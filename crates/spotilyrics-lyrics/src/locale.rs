//! Offline OpenCC dictionary matching. Keep an index transformation for the
//! UTF-16 intervals used by both the native word highlights and the overlay.
use spotilyrics_core::{Row, Sheet};
use std::{collections::HashMap, sync::LazyLock};
struct Dictionary {
    mappings: HashMap<&'static str, &'static str>,
    max_bytes: usize,
}
impl Dictionary {
    fn from(data: [&'static str; 2]) -> Self {
        let mut mappings = HashMap::new();
        let mut max_bytes = 1;
        for (from, to) in data
            .iter()
            .flat_map(|s| s.lines())
            .filter_map(|l| l.split_once('\t'))
        {
            if let Some(v) = to.split_whitespace().next() {
                max_bytes = max_bytes.max(from.len());
                mappings.insert(from, v);
            }
        }
        Self {
            mappings,
            max_bytes,
        }
    }
    fn apply(&self, s: &str) -> (String, Vec<usize>) {
        let mut rest = s;
        let mut result = String::with_capacity(s.len());
        let mut offsets = vec![0];
        let mut index = 0;
        while !rest.is_empty() {
            let first = rest.chars().next().unwrap().len_utf8();
            let (left, right) = if first == 1 {
                (&rest[..1], &rest[..1])
            } else {
                let mut end = rest.len().min(self.max_bytes);
                loop {
                    if let Some(key) = rest.get(..end)
                        && let Some(out) = self.mappings.get(key)
                    {
                        break (key, *out);
                    }
                    if end <= first {
                        break (&rest[..first], &rest[..first]);
                    }
                    end -= 1;
                }
            };
            let a = left.encode_utf16().count();
            let b = right.encode_utf16().count();
            for n in 1..=a {
                offsets.push(index + (n * b + a / 2) / a);
            }
            index += b;
            result.push_str(right);
            rest = &rest[left.len()..];
        }
        (result, offsets)
    }
}
static ST: LazyLock<Dictionary> = LazyLock::new(|| {
    Dictionary::from([
        include_str!("../data/opencc/STCharacters.txt"),
        include_str!("../data/opencc/STPhrases.txt"),
    ])
});
static TS: LazyLock<Dictionary> = LazyLock::new(|| {
    Dictionary::from([
        include_str!("../data/opencc/TSCharacters.txt"),
        include_str!("../data/opencc/TSPhrases.txt"),
    ])
});
fn has_ideograph(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c as u32,0x3400..=0x9fff|0xf900..=0xfaff|0x20000..=0x323af))
}
pub fn chinese(s: &str, traditional: bool) -> String {
    if !has_ideograph(s) {
        return s.to_owned();
    }
    if traditional {
        ST.apply(s).0
    } else {
        TS.apply(s).0
    }
}
/// LyricsPage detects kana once per song. A line composed entirely of
/// kanji (or backing vocals) still belongs to the same Japanese song.
pub(crate) fn translation_only(sheet: &Sheet) -> bool {
    sheet
        .rows
        .iter()
        .any(|r| r.text.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}')))
}
fn convert(row: &mut Row, traditional: bool, translations_only: bool) {
    if !translations_only && has_ideograph(&row.text) {
        let (text, offsets) = if traditional {
            ST.apply(&row.text)
        } else {
            TS.apply(&row.text)
        };
        row.timing.retain_mut(|syllable| {
            let i = syllable[0] as usize;
            let j = i.saturating_add(syllable[1] as usize);
            let (Some(&start), Some(&end)) = (offsets.get(i), offsets.get(j)) else {
                return false;
            };
            syllable[0] = start as i64;
            syllable[1] = (end - start) as i64;
            end > start
        });
        row.text = text;
    }
    row.trans = chinese(&row.trans, traditional);
    if !translations_only {
        row.backing = chinese(&row.backing, traditional);
    }
    if let Some(bg) = &mut row.backing_row {
        convert(bg, traditional, translations_only)
    }
}
pub fn localize(sheet: &mut Sheet, traditional: bool) {
    let translations_only = translation_only(sheet);
    if !translations_only {
        sheet.writer = chinese(&sheet.writer, traditional);
    }
    for row in &mut sheet.rows {
        convert(row, traditional, translations_only);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kana_preserves_kanji_and_timing_across_the_whole_song() {
        let mut song = crate::parse("[1]言葉(0,1100)\n[1]時計を(1100,1000)", None).unwrap();
        let first = &mut song.rows[0];
        first.trans = "葉片".into();
        first.backing = "時計".into();
        first.backing_row = Some(Box::new(Row {
            text: first.backing.clone(),
            trans: "鐘聲".into(),
            ..Default::default()
        }));
        let timing = first.timing.clone();
        for traditional in [false, true, false] {
            localize(&mut song, traditional);
            let row = &song.rows[0];
            assert_eq!(row.text, "言葉");
            assert_eq!(row.trans, if traditional { "葉片" } else { "叶片" });
            assert_eq!(row.timing, timing);
            let backing = row.backing_row.as_deref().unwrap();
            assert_eq!(row.backing, "時計");
            assert_eq!(backing.text, "時計");
            assert_eq!(backing.trans, if traditional { "鐘聲" } else { "钟声" });
            assert_eq!(song.rows[1].text, "時計を");
        }
    }
    #[test]
    fn contextual_conversion_preserves_emoji_and_offsets() {
        let mut s = crate::parse("[1]头发(0,500)🎵(500,500)发展(1000,2000)", None).unwrap();
        let times = s.rows[0].timing.clone();
        localize(&mut s, true);
        assert_eq!(s.rows[0].text, "頭髮🎵發展");
        assert_eq!(s.rows[0].timing, times);
        localize(&mut s, false);
        assert_eq!(s.rows[0].text, "头发🎵发展");
    }
}
