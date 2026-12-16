//! Ask Fontconfig for the actual file and face, including user substitutions.
//! Never run fc-match in the render loop.
use super::{NativeFace, Weight, fontdb};
use fontconfig::{
    CharSet, FC_FAMILY, FC_WEIGHT, FC_WEIGHT_BOLD, FC_WEIGHT_MEDIUM, FC_WEIGHT_REGULAR, Fontconfig,
    Pattern,
};
use std::{collections::BTreeMap, sync::LazyLock};

static FC: LazyLock<Option<Fontconfig>> = LazyLock::new(Fontconfig::new);

// Enumerate active faces instead of scanning hard-coded directories. This
// includes user directories and respects Fontconfig rejectfont rules.
pub(super) fn database() -> Option<(String, fontdb::Database)> {
    let fc = FC.as_ref()?;
    let mut objects = fontconfig::ObjectSet::new(fc).ok()?;
    objects.add(fontconfig::FC_FILE).ok()?;
    objects.add(fontconfig::FC_INDEX).ok()?;
    let pattern = Pattern::new(fc).ok()?;
    let list = fontconfig::list_fonts(&pattern, Some(&objects)).ok()?;
    let mut files = BTreeMap::<std::path::PathBuf, Vec<u32>>::new();
    for face in list.iter() {
        if let Ok(file) = face.filename() {
            let i = (face.face_index().unwrap_or(0) & 0xffff) as u32;
            files.entry(file.into()).or_default().push(i);
        }
    }
    let mut db = fontdb::Database::new();
    for file in files.keys() {
        let _ = db.load_font_file(file);
    }
    let excluded: Vec<_> = db
        .faces()
        .filter_map(|f| {
            let fontdb::Source::File(path) = &f.source else {
                return None;
            };
            (!files.get(path)?.contains(&f.index)).then_some(f.id)
        })
        .collect();
    for id in excluded {
        db.remove_face(id);
    }
    let locale = sys_locale::get_locale().unwrap_or_else(|| "en-US".to_owned());
    Some((locale, db))
}

pub(super) fn select(text: &str, weight: Weight, use_sf: bool) -> Option<NativeFace> {
    let fc = FC.as_ref()?;
    let mut pattern = Pattern::new(fc).ok()?;
    if use_sf {
        // Use the real name in Fontconfig rules, never the private shaper alias.
        pattern.add_string(FC_FAMILY, c"SF Pro Display").ok()?;
    } else {
        pattern.add_string(FC_FAMILY, c"sans-serif").ok()?;
    }
    pattern
        .add_integer(
            FC_WEIGHT,
            match weight {
                Weight::NORMAL => FC_WEIGHT_REGULAR,
                Weight::MEDIUM => FC_WEIGHT_MEDIUM,
                _ => FC_WEIGHT_BOLD,
            },
        )
        .ok()?;
    let mut chars = CharSet::new(fc).ok()?;
    for c in text.chars().filter(|&c| !super::format_control(c)) {
        chars.add_char(c).ok()?;
    }
    pattern.add_charset(chars).ok()?;
    let font = pattern.font_match().ok()?;
    // The high bits identify a named variable instance. The atlas applies
    // the actual requested wght value at rasterization.
    Some(NativeFace::file(
        font.filename().ok()?,
        (font.face_index().ok()? & 0xffff) as u32,
    ))
}
