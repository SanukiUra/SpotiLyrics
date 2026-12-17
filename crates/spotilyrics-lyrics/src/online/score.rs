//! CompareHelper: title, artists, album, album artists and duration.
// Use UTF-16 for lengths and the same 25.2 point normalization as Mobile.
use super::{Candidate, Credit, Query};
use crate::locale::chinese;
use icu_normalizer::ComposingNormalizer;
use regex::{Regex, RegexSet};
use std::{cmp::Reverse, sync::LazyLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[repr(i16)]
pub enum Grade {
    #[default]
    NoMatch = -1,
    VeryLow = 10,
    Low = 30,
    Medium = 70,
    PrettyHigh = 90,
    High = 95,
    VeryHigh = 99,
    Perfect = 100,
}
pub(super) fn order(q: &Query, hit: &Candidate) -> (Reverse<Grade>, bool, u64) {
    // QQ and some media sessions only report whole seconds. Keep catalog
    // relevance within that precision instead of favoring a compilation
    // whose rounded time happens to be a few milliseconds closer.
    let delta = if hit.duration == 0 || q.duration == 0 {
        u64::MAX
    } else {
        q.duration.abs_diff(hit.duration) / 1000
    };
    let other_album = !q.album.is_empty() && norm(&q.album) != norm(&hit.album);
    (Reverse(hit.grade), other_album, delta)
}
// Metadata can establish the recording even when a player reports a shortened
// duration. Keep the two decisions separate: a clock is not an artist alias.
pub(super) struct Identity {
    title: u8,
    vocals: Option<u8>,
    album: Option<u8>,
    album_artist: Option<u8>,
    pub strong: bool,
}

impl Identity {
    pub fn compare(q: &Query, hit: &Candidate) -> Result<Self, Grade> {
        let title = title_score(&q.title, hit).ok_or(Grade::NoMatch)?;
        let requested = artist_keys(&q.artists);
        let credits = artist_keys(&credited_artists(q, hit));
        let vocals = artist(&requested, &credits);
        if vocals == Some(0) || title == 0 {
            return Err(Grade::VeryLow);
        }
        // A shared guest credit is not evidence that two different leads
        // recorded the same song. Allow a catalog to reorder the full cast.
        let lead = requested.first().is_some_and(|v| credits.contains(v));
        if !lead && requested.len() > 1 && !credits.is_empty() {
            return Err(Grade::VeryLow);
        }
        let album = name(&q.album, &hit.album);
        let album_artist = if hit.artists == hit.album_artists {
            vocals
        } else {
            artist(&requested, &artist_keys(&hit.album_artists))
        };
        // A fuzzy title resemblance must never rescue a bad time match.
        let strong = lead
            && vocals.is_some_and(|v| v >= 4)
            && (title == 7
                || (title == 6 && same_featured_title(&norm(&q.title), &norm(&hit.title))));
        Ok(Self {
            title,
            vocals,
            album,
            album_artist,
            strong,
        })
    }

    pub fn same_album(&self) -> bool {
        self.album == Some(7)
    }

    // A missing optional field does not dilute positive evidence.
    fn weighted(&self, elapsed: Option<u8>) -> Grade {
        let mut score = f64::from(self.title + self.vocals.unwrap_or(0));
        let mut available = 14.;
        for (v, weight) in [(self.album, 0.4), (self.album_artist, 0.2), (elapsed, 1.)] {
            if let Some(n) = v {
                available += 7. * weight;
                score += f64::from(n) * weight
            }
        }
        let score = score * 25.2 / available;
        let grade = if score > 21. {
            Grade::Perfect
        } else if score > 19. {
            Grade::VeryHigh
        } else if score > 17. {
            Grade::High
        } else if score > 15. {
            Grade::PrettyHigh
        } else if score > 11. {
            Grade::Medium
        } else if score > 8. {
            Grade::Low
        } else if score > 3. {
            Grade::VeryLow
        } else {
            Grade::NoMatch
        };
        if self.title < 4 || self.vocals.is_some_and(|v| v < 4) {
            grade.min(Grade::Low)
        } else if elapsed == Some(0) {
            grade.min(Grade::Medium)
        } else {
            grade
        }
    }

    pub fn grade(&self, player: u64, catalog: u64) -> Grade {
        let elapsed = duration(player, catalog);
        if elapsed != Some(0) {
            return self.weighted(elapsed);
        }

        let delta = player.abs_diff(catalog);
        if self.strong && self.same_album() && plausible_drift(player, catalog) {
            // Same edition, title, lead and album. Do not give a perfect
            // timing score for uncertain metadata, or change the session clock.
            return self.weighted(None).min(Grade::PrettyHigh);
        }
        if delta > (player / 25).clamp(4500, 10_000) {
            return Grade::NoMatch;
        }
        self.weighted(elapsed)
    }
}

// Never let plausible metadata override a preview, a long edit or a different
// master. Bound disagreement both proportionally for short tracks and in
// absolute terms for extended recordings.
pub(super) fn plausible_drift(a: u64, b: u64) -> bool {
    a.abs_diff(b) <= (a.min(b) / 10).clamp(3500, 15_000)
}

pub fn rank(q: &Query, hit: &Candidate) -> Grade {
    match Identity::compare(q, hit) {
        Ok(identity) => identity.grade(q.duration, hit.duration),
        Err(grade) => grade,
    }
}
fn duration(a: u64, b: u64) -> Option<u8> {
    if a == 0 || b == 0 {
        return None;
    }
    Some(match a.abs_diff(b) {
        0 => 7,
        1..300 => 6,
        300..700 => 5,
        700..1500 => 4,
        1500..3500 => 2,
        _ => 0,
    })
}
pub(super) fn norm(s: &str) -> String {
    let normalized = ComposingNormalizer::new_nfkc().normalize(s);
    chinese(&normalized, false)
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('’', "'")
        .replace(['【', '['], "(")
        .replace(['】', ']'], ")")
        .replace(" (", "(")
        .replace("( ", "(")
        .replace(" )", ")")
}

// Look for edition markers only in qualified parts of the title. "Live
// Forever" and "The Sound of Silence" are ordinary song names.
const EDITION_PATTERNS: &[&str] = &[
    r"\blive\b|现场|演唱会|ライブ|라이브",
    r"\b(inst|instrumental|karaoke|off vocal|without (main )?vocals?|backing track)\b|伴奏|纯音乐|カラオケ|オフボーカル",
    r"\b(re[- ]?mix|mix|bootleg|mashup)\b|混音|リミックス",
    r"\b(acoustic|unplugged)\b|不插电|アコースティック",
    r"\bcover(ed)?\b|翻唱|翻自|カバー",
    r"\b(sped[- ]?up|speed up|nightcore)\b|加速版",
    r"\b(slowed|slow version)\b|降速版|慢速版",
    r"\b(radio edit|short ver|short version|tv size|demo)\b|片段|试听版",
    r"\b(japanese|jpn)\b|日语版|日文版|日本語",
    r"\b(korean|kor)\b|韩语版|韩文版|韓国語",
    r"\b(english|eng)\b|英语版|英文版",
    r"\b(mandarin|chinese)\b|国语版|中文版|普通话版",
    r"cantonese|粤语",
    r"\b(re[- ]?recorded|(?:19|20)\d{2}\s*(?:ver|version))\b|重录|再录",
];
static EDITIONS: LazyLock<RegexSet> = LazyLock::new(|| RegexSet::new(EDITION_PATTERNS).unwrap());
fn edition(s: &str) -> (u32, Option<&str>, Option<&str>) {
    // A speed label identifies an edit even when the provider also lists
    // the original title as an alias. Different rates cannot share a clock.
    static SPEED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[\s(])([0-9]+(?:\.[0-9]+)?)\s*(?:x\b|×|倍速?)").unwrap()
    });
    let speed = SPEED.captures(s).and_then(|c| c.get(1)).map(|m| m.as_str());
    // A mathematical expression inside a title is part of its name. Never
    // drop it as though it were a localized subtitle or performer credit.
    let expression = s
        .split('(')
        .skip(1)
        .filter_map(|v| v.split_once(')'))
        .map(|(part, _)| part)
        .find(|part| part.contains(['=', '≠', '≤', '≥']));
    let tail = s.find('(').into_iter().chain(s.find(" - ")).min();
    let flags = tail.map_or(0, |i| {
        EDITIONS
            .matches(&s[i..])
            .into_iter()
            .fold(0, |flags, j| flags | (1 << j))
    });
    (flags, speed, expression)
}
fn pieces(s: &str) -> impl Iterator<Item = &str> {
    s.split(['(', ')', '、', '|'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
}
fn same_featured_title(a: &str, b: &str) -> bool {
    static CREDIT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?:\((?:feat(?:uring)?|ft|with)\.?\s+[^()]+\)|\s+(?:feat(?:uring)?|ft)\.?\s+.+)$",
        )
        .unwrap()
    });
    let (x, y) = (CREDIT.replace(a, ""), CREDIT.replace(b, ""));
    !x.is_empty() && x == y && (x == a || y == b)
}
pub(super) fn title_score(requested: &str, hit: &Candidate) -> Option<u8> {
    let q = norm(requested);
    let title = norm(&hit.title);
    if q == title {
        return Some(7);
    }
    if edition(&q) != edition(&title) {
        return None;
    }
    // A localized parenthesis is useful only as an exact alternative. Never
    // fuzzily match a generic subtitle, film credit or edition marker.
    let exact = |alias: &str| alias == q || pieces(alias).any(|p| p == q && !EDITIONS.is_match(p));
    if exact(&title) || hit.titles.iter().any(|s| exact(&norm(s))) {
        return Some(7);
    }
    if same_featured_title(&q, &title) {
        return Some(6);
    }
    name(&q, &title)
}
fn artist_key(s: &str) -> String {
    let key = norm(s);
    let stripped = key.trim_end_matches(['.', '。']);
    if stripped.is_empty() {
        key
    } else {
        stripped.to_owned()
    }
}
pub(super) fn credited(artist: &Credit, query: &str) -> bool {
    let key = artist_key(query);
    !key.is_empty()
        && (key == artist_key(&artist.name)
            || artist.aliases.iter().any(|s| {
                let alias = artist_key(s);
                alias == key || pieces(&alias).any(|p| p == key)
            }))
}
fn credited_artists(q: &Query, hit: &Candidate) -> Vec<String> {
    hit.artists
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let matched = hit
                .credits
                .get(i)
                .and_then(|credit| q.artists.iter().find(|a| credited(credit, a)));
            matched.unwrap_or(name).clone()
        })
        .collect()
}
fn name(a: &str, b: &str) -> Option<u8> {
    if a.trim().is_empty() || b.trim().is_empty() {
        return None;
    }
    let (a, b) = (norm(a), norm(b));
    if a == b {
        return Some(7);
    }
    let (a, b) = (
        a.replace("acoustic version", "acoustic"),
        b.replace("acoustic version", "acoustic"),
    );
    let compact = |s: &str| s.replace(" - ", "(").replace(' ', "");
    if compact(&a) == compact(&b) {
        return Some(6);
    }
    let (x, a_tag) = a.split_once('(').unwrap_or((&a, ""));
    let (y, b_tag) = b.split_once('(').unwrap_or((&b, ""));
    if x == y {
        let special = |v: &str| {
            [
                "deluxe",
                "explicit",
                "special edition",
                "bonus track",
                "feat",
                "with",
            ]
            .iter()
            .any(|t| v.starts_with(t))
        };
        if a_tag.is_empty() != b_tag.is_empty() {
            return Some(if special(a_tag) || special(b_tag) {
                6
            } else {
                4
            });
        }
        if ["with", "feat"].iter().any(|t| {
            a_tag.starts_with(t) && b_tag.starts_with(t)
                || a_tag.starts_with(t) && b_tag.starts_with("explicit")
                || b_tag.starts_with(t) && a_tag.starts_with("explicit")
        }) {
            return Some(5);
        }
    }
    let l: Vec<_> = a.encode_utf16().take(512).collect();
    let r: Vec<_> = b.encode_utf16().take(512).collect();
    if l.len() == r.len() {
        let count = l.iter().zip(&r).filter(|(x, y)| x == y).count();
        if l.len() >= 4 && count * 5 >= l.len() * 4 {
            return Some(5);
        }
    }
    let mut dp = vec![0usize; r.len() + 1];
    for x in &l {
        let mut prev = 0;
        for (j, y) in r.iter().enumerate() {
            let old = dp[j + 1];
            dp[j + 1] = if x == y { prev + 1 } else { old.max(dp[j]) };
            prev = old;
        }
    }
    let pct =
        (10000. * dp[r.len()] as f64 / l.len().max(r.len()).max(1) as f64).round_ties_even() / 100.;
    Some(if pct > 90. {
        6
    } else if pct > 80. {
        5
    } else if pct > 68. {
        4
    } else if pct > 55. {
        2
    } else {
        0
    })
}
fn artist_keys(v: &[String]) -> Vec<String> {
    static GUEST: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\s+(?:feat(?:uring)?|ft)\.?\s+").unwrap());
    v.iter()
        .flat_map(|s| GUEST.split(s))
        .map(artist_key)
        .filter(|s| !s.is_empty())
        .collect()
}
fn artist(l: &[String], r: &[String]) -> Option<u8> {
    let (m, n) = (l.len(), r.len());
    if m == 0 || n == 0 {
        return None;
    }
    let common = r.iter().filter(|s| l.contains(s)).count();
    let first = m == 1
        && n > 1
        && l[0]
            .split([',', '/', '&', '、', ';'])
            .any(|part| part.trim() == r[0]);
    let len = r[0].encode_utf16().count();
    Some(if common == m && m == n {
        7
    } else if common + 1 >= m && m >= 2
        || m > 6 && common * 5 > m * 4
        || m > 5 && (r[0].contains("various") || r[0].contains("群星"))
    {
        6
    } else if m == 1 && common == 1 && n == 2
        || m > 7 && n > 7 && common * 100 > m * 66
        || first && len > 3
    {
        5
    } else if first && len > 1 || common == 1 && m == 1 && n >= 3 {
        4
    } else if common >= 2 {
        2
    } else {
        0
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_edges() {
        for (d, s) in [(0, 7), (299, 6), (300, 5), (700, 4), (1500, 2), (3500, 0)] {
            assert_eq!(duration(8900, 8900 + d), Some(s));
        }
    }
    #[test]
    fn match_variants() {
        assert_eq!(name("時光", "时光"), Some(7));
        assert_eq!(name("Time (feat. Air)", "time"), Some(6));
        assert_eq!(name("Time (Live)", "time"), Some(4));
        assert_eq!(name("Time", "noise"), Some(0));
    }
}
