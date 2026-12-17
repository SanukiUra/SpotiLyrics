//! Local media metadata -> timed text only. No media URL or playback token is
//! needed by this layer. Hosts run it on a worker, never in the render loop.
mod cache;
mod providers;
mod quality;
mod recording;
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
        let mut clocks = recording::Clocks::default();
        clocks.observe(query, &list);
        recording::reconcile(query, &mut list, clocks.reference(query));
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
    fn best_from(&self, q: &Query, p: Source, list: &[Candidate]) -> Response<(Sheet, Rank)> {
        // All lyric downloads for this catalog share one timeout.
        let http = providers::Http::new(self.cancel.clone())?;
        let result = quality::best_in(q, p, list, |hit| {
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
            let mut list = self.search(q, p)?;
            let mut clocks = recording::Clocks::default();
            clocks.observe(q, &list);
            recording::reconcile(q, &mut list, clocks.reference(q));
            let sheet = self.best_from(q, p, &list)?.0;
            self.save(q, &sheet, false);
            return Ok(Loaded::new(sheet, q, false));
        }
        let sheet = match self.automatic(q) {
            Ok(sheet) => sheet,
            Err(e) => {
                self.cancel.check()?;
                return self
                    .read_stale(q)
                    .map(|sheet| Loaded::new(sheet, q, true))
                    .ok_or(e);
            }
        };
        self.save(q, &sheet, false);
        Ok(Loaded::new(sheet, q, false))
    }

    fn automatic(&self, q: &Query) -> Response<Sheet> {
        enum Event {
            Catalog(Response<Vec<Candidate>>),
            Lyrics(Response<(Sheet, Rank)>),
        }
        let preferred = Source::parse(&q.preferred);
        let mut sources = Source::ALL;
        sources.sort_by_key(|s| Some(*s) != preferred);
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(21);
        let worker = Library::new(None, self.mode);
        for (index, p) in sources.into_iter().enumerate() {
            let (lib, q, tx) = (worker.clone(), q.clone(), tx.clone());
            std::thread::spawn(move || {
                let _ = tx.send((index, Event::Catalog(lib.search(&q, p))));
            });
        }
        let mut clocks = recording::Clocks::default();
        let mut pending = Vec::new();
        let mut searching = sources.len();
        let mut slots = [const { None }; 5];
        while Instant::now() < deadline && self.cancel.check().is_ok() {
            let (i, event) = match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(msg) => msg,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match event {
                Event::Catalog(result) => {
                    searching -= 1;
                    match result {
                        Ok(hits) => {
                            clocks.observe(q, &hits);
                            pending.push((i, hits));
                        }
                        Err(e) => slots[i] = Some(Err(e)),
                    }
                    // Normal sessions can start downloading immediately. Only
                    // conflicting clocks need to wait for the other searches.
                    if searching == 0 || clocks.settled(q) {
                        let clock = clocks.reference(q);
                        for (index, mut hits) in pending.drain(..) {
                            recording::reconcile(q, &mut hits, clock);
                            let (lib, q, tx) = (worker.clone(), q.clone(), tx.clone());
                            std::thread::spawn(move || {
                                let result = lib.best_from(&q, sources[index], &hits);
                                let _ = tx.send((index, Event::Lyrics(result)));
                            });
                        }
                    }
                }
                Event::Lyrics(result) => slots[i] = Some(result),
            }
            // Completion order cannot decide a tie, including an early optimum.
            if slots.iter().all(Option::is_some)
                || slots.iter().map_while(Option::as_ref).any(|r| {
                    r.as_ref()
                        .is_ok_and(|(_, rank)| rank.optimal(q.prefer_words))
                })
            {
                break;
            }
        }
        worker.cancel.stop();
        self.cancel.check()?;
        let mut errors = vec![];
        let answers = slots
            .into_iter()
            .zip(sources)
            .filter_map(|(slot, source)| match slot? {
                Ok(answer) => Some(answer),
                Err(e) => {
                    errors.push(format!("{} · {e}", source.name()));
                    None
                }
            });
        quality::best_across(answers).ok_or_else(|| {
            if errors.is_empty() {
                "搜索超时".into()
            } else {
                errors.join(" · ")
            }
        })
    }
    /// Fetch only player artwork, with the same offline/cancellation gate.
    pub fn cover(&self, url: &str) -> Response<Vec<u8>> {
        if self.mode == Mode::Offline {
            return Err("离线模式".into());
        }
        providers::Http::new(self.cancel.clone())?.cover(url)
    }
}
