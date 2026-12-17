//! Local transport and asynchronous asset acquisition. A receiver belongs
//! exclusively to one track. Replacing it also stops the previous operation.
use crate::{
    art,
    media::{self, Remote, Snapshot},
    prefs::{Change, Prefs, Settings},
    ui::{Panel, Tool, Ui},
};
use spotilyrics_anim::words::PreparedSheet;
use spotilyrics_core::{Command, Intent, Session, Sheet};
use spotilyrics_lyrics::online::{Cancel, Candidate, Library, Loaded, Mode, Source};
use std::{path::PathBuf, sync::mpsc, time::Instant};

struct Job<T> {
    cancel: Cancel,
    rx: mpsc::Receiver<Result<T, String>>,
}
impl<T: Send + 'static> Job<T> {
    fn start(
        wake: &crate::Wake,
        lib: Library,
        f: impl FnOnce(Library) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let wake = wake.clone();
        let cancel = lib.cancel.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            if tx.send(f(lib)).is_ok() {
                wake();
            }
        });
        Self { rx, cancel }
    }
    fn take(job: &mut Option<Self>) -> Option<Result<T, String>> {
        let result = match job.as_ref()?.rx.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => Err("任务意外结束".into()),
            Err(mpsc::TryRecvError::Empty) => return None,
        };
        *job = None;
        Some(result)
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel.stop()
    }
}
#[derive(Debug, PartialEq)]
pub enum HostAction {
    MediaAccess,
    Open,
    Overlay,
    Fullscreen,
    Bass(bool),
    ClickThrough(bool),
}
pub struct Player {
    wake: crate::Wake,
    pub ui: Ui,
    pub session: Session,
    pub sheet: PreparedSheet,
    original: Sheet,
    pub start: Instant,
    sampled: Instant,
    pub cover: Option<image::RgbaImage>,
    pub cover_changed: bool,
    pub cover_revision: u64,
    settings: Settings,
    remote: Option<Remote>,
    lookup: Option<Job<Loaded>>,
    cover_job: Option<Job<image::RgbaImage>>,
    search: Option<Job<Vec<Candidate>>>,
    import: Option<Job<Snapshot>>,
    players: Option<Job<Vec<String>>>,
    manual: bool,
    local: bool,
    cached: bool,
    epoch: u64,
}
impl Player {
    pub fn new(settings: Settings, prefs: Prefs) -> Self {
        Self::with_wake(settings, prefs, std::sync::Arc::new(|| {}))
    }
    pub fn with_wake(settings: Settings, prefs: Prefs, wake: crate::Wake) -> Self {
        let mut ui = Ui::default();
        ui.prefs = prefs;
        ui.chrome.offline = settings.offline;
        let now = Instant::now();
        Self {
            wake,
            ui,
            session: Session::default(),
            sheet: PreparedSheet::default(),
            original: Sheet::default(),
            cover: None,
            cover_changed: true,
            cover_revision: 0,
            settings,
            remote: None,
            lookup: None,
            cover_job: None,
            search: None,
            import: None,
            players: None,
            manual: false,
            local: false,
            cached: false,
            start: now,
            sampled: now,
            epoch: 0,
        }
    }
    pub fn track_epoch(&self) -> u64 {
        self.epoch
    }
    pub fn artwork(&self) -> &image::RgbaImage {
        self.cover.as_ref().unwrap_or(&art::DEFAULT)
    }
    pub fn position(&self) -> u64 {
        self.session.position_after(self.sampled.elapsed())
    }
    pub fn time(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    pub fn restart_clock(&mut self) {
        self.sampled = Instant::now();
    }
    pub fn preview(&mut self, mut preview: Snapshot, paused: bool, at: Option<u64>) {
        self.remote = None;
        preview.time = Instant::now();
        preview.session.playing = !paused;
        preview.session.position = at
            .unwrap_or_default()
            .min(preview.session.track.duration.unwrap_or(u64::MAX));
        self.ui.chrome.preview = true;
        self.ui.chrome.demo = preview.session.track.id == "spotilyrics:demo";
        self.ui.chrome.player = None;
        self.apply(preview);
    }
    pub fn connect(&mut self, name: Option<String>, fixed: Option<Sheet>) {
        self.ui.chrome.preview = false;
        self.ui.chrome.demo = false;
        self.ui.chrome.player = name.clone();
        self.clear();
        self.session = Session::default();
        self.remote = Some(media::connect(name, fixed, self.wake.clone()));
        self.status();
    }
    fn cancel_matches(&mut self) {
        self.lookup = None;
        self.search = None;
        self.ui.chrome.busy = false;
        self.ui.chrome.searching = false;
        self.ui.chrome.results.clear();
        self.manual = false;
    }
    fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.cancel_matches();
        self.import = None;
        self.cover_job = None;
        self.cover = None;
        self.cover_changed = true;
        self.cover_revision = self.cover_revision.wrapping_add(1);
        self.sheet = PreparedSheet::default();
        self.original = Sheet::default();
        self.local = false;
        self.cached = false;
        self.ui.reset();
        self.ui.chrome.error.clear();
        if self.ui.chrome.editing() {
            self.ui.chrome.panel = Panel::Closed;
        }
    }
    fn apply(&mut self, next: Snapshot) {
        if let Some(warning) = next.notice {
            self.ui.chrome.message(warning);
        }
        self.ui.chrome.players = next.players;
        self.sampled = next.time;
        let same = self.session.player == next.session.player
            && !next.session.player.is_empty()
            && self.session.track.id == next.session.track.id
            && self.session.track.uri == next.session.track.uri
            && self.session.track.title == next.session.track.title
            && self.session.track.artists == next.session.track.artists
            && self.session.track.album == next.session.track.album;
        self.session = next.session;
        if let Some(assets) = next.assets {
            if !same || self.remote.is_none() {
                self.clear();
                if !assets.lyrics.rows.is_empty() {
                    self.apply_local(assets.lyrics);
                } else if !self.session.player.is_empty() {
                    self.lookup(false);
                }
            }
            self.cover = assets.artwork;
            self.cover_changed = true;
            self.cover_revision = self.cover_revision.wrapping_add(1);
            self.fetch_cover();
            self.status();
        }
    }
    fn online(&self) -> bool {
        self.ui.prefs.online && !self.settings.offline
    }
    fn library(&self, refresh: bool) -> Library {
        self.settings.library(&self.ui.prefs, refresh)
    }
    fn fetch_cover(&mut self) {
        self.cover_job = None;
        if self.cover.is_none()
            && self.online()
            && let Some(url) = self
                .session
                .track
                .artwork
                .clone()
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        {
            self.cover_job = Some(Job::start(&self.wake, self.library(false), move |lib| {
                let pixels = media::decode_art(&lib.cover(&url)?).ok_or("封面无法解码")?;
                Ok(art::atlas(&pixels))
            }));
        }
    }
    fn status(&mut self) {
        let c = &mut self.ui.chrome;
        c.busy = self.lookup.is_some() || self.import.is_some();
        c.searching = self.search.is_some();
        c.status = if self.sheet.rows.is_empty() {
            String::new()
        } else {
            let label = match Source::parse(&self.sheet.source) {
                Some(source) => source.name(),
                None => self.sheet.source.as_str(),
            };
            let mut parts = vec![label];
            if self.local {
                parts.insert(0, "本地");
            } else if self.cached {
                parts.push("缓存");
            }
            parts.push(if self.sheet.rows.iter().any(|r| !r.timing.is_empty()) {
                "逐字"
            } else {
                "逐行"
            });
            if self.sheet.rows.iter().any(|r| !r.trans.is_empty()) {
                parts.push("译文");
            }
            parts.join("  ·  ")
        };
    }
    fn apply_local(&mut self, mut sheet: Sheet) {
        self.cancel_matches();
        self.original = sheet.clone();
        if self.ui.prefs.traditional {
            spotilyrics_lyrics::locale::localize(&mut sheet, true);
        }
        self.sheet = sheet.into();
        self.local = true;
        self.cached = false;
        self.ui.chrome.error.clear();
        self.ui.reset();
        self.status();
    }
    fn lookup(&mut self, refresh: bool) {
        let q = self.ui.prefs.query(&self.session.track);
        self.lookup = None;
        if q.title.trim().is_empty() {
            self.ui.chrome.error = "缺少歌名，可导入或手动匹配".into();
            self.status();
            return;
        }
        let lib = self.library(refresh);
        if refresh && lib.mode == Mode::Offline {
            self.ui.chrome.message("当前为离线模式");
            self.status();
            return;
        }
        self.manual = false;
        self.lookup = Some(Job::start(&self.wake, lib, move |lib| lib.lookup(&q, None)));
        self.status();
    }
    pub fn import(&mut self, path: PathBuf) {
        self.cancel_matches();
        self.import = Some(Job::start(&self.wake, self.library(false), move |_| {
            media::demo(Some(&path))
        }));
        self.ui.chrome.panel = Panel::Closed;
        self.status();
    }
    fn search(&mut self) {
        if !self.online() {
            self.ui.chrome.message("离线模式下无法搜索");
            return;
        }
        let mut q = self.ui.prefs.query(&self.session.track);
        let c = &mut self.ui.chrome;
        q.title = c.query[0].trim().to_owned();
        if q.title.is_empty() {
            c.focus(0);
            c.message("请填写歌名");
            return;
        }
        q.artists = c.query[1]
            .split(['/', ',', '、', '，', ';'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        q.album.clear();
        let source = c.provider;
        c.page = 0;
        c.results.clear();
        c.description.clear();
        c.select_all = false;
        self.search = Some(Job::start(&self.wake, self.library(false), move |lib| {
            lib.candidates(&q, source)
        }));
        self.status();
    }
    fn pick(&mut self, index: usize) {
        if let Some(hit) = self.ui.chrome.results.get(index).cloned() {
            let q = self.ui.prefs.query(&self.session.track);
            self.manual = true;
            self.lookup = Some(Job::start(&self.wake, self.library(false), move |lib| {
                lib.select(&q, &hit)
            }));
            self.ui.chrome.description = "正在读取所选歌词…".into();
            self.status();
        }
    }
    pub fn action(&mut self, request: Intent) {
        let Some(cmd) = self.session.command(request) else {
            return;
        };
        if matches!(cmd, Command::Seek(_)) {
            self.ui.seek();
        }
        if let Some(worker) = &self.remote {
            if worker
                .actions
                .try_send((self.session.clone(), request))
                .is_err()
            {
                self.ui.chrome.message("播放器暂时不可用");
            }
            return;
        }
        self.session.position = self.position();
        self.sampled = Instant::now();
        match cmd {
            Command::Play => self.session.playing = true,
            Command::Pause => self.session.playing = false,
            Command::Seek(ms) => self.session.position = ms,
            _ => (),
        }
    }
    pub fn tool(&mut self, tool: Tool) -> Option<HostAction> {
        match tool {
            Tool::Panel(panel) => {
                self.search = None;
                self.ui.chrome.results.clear();
                self.ui.chrome.description.clear();
                self.ui.chrome.panel = panel;
                self.ui.chrome.page = 0;
                self.ui.cancel();
                if panel == Panel::Search {
                    self.ui.chrome.query = [
                        self.session.track.title.clone(),
                        self.session.track.artists.join(" / "),
                    ];
                    self.ui.chrome.focus(0);
                } else if panel == Panel::Players && self.remote.is_none() {
                    self.players = Some(Job::start(&self.wake, self.library(false), |_| {
                        Ok(media::players())
                    }));
                }
                self.status();
            }
            Tool::Demo => {
                self.ui.chrome.panel = Panel::Closed;
                match media::demo(None) {
                    Ok(demo) => self.preview(demo, false, None),
                    Err(e) => self.ui.chrome.message(e),
                }
            }
            Tool::PickPlayer(i) => {
                if let Some(name) = self.ui.chrome.players.get(i).cloned() {
                    self.ui.chrome.panel = Panel::Closed;
                    self.connect(Some(name), None);
                }
            }
            Tool::Auto => {
                self.ui.chrome.panel = Panel::Closed;
                self.connect(None, None);
            }
            Tool::MediaAccess => {
                self.ui.chrome.panel = Panel::Closed;
                return Some(HostAction::MediaAccess);
            }
            Tool::ToggleBars => self.ui.clean = !self.ui.clean,
            Tool::Open => return Some(HostAction::Open),
            Tool::Desktop => return Some(HostAction::Overlay),
            Tool::Fullscreen => return Some(HostAction::Fullscreen),
            Tool::Refresh => {
                if self.ui.chrome.demo {
                    self.ui.chrome.message("本地演示使用内置歌词");
                } else {
                    self.lookup(true);
                }
            }
            Tool::Follow => self.ui.follow(self.time()),
            Tool::Set(change) => {
                if change == Change::Online && self.settings.offline {
                    self.ui.chrome.message("启动时已禁用网络");
                    return None;
                }
                self.ui.prefs.change(change);
                self.settings.save(&self.ui.prefs);
                match change {
                    Change::Bass => return Some(HostAction::Bass(self.ui.prefs.bass)),
                    Change::ClickThrough => {
                        return Some(HostAction::ClickThrough(
                            self.ui.prefs.overlay_click_through,
                        ));
                    }
                    Change::Online => {
                        self.cancel_matches();
                        self.fetch_cover();
                        if self.sheet.rows.is_empty() && !self.session.player.is_empty() {
                            self.lookup(false);
                        }
                    }
                    Change::Traditional => {
                        let mut sheet = self.original.clone();
                        spotilyrics_lyrics::locale::localize(&mut sheet, self.ui.prefs.traditional);
                        self.sheet = sheet.into();
                        self.ui.reset();
                        if self.lookup.is_some() {
                            self.lookup(false);
                        }
                    }
                    Change::Preferred | Change::Words
                        if !self.local && !self.session.player.is_empty() =>
                    {
                        self.lookup(false)
                    }
                    _ => (),
                }
                self.status();
            }
            Tool::Tab(t) => self.ui.chrome.tab = t.min(3),
            Tool::Focus(i) => self.ui.chrome.focus(i),
            Tool::Clear(i) => {
                self.ui.chrome.focus(i);
                self.ui.chrome.edit("");
            }
            Tool::Search => self.search(),
            Tool::SearchSource => {
                self.search = None;
                self.ui.chrome.select_source();
                self.status();
            }
            Tool::Pick(i) => self.pick(i),
            Tool::Page(n) => self.ui.chrome.page(n),
            Tool::Ignore => (),
        }
        None
    }
    pub fn poll(&mut self) {
        while let Some(msg) = self.remote.as_ref().and_then(|r| r.events.try_recv().ok()) {
            self.apply(msg);
        }
        if let Some(Ok(players)) = Job::take(&mut self.players) {
            self.ui.chrome.players = players;
        }
        if let Some(Ok(image)) = Job::take(&mut self.cover_job) {
            self.cover = Some(image);
            self.cover_changed = true;
            self.cover_revision = self.cover_revision.wrapping_add(1);
        }
        if let Some(result) = Job::take(&mut self.import) {
            match result {
                Ok(preview) if self.remote.is_none() || self.session.player.is_empty() => {
                    self.preview(preview, false, None)
                }
                Ok(preview) => {
                    if let Some(assets) = preview.assets {
                        self.apply_local(assets.lyrics);
                    }
                }
                Err(e) => self.ui.chrome.message(e),
            }
            self.status();
        }
        if let Some(result) = Job::take(&mut self.search) {
            match result {
                Ok(hits) => {
                    self.ui.chrome.description =
                        format!("找到 {} 个结果，选择后绑定到当前曲目", hits.len());
                    self.ui.chrome.results = hits;
                }
                Err(e) => self.ui.chrome.description = e,
            }
            self.status();
        }
        if let Some(result) = Job::take(&mut self.lookup) {
            match result {
                Ok(loaded) => {
                    if self.manual {
                        self.ui.chrome.panel = Panel::Closed;
                        self.ui.chrome.results.clear();
                    }
                    self.original = loaded.original;
                    self.sheet = loaded.sheet.into();
                    self.cached = loaded.cached;
                    self.local = false;
                    self.ui.chrome.error.clear();
                    self.ui.reset();
                }
                Err(e) => {
                    if self.manual {
                        self.ui.chrome.description = e.clone();
                    } else if !self.sheet.rows.is_empty() {
                        self.ui.chrome.message("匹配失败，保留已有歌词");
                    }
                    self.ui.chrome.error = e;
                }
            }
            self.manual = false;
            self.status();
        }
        if self.remote.is_none()
            && self.session.playing
            && self
                .session
                .track
                .duration
                .is_some_and(|d| self.position() >= d)
        {
            self.action(Intent::Seek(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Duration};

    #[test]
    fn completed_job_is_ready_when_the_host_wakes() {
        let (tx, rx) = mpsc::channel();
        let wake: crate::Wake = Arc::new(move || {
            let _ = tx.send(());
        });
        let mut job = Some(Job::start(&wake, Library::new(None, Mode::Offline), |_| {
            Ok(42)
        }));
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(Job::take(&mut job), Some(Ok(42)));
        assert!(Job::take(&mut job).is_none());
        assert!(rx.try_recv().is_err());
    }
}
