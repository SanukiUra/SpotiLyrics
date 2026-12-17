//! Precompute lift and emphasis when lyrics change. The highlight sweep still
//! reads the original UTF-16 timing directly from the sheet.
mod segment;

use crate::{critical, floating_progress, glow};
use spotilyrics_core::{Row, Sheet, byte_at_utf16};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub bytes: Range<usize>,
    pub lift: f32,
    pub glow: f32,
    pub scale: f32,
    pub word: Range<usize>,
}
struct Word {
    bytes: Range<usize>,
    start: i64,
    end: i64,
    kind: Kind,
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Sustained,
    Semantic,
}

fn source_parts(row: &Row) -> Vec<Word> {
    let mut parts = Vec::new();
    let mut from = 0;
    let mut units = 0;
    for &[offset, len, start, end, emphasis] in &row.timing {
        if offset < units || len <= 0 {
            continue;
        }
        let Some(skip) = byte_at_utf16(&row.text[from..], (offset - units) as usize) else {
            continue;
        };
        let left = from + skip;
        let Some(size) = byte_at_utf16(&row.text[left..], len as usize) else {
            continue;
        };
        from = left + size;
        units = offset + len;
        // Legacy lyric sources suppress emphasis on an isolated Han character.
        // Restore it here, using that note's own duration, never the sum of a word.
        let text = row.text[left..from].trim();
        let sustained = end.saturating_sub(start) > 1000
            && (emphasis > 0 || text.graphemes(true).count() == 1 && segment::is_cjk(text));
        parts.push(Word {
            bytes: left..from,
            start,
            end,
            kind: if sustained {
                Kind::Sustained
            } else {
                Kind::Plain
            },
        })
    }
    parts
}

fn words(row: &Row, parts: Vec<Word>) -> Vec<Word> {
    let groups = segment::groups(&row.text);
    if groups.is_empty() {
        return parts;
    }
    // Intersect dictionary ranges with the timed spans. An interval that
    // crosses a word or script boundary keeps its original times on both sides.
    let mut result = Vec::<Word>::new();
    let mut groups = groups.into_iter().peekable();
    for p in parts {
        let mut left = p.bytes.start;
        while left < p.bytes.end {
            while groups.next_if(|g| g.end <= left).is_some() {}
            let group = groups.peek();
            let inside = group.is_some_and(|g| g.contains(&left));
            let right = match group {
                Some(g) if inside => g.end.min(p.bytes.end),
                Some(g) => g.start.min(p.bytes.end),
                None => p.bytes.end,
            };
            if let Some(g) = group.filter(|_| inside)
                && let Some(last) = result.last_mut()
                && last.bytes.start >= g.start
                && last.bytes.end == left
            {
                last.bytes.end = right;
                last.start = last.start.min(p.start);
                last.end = last.end.max(p.end);
            } else if !row.text[left..right].trim().is_empty() {
                result.push(Word {
                    bytes: left..right,
                    start: p.start,
                    end: p.end,
                    kind: if inside { Kind::Semantic } else { p.kind },
                });
            }
            left = right;
        }
    }
    result
}
// The native transform origin depends on the glyph's position in its visual word.
pub fn shine_anchor(local: f32, width: f32, word_width: f32, characters: usize) -> f32 {
    if width <= 0. || word_width <= 0. {
        return 0.5;
    }
    let f = (local + width * 0.5) / word_width;
    let ratio = match characters {
        1 => 0.5,
        2 => 0.55 - 0.1 * f,
        3 => 0.525 - 0.05 * f,
        4 => 0.45 + 0.1 * f,
        5 => 0.425 + 0.15 * f,
        6 => 0.4 + 0.2 * f,
        _ => 0.375 + 0.25 * f,
    };
    (ratio * word_width - local) / width
}
pub fn scale_envelope(t: f64, response: f64, lead: f64) -> f64 {
    if t <= 0. || response <= 0. {
        return 0.;
    }
    if t <= lead {
        critical(t, response)
    } else {
        critical(lead, response) * (1. - critical(t - lead, response))
    }
}
/// A sheet is immutable once prepared so timing and byte ranges always match.
/// The main and floating surfaces share this data, even when seeking separately.
#[derive(Default)]
pub struct PreparedSheet {
    sheet: Sheet,
    animations: Vec<Voices>,
}

struct Voices {
    lead: Timeline,
    backing: Timeline,
}

impl From<Sheet> for PreparedSheet {
    fn from(sheet: Sheet) -> Self {
        let animations = sheet
            .rows
            .iter()
            .map(|row| Voices {
                lead: Timeline::new(row),
                backing: row
                    .backing_row
                    .as_deref()
                    .map(Timeline::new)
                    .unwrap_or_default(),
            })
            .collect();
        Self { sheet, animations }
    }
}

impl std::ops::Deref for PreparedSheet {
    type Target = Sheet;
    fn deref(&self) -> &Sheet {
        &self.sheet
    }
}

impl PreparedSheet {
    pub fn poses(&self, index: usize, ms: i64, release: Option<f64>) -> Vec<Pose> {
        self.animations[index].lead.poses(ms, release)
    }
    pub fn backing_poses(&self, index: usize, ms: i64) -> Vec<Pose> {
        self.animations[index].backing.poses(ms, None)
    }
}

#[derive(Default)]
struct Timeline(Vec<Motion>);

// Only a genuine sustained source interval can supply a shine envelope.
// Lifting a dictionary word together must not light all its syllables.
struct Shine {
    start: i64,
    seconds: f64,
    delay: f64,
    lead: f64,
}

impl Shine {
    fn at(&self, ms: i64) -> (f32, f32, f32) {
        let elapsed = ms.saturating_sub(self.start) as f64 / 1000.;
        let t = elapsed - self.delay;
        let response = self.seconds.min(3.);
        let expand = scale_envelope(t, response, self.lead) * (self.seconds - 1.).clamp(0., 1.);
        (
            critical(t, response) as f32,
            glow(elapsed, self.seconds) as f32,
            0.14 * expand as f32,
        )
    }
}

fn shines(text: &str, parts: &[Word]) -> Vec<(usize, Shine)> {
    let mut out = Vec::new();
    for p in parts.iter().filter(|p| p.kind == Kind::Sustained) {
        let letters = text[p.bytes.clone()]
            .grapheme_indices(true)
            .filter(|(_, g)| !g.trim().is_empty());
        let count = letters.clone().count().max(1) as f64;
        let duration = p.end.saturating_sub(p.start) as f64;
        let step = (duration * 0.4 / count).min(400.);
        let seconds = duration / 1000.;
        for (i, (offset, _)) in letters.enumerate() {
            out.push((
                p.bytes.start + offset,
                Shine {
                    start: p.start,
                    seconds,
                    delay: ((i + 1) as f64 * step).round_ties_even() / 1000.,
                    lead: seconds / (count * 0.5),
                },
            ));
        }
    }
    out
}

struct Motion {
    bytes: Range<usize>,
    word: Range<usize>,
    start: i64,
    lift_ms: f64,
    semantic: bool,
    shine: Option<Shine>,
}

impl Timeline {
    fn new(row: &Row) -> Self {
        if row.timing.is_empty() || row.text.len() > 4096 {
            return Self::default();
        }
        let parts = source_parts(row);
        let mut shines = shines(&row.text, &parts).into_iter().peekable();
        let mut motions = Vec::with_capacity(parts.len());
        for word in words(row, parts) {
            let duration = word.end.saturating_sub(word.start) as f64;
            let lift_ms = (duration.clamp(900., 1300.) * 1.76).round_ties_even();
            if word.kind == Kind::Plain {
                motions.push(Motion {
                    bytes: word.bytes.clone(),
                    word: word.bytes,
                    start: word.start,
                    lift_ms,
                    semantic: false,
                    shine: None,
                });
                continue;
            }
            let semantic = word.kind == Kind::Semantic;
            for (i, (offset, letter)) in row.text[word.bytes.clone()]
                .grapheme_indices(true)
                .filter(|(_, g)| !g.trim().is_empty())
                .enumerate()
            {
                let left = word.bytes.start + offset;
                // A source can split a combining sequence that renders as one glyph.
                // Don't let an unmatched mark block all later accents.
                while shines.next_if(|(at, _)| *at < left).is_some() {}
                let shine = shines.next_if(|(at, _)| *at == left).map(|(_, s)| s);
                // A small fixed ripple travels within each word. Word starts
                // and the syllable sweep remain on the source clock.
                let delay = if semantic { i as i64 * 30 } else { 0 };
                motions.push(Motion {
                    bytes: left..left + letter.len(),
                    word: word.bytes.clone(),
                    start: word.start.saturating_add(delay),
                    lift_ms,
                    semantic,
                    shine,
                });
            }
        }
        Self(motions)
    }

    /// Lift in logical pixels. Release is measured from the previous row losing focus.
    fn poses(&self, ms: i64, release: Option<f64>) -> Vec<Pose> {
        let weight = release.map_or(1., |dt| {
            (1. - floating_progress(dt / 240.)) / (1. - floating_progress(0.))
        }) as f32;
        if weight <= 0. {
            return vec![];
        }
        let mut out = Vec::with_capacity(self.0.len());
        for m in &self.0 {
            if ms < m.start {
                continue;
            }
            let (accent_lift, glow, expand) = m.shine.as_ref().map_or((0., 0., 0.), |s| s.at(ms));
            let lift = if m.semantic || m.shine.is_none() {
                floating_progress(ms.saturating_sub(m.start) as f64 / m.lift_ms) as f32
            } else {
                accent_lift
            };
            out.push(Pose {
                word: m.word.clone(),
                bytes: m.bytes.clone(),
                lift: 4. * weight * lift,
                glow: weight * glow,
                scale: 1. + weight * expand,
            });
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_voices_keep_independent_timing_across_seeks() {
        let backing = Row {
            text: "oh".into(),
            timing: vec![[0, 2, 600, 1200, 0]],
            ..Default::default()
        };
        let sheet = PreparedSheet::from(Sheet {
            rows: vec![Row {
                text: "lead".into(),
                timing: vec![[0, 4, 200, 950, 0]],
                backing_row: Some(Box::new(backing)),
                ..Default::default()
            }],
            ..Default::default()
        });
        let lead = sheet.poses(0, 400, None);
        assert_eq!(lead[0].bytes, 0..4);
        assert_eq!(sheet.backing_poses(0, 800)[0].bytes, 0..2);
        assert!(sheet.backing_poses(0, 400).is_empty());
        assert_eq!(sheet.poses(0, 400, None), lead);
    }
    #[test]
    fn group_crossing_and_non_bmp() {
        let row = Row {
            text: "𠀀海 hello".into(),
            timing: vec![[0, 2, 20, 700, 0], [2, 7, 700, 1500, 0]],
            ..Default::default()
        };
        let w = words(&row, source_parts(&row));
        assert_eq!(w.len(), 3);
        assert_eq!(&row.text[w[0].bytes.clone()], "𠀀");
        assert_eq!((w[0].start, w[0].end), (20, 700));
        assert_eq!(&row.text[w[1].bytes.clone()], "海");
        assert_eq!(&row.text[w[2].bytes.clone()], " hello");
        assert_eq!((w[1].start, w[1].end), (700, 1500));
    }
    fn timed(text: &str) -> Row {
        let mut offset = 0;
        let timing = text
            .chars()
            .enumerate()
            .map(|(i, c)| {
                let len = c.len_utf16() as i64;
                let start = i as i64 * 200;
                let part = [offset, len, start, start + 200, 0];
                offset += len;
                part
            })
            .collect();
        Row {
            text: text.into(),
            timing,
            ..Default::default()
        }
    }

    #[test]
    fn lift_uses_word_starts_and_leaves_source_timing_intact() {
        for (text, starts) in [
            ("我们一起走过漫长的夜", &[0, 400, 800, 1200, 1800][..]),
            ("僕の中に誰がいるの", &[0, 400, 800, 1200]),
            ("나는 너를 사랑해", &[0, 600, 1200]),
        ] {
            let row = timed(text);
            let got: Vec<_> = words(&row, source_parts(&row))
                .iter()
                .map(|w| w.start)
                .collect();
            assert_eq!(got, starts, "{text}");
            let sheet = PreparedSheet::from(Sheet {
                rows: vec![row.clone()],
                ..Default::default()
            });
            assert_eq!(sheet.rows[0], row);
        }
    }

    #[test]
    fn short_notes_ripple_without_creating_a_sustained_note() {
        let mut row = timed("世界你好");
        for (i, note) in row.timing.iter_mut().enumerate() {
            note[2] = i as i64 * 650;
            note[3] = note[2] + 650;
        }
        let line = Timeline::new(&row);
        assert_eq!(line.poses(29, None).len(), 1);
        let pair = line.poses(30, None);
        assert_eq!(pair.len(), 2);
        assert_eq!(pair[0].word, pair[1].word);
        assert!(pair[0].lift > pair[1].lift);
        assert_eq!(line.poses(1299, None).len(), 2);
        assert_eq!(line.poses(1300, None).len(), 3);
        assert!(
            line.poses(900, None)
                .iter()
                .all(|p| p.glow == 0. && p.scale == 1.)
        );
    }

    #[test]
    fn sustained_han_uses_its_own_envelope_inside_a_word() {
        let mut row = timed("世界");
        row.timing[1][3] = 2000;
        let line = Timeline::new(&row);
        assert!(line.poses(190, None).iter().all(|p| p.glow == 0.));
        let p = line.poses(1100, None);
        assert_eq!(p[0].word, p[1].word);
        assert_eq!((p[0].glow, p[0].scale), (0., 1.));
        assert_eq!(p[1].glow, glow(0.9, 1.8) as f32);
        assert!(p[1].scale > 1.);
    }

    #[test]
    fn mixed_scripts_preserve_provider_syllables_and_visual_order() {
        let row = Row {
            text: "世界daylight".into(),
            timing: vec![
                [0, 1, 0, 300, 0],
                [1, 1, 300, 500, 0],
                [2, 3, 500, 680, 0],
                [5, 5, 680, 2200, 1],
            ],
            ..Default::default()
        };
        let line = Timeline::new(&row);
        let before = line.poses(679, None);
        assert_eq!(before.len(), 3);
        assert_eq!(&row.text[before[2].bytes.clone()], "day");
        let after = line.poses(1600, None);
        assert!(after.windows(2).all(|p| p[0].bytes.end <= p[1].bytes.start));
        assert!(after[..3].iter().all(|p| p.glow == 0.));
        assert!(after[3..].iter().all(|p| p.glow > 0.));
        assert_eq!(line.poses(679, None), before);
    }

    #[test]
    fn native_scale_and_anchor() {
        assert!((shine_anchor(0., 16., 32., 2) - 1.05).abs() < 1e-5);
        assert_eq!(scale_envelope(0., 1., 0.7), 0.);
        let peak = scale_envelope(0.7, 1., 0.7);
        assert!(peak > 0.9 && scale_envelope(0.8, 1., 0.7) < peak);
        assert_eq!(scale_envelope(2.5, 1., 0.7), 0.)
    }
    #[test]
    fn release_and_rewind() {
        let row = Row {
            text: "hey".into(),
            timing: vec![[0, 3, 400, 2200, 1]],
            ..Default::default()
        };
        let timeline = Timeline::new(&row);
        assert!(timeline.poses(399, None).is_empty());
        let p = timeline.poses(2000, None);
        assert_eq!(p.len(), 3);
        assert!(p[0].lift > p[2].lift && p[0].glow > 0.);
        assert!(timeline.poses(2400, Some(240.)).is_empty());
        assert!(timeline.poses(399, None).is_empty());
        assert_eq!(p, timeline.poses(2000, None));
    }
}
