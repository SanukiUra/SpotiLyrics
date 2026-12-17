use super::{Library, Mode, Query, quality};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use spotilyrics_core::{Row, Sheet};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    time::Duration,
};
#[derive(Serialize, Deserialize)]
struct Record {
    sheet: Sheet,
    #[serde(default)]
    backing: Vec<(usize, Row)>,
    manual: bool,
    // Missing in records created before bilingual coverage ranking.
    #[serde(default)]
    matcher: u8,
    // A temporarily unavailable catalog may have better word timing.
    #[serde(default)]
    partial_search: bool,
    // Older preview records hold localized text, which could include
    // simplified Japanese kanji. New entries retain the source verbatim.
    #[serde(default)]
    original: bool,
}
const MATCHER: u8 = 2;
const TTL: Duration = Duration::from_secs(30 * 86400);
const PARTIAL_TTL: Duration = Duration::from_secs(15 * 60);
const SIZE: u64 = 16 * 1024 * 1024;
impl Library {
    // The source is independent of simplified/traditional display preferences.
    fn cache_path(&self, q: &Query) -> Option<PathBuf> {
        let key = (
            &q.title,
            &q.artists,
            &q.album,
            q.duration,
            &q.preferred,
            q.prefer_words,
        );
        let hash = Sha256::digest(serde_json::to_vec(&key).ok()?);
        Some(self.cache.as_ref()?.join(format!("source-{hash:x}.json")))
    }
    fn preview_path(&self, q: &Query) -> Option<PathBuf> {
        let hash = Sha256::digest(serde_json::to_vec(q).ok()?);
        Some(self.cache.as_ref()?.join(format!("{hash:x}.json")))
    }
    fn pin_path(&self, q: &Query) -> Option<PathBuf> {
        // A hand correction belongs to this recording, across user preferences.
        let id = (&q.title, &q.artists, &q.album, q.duration);
        let hash = Sha256::digest(serde_json::to_vec(&id).ok()?);
        Some(self.cache.as_ref()?.join(format!("selected-{hash:x}.json")))
    }
    fn cached(&self, q: &Query, stale: bool) -> Option<Sheet> {
        // A manual match takes precedence across languages and providers.
        if let Some(sheet) = self.pin_path(q).and_then(|p| self.load_record(p, true)) {
            return Some(sheet);
        }
        let current = self.cache_path(q)?;
        if current.is_file() {
            return self.load_record(current, stale);
        }
        // Older record keys in the same application cache are still valid.
        self.load_record(self.preview_path(q)?, stale)
    }
    fn load_record(&self, path: PathBuf, stale: bool) -> Option<Sheet> {
        let file = fs::File::open(path).ok()?;
        let info = file.metadata().ok()?;
        if !info.is_file() || info.len() > SIZE {
            return None;
        }
        let mut bytes = vec![];
        file.take(SIZE + 1).read_to_end(&mut bytes).ok()?;
        let Record {
            mut sheet,
            backing,
            manual,
            matcher,
            partial_search,
            original,
        } = serde_json::from_slice(&bytes).ok()?;
        let ttl = if partial_search { PARTIAL_TTL } else { TTL };
        if !stale
            && !manual
            && self.mode != Mode::Offline
            && (info.modified().ok()?.elapsed().unwrap_or_default() > ttl
                || (!original && crate::locale::translation_only(&sheet))
                || (matcher < MATCHER && !quality::keep_previous(&sheet)))
        {
            return None;
        }
        if sheet.rows.is_empty() || sheet.rows.windows(2).any(|p| p[0].start > p[1].start) {
            return None;
        }
        for (i, row) in backing {
            sheet.rows.get_mut(i)?.backing_row = Some(Box::new(row));
        }
        let valid = |r: &Row| {
            r.start >= 0
                && r.start <= u32::MAX as i64
                && (-1..=i64::from(u32::MAX)).contains(&r.end)
                && r.timing
                    .iter()
                    .all(|t| t[..4].iter().all(|v| (0..=u32::MAX as i64).contains(v)))
        };
        sheet
            .rows
            .iter()
            .all(|r| valid(r) && r.backing_row.as_deref().is_none_or(valid))
            .then_some(sheet)
    }
    pub(super) fn read(&self, q: &Query) -> Option<Sheet> {
        self.cached(q, false)
    }
    pub(super) fn read_stale(&self, q: &Query) -> Option<Sheet> {
        self.cached(q, true)
    }
    pub(super) fn save(&self, q: &Query, sheet: &Sheet, manual: bool) {
        let Some(path) = (if manual {
            self.pin_path(q)
        } else {
            self.cache_path(q)
        }) else {
            return;
        };
        let Some(parent) = path.parent() else { return };
        let save = || -> std::io::Result<()> {
            fs::create_dir_all(parent)?;
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            let backing = sheet
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, r)| Some((i, r.backing_row.as_deref()?.clone())))
                .collect();
            serde_json::to_writer(
                &mut temp,
                &Record {
                    sheet: sheet.clone(),
                    manual,
                    original: true,
                    matcher: MATCHER,
                    partial_search: !manual
                        && q.prefer_words
                        && super::providers::search_throttled()
                        && !quality::keep_previous(sheet),
                    backing,
                },
            )?;
            temp.flush()?;
            if temp.as_file().metadata()?.len() <= SIZE && self.cancel.check().is_ok() {
                temp.persist(&path)?;
                // Keep the previous choice if a refresh fails or is cancelled.
                if !manual
                    && self.mode == Mode::Refresh
                    && let Some(pin) = self.pin_path(q)
                {
                    match fs::remove_file(pin) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                        _ => (),
                    }
                }
            }
            Ok(())
        };
        if let Err(e) = save() {
            eprintln!("歌词缓存写入失败 {e}");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_partial_automatic_results_without_expiring_offline_playback() {
        let dir = tempfile::tempdir().unwrap();
        let q = Query {
            title: "Song".into(),
            ..Default::default()
        };
        let mut library = Library::new(Some(dir.path().into()), Mode::Normal);
        let sheet = crate::parse("[00:01]Clouds", None).unwrap();
        let path = library.cache_path(&q).unwrap();
        let write = |version, partial| {
            fs::write(
                &path,
                serde_json::to_vec(&serde_json::json!({
                    "sheet":sheet, "manual":false, "original":true, "matcher":version,
                    "partial_search":partial
                }))
                .unwrap(),
            )
            .unwrap();
        };
        write(1, false);
        assert!(library.read(&q).is_none());
        write(MATCHER, true);
        assert_eq!(library.read(&q), Some(sheet.clone()));
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - PARTIAL_TTL - Duration::from_secs(1))
            .unwrap();
        assert!(library.read(&q).is_none());
        assert_eq!(library.read_stale(&q), Some(sheet.clone()));
        library.mode = Mode::Offline;
        assert_eq!(library.read(&q), Some(sheet));
    }

    #[test]
    fn upgrade_old_automatic_matches_without_losing_pins_or_offline_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let q = Query {
            title: "Sea".into(),
            ..Default::default()
        };
        let mut library = Library::new(Some(dir.path().into()), Mode::Normal);
        let mut mono = crate::parse("[00:01]Sea breeze", None).unwrap();
        mono.quality = "Perfect".into();
        let old = |sheet: &Sheet, manual| {
            serde_json::to_vec(&serde_json::json!({
                "sheet":sheet, "original":true, "manual":manual
            }))
            .unwrap()
        };
        let record = library.cache_path(&q).unwrap();
        fs::write(&record, old(&mono, false)).unwrap();
        assert!(library.read(&q).is_none());
        assert_eq!(library.read_stale(&q).unwrap(), mono);
        library.mode = Mode::Offline;
        assert_eq!(library.lookup(&q, None).unwrap().original, mono);
        library.mode = Mode::Normal;

        // A current single-language result remains usable for the usual TTL.
        library.save(&q, &mono, false);
        assert_eq!(library.read(&q).unwrap(), mono);
        let mut bilingual = crate::parse("[1]海(0,500)风(500,400)", None).unwrap();
        bilingual.quality = "High".into();
        bilingual.rows[0].trans = "Sea breeze".into();
        fs::write(&record, old(&bilingual, false)).unwrap();
        assert_eq!(library.read(&q).unwrap(), bilingual);
        fs::write(library.pin_path(&q).unwrap(), old(&mono, true)).unwrap();
        let pin = library.lookup(&q, None).unwrap();
        assert!(pin.cached);
        assert_eq!(pin.original, mono);
    }

    #[test]
    fn japanese_auto_cache_is_refreshed_without_deleting_offline_data() {
        let dir = tempfile::tempdir().unwrap();
        let q = Query {
            title: "Song".into(),
            ..Default::default()
        };
        let mut library = Library::new(Some(dir.path().into()), Mode::Normal);
        let old_sheet = crate::parse("[00:01]言叶の声", None).unwrap();
        let path = library.preview_path(&q).unwrap();
        let old =
            serde_json::to_vec(&serde_json::json!({"sheet":old_sheet,"manual":false})).unwrap();
        fs::write(&path, &old).unwrap();
        assert!(library.read(&q).is_none());
        assert_eq!(library.read_stale(&q), Some(old_sheet.clone()));
        library.mode = Mode::Offline;
        assert_eq!(library.read(&q), Some(old_sheet));
        let source = crate::parse("[00:01]言葉の声", Some("[00:01]葉片")).unwrap();
        library.save(&q, &source, false);
        let loaded = library.lookup(&q, None).unwrap();
        assert_eq!(loaded.original, source);
        assert_eq!(loaded.sheet.rows[0].trans, "叶片");
        assert_eq!(loaded.sheet.rows[0].text, "言葉の声");
        let traditional = Query {
            traditional: true,
            ..q
        };
        assert_eq!(library.lookup(&traditional, None).unwrap().sheet, source);
        assert_eq!(fs::read(&path).unwrap(), old);
    }
    #[test]
    fn manual_match_survives_cancellation_until_a_successful_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let q = Query {
            title: "Sea".into(),
            ..Default::default()
        };
        let mut library = Library::new(Some(dir.path().to_owned()), Mode::Offline);
        let previous = crate::parse("[00:01]Manual", None).unwrap();
        library.save(&q, &previous, true);
        let other = Query {
            preferred: "Netease".into(),
            traditional: true,
            ..q.clone()
        };
        assert_eq!(library.read(&q), Some(previous.clone()));
        assert_eq!(library.read(&other), Some(previous.clone()));
        let refreshed = crate::parse("[00:01]Current", None).unwrap();
        let mut cancelled = library.clone();
        cancelled.mode = Mode::Refresh;
        cancelled.cancel = super::super::Cancel::default();
        cancelled.cancel.stop();
        cancelled.save(&q, &refreshed, false);
        assert_eq!(library.read(&q), Some(previous.clone()));
        library.mode = Mode::Refresh;
        library.save(&q, &refreshed, false);
        assert_eq!(library.read(&q), Some(refreshed));
        assert!(library.read(&other).is_none());
        assert!(!library.pin_path(&q).unwrap().exists());
    }
    #[test]
    fn unicode_entries_are_confined_to_the_selected_cache() {
        let dir = tempfile::tempdir().unwrap();
        let q = Query {
            title: "海: 浪".into(),
            artists: vec!["春".into(), "夏".into()],
            ..Default::default()
        };
        let source = Library::new(Some(dir.path().join("first")), Mode::Offline);
        let target = Library::new(Some(dir.path().join("second")), Mode::Offline);
        let sheet = crate::parse("[00:01]歌", None).unwrap();
        source.save(&q, &sheet, true);
        let saved = source.pin_path(&q).unwrap();
        let bytes = fs::read(&saved).unwrap();
        assert_eq!(source.lookup(&q, None).unwrap().sheet, sheet);
        assert!(target.lookup(&q, None).is_err());
        target.save(&q, &crate::parse("[00:01]歌詞", None).unwrap(), true);
        assert_eq!(fs::read(&saved).unwrap(), bytes);
    }
    #[test]
    fn serializes_backing_and_guards_offline() {
        let dir = tempfile::tempdir().unwrap();
        let q = Query {
            title: "A".into(),
            ..Default::default()
        };
        let lib = Library::new(Some(dir.path().to_owned()), Mode::Offline);
        assert!(lib.lookup(&q, None).is_err());
        assert!(lib.search(&q, super::super::Source::QQMusic).is_err());
        assert!(lib.cover("https://example.com").is_err());
        let sheet = crate::parse("[1]A(0,500)\n[7]B(0,490)", None).unwrap();
        lib.save(&q, &sheet, true);
        let got = lib.lookup(&q, None).unwrap();
        assert!(got.cached);
        assert_eq!(got.sheet, sheet);
        let mut other = q.clone();
        other.traditional = true;
        other.preferred = "Kugou".into();
        assert_eq!(lib.lookup(&other, None).unwrap().sheet, sheet);
        fs::write(lib.pin_path(&q).unwrap(), b"bad").unwrap();
        assert!(lib.lookup(&q, None).is_err());
    }
}
