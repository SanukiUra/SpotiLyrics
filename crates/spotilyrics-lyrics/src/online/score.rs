//! CompareHelper: title, artists, album, album artists and duration.
// Use UTF-16 for lengths and the same 25.2 point normalization as Mobile.
use super::{Candidate, Query};
use crate::locale::chinese;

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
pub fn rank(q: &Query, hit: &Candidate) -> Grade {
    let album = name(&q.album, &hit.album);
    let album_artist = artist(&q.artists, &hit.album_artists);
    let elapsed = duration(q.duration, hit.duration);
    let mut score = f64::from(
        name(&q.title, &hit.title).unwrap_or(0) + artist(&q.artists, &hit.artists).unwrap_or(0),
    );
    let mut available = 14.;
    for (v, weight) in [(album, 0.4), (album_artist, 0.2), (elapsed, 1.)] {
        if let Some(n) = v {
            available += 7. * weight;
            score += f64::from(n) * weight
        }
    }
    let score = score * 25.2 / available;
    if score > 21. {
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
fn norm(s: &str) -> String {
    chinese(s, false)
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('’', "'")
        .replace('，', ",")
        .replace(['（', '['], "(")
        .replace(['）', ']'], ")")
        .replace(" (", "(")
        .replace("( ", "(")
        .replace(" )", ")")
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
        if l.len() >= 4 && count * 5 >= l.len() * 4
            || (2..=3).contains(&l.len()) && count * 2 >= l.len()
        {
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
fn artist(a: &[String], b: &[String]) -> Option<u8> {
    let norm_all = |v: &[String]| {
        v.iter()
            .map(|s| norm(s))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
    };
    let (l, r) = (norm_all(a), norm_all(b));
    let (m, n) = (l.len(), r.len());
    if m == 0 || n == 0 {
        return None;
    }
    let common = r.iter().filter(|s| l.contains(s)).count();
    let first = m == 1 && n > 1 && l[0].contains(&r[0]);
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
        || first && (l[0].starts_with(&r[0]) || len > 3)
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
