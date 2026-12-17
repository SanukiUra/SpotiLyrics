//! Shape the selected variable SF Pro at its logical point size. Cosmic Text
//! resolves fonts, scripts and breaks, but its default face has no variations.
//! Apply the same optical size and weight used by the rasterizer before wrap.
use glyphon::{Font, FontSystem, ShapeGlyph, ShapeLine, cosmic_text::rustybuzz as rb, fontdb};
use std::sync::Arc;

pub(super) struct Face {
    font: Arc<Font>,
    min: f32,
    max: f32,
}

impl Face {
    pub(super) fn detect(fonts: &mut FontSystem, alias: &str) -> Option<Self> {
        let id = fonts.db().query(&fontdb::Query {
            families: &[fontdb::Family::Name(alias)],
            ..Default::default()
        })?;
        let font = fonts.get_font(id)?;
        let axis = font
            .as_swash()
            .variations()
            .find(|v| v.tag() == swash::tag_from_bytes(b"opsz"))?;
        let (min, max) = (axis.min_value(), axis.max_value());
        (min > 0. && min < max).then_some(Self { font, min, max })
    }

    pub(super) fn instance(&self, weight: u16, points: f32) -> Instance<'_> {
        let optical = (points.clamp(self.min, self.max) * 64.).round() as u16;
        let mut face = self.font.rustybuzz().clone();
        face.set_points_per_em(Some(points));
        // This version of ttf-parser remaps all normalized coordinates
        // through avar on each write. SF Pro has a linear weight axis and
        // nonlinear optical sizes, so opsz must be set last.
        face.set_variations(&[
            rb::Variation {
                tag: rb::ttf_parser::Tag::from_bytes(b"wght"),
                value: f32::from(weight),
            },
            rb::Variation {
                tag: rb::ttf_parser::Tag::from_bytes(b"opsz"),
                value: f32::from(optical) / 64.,
            },
        ]);
        Instance {
            id: self.font.id(),
            face,
            optical,
        }
    }
}

pub(super) struct Instance<'a> {
    id: fontdb::ID,
    face: rb::Face<'a>,
    optical: u16,
}

impl Instance<'_> {
    pub(super) fn optical_size(&self, id: fontdb::ID) -> u16 {
        if self.id == id { self.optical } else { 0 }
    }

    pub(super) fn apply(&self, line: &mut ShapeLine, text: &str) {
        let mut buffer = rb::UnicodeBuffer::new();
        for span in &mut line.spans {
            let direction = if span.level.is_rtl() {
                rb::Direction::RightToLeft
            } else {
                rb::Direction::LeftToRight
            };
            for word in &mut span.words {
                for run in word.glyphs.chunk_by_mut(|a, b| a.font_id == b.font_id) {
                    if run[0].font_id != self.id {
                        continue;
                    }
                    // Keep the existing cluster ranges for ligatures and the
                    // lyric timeline. Tabs already have a paragraph-relative advance.
                    let start = run.iter().map(|g| g.start).min().unwrap();
                    let end = run.iter().map(|g| g.end).max().unwrap();
                    let Some(part) = text.get(start..end).filter(|s| !s.contains('\t')) else {
                        continue;
                    };
                    buffer.set_direction(direction);
                    buffer.push_str(part);
                    buffer.guess_segment_properties();
                    let result = rb::shape(&self.face, &[], buffer);
                    self.apply_positions(run, start, line.rtl, &result);
                    buffer = result.clear();
                }
            }
        }
    }

    fn apply_positions(
        &self,
        run: &mut [ShapeGlyph],
        start: usize,
        rtl: bool,
        result: &rb::GlyphBuffer,
    ) {
        // Cosmic Text stores each word in reverse visual order in RTL paragraphs.
        let index = |i: usize| if rtl { result.len() - 1 - i } else { i };
        let infos = result.glyph_infos();
        if infos.len() != run.len()
            || run.iter().enumerate().any(|(i, g)| {
                let info = infos[index(i)];
                info.glyph_id == 0 || info.cluster as usize + start != g.start
            })
        {
            return;
        }
        let em = self.face.units_per_em() as f32;
        for (i, glyph) in run.iter_mut().enumerate() {
            let j = index(i);
            let pos = &result.glyph_positions()[j];
            glyph.glyph_id = infos[j].glyph_id as u16;
            glyph.x_advance = pos.x_advance as f32 / em;
            glyph.y_advance = pos.y_advance as f32 / em;
            glyph.x_offset = pos.x_offset as f32 / em;
            glyph.y_offset = pos.y_offset as f32 / em;
        }
    }
}
