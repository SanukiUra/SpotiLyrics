//! Let Core Text choose the language-sensitive cascade for the same SF
//! font used to shape the Latin run, including user-installed fonts.
use super::{FontSystem, Installed, NativeFace, SfPro, WEIGHTS, Weight, fontdb, slot, weight_axis};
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
}
/// The built-in SF Pro is a private UI face on recent macOS releases.
/// Query the UI font instead of trying to open private PostScript names.
/// A substitute returned for an unavailable named font is not evidence.
pub(super) fn use_native_sf(fonts: &mut FontSystem, installed: &mut Installed) {
    if installed.sf_pro.is_some_and(|sf| sf < SfPro::System) {
        return;
    }
    let mut cuts = [None; 3];
    for (cut, weight) in cuts.iter_mut().zip(WEIGHTS) {
        let Some(key) = select("A", weight, None) else {
            return;
        };
        let name = key.postscript.trim_start_matches('.');
        let is_sf = [
            "SFNS-",
            "SFNSDisplay-",
            "SFNSText-",
            "SFPro-",
            "SFProDisplay-",
            "SFProText-",
        ]
        .iter()
        .any(|prefix| name.starts_with(prefix));
        if !is_sf {
            return;
        }
        let Some(id) = key.resolve(fonts) else { return };
        let Some(font) = fonts.get_font(id) else {
            return;
        };
        let cmap = font.as_swash().charmap();
        if cmap.map('A') == 0 || cmap.map('a') == 0 {
            return;
        }
        *cut = Some(id);
    }
    installed.western = cuts;
    installed.sf_pro = Some(SfPro::System);
}
pub(super) fn select(text: &str, weight: Weight, sf: Option<SfPro>) -> Option<NativeFace> {
    let s = CFString::new(text);
    let base = sf
        .filter(|sf| *sf != SfPro::System)
        .and_then(|family| font::new_from_name(family.label(), 16.).ok())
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
            let wanted = select("V", weight, None).unwrap();
            let id = wanted
                .resolve(&mut t.fonts)
                .expect("missing native system UI instance");
            assert!(!t.fonts.db().face(id).unwrap().monospaced);
        }
    }
    #[test]
    fn variable_ui_font_matches_core_text_across_optical_sizes() {
        use super::super::{Role, Typography};
        use core_foundation::attributed_string::CFMutableAttributedString;
        use core_text::{line::CTLine, string_attributes::kCTFontAttributeName};

        // Isolate the built-in UI font even if the user installed Display.
        let mut ty = Typography::with_fonts(FontSystem::new_with_locale_and_db(
            "en-US".into(),
            fontdb::Database::new(),
        ));
        assert_eq!(ty.available().sf_pro, Some(SfPro::System));
        if ty.faces.optical[0].is_none() {
            return;
        }
        let sample = "Vivi office AV";
        for points in [13., 17., 18., 22., 28., 36., 48.] {
            for (role, kind) in [
                (Role::Regular, font::kCTFontSystemFontType),
                (Role::Lyric, font::kCTFontEmphasizedSystemFontType),
            ] {
                let font = font::new_ui_font_for_language(kind, points, None);
                let mut text = CFMutableAttributedString::new();
                text.replace_str(&CFString::new(sample), CFRange::init(0, 0));
                // SAFETY: Core Text exports an immutable attribute key.
                text.set_attribute(
                    CFRange::init(0, text.char_len()),
                    unsafe { kCTFontAttributeName },
                    &font,
                );
                let native = CTLine::new_with_attributed_string(text.as_concrete_TypeRef())
                    .get_typographic_bounds()
                    .width;
                let width = ty.shape(sample, role, points as f32, None).width;
                assert!(
                    (f64::from(width) - native).abs() < 0.25,
                    "{points} pt {role:?}: Rust {width}, Core Text {native}"
                );
            }
        }
    }

    #[test]
    fn apple_ui_font_is_available_without_installing_display() {
        let mut t = super::super::Typography::default();
        let mut system = Installed::default();
        use_native_sf(&mut t.fonts, &mut system);
        assert_eq!(system.available().sf_pro, Some(SfPro::System));
        for id in system.western {
            assert!(t.fonts.get_font(id.unwrap()).is_some());
        }
        assert!(t.available().sf_pro.is_some());
    }
}
