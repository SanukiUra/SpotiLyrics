//! Android media and output-capture ports. The application owns the permission
//! UI, the service and Java objects. Only bounded value snapshots cross JNI.
use serde::Deserialize;
use serde_json::{Value, json};
use spotilyrics_core::Track;
use spotilyrics_platform::{
    AudioBlock, AudioPulseProvider, Capabilities, Command, DesktopOverlayProvider, Error, Intent,
    MediaSessionProvider, OverlayOptions, Result, Session, StoragePathsProvider,
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

pub const BACKEND: spotilyrics_platform::Backend = spotilyrics_platform::Backend {
    system: "android",
    media: "MediaSessionManager",
    audio: "AudioPlaybackCapture",
    overlay: "WindowManager",
};
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    player: String,
    id: String,
    title: String,
    artists: Vec<String>,
    album: String,
    artwork: Option<String>,
    duration: Option<u64>,
    position: u64,
    playing: bool,
    rate: f64,
    actions: u64,
}
impl From<State> for Session {
    fn from(s: State) -> Self {
        // android.media.session.PlaybackState.ACTION_* values. Platform
        // TransportControls has no standard repeat or shuffle setters.
        let has = |bits| s.actions & bits != 0;
        let play = has(4 | 512);
        let pause = has(2 | 512);
        let caps = Capabilities {
            control: play || pause || has(16 | 32 | 256),
            play,
            pause,
            previous: has(16),
            next: has(32),
            seek: has(256) && !s.id.is_empty(),
            ..Default::default()
        };
        Session {
            player: s.player,
            playing: s.playing,
            position: s.position.min(s.duration.unwrap_or(u64::MAX)),
            rate: s.rate,
            track: Track {
                id: s.id,
                title: s.title,
                artists: s.artists,
                album: s.album,
                artwork: s.artwork,
                duration: s.duration,
                uri: None,
            },
            caps,
            ..Default::default()
        }
    }
}
#[derive(Default)]
struct Bus {
    sessions: Vec<Session>,
    when: Option<Instant>,
    granted: bool,
    queue: VecDeque<(Instant, Value)>,
}
impl Bus {
    fn update(&mut self, granted: bool, sessions: Vec<State>) {
        self.granted = granted;
        self.when = Some(Instant::now());
        self.sessions = if granted {
            sessions.into_iter().take(64).map(Into::into).collect()
        } else {
            self.queue.clear();
            vec![]
        };
        self.sessions.sort_by_key(|s| !s.playing);
    }
    fn elapsed(&self) -> Result<Duration> {
        if !self.granted {
            return Err(Error::PermissionDenied);
        }
        self.when
            .map(|t| t.elapsed())
            .filter(|d| *d < Duration::from_secs(3))
            .ok_or(Error::Disconnected)
    }
    fn enqueue(&mut self, expected: &Session, intent: Intent) -> Result<()> {
        self.elapsed()?;
        let fresh = self
            .sessions
            .iter()
            .find(|s| {
                s.player == expected.player
                    && s.track.id == expected.track.id
                    && s.track.title == expected.track.title
                    && s.track.artists == expected.track.artists
            })
            .ok_or(Error::StaleTrack)?;
        let (op, ms) = match fresh.command(intent).ok_or(Error::Unsupported)? {
            Command::Play => ("play", 0),
            Command::Pause => ("pause", 0),
            Command::Next => ("next", 0),
            Command::Previous => ("previous", 0),
            Command::Seek(v) => ("seek", v),
            Command::Repeat(_) | Command::Shuffle(_) => return Err(Error::Unsupported),
        };
        if self.queue.len() >= 8 {
            return Err(Error::Disconnected);
        }
        self.queue.push_back((
            Instant::now(),
            json!({"op":op,"player":fresh.player,"id":fresh.track.id,"ms":ms}),
        ));
        Ok(())
    }
}
static BUS: LazyLock<Mutex<Bus>> = LazyLock::new(|| Mutex::new(Bus::default()));
pub struct Media;
impl Media {
    pub fn publish(granted: bool, snapshot: &str) -> Result<()> {
        if snapshot.len() > 1024 * 1024 {
            return Err(Error::Backend("媒体快照过大".into()));
        }
        let states = serde_json::from_str(snapshot).map_err(|e| Error::Backend(e.to_string()))?;
        BUS.lock()
            .map_err(|_| Error::Disconnected)?
            .update(granted, states);
        Ok(())
    }
    pub fn commands() -> Vec<Value> {
        let Ok(mut bus) = BUS.lock() else {
            return vec![];
        };
        bus.queue
            .drain(..)
            .filter_map(|(t, v)| (t.elapsed() < Duration::from_millis(1250)).then_some(v))
            .collect()
    }
}
impl MediaSessionProvider for Media {
    fn sessions(&self) -> Result<Vec<Session>> {
        let bus = BUS.lock().map_err(|_| Error::Disconnected)?;
        if !bus.granted {
            return Ok(vec![]);
        }
        let elapsed = bus.elapsed()?;
        let mut sessions = bus.sessions.clone();
        for s in &mut sessions {
            s.position = s.position_after(elapsed);
        }
        Ok(sessions)
    }
    fn send(&self, expected: &Session, request: Intent) -> Result<()> {
        BUS.lock()
            .map_err(|_| Error::Disconnected)?
            .enqueue(expected, request)
    }
}

type Sink = Box<dyn FnMut(AudioBlock<'_>) + Send>;
struct Capture {
    owner: Arc<()>,
    sink: Sink,
}
static AUDIO: Mutex<Option<Capture>> = Mutex::new(None);
#[derive(Default)]
pub struct Monitor(Arc<()>);
impl Monitor {
    pub fn deliver(mono: &[f32], sample_rate: u32, end_seconds: f64) {
        if let Ok(mut capture) = AUDIO.try_lock()
            && let Some(capture) = capture.as_mut()
        {
            (capture.sink)(AudioBlock {
                mono,
                sample_rate,
                end_seconds,
            });
        }
    }
}
impl AudioPulseProvider for Monitor {
    fn start(&mut self, receive: Sink) -> Result<()> {
        *AUDIO.lock().map_err(|_| Error::Disconnected)? = Some(Capture {
            owner: self.0.clone(),
            sink: receive,
        });
        Ok(())
    }
    fn stop(&mut self) {
        if let Ok(mut active) = AUDIO.lock()
            && active
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(&self.0, &c.owner))
        {
            *active = None;
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Overlay<'a> {
    pub granted: bool,
    pub events: &'a mut Vec<Value>,
}
impl DesktopOverlayProvider for Overlay<'_> {
    type Window = ();
    fn open(&mut self, options: OverlayOptions) -> Result<()> {
        if !self.granted {
            return Err(Error::PermissionDenied);
        }
        if !options.topmost {
            return Err(Error::Unsupported);
        }
        self.events
            .push(json!({"op":"overlay","open":true,"through":options.click_through}));
        Ok(())
    }
    fn close(&mut self) {
        self.events.push(json!({"op":"overlay","open":false}));
    }
}
pub struct Paths {
    pub files: PathBuf,
    pub temporary: PathBuf,
}
fn writable(dir: &Path) -> Result<PathBuf> {
    if !dir.is_absolute() {
        return Err(Error::PermissionDenied);
    }
    let path = dir.join("spotilyrics");
    std::fs::create_dir_all(&path).map_err(|e| Error::Backend(e.to_string()))?;
    if std::fs::metadata(&path)
        .map_err(|_| Error::PermissionDenied)?
        .permissions()
        .readonly()
    {
        return Err(Error::PermissionDenied);
    }
    Ok(path)
}
impl StoragePathsProvider for Paths {
    fn configuration(&self) -> Result<PathBuf> {
        writable(&self.files)
    }
    fn cache(&self) -> Result<PathBuf> {
        writable(&self.temporary)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_permissions_and_transport() {
        let mut bus = Bus::default();
        let make = |id, actions| {
            serde_json::from_value(json!({"player":"local","title":"Song","artists":[],"id":id,"album":"","duration":3000,"position":100,"playing":true,"rate":1.,"actions":actions})).unwrap()
        };
        bus.update(true, vec![make("a", 512 + 256)]);
        let s = bus.sessions[0].clone();
        assert_eq!(bus.enqueue(&s, Intent::Next), Err(Error::Unsupported));
        bus.enqueue(&s, Intent::Seek(9000)).unwrap();
        assert_eq!(bus.queue[0].1["ms"], 3000);
        bus.update(true, vec![make("b", 512)]);
        assert_eq!(bus.enqueue(&s, Intent::Toggle), Err(Error::StaleTrack));
        bus.update(false, vec![]);
        assert!(bus.queue.is_empty());
        assert_eq!(
            bus.enqueue(&s, Intent::Toggle),
            Err(Error::PermissionDenied)
        );
    }
}
