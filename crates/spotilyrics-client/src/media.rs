//! The desktop UI owns the clock. A worker handles the bus and local files.
use spotilyrics_core::{Capabilities, Intent, Session, Sheet, Track};
use spotilyrics_lyrics::MAX_BYTES;
use spotilyrics_platform::MediaSessionProvider;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

pub struct Snapshot {
    pub time: Instant,
    pub session: Session,
    pub assets: Option<Assets>,
    pub players: Vec<String>,
    pub notice: Option<String>,
}
pub struct Assets {
    pub lyrics: Sheet,
    pub artwork: Option<image::RgbaImage>,
}
pub struct Remote {
    pub actions: mpsc::SyncSender<(Session, Intent)>,
    pub events: mpsc::Receiver<Snapshot>,
}
fn backend() -> Result<Box<dyn MediaSessionProvider>, String> {
    #[cfg(target_os = "linux")]
    {
        spotilyrics_platform_linux::Mpris::connect()
            .map(|p| Box::new(p) as _)
            .map_err(|e| format!("{e:?}"))
    }
    #[cfg(target_os = "android")]
    {
        Ok(Box::new(spotilyrics_platform_android::Media))
    }
    #[cfg(target_os = "windows")]
    {
        spotilyrics_platform_windows::Media::connect()
            .map(|b| Box::new(b) as _)
            .map_err(|e| format!("{e:?}"))
    }
    #[cfg(target_os = "macos")]
    {
        spotilyrics_platform_macos::Media::connect()
            .map(|b| Box::new(b) as _)
            .map_err(|e| format!("{e:?}"))
    }
}
pub fn title(track: &Track) -> String {
    if !track.title.is_empty() {
        return track.title.clone();
    }
    local(track.uri.as_deref())
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default()
}
pub fn players() -> Vec<String> {
    backend()
        .ok()
        .and_then(|b| b.sessions().ok())
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.player)
        .collect()
}
pub fn list() -> Result<Vec<String>, String> {
    let sessions = backend()?.sessions().map_err(|e| format!("{e:?}"))?;
    Ok(sessions
        .iter()
        .map(|s| {
            serde_json::json!({
                "player": s.player, "title": title(&s.track), "artists": s.track.artists,
                "position_ms": s.position, "duration_ms": s.track.duration,
                "playing": s.playing, "shuffle": s.shuffle,
                "loop": s.repeat.map(|r|format!("{r:?}")),
                "can_seek": s.caps.control && s.caps.seek,
                "can_shuffle": s.caps.control && s.caps.shuffle,
                "can_loop": s.caps.control && s.caps.repeat
            })
            .to_string()
        })
        .collect())
}
/// Logs intended for bug reports omit titles, artist names, player IDs,
/// filenames, URLs and the media timeline. Never send playback commands.
pub fn diagnostics() -> Result<Vec<String>, String> {
    let sessions = backend()?.sessions().map_err(|e| format!("{e:?}"))?;
    let mut rows = vec![format!("local media sessions: {}", sessions.len())];
    for (index, s) in sessions.iter().enumerate() {
        rows.push(format!(
            "#{} playing={} duration_known={} artwork={} {:?}",
            index + 1,
            s.playing,
            s.track.duration.is_some(),
            s.track.artwork.is_some(),
            s.caps
        ));
    }
    Ok(rows)
}
fn local(uri: Option<&str>) -> Option<PathBuf> {
    let url = url::Url::parse(uri?).ok()?;
    if url.scheme() != "file" || url.host_str().is_some() {
        return None;
    }
    url.to_file_path().ok()
}
fn text(path: &Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("找不到文件 {}", path.display()));
    }
    let mut s = Vec::new();
    File::open(path)
        .and_then(|f| f.take((MAX_BYTES + 1) as u64).read_to_end(&mut s))
        .map_err(|e| format!("{} {e}", path.display()))?;
    if s.len() > MAX_BYTES {
        return Err("歌词超过 2 MiB".into());
    }
    spotilyrics_lyrics::files::decode(&s).map_err(|_| "歌词编码无效".into())
}
pub fn read(path: &Path) -> Result<Sheet, String> {
    let raw = text(path)?;
    let raw = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("qrc"))
        && raw.trim().bytes().all(|b| b.is_ascii_hexdigit())
    {
        spotilyrics_lyrics::files::qrc(&raw).map_err(|_| "无效的 QRC 文件")?
    } else {
        raw
    };
    let tr = ["trans.lrc", "TRANS.LRC"]
        .iter()
        .map(|ext| path.with_extension(ext))
        .find_map(|p| (p != path).then(|| text(&p).ok()).flatten());
    let parse = |translation| spotilyrics_lyrics::parse(&raw, translation);
    parse(tr.as_deref())
        .or_else(|_| parse(None))
        .map_err(|e| format!("{} {e:?}", path.display()))
}
fn artwork(track: &Track) -> Option<image::RgbaImage> {
    let path = local(track.artwork.as_deref())?;
    if !path.is_file() || path.metadata().ok()?.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut data)
        .ok()?;
    decode_art(&data)
}
pub fn decode_art(data: &[u8]) -> Option<image::RgbaImage> {
    if data.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    use image::ImageDecoder;
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > 24_000_000 || w == 0 || h == 0 {
        return None;
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut cover = image::DynamicImage::from_decoder(decoder).ok()?;
    cover.apply_orientation(orientation);
    Some(
        cover
            .resize_to_fill(768, 768, image::imageops::FilterType::Lanczos3)
            .into_rgba8(),
    )
}
fn sidecar(track: &Track) -> Option<Sheet> {
    let path = local(track.uri.as_deref())?;
    ["lys", "yrc", "ttml", "qrc", "krc", "lyl", "lrc"]
        .into_iter()
        .flat_map(|ext| [ext.to_owned(), ext.to_ascii_uppercase()])
        .find_map(|ext| read(&path.with_extension(ext)).ok())
}
pub fn demo(path: Option<&Path>) -> Result<Snapshot, String> {
    let lyrics = match path {
        Some(p) => read(p)?,
        None => spotilyrics_lyrics::parse(
            include_str!("../../../assets/demo.yrc"),
            Some(include_str!("../../../assets/demo.trans.lrc")),
        )
        .map_err(|e| format!("{e:?}"))?,
    };
    let last = lyrics.rows.last().unwrap();
    let duration = last.end.max(last.start + 4000).max(0) as u64 + 1100;
    let session = Session {
        player: "本地预览".into(),
        track: Track {
            id: if path.is_none() {
                "spotilyrics:demo".into()
            } else {
                "spotilyrics:preview".into()
            },
            title: path
                .and_then(|p| p.file_stem())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| "潮汐来信".into()),
            artists: vec![
                if path.is_some() {
                    "本地歌词预览"
                } else {
                    "暮色电台"
                }
                .into(),
            ],
            duration: Some(duration),
            ..Default::default()
        },
        playing: true,
        rate: 1.,
        caps: Capabilities {
            control: true,
            pause: true,
            play: true,
            seek: true,
            ..Default::default()
        },
        ..Default::default()
    };
    Ok(Snapshot {
        time: Instant::now(),
        players: vec![],
        notice: None,
        session,
        assets: Some(Assets {
            lyrics,
            artwork: None,
        }),
    })
}

// A provider's sort order changes as soon as a player pauses. It is a good
// initial ranking, but should never redirect a user's next Play command.
#[derive(Default)]
struct Selection {
    paused: Option<PauseTarget>,
}
struct PauseTarget {
    player: String,
    track: String,
    acknowledged: bool,
    missing_since: Option<Instant>,
}
impl Selection {
    fn sent(&mut self, session: &Session, intent: Intent) {
        if intent == Intent::Toggle && session.playing {
            self.paused = Some(PauseTarget {
                player: session.player.clone(),
                track: session.track.id.clone(),
                acknowledged: false,
                missing_since: None,
            });
        }
    }
    fn pick(
        &mut self,
        sessions: Vec<Session>,
        fixed: Option<&str>,
        previous: Option<&Session>,
        now: Instant,
    ) -> Session {
        if let Some(name) = fixed {
            #[cfg(target_os = "macos")]
            let name = match name.to_ascii_lowercase().as_str() {
                "spotify" => "com.spotify.client",
                "music" => "com.apple.Music",
                _ => name,
            };
            return sessions
                .into_iter()
                .find(|s| {
                    s.player == name
                        || s.player.strip_prefix("org.mpris.MediaPlayer2.") == Some(name)
                })
                .unwrap_or_default();
        }
        // Some applications publish several sessions under the same app ID.
        let find = |player: &str, track: &str| {
            sessions
                .iter()
                .find(|s| s.player == player && s.track.id == track)
                .or_else(|| sessions.iter().find(|s| s.player == player))
        };
        if let Some(target) = &mut self.paused {
            if let Some(s) = find(&target.player, &target.track) {
                target.missing_since = None;
                // The first snapshot after Pause can still report Playing.
                if !s.playing {
                    target.acknowledged = true;
                } else if target.acknowledged {
                    self.paused = None;
                }
                return s.clone();
            }
            // A player can briefly disappear during a media-session update.
            // Never route controls to another app in that gap.
            if now.saturating_duration_since(*target.missing_since.get_or_insert(now))
                < Duration::from_millis(1500)
                && let Some(last) = previous.filter(|s| s.player == target.player)
            {
                let mut waiting = last.clone();
                waiting.playing = false;
                waiting.caps.control = false;
                return waiting;
            }
            self.paused = None;
        }
        let current = previous.and_then(|s| find(&s.player, &s.track.id));
        current
            .filter(|s| s.playing)
            .or_else(|| sessions.iter().find(|s| s.playing))
            .or(current)
            .or_else(|| sessions.first())
            .cloned()
            .unwrap_or_default()
    }
}
pub fn connect(player: Option<String>, fixed: Option<Sheet>, wake: crate::Wake) -> Remote {
    let (actions, rx) = mpsc::sync_channel::<(Session, Intent)>(8);
    let (tx, events) = mpsc::sync_channel(3);
    std::thread::spawn(move || {
        let mut bus = None;
        let mut previous: Option<Session> = None;
        let mut last_players = Vec::new();
        let mut last_notice = None;
        let mut selection = Selection::default();
        let mut notice = None;
        loop {
            if bus.is_none() {
                bus = backend().map_err(|e| notice = Some(e)).ok()
            }
            let result = bus.as_ref().map(|b| b.sessions());
            let sessions = match result {
                Some(Ok(list)) => list,
                Some(Err(spotilyrics_platform::Error::PermissionDenied)) => {
                    // Keep the permission state on this backend. Recreating
                    // it after denial can immediately reopen an OS prompt.
                    let hint = if cfg!(target_os = "macos") {
                        "请在系统设置 → 隐私与安全性 → 自动化中允许 SpotiLyrics 控制播放器"
                    } else {
                        "未获授权，请在系统隐私设置中允许媒体访问"
                    };
                    notice = Some(hint.into());
                    Vec::new()
                }
                _ => {
                    bus = None;
                    Vec::new()
                }
            };
            let now = Instant::now();
            let players: Vec<_> = sessions.iter().map(|s| s.player.clone()).collect();
            let session = selection.pick(sessions, player.as_deref(), previous.as_ref(), now);
            let changed = previous
                .as_ref()
                .is_none_or(|s| s.player != session.player || s.track != session.track);
            let assets = changed.then(|| Assets {
                lyrics: fixed
                    .clone()
                    .or_else(|| sidecar(&session.track))
                    .unwrap_or_default(),
                artwork: artwork(&session.track).map(|cover| crate::art::atlas(&cover)),
            });
            let warning = (last_notice != notice).then(|| notice.clone()).flatten();
            last_notice = notice.take();
            if session.playing
                || previous.as_ref() != Some(&session)
                || last_players != players
                || warning.is_some()
            {
                previous = Some(session.clone());
                last_players.clone_from(&players);
                if tx
                    .send(Snapshot {
                        time: now,
                        players,
                        notice: warning,
                        session,
                        assets,
                    })
                    .is_err()
                {
                    break;
                }
                wake();
            }
            let timeout = if bus.is_some() {
                Duration::from_millis(500)
            } else {
                Duration::from_secs(4)
            };
            match rx.recv_timeout(timeout) {
                Ok((expected, intent)) => {
                    if let Some(ref b) = bus {
                        match b.send(&expected, intent) {
                            Ok(()) => {
                                if player.is_none() {
                                    selection.sent(&expected, intent);
                                }
                                // Android drains transport commands on the render
                                // thread before playback state can change.
                                #[cfg(target_os = "android")]
                                wake();
                            }
                            Err(e) => notice = Some(format!("播放控制失败 {e:?}")),
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                _ => (),
            }
        }
    });
    Remote { actions, events }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn session(name: &str, playing: bool) -> Session {
        Session {
            player: name.into(),
            playing,
            ..Session::default()
        }
    }
    #[test]
    fn pause_keeps_the_same_transport_even_with_a_playing_browser() {
        let mut focus = Selection::default();
        let now = Instant::now();
        let music = session("music", true);
        let chrome = session("chrome", true);
        focus.sent(&music, Intent::Toggle);
        for playing in [true, false, false, true] {
            let next = focus.pick(
                vec![chrome.clone(), session("music", playing)],
                None,
                Some(&music),
                now,
            );
            assert_eq!(next.player, "music");
            assert_eq!(next.playing, playing);
        }
        assert!(focus.paused.is_none());
        // External changes can be followed again once playback has resumed.
        assert_eq!(
            focus
                .pick(
                    vec![chrome, session("music", false)],
                    None,
                    Some(&music),
                    now
                )
                .player,
            "chrome"
        );
    }
    #[test]
    fn prefer_previous_when_idle_and_release_disconnected_target() {
        let mut focus = Selection::default();
        let now = Instant::now();
        let music = session("music", true);
        let idle = session("chrome", false);
        assert_eq!(
            focus
                .pick(
                    vec![idle.clone(), session("music", false)],
                    None,
                    Some(&music),
                    now
                )
                .player,
            "music"
        );
        focus.sent(&music, Intent::Toggle);
        let waiting = focus.pick(vec![idle.clone()], None, Some(&music), now);
        assert_eq!(waiting.player, "music");
        assert!(!waiting.playing && !waiting.caps.control);
        assert_eq!(
            focus
                .pick(
                    vec![idle.clone()],
                    None,
                    Some(&waiting),
                    now + Duration::from_secs(2)
                )
                .player,
            "chrome"
        );
        assert_eq!(
            focus
                .pick(vec![idle], Some("music"), Some(&music), now)
                .player,
            ""
        );
    }
    #[test]
    fn reads_only_local_uris() {
        assert!(local(Some("https://example.org/cover.jpg")).is_none());
        assert!(local(Some("file://other/music/song.flac")).is_none());
        assert!(
            local(Some("file:///D:/music/sea%20song.flac"))
                .unwrap()
                .ends_with("sea song.flac")
        );
    }
}
