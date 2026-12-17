use serde::{Deserialize, Serialize};
use spotilyrics_lyrics::online::{Library, Mode, Query, Source};
use spotilyrics_platform::StoragePathsProvider;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub online: bool,
    pub words: bool,
    pub translation: bool,
    pub traditional: bool,
    pub system_western: bool,
    pub system_cjk: bool,
    pub preferred: String,
    pub motion: bool,
    pub blur: bool,
    pub size: i32,
    pub overlay_size: i32,
    pub overlay_artwork: bool,
    pub overlay_opacity: i32,
    pub overlay_blur: i32,
    pub artwork_opacity: i32,
    pub artwork_blur: i32,
    pub offset: i32,
    pub plus_lighter: bool,
    pub advanced: bool,
    pub bass: bool,
    pub extended_color: bool,
    pub second_line: bool,
    pub overlay_click_through: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            online: true,
            words: true,
            translation: true,
            traditional: false,
            system_western: false,
            system_cjk: false,
            preferred: "QQMusic".into(),
            motion: true,
            blur: true,
            size: 100,
            overlay_size: 28,
            overlay_artwork: false,
            overlay_opacity: 84,
            overlay_blur: 0,
            artwork_opacity: 88,
            artwork_blur: 18,
            offset: 0,
            plus_lighter: true,
            advanced: true,
            bass: false,
            extended_color: !cfg!(target_os = "android"),
            second_line: true,
            overlay_click_through: false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Online,
    Words,
    Translation,
    Traditional,
    SystemWestern(bool),
    SystemCjk(bool),
    Motion,
    Blur,
    Preferred,
    Offset(i32),
    Size(i32),
    OverlaySize(i32),
    OverlayBackground,
    OverlayOpacity(i32),
    OverlayBlur(i32),
    SystemBlur,
    Light,
    Advanced,
    Bass,
    Color,
    SecondLine,
    ClickThrough,
}
impl Prefs {
    pub fn clamp(&mut self) {
        self.offset = self.offset.clamp(-10000, 10000);
        self.size = self.size.clamp(65, 150);
        self.overlay_size = self.overlay_size.clamp(18, 42);
        self.overlay_opacity = self.overlay_opacity.clamp(0, 100);
        self.artwork_opacity = self.artwork_opacity.clamp(0, 100);
        self.overlay_blur = self.overlay_blur.clamp(0, 40);
        self.artwork_blur = self.artwork_blur.clamp(0, 40);
        if self.preferred != "best" && Source::parse(&self.preferred).is_none() {
            self.preferred = "QQMusic".into();
        }
    }
    pub fn change(&mut self, c: Change) {
        match c {
            Change::Online => self.online = !self.online,
            Change::Words => self.words = !self.words,
            Change::Translation => self.translation = !self.translation,
            Change::Traditional => self.traditional = !self.traditional,
            Change::SystemWestern(system) => self.system_western = system,
            Change::SystemCjk(system) => self.system_cjk = system,
            Change::Motion => self.motion = !self.motion,
            Change::Blur => self.blur = !self.blur,
            Change::Light => self.plus_lighter = !self.plus_lighter,
            Change::Advanced => self.advanced = !self.advanced,
            Change::Bass => self.bass = !self.bass,
            Change::Color => self.extended_color = !self.extended_color,
            Change::SecondLine => self.second_line = !self.second_line,
            Change::ClickThrough => self.overlay_click_through = !self.overlay_click_through,
            Change::Preferred => {
                let mut list = Source::ALL
                    .into_iter()
                    .map(Source::id)
                    .chain(["best"])
                    .cycle();
                let next = list
                    .by_ref()
                    .take(6)
                    .position(|s| s == self.preferred)
                    .and_then(|_| list.next())
                    .unwrap_or("QQMusic");
                self.preferred = next.to_owned();
            }
            Change::Offset(0) => self.offset = 0,
            Change::Offset(delta) => self.offset = self.offset.saturating_add(delta),
            Change::Size(n) => self.size = n,
            Change::OverlaySize(n) => self.overlay_size = n,
            Change::OverlayBackground => self.overlay_artwork = !self.overlay_artwork,
            Change::OverlayOpacity(n) if self.overlay_artwork => self.artwork_opacity = n,
            Change::OverlayOpacity(n) => self.overlay_opacity = n,
            Change::OverlayBlur(n) if self.overlay_artwork => self.artwork_blur = n,
            Change::OverlayBlur(n) => self.overlay_blur = n,
            Change::SystemBlur => self.overlay_blur = if self.overlay_blur > 0 { 0 } else { 18 },
        }
        self.clamp()
    }
    pub fn fonts(&self) -> spotilyrics_render::FontOptions {
        spotilyrics_render::FontOptions {
            system_western: self.system_western,
            system_cjk: self.system_cjk,
            traditional: self.traditional,
        }
    }
    pub fn background_opacity(&self) -> i32 {
        if self.overlay_artwork {
            self.artwork_opacity
        } else {
            self.overlay_opacity
        }
    }
    pub fn background_blur(&self) -> i32 {
        if self.overlay_artwork {
            self.artwork_blur
        } else {
            self.overlay_blur
        }
    }
    pub fn backdrop_radius(&self) -> i32 {
        if self.overlay_artwork {
            0
        } else {
            self.overlay_blur
        }
    }
    pub fn at(&self, ms: u64) -> i64 {
        (ms.min(i64::MAX as u64) as i64).saturating_add(self.offset as i64)
    }
    pub fn seek(&self, ms: u64) -> u64 {
        ms.saturating_add_signed(-i64::from(self.offset))
    }
    pub fn query(&self, track: &spotilyrics_core::Track) -> Query {
        Query {
            preferred: self.preferred.clone(),
            prefer_words: self.words,
            traditional: self.traditional,
            ..track.into()
        }
    }
}
fn read(path: &Path) -> Option<Prefs> {
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let obj: serde_json::Value = serde_json::from_reader(file.take(65537)).ok()?;
    let mut cfg = serde_json::to_value(Prefs::default()).ok()?;
    // Ignore individual mistyped settings without losing all others.
    for (key, from) in obj.as_object()? {
        if let Some(to) = cfg.get_mut(key)
            && (from.is_boolean() && to.is_boolean()
                || from.is_string() && to.is_string()
                || from.as_i64().is_some_and(|v| i32::try_from(v).is_ok()) && to.is_i64())
        {
            *to = from.clone();
        }
    }
    let mut prefs: Prefs = serde_json::from_value(cfg).ok()?;
    prefs.clamp();
    Some(prefs)
}
fn persist(path: &Path, prefs: &Prefs) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::NotFound)?;
    fs::create_dir_all(parent)?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut f, prefs)?;
    f.flush()?;
    f.persist(path)?;
    Ok(())
}
pub struct Settings {
    cache: Option<PathBuf>,
    pub offline: bool,
    save: Option<mpsc::Sender<Prefs>>,
    writer: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Settings {
    fn drop(&mut self) {
        self.save = None;
        if let Some(handle) = self.writer.take() {
            let _ = handle.join();
        }
    }
}
impl Settings {
    pub fn new(paths: &dyn StoragePathsProvider, offline: bool) -> (Self, Prefs) {
        Self::load(paths.configuration().ok(), paths.cache().ok(), offline)
    }
    fn load(config: Option<PathBuf>, cache: Option<PathBuf>, offline: bool) -> (Self, Prefs) {
        let path = config.map(|p| p.join("settings.json"));
        let prefs = path.as_deref().and_then(read).unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        let writer = path.map(|path| {
            std::thread::spawn(move || {
                while let Ok(mut prefs) = rx.recv() {
                    while let Ok(next) = rx.try_recv() {
                        prefs = next;
                    }
                    if let Err(e) = persist(&path, &prefs) {
                        eprintln!("保存歌词设置失败 {e}");
                    }
                }
            })
        });
        (
            Self {
                cache,
                offline,
                save: Some(tx),
                writer,
            },
            prefs,
        )
    }
    pub fn save(&self, prefs: &Prefs) {
        if let Some(tx) = &self.save
            && tx.send(prefs.clone()).is_err()
        {
            eprintln!("设置目录不可写");
        }
    }
    pub fn library(&self, prefs: &Prefs, refresh: bool) -> Library {
        let mode = if self.offline || !prefs.online {
            Mode::Offline
        } else if refresh {
            Mode::Refresh
        } else {
            Mode::Normal
        };
        Library::new(self.cache.clone(), mode)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retired_emphasis_switch_does_not_override_other_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        for value in [false, true] {
            let old = serde_json::json!({"cjkEmphasis": value, "size": 95, "words": false});
            fs::write(&file, old.to_string()).unwrap();
            let prefs = read(&file).unwrap();
            assert_eq!(prefs.size, 95);
            assert!(!prefs.words);
            assert!(
                serde_json::to_value(prefs)
                    .unwrap()
                    .get("cjkEmphasis")
                    .is_none()
            );
        }
    }
    #[test]
    fn font_selections_are_independent_and_survive_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        fs::write(&file, r#"{"size":95}"#).unwrap();
        let mut p = read(&file).unwrap();
        assert_eq!(p.fonts(), Default::default());
        for (a, b) in [(true, false), (false, true), (true, true), (false, false)] {
            p.change(Change::SystemWestern(a));
            p.change(Change::SystemCjk(b));
            persist(&file, &p).unwrap();
            p = read(&file).unwrap();
            assert_eq!((p.fonts().system_western, p.fonts().system_cjk), (a, b));
            assert_eq!(p.size, 95);
        }
    }
    #[test]
    fn independent_desktop_and_cover_effects_survive_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings.json");
        let mut p = Prefs::default();
        p.change(Change::OverlayOpacity(0));
        p.change(Change::OverlayBlur(26));
        p.change(Change::OverlayBackground);
        assert_eq!(p.backdrop_radius(), 0);
        p.change(Change::OverlayOpacity(155));
        p.change(Change::OverlayBlur(53));
        persist(&file, &p).unwrap();
        let mut p = read(&file).unwrap();
        assert_eq!((p.background_opacity(), p.background_blur()), (100, 40));
        p.change(Change::OverlayBackground);
        assert_eq!((p.background_opacity(), p.background_blur()), (0, 26));
        p.change(Change::SystemBlur);
        assert_eq!(p.backdrop_radius(), 0);
    }
    #[test]
    fn reads_and_writes_only_the_configured_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let current = tmp.path().join("spotilyrics");
        let sibling = tmp.path().join("other");
        fs::create_dir_all(&sibling).unwrap();
        let path = sibling.join("settings.json");
        let raw = r#"{"offset":-190,"translation":false}"#;
        fs::write(&path, raw).unwrap();
        let (store, mut prefs) = Settings::load(Some(current.clone()), None, true);
        assert_eq!(prefs, Prefs::default());
        prefs.offset = 15;
        store.save(&prefs);
        drop(store);
        assert_eq!(read(&current.join("settings.json")).unwrap().offset, 15);
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }
    #[test]
    fn local_settings_persist_with_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_owned();
        let raw =
            r#"{"translation":false,"overlaySize":33,"words":"yes","size":900,"offset":-800}"#;
        fs::write(base.join("settings.json"), raw).unwrap();
        let (store, mut prefs) = Settings::load(Some(base.clone()), None, true);
        assert!(!prefs.translation && prefs.words);
        assert_eq!(prefs.overlay_size, 33);
        assert_eq!(prefs.size, 150);
        assert_eq!(prefs.at(600), -200);
        assert_eq!(prefs.seek(0), 800);
        assert_eq!(store.library(&prefs, true).mode, Mode::Offline);
        prefs.change(Change::Preferred);
        store.save(&prefs);
        drop(store);
        assert_eq!(read(&base.join("settings.json")).unwrap(), prefs);
    }
}
