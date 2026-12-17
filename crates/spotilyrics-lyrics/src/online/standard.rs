use super::Candidate;
use crate::{files, locale};
use serde_json::Value;
use spotilyrics_core::{Row, Sheet, byte_at_utf16};

/// Extract credit rows before removing metadata. Also useful for local files.
pub fn writer(text: &str) -> Option<String> {
    let (tag, value) = text.split_once([':', '：'])?;
    let key = locale::chinese(tag, false).to_lowercase().replace(' ', "");
    if !matches!(
        key.as_str(),
        "writtenby"
            | "lyricsby"
            | "lyricist"
            | "lyrics"
            | "词"
            | "作词"
            | "词lyrics"
            | "词lyricist"
            | "作词lyricist"
            | "作词作曲"
            | "词曲"
    ) {
        return None;
    }
    Some(
        value
            .split(['、', '/'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
    )
}
pub(super) fn credit(s: &str) -> bool {
    if writer(s).is_some() {
        return true;
    }
    let Some((key, _)) = s.split_once([':', '：']) else {
        return false;
    };
    matches!(
        locale::chinese(key, false).to_lowercase().trim(),
        "lyricist"
            | "composed by"
            | "music by"
            | "arranged by"
            | "produced by"
            | "production"
            | "composer"
            | "producer"
            | "词曲"
            | "作曲"
            | "曲"
            | "编曲"
            | "录音"
            | "混音"
            | "制作"
            | "制作人"
            | "演唱"
            | "原唱"
            | "和声"
            | "吉他"
            | "母带"
            | "出品"
            | "监制"
            | "发行"
            | "作词人"
            | "歌词"
            | "中文翻译"
            | "翻译"
    )
}
fn clean(s: &str) -> String {
    s.replace("&apos;", "'")
        .replace("&amp;", "'")
        .replace("&quot;", "\"")
        .replace(" i ", " I ")
        .replace("i'm", "I'm")
        .replace("i'll", "I'll")
        .replace("i've", "I've")
}
// Mobile ChineseConvertor.OptimizeCJK treats straight double quotes and
// whitespace as non-CJK text. Its single replacement pass is significant.
fn optimize_cjk(text: &str) -> String {
    if credit(text) {
        return text.to_owned();
    }
    const PUNCT: &str = "`~!@#$%^&*()+=|{}':;',[].<>/?！￥%…&*（）—+|{}【】‘；：”“’。，、？";
    let mut result = String::with_capacity(text.len());
    let (mut cjk, mut symbol) = (false, false);
    for ch in text.chars() {
        let is_symbol = PUNCT.contains(ch);
        let is_cjk = ('一'..='鿿').contains(&ch);
        if cjk != is_cjk && !symbol && !is_symbol {
            result.push(' ');
        }
        result.push(ch);
        cjk = is_cjk;
        symbol = is_symbol;
    }
    result.replace("  ", " ").trim().into()
}
fn clean_row(r: &mut Row) {
    let mut content = String::new();
    let mut parts = Vec::new();
    let mut offset = 0;
    let mut last = 0;
    for &[at, len, start, end, shine] in &r.timing {
        let Some(a) = byte_at_utf16(&r.text, at as usize) else {
            continue;
        };
        let Some(b) = byte_at_utf16(&r.text, (at + len) as usize) else {
            continue;
        };
        if a < last || b <= a {
            continue;
        }
        content.push_str(&r.text[last..a]);
        offset += r.text[last..a].encode_utf16().count() as i64;
        let piece = clean(&r.text[a..b]);
        let size = piece.encode_utf16().count() as i64;
        parts.push([offset, size, start, end, shine]);
        offset += size;
        content.push_str(&piece);
        last = b;
    }
    if last == 0 {
        r.text = clean(r.text.trim()).replace("  ", ", ").replace('：', ": ");
    } else {
        content.push_str(&r.text[last..]);
        r.text = content;
        r.timing = parts;
    }
    r.trans = optimize_cjk(&clean(r.trans.trim()));
    if r.trans == "//" || r.trans == r.text.trim() {
        r.trans.clear();
    }
    if let Some(b) = &mut r.backing_row {
        clean_row(b);
        r.backing = b.text.clone();
    }
}
pub fn normalize(sheet: &mut Sheet, hit: &Candidate) {
    if sheet.writer.is_empty() {
        sheet.writer = sheet
            .rows
            .iter()
            .take(5)
            .find_map(|r| writer(&r.text))
            .unwrap_or_default();
    }
    let mut intro = 0;
    if let Some(first) = sheet.rows.first() {
        let s = first.text.to_lowercase().replace('’', "'");
        if s.contains(&hit.title.to_lowercase().replace('’', "'"))
            && !hit.artists.is_empty()
            && hit.artists.iter().all(|a| s.contains(&a.to_lowercase()))
        {
            intro = 1;
        }
    }
    if intro == 0 && sheet.rows.len() >= 3 && credit(&sheet.rows[1].text) {
        intro = 2;
    }
    while intro < sheet.rows.len() && credit(&sheet.rows[intro].text) {
        intro += 1;
    }
    if intro < sheet.rows.len() {
        sheet.rows.drain(..intro);
    }
    while sheet.rows.last().is_some_and(|r| credit(&r.text)) {
        sheet.rows.pop();
    }
    sheet
        .rows
        .retain(|r| !r.text.trim().is_empty() && r.text.trim() != "//");
    for r in &mut sheet.rows {
        clean_row(r)
    }
    for i in 1..sheet.rows.len() {
        if sheet.rows[i - 1].timing.is_empty() && sheet.rows[i - 1].end <= 0 {
            sheet.rows[i - 1].end = sheet.rows[i].start;
        }
    }
}
pub fn timed(raw: &str, trans: Option<&str>, tolerance: u64) -> Result<Sheet, String> {
    let mut s = crate::parse(raw, None).map_err(|e| format!("无同步歌词 {e:?}"))?;
    if let Some(translation) = trans.and_then(|t| crate::parse(t, None).ok()) {
        for row in &mut s.rows {
            let idx = translation.rows.partition_point(|r| r.start < row.start);
            if let Some(t) = translation.rows
                [idx.saturating_sub(1)..translation.rows.len().min(idx + 1)]
                .iter()
                .min_by_key(|t| t.start.abs_diff(row.start))
                .filter(|t| t.start.abs_diff(row.start) <= tolerance)
            {
                row.trans.clone_from(&t.text);
            }
        }
    }
    Ok(s)
}
pub fn krc_translations(raw: &str, sheet: &mut Sheet) {
    let Some(tag) = raw
        .split_once("[language:")
        .and_then(|(_, s)| s.split_once(']'))
        .map(|v| v.0)
    else {
        return;
    };
    let Some(data) = files::from_base64(tag)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return;
    };
    if let Some(parts) = data["content"]
        .as_array()
        .and_then(|v| v.iter().find(|t| t["type"] == 1))
        .and_then(|t| t["lyricContent"].as_array())
    {
        for (row, part) in sheet.rows.iter_mut().zip(parts) {
            if let Some(v) = part.as_array() {
                row.trans = v.iter().filter_map(Value::as_str).collect::<String>();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_script_translation() {
        assert_eq!(optimize_cjk("海上Moon，你好"), "海上 Moon，你好");
        assert_eq!(optimize_cjk("北 风"), "北  风");
    }
    #[test]
    fn nearest_and_writer() {
        assert_eq!(writer("作詞：甲 / 乙").as_deref(), Some("甲, 乙"));
        let s = timed(
            "[00:01]a\n[00:02]b",
            Some("[00:01.20]甲\n[00:02.201]乙"),
            200,
        )
        .unwrap();
        assert_eq!(s.rows[0].trans, "甲");
        assert!(s.rows[1].trans.is_empty());
    }
}
