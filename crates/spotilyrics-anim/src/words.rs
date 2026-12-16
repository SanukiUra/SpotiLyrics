//! Time evaluation for the glyphs of one line. Keep the syllable sweep independent
//! of WordShineGrouping, which only changes the emphasis and lift timeline.
use crate::{critical, floating_progress, glow};
use spotilyrics_core::{Row, byte_at_utf16};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug)]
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
    emphasis: bool,
}
fn cjk(c: char) -> bool {
    matches!(c as u32,12352..=12543|12784..=12799|13312..=19903|19968..=40959|63744..=64255|65382..=65439|110592..=110959|131072..=205743)
}
fn words(row: &Row, join: bool) -> Vec<Word> {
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
        parts.push(Word {
            bytes: left..from,
            start,
            end,
            emphasis: emphasis > 0,
        })
    }
    if !join || !row.text.chars().any(cjk) {
        return parts;
    }
    // Whitespace belongs to the preceding group. Split spans at each new word,
    // retaining both source times for every fragment.
    let mut boundaries = vec![0];
    let mut space = false;
    let mut seen = false;
    for (i, c) in row.text.char_indices() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space && seen {
            boundaries.push(i)
        }
        seen = true;
        space = false;
    }
    boundaries.push(row.text.len());
    let mut result = Vec::<Word>::new();
    let mut i = 0;
    for pair in boundaries.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let merge = row.text[a..b].chars().any(cjk);
        let first = result.len();
        while i < parts.len() && parts[i].bytes.start < b {
            let p = &parts[i];
            let bytes = p.bytes.start.max(a)..p.bytes.end.min(b);
            if merge && result.len() > first {
                let last = result.last_mut().unwrap();
                last.bytes.end = bytes.end;
                last.start = last.start.min(p.start);
                last.end = last.end.max(p.end);
            } else {
                result.push(Word {
                    bytes,
                    start: p.start,
                    end: p.end,
                    emphasis: false,
                })
            }
            if p.bytes.end > b {
                break;
            }
            i += 1;
        }
    }
    let count = result.len();
    for (i, p) in result.iter_mut().enumerate() {
        let n = row.text[p.bytes.clone()].trim().encode_utf16().count();
        p.emphasis = p.end - p.start > 1000 && n > 0 && n <= if i + 1 == count { 7 } else { 6 };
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
/// Lift in logical pixels. A release time is relative to the previous row losing focus.
pub fn poses(row: &Row, ms: i64, join: bool, release: Option<f64>) -> Vec<Pose> {
    let weight = release.map_or(1., |dt| {
        (1. - floating_progress(dt / 240.)) / (1. - floating_progress(0.))
    }) as f32;
    if weight <= 0. || row.timing.is_empty() || row.text.len() > 4096 {
        return vec![];
    }
    let mut out = Vec::new();
    for w in words(row, join) {
        let elapsed = (ms - w.start) as f64;
        if elapsed < 0. {
            continue;
        }
        let duration = (w.end - w.start).max(1) as f64;
        if !w.emphasis {
            let t = elapsed / (duration.clamp(900., 1300.) * 1.76).round_ties_even();
            out.push(Pose {
                word: w.bytes.clone(),
                bytes: w.bytes,
                lift: 4. * weight * floating_progress(t) as f32,
                glow: 0.,
                scale: 1.,
            });
            continue;
        }
        let text = &row.text[w.bytes.clone()];
        let spans: Vec<_> = text
            .grapheme_indices(true)
            .filter(|(_, g)| !g.trim().is_empty())
            .collect();
        let count = spans.len().max(1) as f64;
        let step = (duration * 0.4 / count).min(400.);
        let seconds = duration / 1000.;
        let lead = seconds / (count * 0.5);
        let response = seconds.min(3.);
        for (i, (offset, g)) in spans.into_iter().enumerate() {
            let t = (elapsed - ((i + 1) as f64 * step).round_ties_even()) / 1000.;
            let start = w.bytes.start + offset;
            let expand = scale_envelope(t, response, lead) * (seconds - 1.).clamp(0., 1.);
            out.push(Pose {
                bytes: start..start + g.len(),
                lift: 4. * weight * critical(t, (duration / 1000.).min(3.)) as f32,
                glow: weight * glow(elapsed / 1000., seconds) as f32,
                scale: 1. + 0.14 * expand as f32 * weight,
                word: w.bytes.clone(),
            });
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn group_crossing_and_non_bmp() {
        let row = Row {
            text: "𠀀海 hello".into(),
            timing: vec![[0, 2, 20, 700, 0], [2, 7, 700, 1500, 0]],
            ..Default::default()
        };
        let w = words(&row, true);
        assert_eq!(w.len(), 2);
        assert_eq!(&row.text[w[0].bytes.clone()], "𠀀海 ");
        assert_eq!((w[0].start, w[0].end, w[0].emphasis), (20, 1500, true));
        assert_eq!(&row.text[w[1].bytes.clone()], "hello");
        assert_eq!((w[1].start, w[1].end, w[1].emphasis), (700, 1500, false));
        assert_eq!(words(&row, false)[0].bytes, 0..4);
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
        assert!(poses(&row, 399, false, None).is_empty());
        let p = poses(&row, 2000, false, None);
        assert_eq!(p.len(), 3);
        assert!(p[0].lift > p[2].lift && p[0].glow > 0.);
        assert!(poses(&row, 2400, false, Some(240.)).is_empty());
    }
}
