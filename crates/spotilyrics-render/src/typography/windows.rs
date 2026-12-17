//! DirectWrite maps a UTF-16 grapheme using the user's locale and installed
//! fallback collection. Keep the analysis text alive for the entire call.
use super::{NativeFace, SfPro, Weight};
use std::ptr::null_mut;
use windows::{
    Win32::{Foundation::BOOL, Globalization::GetUserDefaultLocaleName, Graphics::DirectWrite::*},
    core::{Result, implement, w},
};

#[implement(IDWriteTextAnalysisSource)]
struct Source {
    text: Vec<u16>,
    locale: [u16; 85],
}
impl Source_Impl {
    fn slice(&self, range: std::ops::Range<usize>, data: *mut *mut u16, len: *mut u32) {
        let text = self.text.get(range).unwrap_or_default();
        // SAFETY: DirectWrite provides writable out-parameters. The callback
        // only lends immutable storage owned by this COM object.
        unsafe {
            *data = if text.is_empty() {
                null_mut()
            } else {
                text.as_ptr().cast_mut()
            };
            *len = text.len() as u32;
        }
    }
}
#[allow(non_snake_case)]
impl IDWriteTextAnalysisSource_Impl for Source_Impl {
    fn GetTextAtPosition(&self, at: u32, data: *mut *mut u16, len: *mut u32) -> Result<()> {
        self.slice(at as usize..self.text.len(), data, len);
        Ok(())
    }
    fn GetTextBeforePosition(&self, at: u32, data: *mut *mut u16, len: *mut u32) -> Result<()> {
        self.slice(0..at as usize, data, len);
        Ok(())
    }
    fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }
    fn GetLocaleName(&self, at: u32, len: *mut u32, name: *mut *mut u16) -> Result<()> {
        // SAFETY: the zero-terminated locale lives as long as the source.
        unsafe {
            *len = (self.text.len() as u32).saturating_sub(at);
            *name = self.locale.as_ptr().cast_mut();
        }
        Ok(())
    }
    fn GetNumberSubstitution(
        &self,
        at: u32,
        len: *mut u32,
        sub: *mut Option<IDWriteNumberSubstitution>,
    ) -> Result<()> {
        // SAFETY: both out-parameters are supplied by the DirectWrite caller.
        unsafe {
            *len = (self.text.len() as u32).saturating_sub(at);
            sub.write(None);
        }
        Ok(())
    }
}
thread_local! {
    static FALLBACK:Option<IDWriteFontFallback>={
        // SAFETY: use a shared factory on the calling render thread.
        unsafe{DWriteCreateFactory::<IDWriteFactory2>(DWRITE_FACTORY_TYPE_SHARED).and_then(|f|f.GetSystemFontFallback()).ok()}
    };
}
pub(super) fn select(text: &str, weight: Weight, sf: Option<SfPro>) -> Option<NativeFace> {
    let fallback = FALLBACK.with(Clone::clone)?;
    let text: Vec<u16> = text.encode_utf16().collect();
    let n = u32::try_from(text.len()).ok()?;
    let mut locale = [0; 85];
    let (mut count, mut face, mut scaling) = (0, None, 1.);
    // SAFETY: the source owns all text and locale storage. COM pointers
    // remain live during the synchronous mapping and name lookup.
    unsafe {
        GetUserDefaultLocaleName(&mut locale);
        let source: IDWriteTextAnalysisSource = Source { text, locale }.into();
        fallback
            .MapCharacters(
                &source,
                0,
                n,
                None::<&IDWriteFontCollection>,
                match sf {
                    Some(SfPro::Display) => w!("SF Pro Display"),
                    Some(SfPro::Standard | SfPro::System) => w!("SF Pro"),
                    Some(SfPro::Text) => w!("SF Pro Text"),
                    Some(SfPro::Rounded) => w!("SF Pro Rounded"),
                    None => w!("Segoe UI"),
                },
                DWRITE_FONT_WEIGHT(weight.0.into()),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                &mut count,
                &mut face,
                &mut scaling,
            )
            .ok()?;
        let mut names = None;
        let mut exists = BOOL::default();
        face?
            .GetInformationalStrings(
                DWRITE_INFORMATIONAL_STRING_POSTSCRIPT_NAME,
                &mut names,
                &mut exists,
            )
            .ok()?;
        let names = names?;
        let mut buf = vec![0; names.GetStringLength(0).ok()? as usize + 1];
        names.GetString(0, &mut buf).ok()?;
        buf.pop();
        Some(NativeFace {
            postscript: String::from_utf16(&buf).ok()?,
        })
    }
}
