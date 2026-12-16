//! Discover Now Playing dynamically. No linking against a private framework,
//! helper injection or assumption that an OS build exposes these functions.
//! Local Apple Events for supported players are independent of this fallback.
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use libloading::Library;
use objc2::{
    rc::{Retained, autoreleasepool},
    runtime::AnyObject,
};
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSData, NSDate, NSDictionary, NSNumber, NSString};
use spotilyrics_core::{Capabilities, Command, Session, Track};
use spotilyrics_platform::{Error, Result, desktop::Artwork};
use std::{
    ffi::c_void,
    sync::{OnceLock, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

type Dictionary = NSDictionary<NSString, AnyObject>;
type Read = unsafe extern "C" fn(*const DispatchQueue, *const c_void);
type SendCommand = unsafe extern "C" fn(i32, *const c_void) -> u8;
type SetTime = unsafe extern "C" fn(f64);
static FRAMEWORK: OnceLock<Option<Library>> = OnceLock::new();

#[derive(Default)]
struct Info {
    title: String,
    artist: String,
    album: String,
    duration: u64,
    position: u64,
    timestamp: Option<f64>,
    rate: Option<f64>,
    bytes: Option<Vec<u8>>,
}

fn field<T: objc2::DowncastTarget>(
    library: &Library,
    dict: &Dictionary,
    name: &str,
) -> Option<Retained<T>> {
    let symbol = format!("kMRMediaRemoteNowPlayingInfo{name}");
    // SAFETY: these exported constants are NSString *const. The framework
    // stays loaded through process exit, including after a callback timeout.
    let key = unsafe {
        let addr = *library
            .get::<*const *const NSString>(symbol.as_bytes())
            .ok()?;
        (*addr).as_ref()?
    };
    dict.objectForKey(key)?.downcast::<T>().ok()
}
fn info(lib: &Library, dict: &Dictionary, art: bool) -> Option<Info> {
    let string = |name| {
        field::<NSString>(lib, dict, name)
            .map(|v| v.to_string())
            .unwrap_or_default()
    };
    let number = |name| {
        field::<NSNumber>(lib, dict, name)
            .map(|v| v.doubleValue())
            .filter(|x| x.is_finite())
    };
    let ms = |name| (number(name).unwrap_or_default() * 1000.).round() as u64;
    let title = string("Title");
    if title.is_empty() {
        return None;
    }
    let bytes = if art {
        field::<NSData>(lib, dict, "ArtworkData")
            .filter(|v| v.length() > 0 && v.length() <= Artwork::MAX)
            .map(|v| v.to_vec())
    } else {
        None
    };
    Some(Info {
        title,
        artist: string("Artist"),
        album: string("Album"),
        duration: ms("Duration"),
        position: ms("ElapsedTime"),
        timestamp: field::<NSDate>(lib, dict, "Timestamp").map(|t| t.timeIntervalSince1970()),
        rate: number("PlaybackRate"),
        bytes,
    })
}

pub(super) struct Remote {
    lib: &'static Library,
    queue: DispatchRetained<DispatchQueue>,
    metadata: Read,
    playing: Read,
    application: Read,
    command: Option<SendCommand>,
    seek: Option<SetTime>,
}
impl Remote {
    pub fn open() -> Option<Self> {
        // SAFETY: absolute system path and typed entry points checked at runtime.
        unsafe {
            let lib = FRAMEWORK
                .get_or_init(|| {
                    Library::new(
                        "/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote",
                    )
                    .ok()
                })
                .as_ref()?;
            Some(Self {
                lib,
                queue: DispatchQueue::new("app.spotilyrics.media", None),
                metadata: *lib.get(b"MRMediaRemoteGetNowPlayingInfo").ok()?,
                playing: *lib
                    .get(b"MRMediaRemoteGetNowPlayingApplicationIsPlaying")
                    .ok()?,
                application: *lib.get(b"MRMediaRemoteGetNowPlayingApplicationPID").ok()?,
                command: lib
                    .get::<SendCommand>(b"MRMediaRemoteSendCommand")
                    .ok()
                    .map(|v| *v),
                seek: lib
                    .get::<SetTime>(b"MRMediaRemoteSetElapsedTime")
                    .ok()
                    .map(|v| *v),
            })
        }
    }
    pub fn read(&self, covers: Option<&Artwork>) -> Option<Session> {
        let lib = self.lib;
        let art = covers.is_some();
        let (tx, meta) = mpsc::sync_channel(1);
        let metadata = RcBlock::new(move |dict: *mut Dictionary| {
            // SAFETY: MediaRemote borrows its CFDictionary to the block.
            // Convert it to owned Rust values before leaving this callback.
            let value =
                autoreleasepool(|_| unsafe { dict.as_ref() }.and_then(|d| info(lib, d, art)));
            let _ = tx.try_send(value);
        });
        let (tx, status) = mpsc::sync_channel(1);
        let playing = RcBlock::new(move |on: u8| {
            let _ = tx.try_send(on != 0);
        });
        let (tx, application) = mpsc::sync_channel(1);
        let pid = RcBlock::new(move |value: i32| {
            let _ = tx.try_send(value);
        });
        let q = DispatchRetained::as_ptr(&self.queue).as_ptr();
        // SAFETY: all three blocks own their channels. Deferred completion
        // uses the system's copied blocks even if this poll has timed out.
        unsafe {
            (self.metadata)(q, RcBlock::as_ptr(&metadata).cast());
            (self.playing)(q, RcBlock::as_ptr(&playing).cast());
            (self.application)(q, RcBlock::as_ptr(&pid).cast());
        }
        let end = Instant::now() + Duration::from_millis(850);
        let wait = || end.saturating_duration_since(Instant::now());
        let m = meta.recv_timeout(wait()).ok()??;
        let pid = application.recv_timeout(wait()).ok()?;
        if pid <= 0 {
            return None;
        }
        let player = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?
            .bundleIdentifier()?
            .to_string();
        let playing = status.recv_timeout(wait()).ok()?;
        let rate = m.rate.filter(|v| *v > 0.).unwrap_or(1.);
        let duration = (m.duration > 0).then_some(m.duration);
        let id = format!(
            "{pid}|{:?}|{:?}|{:?}|{}",
            m.title, m.artist, m.album, m.duration
        );
        let artwork = covers.and_then(|a| a.for_track(&player, &id, || m.bytes));
        let mut session = Session {
            player,
            playing,
            rate,
            position: m.position,
            track: Track {
                id,
                artwork,
                title: m.title,
                artists: (!m.artist.is_empty())
                    .then_some(m.artist)
                    .into_iter()
                    .collect(),
                album: m.album,
                duration,
                uri: None,
            },
            caps: Capabilities {
                control: self.command.is_some() || self.seek.is_some(),
                play: self.command.is_some(),
                pause: self.command.is_some(),
                previous: self.command.is_some(),
                next: self.command.is_some(),
                seek: self.seek.is_some() && duration.is_some(),
                ..Default::default()
            },
            ..Default::default()
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let elapsed = m
            .timestamp
            .filter(|v| *v > 0. && *v <= now)
            .map_or(0., |t| now - t);
        session.position = session.position_after(Duration::from_secs_f64(elapsed));
        Some(session)
    }
    pub fn send(&self, c: Command) -> Result<()> {
        let code = match c {
            Command::Play => 0,
            Command::Pause => 1,
            Command::Next => 4,
            Command::Previous => 5,
            Command::Seek(ms) => {
                let f = self.seek.ok_or(Error::Unsupported)?;
                unsafe { f(ms as f64 / 1000.) };
                return Ok(());
            }
            _ => return Err(Error::Unsupported),
        };
        let send = self.command.ok_or(Error::Unsupported)?;
        if unsafe { send(code, std::ptr::null()) } == 0 {
            Err(Error::Unsupported)
        } else {
            Ok(())
        }
    }
}
