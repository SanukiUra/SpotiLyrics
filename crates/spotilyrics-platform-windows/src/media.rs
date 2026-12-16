use super::runtime::{Apartment, error};
use spotilyrics_core::{Capabilities, Command, Intent, Repeat, Session, Track};
use spotilyrics_platform::{Error, MediaSessionProvider, Result, desktop::Artwork};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::{
    Media::{
        Control::{
            GlobalSystemMediaTransportControlsSession as Native,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
        },
        MediaPlaybackAutoRepeatMode as Mode,
    },
    Storage::Streams::DataReader,
};

pub struct Media {
    manager: Manager,
    covers: Artwork,
    _apartment: Apartment,
}
struct Snapshot {
    session: Session,
    start: i64,
    min: i64,
    max: i64,
    direct_play: bool,
    direct_pause: bool,
}
fn thumbnail(meta: &Properties) -> Option<Vec<u8>> {
    let stream = meta.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;
    let size = usize::try_from(stream.Size().ok()?).ok()?;
    if size == 0 || size > Artwork::MAX {
        return None;
    }
    let input = stream.GetInputStreamAt(0).ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    if reader.LoadAsync(size as u32).ok()?.get().ok()? as usize != size {
        return None;
    }
    let mut bytes = vec![0; size];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

impl Media {
    pub fn connect() -> Result<Self> {
        let apartment = Apartment::enter()?;
        let manager = Manager::RequestAsync()
            .and_then(|op| op.get())
            .map_err(error)?;
        Ok(Self {
            manager,
            covers: Artwork::default(),
            _apartment: apartment,
        })
    }
    fn read(&self, native: &Native, art: bool) -> windows::core::Result<Snapshot> {
        let player = native.SourceAppUserModelId()?.to_string_lossy();
        let m = native.TryGetMediaPropertiesAsync()?.get()?;
        let title = m.Title()?.to_string_lossy();
        let mut artist = m.Artist()?.to_string_lossy();
        if artist.is_empty() {
            artist = m.AlbumArtist()?.to_string_lossy();
        }
        let album = m.AlbumTitle()?.to_string_lossy();
        let timeline = native.GetTimelineProperties()?;
        let start = timeline.StartTime()?.Duration;
        let end = timeline.EndTime()?.Duration;
        let min = timeline.MinSeekTime()?.Duration.max(start);
        let max = timeline.MaxSeekTime()?.Duration;
        let duration = (end.max(max).saturating_sub(start) / 10_000).max(0) as u64;
        let duration = (duration > 0).then_some(duration);
        let id = format!(
            "{title:?}|{artist:?}|{album:?}|{:?}|{duration:?}",
            m.TrackNumber().ok()
        );
        let artwork = if art {
            self.covers.for_track(&player, &id, || thumbnail(&m))
        } else {
            None
        };
        let status = native.GetPlaybackInfo()?;
        let controls = status.Controls()?;
        let playing = status.PlaybackStatus()? == Status::Playing;
        let rate = status
            .PlaybackRate()
            .and_then(|r| r.Value())
            .ok()
            .filter(|v| v.is_finite() && *v != 0.)
            .unwrap_or(1.);
        let shuffle = status.IsShuffleActive().and_then(|r| r.Value()).ok();
        let repeat = match status.AutoRepeatMode().and_then(|r| r.Value()).ok() {
            Some(Mode::List) => Some(Repeat::Playlist),
            Some(Mode::Track) => Some(Repeat::Track),
            Some(Mode::None) => Some(Repeat::Off),
            _ => None,
        };
        let toggle = controls.IsPlayPauseToggleEnabled()?;
        let direct_play = controls.IsPlayEnabled()?;
        let direct_pause = controls.IsPauseEnabled()?;
        let position = (timeline.Position()?.Duration.saturating_sub(start) / 10_000).max(0) as u64;
        let mut session = Session {
            player,
            track: Track {
                id,
                title,
                artists: (!artist.is_empty()).then_some(artist).into_iter().collect(),
                album,
                duration,
                artwork,
                uri: None,
            },
            playing,
            position,
            rate,
            shuffle,
            repeat,
            caps: Capabilities {
                control: true,
                play: direct_play || toggle,
                pause: direct_pause || toggle,
                next: controls.IsNextEnabled()?,
                previous: controls.IsPreviousEnabled()?,
                seek: controls.IsPlaybackPositionEnabled()? && duration.is_some(),
                shuffle: shuffle.is_some() && controls.IsShuffleEnabled()?,
                repeat: repeat.is_some() && controls.IsRepeatEnabled()?,
            },
        };
        // WinRT timestamps are 100 ns since 1601. Some players publish
        // a zero timestamp. Only extrapolate from an actual UTC sample.
        let ticks = timeline.LastUpdatedTime()?.UniversalTime;
        let unix_ms = (ticks / 10_000).saturating_sub(11_644_473_600_000);
        let delta = if unix_ms > 0 {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .saturating_sub(Duration::from_millis(unix_ms as u64))
        } else {
            Duration::ZERO
        };
        session.position = session.position_after(delta);
        Ok(Snapshot {
            session,
            start,
            min,
            max,
            direct_play,
            direct_pause,
        })
    }
    fn all(&self) -> Result<Vec<Native>> {
        let current = self.manager.GetCurrentSession().ok();
        let mut list = self
            .manager
            .GetSessions()
            .map_err(error)?
            .into_iter()
            .collect::<Vec<_>>();
        list.sort_by_key(|s| Some(s) != current.as_ref());
        Ok(list)
    }
}
impl MediaSessionProvider for Media {
    fn sessions(&self) -> Result<Vec<Session>> {
        let mut out = Vec::new();
        for native in self.all()? {
            if let Ok(s) = self.read(&native, true) {
                out.push(s.session);
            }
        }
        out.sort_by_key(|s| !s.playing);
        self.covers.retain_players(&out);
        Ok(out)
    }
    fn send(&self, expected: &Session, request: Intent) -> Result<()> {
        let mut found = false;
        for native in self.all()? {
            if native
                .SourceAppUserModelId()
                .map_err(error)?
                .to_string_lossy()
                != expected.player
            {
                continue;
            }
            found = true;
            let live = self.read(&native, false).map_err(error)?;
            if expected.track.id != live.session.track.id {
                continue;
            }
            let cmd = live.session.command(request).ok_or(Error::Unsupported)?;
            let op = match cmd {
                Command::Play if live.direct_play => native.TryPlayAsync(),
                Command::Pause if live.direct_pause => native.TryPauseAsync(),
                Command::Play | Command::Pause => native.TryTogglePlayPauseAsync(),
                Command::Next => native.TrySkipNextAsync(),
                Command::Previous => native.TrySkipPreviousAsync(),
                Command::Shuffle(v) => native.TryChangeShuffleActiveAsync(v),
                Command::Repeat(v) => native.TryChangeAutoRepeatModeAsync(match v {
                    Repeat::Off => Mode::None,
                    Repeat::Track => Mode::Track,
                    Repeat::Playlist => Mode::List,
                }),
                Command::Seek(ms) => {
                    let ticks = i64::try_from(ms).unwrap_or(i64::MAX).saturating_mul(10_000);
                    let mut pos = live.start.saturating_add(ticks);
                    if live.max > live.min {
                        pos = pos.clamp(live.min, live.max);
                    }
                    native.TryChangePlaybackPositionAsync(pos)
                }
            };
            return if op.and_then(|o| o.get()).map_err(error)? {
                Ok(())
            } else {
                Err(Error::Unsupported)
            };
        }
        Err(if found {
            Error::StaleTrack
        } else {
            Error::Disconnected
        })
    }
}
