//! Semantic lift groups, expressed as UTF-8 ranges. No timing information is
//! used here. Outside these ranges the provider's word boundaries win.
use icu_segmenter::{WordSegmenter, WordSegmenterBorrowed};
use std::{ops::Range, sync::LazyLock};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

static DICTIONARY: LazyLock<WordSegmenterBorrowed<'static>> =
    LazyLock::new(|| WordSegmenter::new_dictionary(Default::default()));

#[derive(PartialEq)]
enum Run {
    HanKana,
    Hangul,
}

fn script(grapheme: &str) -> Option<Run> {
    let first = grapheme.chars().next()?;
    match first.script() {
        Script::Han | Script::Hiragana | Script::Katakana => Some(Run::HanKana),
        Script::Hangul => Some(Run::Hangul),
        _ if matches!(first, 'ー' | 'ｰ' | '々') => Some(Run::HanKana),
        _ => None,
    }
}

pub(super) fn is_cjk(grapheme: &str) -> bool {
    script(grapheme).is_some()
}

pub(super) fn groups(text: &str) -> Vec<Range<usize>> {
    let mut groups = Vec::new();
    if text.is_ascii() {
        return groups;
    }
    let mut it = text.grapheme_indices(true).peekable();
    while let Some((start, g)) = it.next() {
        let Some(run) = script(g) else { continue };
        while it
            .next_if(|(_, next)| script(next).as_ref() == Some(&run))
            .is_some()
        {}
        let end = it.peek().map_or(text.len(), |(i, _)| *i);
        match run {
            // Spacing separates Korean eojeol. Never join across punctuation
            // or a switch to another writing system.
            Run::Hangul => groups.push(start..end),
            Run::HanKana => dictionary_groups(&text[start..end], start, &mut groups),
        }
    }
    groups
}

fn particle(s: &str) -> bool {
    matches!(
        s,
        "的" | "の"
            | "に"
            | "は"
            | "が"
            | "を"
            | "と"
            | "も"
            | "で"
            | "へ"
            | "や"
            | "ね"
            | "よ"
            | "から"
            | "まで"
            | "より"
    )
}

fn dictionary_groups(run: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let mut breaks = DICTIONARY.segment_str(run).skip(1).peekable();
    let mut start = 0;
    while let Some(mut end) = breaks.next() {
        let token = &run[start..end];
        if start > 0
            && let Some(previous) = out.last_mut()
        {
            if particle(token) {
                previous.end = base + end;
                start = end;
                continue;
            }
            // A particle may consume the first kana of the following word.
            // Only move it back if the remainder and the isolated kana form
            // a dictionary word, e.g. 誰 | がい | る → 誰が | いる.
            if let Some(particle @ ("が" | "は" | "を")) = token.graphemes(true).next()
                && token.len() > particle.len()
                && let Some(&next) = breaks.peek()
                && run[end..next].chars().count() == 1
                && run[end..next].starts_with(|c: char| c.script() == Script::Hiragana)
                && DICTIONARY
                    .segment_str(&run[start + particle.len()..next])
                    .count()
                    == 2
            {
                start += particle.len();
                previous.end = base + start;
                end = next;
                breaks.next();
            }
        }
        out.push(base + start..base + end);
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<&str> {
        groups(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn chinese_phrases_and_japanese_particles() {
        assert_eq!(
            words("我们一起走过漫长的夜"),
            ["我们", "一起", "走过", "漫长的", "夜"]
        );
        assert_eq!(
            words("我們一起走過漫長的夜"),
            ["我們", "一起", "走過", "漫長的", "夜"]
        );
        assert_eq!(
            words("僕の中に誰がいるの？"),
            ["僕の", "中に", "誰が", "いるの"]
        );
        assert_eq!(words("星が輝く夜に"), ["星が", "輝く", "夜に"]);
    }

    #[test]
    fn script_changes_spaces_and_punctuation_stop_a_group() {
        assert_eq!(words("나는 너를　사랑해"), ["나는", "너를", "사랑해"]);
        assert_eq!(
            words("你好love世界、君と🎵너를"),
            ["你好", "世界", "君と", "너를"]
        );
        assert_eq!(words("君　の歌"), ["君", "の", "歌"]);
        assert_eq!(words("カタカナの歌"), ["カタカナの", "歌"]);
        assert!(words("Don't change mi canción").is_empty());
    }
}
