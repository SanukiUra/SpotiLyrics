//! Let Core Text choose the language-sensitive cascade for the same SF
//! font used to shape the Latin run, including user-installed fonts.
use super::{FontSystem, NativeFace, WEIGHTS, Weight, fontdb, slot, weight_axis};
use core_foundation::{
    base::{CFRange, TCFType},
    string::{CFString, CFStringRef},
};
use core_text::font::{self, CTFont, CTFontRef};
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    fn CTFontCreateForString(font: CTFontRef, text: CFStringRef, range: CFRange) -> CTFontRef;
}
thread_local! {
    static SYSTEM: [CTFont; 3] = WEIGHTS.map(|weight| {
        let kind = if weight == Weight::BOLD {font::kCTFontEmphasizedSystemFontType}
                   else {font::kCTFontSystemFontType};
        font::new_ui_font_for_language(kind, 16., None)
    });
    static DISPLAY: [Option<CTFont>; 3] = ["SFProDisplay-Regular", "SFProDisplay-Medium", "SFProDisplay-Bold"]
        .map(|name| font::new_from_name(name, 16.).ok());
}
pub(super) fn select(text: &str, weight: Weight, use_sf: bool) -> Option<NativeFace> {
    let s = CFString::new(text);
    let base = DISPLAY
        .with(|fonts| {
            if use_sf {
                fonts[slot(weight)].clone()
            } else {
                None
            }
        })
        .unwrap_or_else(|| SYSTEM.with(|fonts| fonts[slot(weight)].clone()));
    // SAFETY: both borrowed Core Foundation objects live through the call,
    // the range is in UTF-16 units, and Create transfers ownership.
    let font = unsafe {
        let reference = CTFontCreateForString(
            base.as_concrete_TypeRef(),
            s.as_concrete_TypeRef(),
            CFRange::init(0, s.char_len()),
        );
        if reference.is_null() {
            return None;
        }
        CTFont::wrap_under_create_rule(reference)
    };
    Some(NativeFace {
        postscript: font.postscript_name(),
        file: font.url().and_then(|url| url.to_path()),
    })
}

// Core Text can name a variable instance (e.g. the emphasized UI font)
// which has no separate PostScript entry in fontdb. Resolve the backing
// font chosen by Core Text, then let the glyph scaler apply the wght axis.
// Never guess a collection index when multiple faces share a file.
pub(super) fn resolve_instance(fonts: &mut FontSystem, key: &NativeFace) -> Option<fontdb::ID> {
    let path = key.file.as_ref()?;
    let same_file = |f: &fontdb::FaceInfo| match &f.source {
        fontdb::Source::File(p) | fontdb::Source::SharedFile(p, _) => p == path,
        _ => false,
    };
    if !fonts.db().faces().any(same_file) {
        fonts.db_mut().load_font_file(path).ok()?;
    }
    let db = fonts.db();
    if let Some(face) = db.faces().find(|f| same_file(f) && key.matches(f)) {
        return Some(face.id);
    }
    let mut faces = db.faces().filter(|f| same_file(f));
    let first = faces.next()?;
    if faces.any(|other| other.index != first.index) || weight_axis(db, first.id).is_none() {
        return None;
    }
    Some(first.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_ui_cuts_resolve_to_the_native_face_before_shaping() {
        let mut t = super::super::Typography::default();
        for weight in WEIGHTS {
            let wanted = select("V", weight, false).unwrap();
            let id = wanted
                .resolve(&mut t.fonts)
                .expect("missing native system UI instance");
            assert!(!t.fonts.db().face(id).unwrap().monospaced);
        }
    }
}
