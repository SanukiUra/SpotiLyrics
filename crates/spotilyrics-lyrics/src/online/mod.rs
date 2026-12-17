//! Local media metadata -> timed text only. No media URL or playback token is
//! needed by this layer. Hosts run it on a worker, never in the render loop.
mod cache;
mod providers;
mod quality;
mod score;
mod search;
pub(crate) mod standard;
use crate::locale;
use quality::Rank;
pub use score::Grade;
use serde::{Deserialize, Serialize};
use spotilyrics_core::{Sheet, Track};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    QQMusic,
    Netease,
    Kugou,
    Musixmatch,
    #[serde(rename = "LRCLIB")]
    Lrclib,
}
impl Source {
    pub const ALL: [Self; 5] = [
        Self::QQMusic,
        Self::Netease,
        Self::Kugou,
        Self::Musixmatch,
        Self::Lrclib,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::QQMusic => "QQMusic",
            Self::Netease => "Netease",
            Self::Kugou => "Kugou",
            Self::Musixmatch => "Musixmatch",
            Self::Lrclib => "LRCLIB",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::QQMusic => "QQ 音乐",
            Self::Netease => "网易云音乐",
            Self::Kugou => "酷狗音乐",
            other => other.id(),
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.id().eq_ignore_ascii_case(s))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Query {
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub duration: u64,
    pub preferred: String,
    pub prefer_words: bool,
    pub traditional: bool,
}
impl Default for Query {
    fn default() -> Self {
        Self {
            title: String::new(),
            artists: vec![],
            album: String::new(),
            duration: 0,
            preferred: "QQMusic".into(),
            prefer_words: true,
            traditional: false,
        }
    }
}
impl From<&Track> for Query {
    fn from(t: &Track) -> Self {
        Self {
            title: t.title.clone(),
            artists: t.artists.clone(),
            album: t.album.clone(),
            duration: t.duration.unwrap_or_default(),
            ..Self::default()
        }
    }
}
impl Query {
    fn valid(&self) -> bool {
        !self.title.trim().is_empty()
            && self.title.len() <= 4096
            && self.album.len() <= 4096
            && self.artists.len() <= 64
            && self.artists.iter().all(|s| s.len() <= 1024)
    }
    fn keywords(&self) -> String {
        format!(
            "{} {}",
            self.title.trim(),
            self.artists.first().map_or("", String::as_str)
        )
        .trim()
        .to_owned()
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub source: Source,
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub album_artists: Vec<String>,
    pub duration: u64,
    #[serde(serialize_with = "grade_name")]
    pub grade: Grade,
    /// Provider spellings belong to this result only. Never rewrite what
    /// the picker displays or persist aliases as a global artist mapping.
    #[serde(skip)]
    titles: Vec<String>,
    #[serde(skip)]
    credits: Vec<Credit>,
    #[serde(skip)]
    location: providers::Location,
}
#[derive(Clone)]
struct Credit {
    id: String,
    name: String,
    aliases: Vec<String>,
}
fn grade_name<S: serde::Serializer>(g: &Grade, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("{g:?}"))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Offline,
    Normal,
    Refresh,
}
#[derive(Clone)]
pub struct Loaded {
    pub sheet: Sheet,
    pub cached: bool,
    /// Before any display conversion. Chinese variant conversion isn't
    /// reversible, so switching language must always start from this copy.
    pub original: Sheet,
}
impl Loaded {
    fn new(original: Sheet, q: &Query, cached: bool) -> Self {
        let mut sheet = original.clone();
        locale::localize(&mut sheet, q.traditional);
        Self {
            sheet,
            original,
            cached,
        }
    }
}
pub type Response<T> = Result<T, String>;

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Release)
    }
    fn check(&self) -> Response<()> {
        if self.0.load(Ordering::Acquire) {
            Err("已取消".into())
        } else {
            Ok(())
        }
    }
}

#[derive(Clone)]
pub struct Library {
    pub cache: Option<PathBuf>,
    pub mode: Mode,
    pub cancel: Cancel,
}
impl Library {
    pub fn new(cache: Option<PathBuf>, mode: Mode) -> Self {
        Self {
            cache,
            mode,
            cancel: Cancel::default(),
        }
    }
    /// One explicit source, useful for diagnostics and the manual picker.
    pub fn search(&self, query: &Query, source: Source) -> Response<Vec<Candidate>> {
        self.cancel.check()?;
        if self.mode == Mode::Offline {
            return Err("离线模式".into());
        }
        if !query.valid() {
            return Err("无有效歌名".into());
        }
        let http = providers::Http::new(self.cancel.clone())?;
        let mut list = search::songs(&http, query, source)?;
        self.cancel.check()?;
        list.sort_by_cached_key(|c| score::order(query, c));
        let mut seen = std::collections::HashSet::new();
        list.retain(|c| seen.insert(c.id.clone()));
        list.truncate(40);
        if list.is_empty() {
            return Err(format!("{}未找到结果", source.name()));
        }
        Ok(list)
    }
    pub fn candidates(&self, query: &Query, source: Option<Source>) -> Response<Vec<Candidate>> {
        if let Some(source) = source {
            return self.search(query, source);
        }
        if self.mode == Mode::Offline {
            return Err("离线模式".into());
        }
        let (tx, rx) = mpsc::channel();
        for p in Source::ALL {
            let (lib, q, tx) = (self.clone(), query.clone(), tx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(lib.search(&q, p));
            });
        }
        drop(tx);
        let mut list = vec![];
        let mut errors = vec![];
        for result in rx {
            self.cancel.check()?;
            match result {
                Ok(mut v) => list.append(&mut v),
                Err(e) => errors.push(e),
            }
        }
        list.sort_by_key(|c| {
            (
                std::cmp::Reverse(c.grade),
                c.source.id() != query.preferred,
                c.source as u8,
            )
        });
        if list.is_empty() {
            return Err(errors.join(" · "));
        }
        Ok(list)
    }
    pub fn select(&self, query: &Query, hit: &Candidate) -> Response<Loaded> {
        if self.mode == Mode::Offline {
            return Err("离线模式".into());
        }
        self.cancel.check()?;
        let sheet = Self::fetch(&providers::Http::new(self.cancel.clone())?, hit)?;
        self.cancel.check()?;
        self.save(query, &sheet, true);
        Ok(Loaded::new(sheet, query, false))
    }
    fn fetch(http: &providers::Http, hit: &Candidate) -> Response<Sheet> {
        let mut sheet = http.fetch(hit)?;
        standard::normalize(&mut sheet, hit);
        if sheet.rows.is_empty() {
            return Err("无可用时间轴".into());
        }
        sheet.source = hit.source.id().to_string();
        sheet.quality = format!("{:?}", hit.grade);
        Ok(sheet)
    }
    fn best_from(&self, q: &Query, p: Source) -> Response<(Sheet, Rank)> {
        let list = self.search(q, p)?;
        // All lyric downloads for this catalog share one timeout.
        let http = providers::Http::new(self.cancel.clone())?;
        let result = quality::best_in(q, p, &list, |hit| {
            self.cancel.check()?;
            Self::fetch(&http, hit)
        });
        self.cancel.check()?;
        result
    }
    pub fn lookup(&self, q: &Query, only: Option<Source>) -> Response<Loaded> {
        self.cancel.check()?;
        if !q.valid() {
            return Err("无有效歌名".into());
        }
        if self.mode != Mode::Refresh
            && let Some(sheet) = self.read(q)
            && only.is_none_or(|p| p.id() == sheet.source)
        {
            return Ok(Loaded::new(sheet, q, true));
        }
        if self.mode == Mode::Offline {
            return Err("离线模式下没有此曲目的缓存".into());
        }
        if let Some(p) = only {
            let sheet = self.best_from(q, p)?.0;
            self.save(q, &sheet, false);
            return Ok(Loaded::new(sheet, q, false));
        }
        let preferred = Source::parse(&q.preferred);
        let mut sources = Source::ALL;
        sources.sort_by_key(|s| Some(*s) != preferred);
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(21);
        // Results are evaluated in priority order regardless of network latency.
        let mut jobs = Vec::new();
        for (index, p) in sources.into_iter().enumerate() {
            let (mut lib, q, tx) = (self.clone(), q.clone(), tx.clone());
            lib.cancel = Cancel::default();
            jobs.push(lib.cancel.clone());
            std::thread::spawn(move || {
                let answer = lib.best_from(&q, p);
                let _ = tx.send((index, answer));
            });
        }
        drop(tx);
        let mut slots = [const { None }; 5];
        let mut errors = vec![];
        while Instant::now() < deadline {
            if self.cancel.check().is_err() {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((i, answer)) => {
                    if let Err(e) = &answer {
                        errors.push(format!("{} · {}", sources[i].name(), e));
                    }
                    slots[i] = Some(answer);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            // Stop early only when neither a better sheet nor a higher
            // priority tie is still possible.
            if slots.iter().map_while(Option::as_ref).any(|r| {
                r.as_ref()
                    .is_ok_and(|(_, rank)| rank.optimal(q.prefer_words))
            }) {
                break;
            }
        }
        for job in jobs {
            job.stop();
        }
        self.cancel.check()?;
        let chosen = quality::best_across(slots.into_iter().flatten().filter_map(Result::ok));
        let Some(sheet) = chosen else {
            if let Some(sheet) = self.read_stale(q) {
                return Ok(Loaded::new(sheet, q, true));
            }
            return Err(if errors.is_empty() {
                "搜索超时".into()
            } else {
                errors.join(" · ")
            });
        };
        self.save(q, &sheet, false);
        Ok(Loaded::new(sheet, q, false))
    }
    /// Fetch only player artwork, with the same offline/cancellation gate.
    pub fn cover(&self, url: &str) -> Response<Vec<u8>> {
        if self.mode == Mode::Offline {
            return Err("离线模式".into());
        }
        providers::Http::new(self.cancel.clone())?.cover(url)
    }
}
