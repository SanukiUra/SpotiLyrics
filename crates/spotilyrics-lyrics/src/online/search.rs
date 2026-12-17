//! Resolve localized names only within one provider's current search.
//! A provider's IDs never cross catalogs or identify other songs globally.
use super::{Candidate, Credit, Grade, Query, Response, Source, providers::Http, score};
use regex::Regex;
use std::sync::LazyLock;

fn split_name(s: &str) -> String {
    let mut spaced = String::new();
    let mut lower = false;
    for c in s.chars() {
        if lower && c.is_ascii_uppercase() {
            spaced.push(' ');
        }
        spaced.push(c);
        lower = c.is_ascii_lowercase();
    }
    spaced
}

fn same_credit(a: &Credit, b: &Credit) -> bool {
    if !a.id.is_empty() && a.id != "0" && !b.id.is_empty() && b.id != "0" {
        a.id == b.id
    } else {
        !b.name.is_empty() && score::norm(&a.name) == score::norm(&b.name)
    }
}

fn exact_track(q: &Query, hit: &Candidate) -> bool {
    score::title_score(&q.title, hit) == Some(7)
        && (q.duration == 0 || hit.duration == 0 || q.duration.abs_diff(hit.duration) < 3500)
}

fn different_scripts(a: &str, b: &str) -> bool {
    static EAST_ASIAN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}]").unwrap());
    match (EAST_ASIAN.is_match(a), EAST_ASIAN.is_match(b)) {
        (true, false) => b.chars().any(|c| c.is_ascii_alphabetic()),
        (false, true) => a.chars().any(|c| c.is_ascii_alphabetic()),
        _ => false,
    }
}

// An album's parallel titles can credit the same band in two scripts even
// when the artist page does not. Require a whole multiword name in one
// title and the actual credited name in the other, in either order.
fn album_credit(requested: &str, native: &str, album: &str) -> bool {
    if !requested.is_ascii() || !different_scripts(requested, native) || native.chars().count() < 3
    {
        return false;
    }
    let album = score::norm(album);
    let Some((first, second)) = album.split_once('(') else {
        return false;
    };
    let native = score::norm(native);
    let latin = if first.contains(&native) {
        second
    } else if second.contains(&native) {
        first
    } else {
        return false;
    };
    let requested = split_name(requested).to_ascii_lowercase();
    let terms: Vec<_> = requested.split_whitespace().collect();
    if terms.len() < 2 || requested.len() < 8 {
        return false;
    }
    let words: Vec<_> = latin
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    words.windows(terms.len()).any(|w| {
        w.iter()
            .zip(&terms)
            .all(|(a, b)| a == b || (b.len() >= 5 && a.strip_suffix('s') == Some(*b)))
    })
}

// An exact alias is authoritative. Some QQ artist results have no alias,
// only a localized name and a numeric ID. Require the artist and track
// searches to agree, including the title, edition and known duration.
pub(super) fn confirm(q: &Query, hits: &mut [Candidate], directory: &[Credit]) {
    let Some(original) = q.artists.first() else {
        return;
    };
    for hit in hits {
        let exact = exact_track(q, hit);
        let solo = hit.credits.len() == 1;
        for artist in &mut hit.credits {
            let listed = directory.iter().enumerate().any(|(i, a)| {
                same_credit(a, artist)
                    && (score::credited(a, original)
                        || (i == 0
                            && exact
                            && !a.id.is_empty()
                            && a.id != "0"
                            && a.id == artist.id
                            && different_scripts(&a.name, original)))
            });
            if listed || (solo && exact && album_credit(original, &artist.name, &hit.album)) {
                artist.aliases.push(original.clone());
            }
        }
        hit.grade = score::rank(q, hit);
    }
}

fn reliable(hits: &[Candidate]) -> bool {
    hits.iter().any(|h| h.grade >= Grade::PrettyHigh)
}

pub(super) fn songs(http: &Http, q: &Query, source: Source) -> Response<Vec<Candidate>> {
    let mut hits = http.search(q, source)?;
    for hit in &mut hits {
        hit.grade = score::rank(q, hit);
    }
    let Some(artist) = q.artists.first().filter(|a| !a.trim().is_empty()) else {
        return Ok(hits);
    };
    if !matches!(source, Source::QQMusic | Source::Netease) || reliable(&hits) {
        return Ok(hits);
    }

    // All retries share Http's original deadline and cancellation token.
    let spaced = split_name(artist);
    let directory = http.performers(&spaced, source).unwrap_or_default();
    confirm(q, &mut hits, &directory);
    if reliable(&hits) {
        return Ok(hits);
    }
    let localized = directory
        .iter()
        .find(|a| score::credited(a, artist) && a.name != *artist);
    let alternate = localized
        .map(|a| &a.name)
        .or_else(|| (&spaced != artist).then_some(&spaced));
    let mut retry = q.clone();
    if let Some(name) = alternate {
        retry.artists[0] = name.clone();
        if let Ok(mut extra) = http.search(&retry, source) {
            confirm(q, &mut extra, &directory);
            hits.extend(extra);
        }
    }
    if reliable(&hits) || q.title.trim().chars().count() < 3 {
        return Ok(hits);
    }

    // Title-only discovery must still be scored against the original
    // artist, not the relaxed search terms.
    retry.artists.clear();
    if let Ok(mut extra) = http.search(&retry, source) {
        confirm(q, &mut extra, &directory);
        hits.extend(extra);
    }
    Ok(hits)
}
