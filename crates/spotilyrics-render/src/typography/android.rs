//! NDK font matching follows the device's font customization, locale list
//! and system fallback XML. Available on every supported device (API 29+).
use super::{NativeFace, Weight};
use std::{
    cell::RefCell,
    ffi::OsStr,
    ffi::{CStr, CString, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr,
};
#[link(name = "android")]
unsafe extern "C" {
    fn AFontMatcher_create() -> *mut c_void;
    fn AFontMatcher_destroy(matcher: *mut c_void);
    fn AFontMatcher_setStyle(matcher: *mut c_void, weight: u16, italic: bool);
    fn AFontMatcher_setLocales(matcher: *mut c_void, tags: *const c_char);
    fn AFontMatcher_match(
        matcher: *const c_void,
        family: *const c_char,
        text: *const u16,
        len: u32,
        matched: *mut u32,
    ) -> *mut c_void;
    fn AFont_getFontFilePath(font: *const c_void) -> *const c_char;
    fn AFont_getCollectionIndex(font: *const c_void) -> usize;
    fn AFont_close(font: *mut c_void);
}
thread_local! {static LOCALES:RefCell<Option<CString>>=const {RefCell::new(None)};}
pub fn set_android_font_locales(tags: &str) {
    LOCALES.with_borrow_mut(|value| *value = CString::new(tags).ok().filter(|v| !v.is_empty()));
}
pub(super) fn select(text: &str, weight: Weight, use_sf: bool) -> Option<NativeFace> {
    let units: Vec<_> = text.encode_utf16().collect();
    let len = u32::try_from(units.len()).ok().filter(|&n| n != 0)?;
    // SAFETY: the matcher lives only for this call. Strings remain alive
    // through match(), and the result's path is copied before AFont_close.
    unsafe {
        let matcher = AFontMatcher_create();
        if matcher.is_null() {
            return None;
        }
        AFontMatcher_setStyle(matcher, weight.0, false);
        let font = LOCALES.with_borrow(|locales| {
            if let Some(tags) = locales {
                AFontMatcher_setLocales(matcher, tags.as_ptr());
            }
            AFontMatcher_match(
                matcher,
                if use_sf {
                    c"SF Pro Display"
                } else {
                    c"sans-serif"
                }
                .as_ptr(),
                units.as_ptr(),
                len,
                ptr::null_mut(),
            )
        });
        AFontMatcher_destroy(matcher);
        if font.is_null() {
            return None;
        }
        let file = AFont_getFontFilePath(font);
        let index = AFont_getCollectionIndex(font);
        let result = (!file.is_null()).then(|| {
            NativeFace::file(
                Path::new(OsStr::from_bytes(CStr::from_ptr(file).to_bytes())),
                index as u32,
            )
        });
        AFont_close(font);
        result
    }
}
