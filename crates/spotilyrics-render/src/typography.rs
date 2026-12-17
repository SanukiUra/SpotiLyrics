//! Shape once for both measurement and rendering. A visual line break never
//! resets the logical advance used by the syllable mask.
use glyphon::{
    Attrs, AttrsList, CacheKey, Family, FontSystem, ShapeLine, Shaping, Weight, Wrap,
    cosmic_text::BidiParagraphs, fontdb,
};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use unicode_segmentation::UnicodeSegmentation;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Role {
    #[default]
    Regular,
    Medium,
    Bold,
    Lyric,
    Translation,
    Backing,
}
impl Role {
    pub fn lyric(self) -> bool {
        matches!(self, Self::Lyric | Self::Translation | Self::Backing)
    }
    fn weight(self) -> Weight {
        match self {
            Self::Regular => Weight::NORMAL,
            Self::Translation | Self::Medium => Weight::MEDIUM,
            _ => Weight::BOLD,
        }
    }
}
#[derive(Debug)]
pub(crate) struct Glyph {
    pub key: CacheKey,
    pub weight: u16,
    /// Logical optical size in 1/64 pt. Zero for faces without optical sizing.
    pub optical: u16,
    pub start: usize,
    pub end: usize,
    pub x: f32,
    pub offset: f32,
    pub baseline: f32,
    pub advance: f32,
    pub before: f32,
    pub line_width: f32,
    pub rtl: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stop {
    pub x: f32,
    pub visible: usize,
}
pub(crate) struct Paragraph {
    stops: OnceLock<Vec<Stop>>,
    pub glyphs: Vec<Glyph>,
    pub width: f32,
    pub height: f32,
    pub advance: f32,
    pub rtl: bool,
}
impl Paragraph {
    /// A single monotonically increasing axis across wrapped visual lines.
    /// Adjacent timing units can share a shaped cluster (for example an ffi
    /// ligature). Subdivide it by grapheme, never by UTF-8 byte or surrogate.
    pub fn stops(&self, text: &str) -> &[Stop] {
        self.stops.get_or_init(|| {
            let mut result = vec![Stop::default()];
            let mut cursor = 0;
            for glyphs in self.glyphs.chunk_by(|a, b| a.start == b.start) {
                let start = glyphs[0].start;
                let end = glyphs.iter().map(|g| g.end).max().unwrap();
                let last = glyphs.last().unwrap();
                if start < cursor || end > text.len() || end <= start {
                    continue;
                }
                if start > cursor {
                    append_stops(&mut result, &text[cursor..start], glyphs[0].before);
                }
                append_stops(&mut result, &text[start..end], last.before + last.advance);
                cursor = end;
            }
            if cursor < text.len() {
                append_stops(&mut result, &text[cursor..], self.advance);
            }
            result
        })
    }
}
fn append_stops(result: &mut Vec<Stop>, text: &str, right: f32) {
    let from = result.last().unwrap().x;
    let count = text.graphemes(true).count();
    for (i, cluster) in text.graphemes(true).enumerate() {
        let before = *result.last().unwrap();
        for _ in 1..cluster.encode_utf16().count() {
            result.push(before);
        }
        let visible = if cluster.chars().all(char::is_whitespace) {
            before.visible
        } else {
            result.len()
        };
        let x = if i + 1 == count {
            right
        } else {
            from + (right - from) * (i + 1) as f32 / count as f32
        };
        result.push(Stop {
            x: x.max(before.x),
            visible,
        });
    }
}
#[derive(Hash, PartialEq, Eq)]
struct Key {
    role: Role,
    size: u32,
    width: u32,
}
mod installed;
mod optical;
use installed::Installed;
pub use installed::{FontAvailability, FontOptions, SfPro};

#[cfg_attr(target_os = "linux", path = "typography/linux.rs")]
#[cfg_attr(target_os = "android", path = "typography/android.rs")]
#[cfg_attr(target_os = "macos", path = "typography/macos.rs")]
#[cfg_attr(windows, path = "typography/windows.rs")]
mod system;
#[cfg(target_os = "android")]
pub use system::set_android_font_locales;

#[derive(Hash, PartialEq, Eq, Debug)]
struct NativeFace {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    path: std::path::PathBuf,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    index: u32,
    #[cfg(any(target_os = "macos", windows))]
    postscript: String,
    #[cfg(target_os = "macos")]
    file: Option<std::path::PathBuf>,
}
impl NativeFace {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn file(path: impl Into<std::path::PathBuf>, index: u32) -> Self {
        Self {
            path: path.into(),
            index,
        }
    }
    fn matches(&self, face: &fontdb::FaceInfo) -> bool {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            face.index == self.index
                && match &face.source {
                    fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                        path == &self.path
                    }
                    _ => false,
                }
        }
        #[cfg(any(target_os = "macos", windows))]
        {
            face.post_script_name.eq_ignore_ascii_case(&self.postscript)
        }
    }
    fn resolve(&self, fonts: &mut FontSystem) -> Option<fontdb::ID> {
        if let Some(id) = fonts.db().faces().find(|f| self.matches(f)).map(|f| f.id) {
            return Some(id);
        }
        // A font configured outside the standard directories (including
        // downloaded Android system fonts) may be absent from the initial scan.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            fonts.db_mut().load_font_file(&self.path).ok()?;
            fonts.db().faces().find(|f| self.matches(f)).map(|f| f.id)
        }
        #[cfg(target_os = "macos")]
        {
            system::resolve_instance(fonts, self)
        }
        #[cfg(windows)]
        None
    }
}

fn format_control(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

fn weight_axis(db: &fontdb::Database, id: fontdb::ID) -> Option<(f32, f32)> {
    db.with_face_data(id, |bytes, index| {
        let f = swash::FontRef::from_index(bytes, index as usize)?;
        f.variations()
            .find(|v| v.tag() == swash::tag_from_bytes(b"wght"))
            .map(|v| (v.min_value(), v.max_value()))
    })?
}

const WEIGHTS: [Weight; 3] = [Weight::NORMAL, Weight::MEDIUM, Weight::BOLD];
fn slot(weight: Weight) -> usize {
    match weight {
        Weight::NORMAL => 0,
        Weight::MEDIUM => 1,
        _ => 2,
    }
}

// A face is an OS-selected file + collection index, not just a family.
// Keep this mapping separate from the size-dependent paragraph cache.
#[derive(Default)]
struct Faces {
    installed: Installed,
    options: FontOptions,
    primary: [Option<fontdb::ID>; 3],
    optical: [Option<optical::Face>; 3],
    aliases: HashMap<fontdb::ID, String>,
    resolved: HashMap<NativeFace, Option<fontdb::ID>>,
    glyphs: [HashMap<String, Option<fontdb::ID>>; 3],
}
impl Faces {
    fn new(fonts: &mut FontSystem) -> Self {
        let mut faces = Self {
            installed: Installed::detect(fonts),
            ..Self::default()
        };
        #[cfg(target_os = "macos")]
        system::use_native_sf(fonts, &mut faces.installed);
        let options = FontOptions::default().effective(faces.installed.available());
        faces.configure(fonts, options);
        faces
    }
    fn configure(&mut self, fonts: &mut FontSystem, options: FontOptions) {
        self.options = options;
        self.glyphs.iter_mut().for_each(HashMap::clear);
        for (i, weight) in WEIGHTS.into_iter().enumerate() {
            self.primary[i] = if options.system_western {
                self.lookup(fonts, "A", weight)
            } else {
                self.installed.western[i]
            };
            if let Some(id) = self.primary[i] {
                self.bind(fonts, id);
            }
            self.optical[i] = self.primary[i]
                .filter(|_| !options.system_western)
                .and_then(|id| self.aliases.get(&id))
                .and_then(|alias| optical::Face::detect(fonts, alias));
        }
    }
    fn cjk(&self, i: usize) -> &[fontdb::ID] {
        if self.options.system_cjk {
            &[]
        } else if self.options.traditional {
            &self.installed.traditional[i]
        } else {
            &self.installed.simplified[i]
        }
    }
    fn bind(&mut self, fonts: &mut FontSystem, id: fontdb::ID) {
        if !self.aliases.contains_key(&id)
            && let Some(mut info) = fonts.db().face(id).cloned()
        {
            // Bind the exact file and face, even for multiple installations
            // with identical family, style and weight.
            let alias = format!("SpotiLyrics system face {id}");
            info.id = fontdb::ID::dummy();
            info.families.push((alias.clone(), info.families[0].1));
            fonts.db_mut().push_face_info(info);
            self.aliases.insert(id, alias);
        }
    }
    fn lookup(
        &mut self,
        fonts: &mut FontSystem,
        cluster: &str,
        weight: Weight,
    ) -> Option<fontdb::ID> {
        let family = self
            .installed
            .sf_pro
            .filter(|_| !self.options.system_western);
        let key = system::select(cluster, weight, family)?;
        if let Some(id) = self.resolved.get(&key) {
            return *id;
        }
        let id = key.resolve(fonts);
        if let Some(id) = id {
            self.bind(fonts, id);
        }
        self.resolved.insert(key, id);
        id
    }
    fn resolve(
        &mut self,
        fonts: &mut FontSystem,
        cluster: &str,
        weight: Weight,
    ) -> Option<fontdb::ID> {
        let index = slot(weight);
        if let Some(&cached) = self.glyphs[index].get(cluster) {
            return cached;
        }
        let primary = self.primary[index];
        if cluster.chars().all(char::is_whitespace) {
            return primary;
        }
        let mut covers = |id: &fontdb::ID| {
            fonts.get_font(*id).is_some_and(|font| {
                let cmap = font.as_swash().charmap();
                cluster
                    .chars()
                    .all(|c| c != '\u{fe0f}' && (format_control(c) || cmap.map(c) != 0))
            })
        };
        let local = if installed::east_asian(cluster) {
            self.cjk(index).iter().copied().find(covers)
        } else {
            primary.filter(&mut covers)
        };
        let id = if let Some(id) = local {
            self.bind(fonts, id);
            Some(id)
        } else {
            self.lookup(fonts, cluster, weight).or(primary)
        };
        let cache = &mut self.glyphs[index];
        if cache.len() >= 16384 {
            cache.clear();
        }
        cache.insert(cluster.into(), id);
        id
    }
    fn attrs(&self, fonts: &FontSystem, id: Option<fontdb::ID>, weight: Weight) -> Attrs<'_> {
        if let Some(id) = id
            && let Some(face) = fonts.db().face(id)
            && let Some(alias) = self.aliases.get(&id)
        {
            return Attrs::new()
                .family(Family::Name(alias))
                .style(face.style)
                .stretch(face.stretch)
                .weight(face.weight);
        }
        // A headless system may have no platform font service. Let the
        // shaper try its generic sans family in that case.
        Attrs::new().family(Family::SansSerif).weight(weight)
    }
}

pub struct Typography {
    pub(crate) fonts: FontSystem,
    faces: Faces,
    scale_factor: f32,
    cache: HashMap<Key, HashMap<String, Arc<Paragraph>>>,
    cache_count: usize,
    cache_glyphs: usize,
    line_metrics: [(f32, f32); 3],
}
pub(crate) const OVERSAMPLE: f32 = 2.;
impl Default for Typography {
    fn default() -> Self {
        // Reopening an overlay must not rescan all system font directories.
        static DB: std::sync::LazyLock<(String, fontdb::Database)> =
            std::sync::LazyLock::new(|| {
                #[cfg(target_os = "linux")]
                if let Some(index) = system::database() {
                    return index;
                }
                let (locale, db) = FontSystem::new().into_locale_and_db();
                #[cfg(target_os = "android")]
                let mut db = db;
                #[cfg(target_os = "android")]
                for dir in [
                    "/system/fonts",
                    "/product/fonts",
                    "/system_ext/fonts",
                    "/vendor/fonts",
                ] {
                    db.load_fonts_dir(dir);
                }
                (locale, db)
            });
        Self::with_fonts(FontSystem::new_with_locale_and_db(
            DB.0.clone(),
            DB.1.clone(),
        ))
    }
}
impl Typography {
    fn with_fonts(mut fonts: FontSystem) -> Self {
        let faces = Faces::new(&mut fonts);
        let line_metrics = Self::measure_primary(&mut fonts, &faces);
        Self {
            line_metrics,
            fonts,
            faces,
            scale_factor: 1.,
            cache: HashMap::new(),
            cache_count: 0,
            cache_glyphs: 0,
        }
    }
    fn measure_primary(fonts: &mut FontSystem, faces: &Faces) -> [(f32, f32); 3] {
        faces.primary.map(|id| {
            let Some(font) = id.and_then(|id| fonts.get_font(id)) else {
                return (0.95, 1.2);
            };
            let m = font.as_swash().metrics(&[]).scale(1.);
            // Keep the primary baseline and line box through mixed CJK
            // runs. hhea leading from a fallback can exceed half an em.
            let height = (m.ascent + m.descent).clamp(1., 1.25);
            let baseline = ((height + m.ascent - m.descent) * 0.5).clamp(0.75, 1.);
            (baseline, height)
        })
    }
    pub fn available(&self) -> FontAvailability {
        self.faces.installed.available()
    }
    /// Reuse the OS font database and glyph atlas. Only measurements and
    /// script resolutions depend on the selection.
    pub fn configure(&mut self, wanted: FontOptions) -> bool {
        self.configure_at_scale(wanted, self.scale_factor)
    }
    pub fn configure_at_scale(&mut self, wanted: FontOptions, scale_factor: f32) -> bool {
        let options = wanted.effective(self.available());
        let scale = if scale_factor.is_finite() && scale_factor > 0. {
            scale_factor
        } else {
            1.
        };
        let changed_scale = self.scale_factor != scale;
        self.scale_factor = scale;
        if options != self.faces.options {
            self.faces.configure(&mut self.fonts, options);
            self.line_metrics = Self::measure_primary(&mut self.fonts, &self.faces);
        } else if !changed_scale || self.faces.optical.iter().all(Option::is_none) {
            return false;
        }
        self.cache.clear();
        self.cache_count = 0;
        self.cache_glyphs = 0;
        true
    }
    pub fn families(&mut self) -> (String, String) {
        let mut name = |text: &str| {
            self.faces
                .resolve(&mut self.fonts, text, Weight::BOLD)
                .and_then(|id| self.fonts.db().face(id))
                .and_then(|face| face.families.first())
                .map_or_else(String::new, |f| f.0.clone())
        };
        (name("A"), name("中"))
    }
    /// Report what the shaper actually picked for each script and role.
    /// A family's presence in fontdb alone cannot guarantee it was used.
    pub fn diagnostics(&mut self) -> Vec<String> {
        let available = self.available();
        let status = |found: bool, system: bool| {
            if !found {
                "系统检测不到该字体"
            } else if system {
                "已安装，选用系统字体"
            } else {
                "已选用"
            }
        };
        let mut rows = vec![
            format!(
                "{}   {}",
                available.western_label(),
                status(
                    available.sf_pro.is_some(),
                    self.faces.options.system_western
                )
            ),
            format!(
                "PingFang   {}",
                status(available.pingfang, self.faces.options.system_cjk)
            ),
        ];
        for (name, role) in [
            ("主歌词", Role::Lyric),
            ("译文", Role::Translation),
            ("正文", Role::Regular),
        ] {
            for text in ["Vivi", "潮汐", "ひらがな", "한글"] {
                let shaped = self.shape(text, role, 36., None);
                let mut used = Vec::new();
                for glyph in &shaped.glyphs {
                    if glyph.key.glyph_id == 0 {
                        used.push("missing".to_owned());
                    } else if let Some(face) = self.fonts.db().face(glyph.key.font_id) {
                        let variable = weight_axis(self.fonts.db(), face.id).is_some();
                        let weight = if variable {
                            glyph.weight
                        } else {
                            face.weight.0
                        };
                        let optical = if glyph.optical > 0 {
                            format!(", opsz={}", f32::from(glyph.optical) / 64.)
                        } else {
                            String::new()
                        };
                        let label = format!(
                            "系统 {} ({}, {}{}{optical})",
                            face.families.first().map_or("?", |f| f.0.as_str()),
                            face.post_script_name,
                            if variable { "wght=" } else { "" },
                            weight
                        );
                        if !used.contains(&label) {
                            used.push(label)
                        }
                    }
                }
                rows.push(format!("{name}   {text}   {}", used.join(", ")));
            }
        }
        rows
    }
    pub fn height(&mut self, text: &str, role: Role, size: f32, width: f32) -> f32 {
        self.shape(text, role, size, Some(width)).height
    }
    pub(crate) fn shape(
        &mut self,
        text: &str,
        role: Role,
        size: f32,
        width: Option<f32>,
    ) -> Arc<Paragraph> {
        let size = (size.clamp(1., 512.) * 64.).round() / 64.;
        let width = width.map(|v| (v.max(1.) * 64.).floor() / 64.);
        let key = Key {
            role,
            size: size.to_bits(),
            width: width.unwrap_or(0.).to_bits(),
        };
        if let Some(p) = self
            .cache
            .get(&key)
            .and_then(|paragraphs| paragraphs.get(text))
        {
            return p.clone();
        }
        let weight = role.weight();
        let mut runs = Vec::new();
        for (i, g) in text.grapheme_indices(true) {
            let id = self.faces.resolve(&mut self.fonts, g, weight);
            if runs.last().is_none_or(|&(_, prev)| prev != id) {
                runs.push((i, id));
            }
        }
        let default = self
            .faces
            .attrs(&self.fonts, self.faces.primary[slot(weight)], weight);
        let weight_value = if role == Role::Translation {
            520
        } else {
            weight.0
        };
        let instance = self.faces.optical[slot(weight)]
            .as_ref()
            .map(|face| face.instance(weight_value, size / self.scale_factor));
        let wrap = if width.is_some() {
            Wrap::WordOrGlyph
        } else {
            Wrap::None
        };
        let (base, height) = self.line_metrics[slot(weight)];
        let mut ascent = base * size;
        let line_height = (height * size).ceil();
        if cfg!(target_os = "android") && role.lyric() {
            // Native TextPaint rounds baseline and line height independently.
            ascent = ascent.ceil();
        }
        let mut layout = Paragraph {
            stops: OnceLock::new(),
            glyphs: vec![],
            width: 0.,
            height: 0.,
            advance: 0.,
            rtl: false,
        };
        // Work with the same paragraph and word shaper as Buffer, so
        // variable font positions are available before it decides where to wrap.
        let mut run = 0;
        for paragraph in BidiParagraphs::new(text).chain(text.is_empty().then_some(text)) {
            let base = paragraph.as_ptr() as usize - text.as_ptr() as usize;
            let mut attrs = AttrsList::new(&default);
            let mut at = base;
            while at < base + paragraph.len() {
                while runs.get(run + 1).is_some_and(|&(next, _)| next <= at) {
                    run += 1;
                }
                let end = runs
                    .get(run + 1)
                    .map_or(text.len(), |&(next, _)| next)
                    .min(base + paragraph.len());
                let attr = self.faces.attrs(&self.fonts, runs[run].1, weight);
                if attr != default {
                    attrs.add_span(at - base..end - base, &attr);
                }
                at = end;
            }
            let mut shaped =
                ShapeLine::new(&mut self.fonts, paragraph, &attrs, Shaping::Advanced, 8);
            if let Some(instance) = &instance {
                instance.apply(&mut shaped, paragraph);
            }
            for line in shaped.layout(size, width, wrap, None, None) {
                let first = layout.glyphs.len();
                if first == 0 {
                    layout.rtl = shaped.rtl;
                }
                let origin = line
                    .glyphs
                    .iter()
                    .map(|g| g.x)
                    .reduce(f32::min)
                    .unwrap_or_default();
                for g in line.glyphs {
                    let (key, _, _) = CacheKey::new(
                        g.font_id,
                        g.glyph_id,
                        g.font_size * OVERSAMPLE,
                        (0., 0.),
                        g.cache_key_flags,
                    );
                    layout.glyphs.push(Glyph {
                        key,
                        weight: weight_value,
                        optical: instance.as_ref().map_or(0, |v| v.optical_size(g.font_id)),
                        start: base + g.start,
                        end: base + g.end,
                        x: g.x - origin,
                        offset: g.x_offset * g.font_size,
                        baseline: layout.height + ascent + g.y - g.font_size * g.y_offset,
                        advance: g.w,
                        before: 0.,
                        line_width: line.w,
                        rtl: g.level.is_rtl(),
                    });
                }
                // Layout glyphs are in visual order. Animation follows source order.
                layout.glyphs[first..].sort_by_key(|g| g.start);
                for g in &mut layout.glyphs[first..] {
                    g.before = layout.advance;
                    layout.advance += g.advance;
                }
                layout.height += line_height;
                layout.width = layout.width.max(line.w);
            }
        }
        if self.cache_count >= 2048 || self.cache_glyphs > 100_000 {
            self.cache.clear();
            self.cache_count = 0;
            self.cache_glyphs = 0
        }
        self.cache_glyphs += layout.glyphs.len();
        let p = Arc::new(layout);
        self.cache_count += 1;
        self.cache
            .entry(key)
            .or_default()
            .insert(text.to_owned(), p.clone());
        p
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_empty_host_has_no_optional_families() {
        let fonts = FontSystem::new_with_locale_and_db("en-US".into(), fontdb::Database::new());
        assert_eq!(
            Installed::detect(&fonts).available(),
            FontAvailability::default()
        );
    }
    #[test]
    fn selecting_a_font_invalidates_paragraphs_and_keeps_mixed_line_metrics() {
        let mut ty = Typography::default();
        let p = ty.shape("Vivi", Role::Lyric, 48., None);
        assert_eq!(ty.height("A中文かな", Role::Lyric, 48., 1000.), p.height);
        let available = ty.available();
        let system = FontOptions {
            system_western: true,
            system_cjk: true,
            traditional: false,
        };
        let changed = ty.configure(system);
        assert_eq!(changed, available.sf_pro.is_some() || available.pingfang);
        assert_eq!(
            changed,
            !Arc::ptr_eq(&p, &ty.shape("Vivi", Role::Lyric, 48., None))
        );
        assert!(!ty.configure(system));
        assert_eq!(ty.configure(FontOptions::default()), changed);
        assert_eq!(ty.height("A中文かな", Role::Lyric, 48., 1000.), p.height);
    }
    #[test]
    fn primary_script_and_weight_are_resolved_after_shaping() {
        let mut t = Typography::default();
        for role in [Role::Regular, Role::Translation, Role::Lyric] {
            for text in ["V", "潮", "あ", "한"] {
                let weight = role.weight();
                let Some(id) = t.faces.resolve(&mut t.fonts, text, weight) else {
                    continue;
                };
                if t.fonts.get_font_supported_codepoints_in_word(id, text) != Some(1) {
                    continue;
                }
                let native = t.fonts.db().face(id).unwrap().post_script_name.clone();
                let p = t.shape(text, role, 38., None);
                assert!(!p.glyphs.is_empty());
                for g in &p.glyphs {
                    let face = t.fonts.db().face(g.key.font_id).unwrap();
                    assert_eq!(
                        face.post_script_name, native,
                        "wrong face for {text} at {weight:?}"
                    );
                    assert_ne!(g.key.glyph_id, 0);
                }
            }
        }
    }
    #[test]
    fn optical_size_tracks_logical_points_and_keeps_utf16_stops() {
        let mut ty = Typography::default();
        if ty.faces.optical[2].is_none() {
            // On hosts with both Display and the variable family installed,
            // exercise the latter without changing the user's selection.
            let Some(face) = ty
                .fonts
                .db()
                .faces()
                .find(|f| {
                    f.post_script_name == "SFPro-Regular"
                        && weight_axis(ty.fonts.db(), f.id).is_some()
                })
                .cloned()
            else {
                return;
            };
            let mut db = fontdb::Database::new();
            db.push_face_info(face);
            ty = Typography::with_fonts(FontSystem::new_with_locale_and_db("en-US".into(), db));
        }
        if ty.faces.optical[2].is_none() {
            return;
        }
        let text = "Vivi office AV";
        let first = ty.shape(text, Role::Lyric, 36., None);
        let large = first.glyphs[0].optical;
        assert!(
            first
                .glyphs
                .iter()
                .all(|g| g.optical == large && g.weight == 700)
        );
        assert!(ty.configure_at_scale(FontOptions::default(), 2.));
        let second = ty.shape(text, Role::Lyric, 36., None);
        assert!(!ty.configure_at_scale(FontOptions::default(), 2.));
        let small = second.glyphs[0].optical;
        assert!(second.glyphs.iter().all(|g| g.optical == small));
        assert!(large > small && small > 0);
        assert!((first.width - second.width).abs() > 0.1);
        let logical = ty.shape(text, Role::Lyric, 36., Some(110.));
        assert!(logical.height > second.height && logical.width <= 110.01);
        let stops = logical.stops(text);
        assert_eq!(stops.len(), text.encode_utf16().count() + 1);
        assert!(stops.windows(2).all(|w| w[0].x <= w[1].x));
        ty.configure_at_scale(FontOptions::default(), 1.);
        assert!((ty.shape(text, Role::Lyric, 18., None).width * 2. - second.width).abs() < 0.01);
    }

    #[test]
    fn explicit_breaks_keep_source_indices_in_mixed_script_paragraphs() {
        let mut ty = Typography::default();
        let text = "first\n海と空\n\nVivi\u{2029}last";
        let shape = ty.shape(text, Role::Lyric, 32., None);
        for word in ["first", "海", "Vivi", "last"] {
            let at = text.find(word).unwrap();
            assert!(shape.glyphs.iter().any(|g| g.start == at), "{word}");
        }
        assert_eq!(shape.stops(text).len(), text.encode_utf16().count() + 1);
        assert!(ty.shape("", Role::Regular, 18., None).height > 0.);
    }

    #[test]
    fn ligature_splits_and_grapheme_boundaries() {
        let mut points = vec![Stop::default()];
        append_stops(&mut points, "ffi", 15.);
        append_stops(&mut points, "🎵", 30.);
        append_stops(&mut points, "a\u{0301}", 40.);
        append_stops(&mut points, "  ", 48.);
        assert_eq!(
            points.iter().map(|s| s.x).collect::<Vec<_>>(),
            [0., 5., 10., 15., 15., 30., 30., 40., 44., 48.]
        );
        assert_eq!(points.last().unwrap().visible, 7);
    }
    #[test]
    fn wraps_without_resizing_or_losing_time() {
        let mut typefaces = Typography::default();
        let text = "Before dawn 晨曦 across the 🌊 sea";
        let large = typefaces.shape(text, Role::Lyric, 34., Some(1200.));
        let narrow = typefaces.shape(text, Role::Lyric, 34., Some(135.));
        assert!(narrow.height > large.height);
        assert!(narrow.width <= 136.);
        assert!(
            narrow
                .glyphs
                .iter()
                .all(|g| f32::from_bits(g.key.font_size_bits) == 68.)
        );
        let stops = narrow.stops(text);
        assert_eq!(stops.len(), text.encode_utf16().count() + 1);
        assert!(stops.windows(2).all(|pair| pair[0].x <= pair[1].x));
        assert!(stops[stops.len() - 2].x > narrow.width);
        assert_eq!(stops.last().unwrap().x, narrow.advance);
        assert!(Arc::ptr_eq(
            &narrow,
            &typefaces.shape(text, Role::Lyric, 34., Some(135.))
        ));
    }
}
