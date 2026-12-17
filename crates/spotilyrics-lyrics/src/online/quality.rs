//! Compare the content we actually received, after provider normalization.
//! The same ordering applies within a catalog and across catalogs.
use super::{Candidate, Grade, Query, Response, Source, standard};
use spotilyrics_core::{Row, Sheet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Lines,
    TranslatedLines,
    Words,
    PartlyTranslatedWords,
    TranslatedWords,
}

const FULL: u16 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Coverage {
    kind: Kind,
    paired: u16,
    words: u16,
    translations: u16,
}

fn text(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric) && !standard::credit(s)
}

fn translation(row: &Row) -> bool {
    let letters = |c: &char| c.is_alphanumeric();
    text(&row.trans)
        && !row
            .text
            .chars()
            .filter(letters)
            .flat_map(char::to_lowercase)
            .eq(row
                .trans
                .chars()
                .filter(letters)
                .flat_map(char::to_lowercase))
}

fn timed(row: &Row) -> bool {
    if row.timing.is_empty() {
        return false;
    }
    // Offsets in the normalized sheet are UTF-16 code units. A single
    // token or the backing vocal should not turn a verse into karaoke.
    let length = row.text.encode_utf16().count() as i64;
    let mut covered = 0;
    let mut last = 0;
    let mut first_time = None;
    let mut distinct = false;
    for &[at, len, start, end, _] in &row.timing {
        if at < last || len <= 0 || at > length - len || start < 0 || end <= start {
            continue;
        }
        last = at + len;
        covered += len;
        distinct |= start > *first_time.get_or_insert(start);
    }
    let single = || {
        let word = row.text.trim();
        word.chars().count() == 1
            || (!word.contains(char::is_whitespace)
                && !word
                    .chars()
                    .any(|c| matches!(c, 'ぁ'..='ヿ' | '㐀'..='鿿' | '가'..='힣')))
    };
    covered * 2 >= length && (distinct || single())
}

impl Coverage {
    fn measure(sheet: &Sheet, prefer_words: bool) -> Option<Self> {
        let (mut lines, mut words, mut translations, mut paired) = (0u64, 0u64, 0u64, 0u64);
        for row in sheet.rows.iter().filter(|row| text(&row.text)) {
            let word = prefer_words && timed(row);
            let translated = translation(row);
            lines += 1;
            words += u64::from(word);
            translations += u64::from(translated);
            paired += u64::from(word && translated);
        }
        if lines == 0 {
            return None;
        }
        // Require at least half the sung lines to carry the advertised
        // timing. Count translations on the same lines before comparing
        // independent coverage, so disjoint halves cannot win as bilingual.
        let kind = if paired * 2 >= lines {
            Kind::TranslatedWords
        } else if words * 2 >= lines {
            if paired > 0 {
                Kind::PartlyTranslatedWords
            } else {
                Kind::Words
            }
        } else if translations > 0 {
            Kind::TranslatedLines
        } else {
            Kind::Lines
        };
        let fraction = |count| (count * u64::from(FULL) / lines) as u16;
        Some(Self {
            kind,
            paired: fraction(paired),
            words: fraction(words),
            translations: fraction(translations),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank {
    confidence: Grade,
    coverage: Coverage,
    grade: Grade,
}

impl Rank {
    pub(super) fn new(sheet: &Sheet, grade: Grade, prefer_words: bool) -> Option<Self> {
        Some(Self {
            // Only credible matches compete primarily on lyric coverage.
            confidence: grade.min(Grade::PrettyHigh),
            coverage: Coverage::measure(sheet, prefer_words)?,
            grade,
        })
    }

    pub(super) fn optimal(self, prefer_words: bool) -> bool {
        self.grade == Grade::Perfect
            && self.coverage.translations == FULL
            && (!prefer_words || self.coverage.words == FULL)
    }
}

pub(super) fn keep_previous(sheet: &Sheet) -> bool {
    matches!(
        sheet.quality.as_str(),
        "PrettyHigh" | "High" | "VeryHigh" | "Perfect"
    ) && Coverage::measure(sheet, true).is_some_and(|c| c.kind == Kind::TranslatedWords)
}

// The search list is already sorted by recording match and catalog order.
// If the local session has no duration, keep subsequent editions close to
// the first credible hit rather than promoting a preview or a longer edit.
pub(super) fn best_in(
    q: &Query,
    source: Source,
    hits: &[Candidate],
    mut fetch: impl FnMut(&Candidate) -> Response<Sheet>,
) -> Response<(Sheet, Rank)> {
    let mut best: Option<(Sheet, Rank)> = None;
    let mut error = format!("{}匹配度不足", source.name());
    let reference = hits
        .first()
        .filter(|h| q.duration == 0 && h.grade >= Grade::PrettyHigh && h.duration > 0);
    let eligible = |hit: &&Candidate| {
        hit.grade >= Grade::Low
            && reference.is_none_or(|first| {
                hit.duration == 0 || first.duration.abs_diff(hit.duration) < 3500
            })
    };
    for hit in hits.iter().filter(eligible).take(4) {
        if best
            .as_ref()
            .is_some_and(|(_, rank)| hit.grade < rank.confidence)
        {
            break;
        }
        let sheet = match fetch(hit) {
            Ok(sheet) => sheet,
            Err(e) => {
                error = e;
                continue;
            }
        };
        let Some(rank) = Rank::new(&sheet, hit.grade, q.prefer_words) else {
            error = "无有效歌词行".into();
            continue;
        };
        if best.as_ref().is_none_or(|(_, previous)| rank > *previous) {
            best = Some((sheet, rank));
        }
        if rank.optimal(q.prefer_words) {
            break;
        }
    }
    best.ok_or(error)
}

// Input is in source preference order. Keep the first exact tie regardless
// of the order in which concurrent requests completed.
pub(super) fn best_across(results: impl Iterator<Item = (Sheet, Rank)>) -> Option<Sheet> {
    results
        .reduce(|a, b| if a.1 >= b.1 { a } else { b })
        .map(|(sheet, _)| sheet)
}

#[cfg(test)]
mod tests {
    use super::super::providers::Location;
    use super::*;

    fn lyrics(source: &str, words: usize, translations: usize) -> Sheet {
        let rows = (0..10)
            .map(|i| {
                let start = (i * 1000) as i64;
                Row {
                    text: "海风".into(),
                    trans: if i < translations {
                        "sea breeze".into()
                    } else {
                        String::new()
                    },
                    start,
                    end: start + 900,
                    timing: if i < words {
                        vec![
                            [0, 1, start, start + 300, 0],
                            [1, 1, start + 300, start + 900, 0],
                        ]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                }
            })
            .collect();
        Sheet {
            source: source.into(),
            rows,
            ..Default::default()
        }
    }

    fn rank(words: usize, translations: usize) -> Rank {
        Rank::new(&lyrics("test", words, translations), Grade::Perfect, true).unwrap()
    }

    #[test]
    fn require_word_and_translation_coverage_on_the_same_lines() {
        let ordered = [
            rank(0, 0),
            rank(0, 10),
            rank(10, 0),
            rank(10, 1),
            rank(6, 6),
            rank(10, 6),
            rank(10, 9),
            rank(10, 10),
        ];
        assert!(ordered.windows(2).all(|r| r[1] > r[0]));
        assert!(rank(10, 10).optimal(true));
        assert!(!rank(10, 9).optimal(true));
        assert!(!rank(10, 0).optimal(true));

        let mut disjoint = lyrics("mixed", 5, 5);
        for i in 0..5 {
            disjoint.rows[i].trans.clear();
            disjoint.rows[i + 5].trans = "sea breeze".into();
        }
        let quality = Rank::new(&disjoint, Grade::Perfect, true).unwrap();
        assert!(quality < rank(5, 5));
        assert_eq!(quality.coverage.paired, 0);
        let lines_only = Rank::new(&lyrics("lines", 0, 10), Grade::Perfect, false).unwrap();
        assert!(lines_only.optimal(false));
        assert!(lines_only > Rank::new(&lyrics("words", 10, 9), Grade::Perfect, false).unwrap());
    }

    #[test]
    fn ignore_backing_credits_placeholder_translations_and_invalid_timing() {
        let mut sample = lyrics("test", 0, 0);
        let backing = lyrics("test", 10, 0).rows.remove(0);
        sample.rows[0].backing_row = Some(Box::new(backing));
        sample.rows[1].timing = vec![[0, 1, 10, 10, 0], [0, 22, 40, 200, 0]];
        sample.rows[2].timing = vec![[0, 2, 0, 800, 0]];
        for (row, tr) in sample
            .rows
            .iter_mut()
            .zip(["...", "//", "海 风!", "  ", "作词：海"])
        {
            row.trans = tr.into();
        }
        assert_eq!(
            Rank::new(&sample, Grade::Perfect, true).unwrap(),
            rank(0, 0)
        );
        sample.rows[0].text = "作词：海".into();
        sample.rows[0].trans = "writer".into();
        sample.rows[0].timing = vec![[0, 2, 0, 200, 0], [2, 2, 200, 500, 0]];
        assert_eq!(
            Rank::new(&sample, Grade::Perfect, true).unwrap(),
            rank(0, 0)
        );
        sample.rows.truncate(1);
        assert!(Rank::new(&sample, Grade::Perfect, true).is_none());
    }

    #[test]
    fn recording_identity_precedes_coverage_then_preferred_source_breaks_ties() {
        let entry = |name, grade, words, translations| {
            let sheet = lyrics(name, words, translations);
            let rank = Rank::new(&sheet, grade, true).unwrap();
            (sheet, rank)
        };
        let results = [
            entry("monolingual", Grade::Perfect, 10, 0),
            entry("cover", Grade::Medium, 10, 10),
            entry("preferred", Grade::High, 10, 9),
            entry("tie", Grade::High, 10, 9),
        ];
        assert_eq!(
            best_across(results.into_iter()).unwrap().source,
            "preferred"
        );
        let results = [
            entry("other", Grade::Low, 10, 10),
            entry("original", Grade::PrettyHigh, 0, 0),
        ];
        assert_eq!(best_across(results.into_iter()).unwrap().source, "original");
    }

    #[test]
    fn compare_multiple_editions_before_stopping_at_full_coverage() {
        let hit = |id: &str, duration| Candidate {
            source: Source::Netease,
            id: id.into(),
            title: "Song".into(),
            artists: vec!["Band".into()],
            album: String::new(),
            album_artists: vec![],
            duration,
            grade: Grade::Perfect,
            titles: vec![],
            credits: vec![],
            location: Location::Netease,
        };
        let hits = [
            hit("first", 202_000),
            hit("short edit", 167_000),
            hit("failed", 202_100),
            hit("best", 201_500),
            hit("unused", 202_100),
        ];
        let q = Query::default();
        let (got, _) = best_in(&q, Source::Netease, &hits, |candidate| {
            match candidate.id.as_str() {
                "first" => Ok(lyrics("first", 10, 0)),
                "failed" => Err("no lyrics".into()),
                "best" => Ok(lyrics("best", 10, 10)),
                other => panic!("unexpected download {other}"),
            }
        })
        .unwrap();
        assert_eq!(got.source, "best");
    }
}
