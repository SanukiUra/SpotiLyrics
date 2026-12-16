//! Text format readers. Adapted from the 1.6.2 Lyrics Helper parsers (Apache-2.0).
pub mod files;
pub mod locale;
pub mod online;
mod qrc;
use regex::Regex;
use spotilyrics_core::{Row, Sheet};
use std::{collections::BTreeMap, sync::LazyLock};
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Format,
    TooLarge,
}
type Result<T> = std::result::Result<T, Error>;

fn num(v: &str) -> Result<i64> {
    v.parse::<u32>().map(i64::from).map_err(|_| Error::Format)
}
fn timestamp(s: &str) -> Result<i64> {
    if let Some(s) = s.strip_suffix("ms") {
        return num(s);
    }
    if let Some(s) = s.strip_suffix('s') {
        let seconds = s.parse::<f64>().map_err(|_| Error::Format)?;
        if !(0.0..=4_294_967.).contains(&seconds) {
            return Err(Error::Format);
        }
        return Ok((seconds * 1000.).round() as i64);
    }
    let (clock, frac) = s.split_once('.').unwrap_or((s, ""));
    let fields: Vec<_> = clock.split(':').collect();
    let seconds = match fields.as_slice() {
        [min, sec] => num(min)? * 60 + num(sec)?,
        [h, m, s] => num(h)? * 3600 + num(m)? * 60 + num(s)?,
        _ => return Err(Error::Format),
    };
    if !frac.bytes().all(|x| x.is_ascii_digit()) {
        return Err(Error::Format);
    }
    let ms = frac
        .bytes()
        .chain(std::iter::repeat(b'0'))
        .take(3)
        .fold(0, |n, c| n * 10 + i64::from(c - b'0'));
    Ok(seconds * 1000 + ms)
}
fn lrc(input: &str) -> Result<Vec<Row>> {
    let mut lines = BTreeMap::<i64, Vec<&str>>::new();
    let mut offset = 0i64;
    let mut expanded = 0usize;
    for line in input.lines() {
        let mut tail = line.trim();
        let mut times = vec![];
        while let Some((tag, rest)) = tail.strip_prefix('[').and_then(|t| t.split_once(']')) {
            if let Some(raw) = tag.strip_prefix("offset:") {
                // Preserve LrcParser.cs:175: even a leading sign is accumulated as char - '0'.
                if raw.parse::<i32>().is_ok() {
                    offset = i64::from(raw.bytes().fold(0i32, |x, b| {
                        x.wrapping_mul(10).wrapping_add(i32::from(b) - 48)
                    }))
                }
            } else if tag.starts_with(|c: char| c.is_ascii_digit()) {
                let mut s = tag.to_owned();
                if !s.contains('.') && s.matches(':').count() == 2 {
                    let i = s.rfind(':').unwrap();
                    s.replace_range(i..=i, ".");
                }
                times.push(timestamp(&s)? - offset);
            } else if !times.is_empty() {
                break;
            }
            tail = rest
        }
        let text = tail.trim();
        if text.is_empty() {
            continue;
        }
        expanded = expanded.saturating_add(text.len().saturating_mul(times.len()));
        if expanded > MAX_BYTES * 4 {
            return Err(Error::TooLarge);
        }
        for t in times {
            let group = lines.entry(t).or_default();
            if !group.iter().skip(1).any(|x| *x == text) {
                group.push(text);
            }
        }
    }
    Ok(lines
        .into_iter()
        .map(|(t, lines)| Row {
            start: t.max(0),
            text: lines[0].into(),
            trans: lines[1..].join(" / "),
            ..Default::default()
        })
        .collect())
}
#[derive(Debug, Clone)]
struct Syllable {
    text: String,
    start: i64,
    end: i64,
}
fn timed(parts: Vec<Syllable>, right: bool) -> Result<Row> {
    let mut row = Row {
        start: parts.first().ok_or(Error::Format)?.start,
        end: parts.last().unwrap().end,
        right,
        ..Default::default()
    };
    let mut offset = 0;
    for (i, s) in parts.iter().enumerate() {
        let len = s.text.encode_utf16().count() as i64;
        let word = s.text.trim();
        let n = word.encode_utf16().count();
        let cjk = n == 1 && word.chars().any(|c| matches!(c, '\u{4e00}'..='\u{9fff}'));
        let emph = s.end - s.start > 1000
            && !cjk
            && n > 0
            && n <= if i + 1 == parts.len() { 7 } else { 6 };
        if len > 0 {
            row.timing.push([offset, len, s.start, s.end, emph as i64]);
        }
        offset += len;
        row.text.push_str(&s.text)
    }
    Ok(row)
}
static POST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([0-9]+),([0-9]+)\)").unwrap());
static YRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(([0-9]+),([0-9]+),[0-9]+\)").unwrap());
static KRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([0-9]+),([0-9]+),[0-9]+>").unwrap());
fn tagged(rest: &str, kind: &str, base: i64, right: bool) -> Result<Row> {
    let mut items = vec![];
    let mut last = 0;
    let rx = match kind {
        "Yrc" => &YRC,
        "Krc" => &KRC,
        _ => &POST,
    };
    let mut tags = rx.captures_iter(rest).peekable();
    while let Some(m) = tags.next() {
        let start = num(&m[1])? + if kind == "Krc" { base } else { 0 };
        let text = if matches!(kind, "Krc" | "Yrc") {
            &rest[m.get(0).unwrap().end()
                ..tags
                    .peek()
                    .map_or(rest.len(), |n| n.get(0).unwrap().start())]
        } else {
            &rest[last..m.get(0).unwrap().start()]
        };
        last = m.get(0).unwrap().end();
        items.push(Syllable {
            text: text.to_owned(),
            start,
            end: start + num(&m[2])?,
        });
    }
    timed(items, right)
}
fn ttml(s: &str) -> Result<Vec<Row>> {
    let doc = roxmltree::Document::parse(s).map_err(|_| Error::Format)?;
    let mut rows = vec![];
    for p in doc.descendants().filter(|n| n.has_tag_name("p")) {
        let mut parts = vec![];
        for node in p.descendants().filter(|n| n.is_text()) {
            let text = node.text().unwrap_or_default();
            if let Some(span) = node
                .ancestors()
                .take_while(|a| *a != p)
                .find(|a| a.has_tag_name("span") && a.has_attribute("begin"))
            {
                let start = timestamp(span.attribute("begin").unwrap())?;
                let end = timestamp(span.attribute("end").ok_or(Error::Format)?)?;
                parts.push(Syllable {
                    text: text.into(),
                    start,
                    end,
                });
            } else if text.trim().is_empty()
                && let Some(last) = parts.last_mut()
            {
                last.text.push_str(text)
            }
        }
        let row = if parts.is_empty() {
            let start = timestamp(p.attribute("begin").ok_or(Error::Format)?)?;
            let end = if let Some(e) = p.attribute("end") {
                timestamp(e)?
            } else {
                start + timestamp(p.attribute("dur").ok_or(Error::Format)?)?
            };
            let text = p
                .descendants()
                .filter(|n| n.is_text())
                .filter_map(|n| n.text())
                .collect::<String>();
            Row {
                start,
                end,
                text: text.trim().into(),
                ..Default::default()
            }
        } else {
            timed(parts, false)?
        };
        rows.push(row)
    }
    Ok(rows)
}
fn parse_text(s: &str) -> Result<(&'static str, Vec<Row>)> {
    if s.starts_with('<') {
        return Ok(("Ttml", ttml(s)?));
    }
    let lines = || {
        s.lines()
            .filter_map(|line| line.trim().strip_prefix('[')?.split_once(']'))
            .filter(|(tag, _)| tag.starts_with(|c: char| c.is_ascii_digit()))
    };
    let (tag, rest) = lines().next().ok_or(Error::Format)?;
    if tag.contains(':') {
        return Ok(("Lrc", lrc(s)?));
    }
    let kind = if !tag.contains(',') {
        "LYS"
    } else if KRC.is_match(rest) {
        "Krc"
    } else if YRC.is_match(rest) {
        "Yrc"
    } else if POST.is_match(rest) {
        "Qrc"
    } else {
        "LYL"
    };
    let mut rows = Vec::<Row>::new();
    for (tag, text) in lines() {
        let (base, side, limit) = if let Some((start, end)) = tag.split_once(',') {
            (num(start)?, 0, num(end)?)
        } else {
            (0, num(tag)?, 0)
        };
        let row = if kind == "LYL" {
            Row {
                start: base,
                end: limit,
                text: text.trim().into(),
                ..Default::default()
            }
        } else {
            tagged(text, kind, base, side % 3 == 2)?
        };
        if side >= 6
            && let Some(parent) = rows.last_mut()
        {
            parent.backing = row.text.clone();
            parent.backing_row = Some(Box::new(row));
        } else {
            rows.push(row)
        }
    }
    Ok((kind, rows))
}
pub fn parse(input: &str, translation: Option<&str>) -> Result<Sheet> {
    if input.len() > MAX_BYTES || translation.is_some_and(|s| s.len() > MAX_BYTES) {
        return Err(Error::TooLarge);
    }
    let (kind, mut rows) = parse_text(input.trim_start_matches('\u{feff}').trim())?;
    rows.retain(|r| !r.text.trim().is_empty());
    if rows.is_empty() {
        return Err(Error::Format);
    }
    rows.sort_by_key(|r| r.start);
    if let Some(trans) = translation {
        let tr = lrc(trans.trim_start_matches('\u{feff}'))?;
        for row in &mut rows {
            if let Ok(i) = tr.binary_search_by_key(&row.start, |x| x.start) {
                row.trans.clone_from(&tr[i].text)
            }
        }
    }
    let mut sheet = Sheet {
        source: kind.into(),
        rows,
        ..Default::default()
    };
    sheet.writer = sheet
        .rows
        .iter()
        .take(5)
        .find_map(|r| online::standard::writer(&r.text))
        .unwrap_or_default();
    if kind == "Krc" && translation.is_none() {
        online::standard::krc_translations(input, &mut sheet);
    }
    Ok(sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_format_identifiers_preserve_timing() {
        let syllables = parse("[1]你(1000,400)好(1400,600)", None).unwrap();
        assert_eq!(syllables.source, "LYS");
        assert_eq!(syllables.rows[0].timing[1][2..4], [1400, 2000]);
        let lines = parse("[1000,2000]你好", None).unwrap();
        assert_eq!(lines.source, "LYL");
        let line = &lines.rows[0];
        assert_eq!(
            (line.start, line.end, line.text.as_str()),
            (1000, 2000, "你好")
        );
    }
    #[test]
    fn duet() {
        let s = parse("[4]A(0,2000)\n[7]🎵(500,800)\n[5]B(3000,300)", None).unwrap();
        assert!(s.rows[1].right);
        assert_eq!(
            s.rows[0].backing_row.as_ref().unwrap().timing[0],
            [0, 2, 500, 1300, 0]
        );
    }
    #[test]
    fn bad() {
        for s in [
            "bad",
            "[1]no time",
            "[1,2](99999999999999,20,0)坏",
            "<tt>",
            "[00:00.1]",
        ] {
            assert!(parse(s, None).is_err());
        }
    }
    #[test]
    fn lrc_bilingual() {
        let s = parse("[00:00.10][00:02.1]原\n[00:00.10]译", None).unwrap();
        assert_eq!(s.rows[0].trans, "译");
        assert_eq!(s.rows[1].start, 2100)
    }
    #[test]
    fn xml() {
        let s=parse(r#"<tt><p><span begin="0s" end="1s">a</span> <span begin="1s" end="2s">🎵</span></p></tt>"#,None).unwrap();
        assert_eq!(s.rows[0].timing[1], [2, 2, 1000, 2000, 0]);
    }
}
