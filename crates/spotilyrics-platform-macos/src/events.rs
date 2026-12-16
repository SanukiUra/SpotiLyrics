//! Local Apple Events. Property and command codes come from the installed
//! Spotify.sdef and com.apple.Music.sdef. Only address running processes.
//! All requests run on the media worker, never on the AppKit/render thread.
use objc2::rc::Retained;
use objc2_app_kit::NSRunningApplication;
use objc2_core_services as ae;
use objc2_foundation::{
    NSAppleEventDescriptor as Descriptor, NSAppleEventSendOptions as Options, NSString,
};
use spotilyrics_core::{Capabilities, Command, Repeat, Session, Track};
use spotilyrics_platform::{Error, Result};
use std::cell::Cell;

type Value = Retained<Descriptor>;
type FourCC = &'static [u8; 4];

fn code(value: FourCC) -> u32 {
    u32::from_be_bytes(*value)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Player {
    Spotify,
    Music,
}

impl Player {
    pub const ALL: [Self; 2] = [Self::Spotify, Self::Music];

    pub fn bundle(self) -> &'static str {
        match self {
            Self::Spotify => "com.spotify.client",
            Self::Music => "com.apple.Music",
        }
    }

    fn suite(self) -> u32 {
        code(match self {
            Self::Spotify => b"spfy",
            Self::Music => b"hook",
        })
    }

    fn duration(self, raw: f64) -> Option<u64> {
        // Spotify desktop reports milliseconds, even though its scripting
        // dictionary labels the field seconds. Both positions use seconds.
        let ms = match self {
            Self::Spotify => raw,
            Self::Music => raw * 1000.,
        };
        (ms.is_finite() && ms >= 1.).then(|| ms.round() as u64)
    }

    fn repeat_value(self, mode: Repeat) -> (FourCC, Value) {
        match self {
            // Spotify exposes one Boolean. The shared command cycle asks
            // for Track after Playlist, which here toggles the switch off.
            Self::Spotify => (
                b"pRep",
                Descriptor::descriptorWithBoolean(u8::from(mode == Repeat::Playlist)),
            ),
            Self::Music => (
                b"pRpt",
                Descriptor::descriptorWithEnumCode(code(match mode {
                    Repeat::Off => b"kRpO",
                    Repeat::Track => b"kRp1",
                    Repeat::Playlist => b"kAll",
                })),
            ),
        }
    }
}

pub(super) struct Source {
    pub player: Player,
    denied: Cell<bool>,
    permitted_pid: Cell<Option<i32>>,
}

impl Source {
    pub fn new(player: Player) -> Self {
        Self {
            player,
            denied: Cell::new(false),
            permitted_pid: Cell::new(None),
        }
    }

    pub fn running(&self) -> Result<Option<Connection>> {
        let name = NSString::from_str(self.player.bundle());
        let Some(app) =
            NSRunningApplication::runningApplicationsWithBundleIdentifier(&name).firstObject()
        else {
            self.permitted_pid.set(None);
            return Ok(None);
        };
        let pid = app.processIdentifier();
        if pid <= 0 {
            return Ok(None);
        }
        let target = Descriptor::descriptorWithProcessIdentifier(pid);
        if self.permitted_pid.get() != Some(pid) {
            // After a denial only query the current permission. This lets
            // the user enable this player in System Settings without a restart.
            // SAFETY: the retained descriptor owns the AEDesc for this call.
            let status = unsafe {
                ae::AEDeterminePermissionToAutomateTarget(
                    target.aeDesc(),
                    ae::kAECoreSuite,
                    ae::kAEGetData,
                    !self.denied.get(),
                )
            };
            if status != 0 {
                let err = event_error(status as isize);
                if err == Error::PermissionDenied {
                    self.denied.set(true);
                }
                return Err(err);
            }
            self.denied.set(false);
            self.permitted_pid.set(Some(pid));
        }
        Ok(Some(Connection {
            target,
            pid,
            player: self.player,
        }))
    }

    pub fn read(&self) -> Result<Option<Session>> {
        let Some(app) = self.running()? else {
            return Ok(None);
        };
        app.read().inspect_err(|e| {
            if *e == Error::PermissionDenied {
                self.denied.set(true);
                self.permitted_pid.set(None);
            }
        })
    }
}

fn event_error(status: isize) -> Error {
    match status as i32 {
        ae::errAEEventNotPermitted | ae::errAEEventWouldRequireUserConsent => {
            Error::PermissionDenied
        }
        -600 | -609 | -1712 | -1728 => Error::Disconnected,
        _ => Error::Backend(format!("Apple Event {status}")),
    }
}

fn property(key: FourCC, parent: &Descriptor) -> Result<Value> {
    let spec = Descriptor::recordDescriptor();
    spec.setDescriptor_forKeyword(
        &Descriptor::descriptorWithTypeCode(ae::typeProperty),
        ae::keyAEDesiredClass,
    );
    spec.setDescriptor_forKeyword(
        &Descriptor::descriptorWithEnumCode(ae::formPropertyID),
        ae::keyAEKeyForm,
    );
    spec.setDescriptor_forKeyword(
        &Descriptor::descriptorWithTypeCode(code(key)),
        ae::keyAEKeyData,
    );
    spec.setDescriptor_forKeyword(parent, ae::keyAEContainer);
    spec.coerceToDescriptorType(ae::typeObjectSpecifier)
        .ok_or(Error::Unsupported)
}

fn numeric(value: &Descriptor) -> Option<f64> {
    value
        .coerceToDescriptorType(ae::typeIEEE64BitFloatingPoint)
        .map(|v| v.doubleValue())
        .filter(|v| v.is_finite() && *v >= 0.)
}

pub(super) struct Connection {
    target: Value,
    pid: i32,
    player: Player,
}
impl Connection {
    fn event(&self, suite: u32, id: u32) -> Value {
        Descriptor::appleEventWithEventClass_eventID_targetDescriptor_returnID_transactionID(
            suite,
            id,
            Some(&self.target),
            -1,
            0,
        )
    }

    fn send(&self, event: &Descriptor) -> Result<Value> {
        let reply = event
            .sendEventWithOptions_timeout_error(
                Options::WaitForReply | Options::NeverInteract | Options::DontRecord,
                0.6,
            )
            .map_err(|error| event_error(error.code()))?;
        if let Some(err) = reply.paramDescriptorForKeyword(ae::keyErrorNumber)
            && err.int32Value() != 0
        {
            return Err(event_error(err.int32Value() as isize));
        }
        Ok(reply)
    }

    fn get(&self, key: FourCC, parent: &Descriptor) -> Result<Value> {
        let event = self.event(ae::kAECoreSuite, ae::kAEGetData);
        let prop = property(key, parent)?;
        event.setParamDescriptor_forKeyword(&prop, ae::keyDirectObject);
        self.send(&event)?
            .paramDescriptorForKeyword(ae::keyDirectObject)
            .filter(|v| v.descriptorType() != ae::typeNull)
            .ok_or(Error::Disconnected)
    }

    fn set(&self, key: FourCC, value: &Descriptor) -> Result<()> {
        let event = self.event(ae::kAECoreSuite, ae::kAESetData);
        let prop = property(key, &Descriptor::nullDescriptor())?;
        event.setParamDescriptor_forKeyword(&prop, ae::keyDirectObject);
        event.setParamDescriptor_forKeyword(value, ae::keyAEData);
        self.send(&event).map(drop)
    }

    pub fn read(&self) -> Result<Option<Session>> {
        let root = Descriptor::nullDescriptor();
        let get = |key| self.get(key, &root);
        let state = get(b"pPlS")?.enumCodeValue();
        if state == code(b"kPSS") || state == 0 {
            return Ok(None);
        }
        let track = property(b"pTrk", &root)?;
        let attr = |name| self.get(name, &track);
        let text = |key| {
            attr(key)
                .ok()
                .and_then(|v| v.stringValue())
                .map(|s| s.to_string())
                .unwrap_or_default()
        };
        let spotify = self.player == Player::Spotify;
        let uid = || text(if spotify { b"ID  " } else { b"pPIS" });
        let persistent = uid();
        let title = text(b"pnam");
        if title.trim().is_empty() {
            return Ok(None);
        }
        let artist = text(b"pArt");
        let album = text(b"pAlb");
        let duration = attr(b"pDur")
            .ok()
            .and_then(|v| numeric(&v))
            .and_then(|v| self.player.duration(v));
        let artwork = spotify
            .then(|| text(b"aUrl"))
            .filter(|s| s.starts_with("https://"));
        let boolean = |key| get(key).ok().map(|v| v.booleanValue() != 0);
        let (shuffle, repeat) = match self.player {
            Player::Spotify => (
                boolean(b"pShu"),
                boolean(b"pRep").map(|on| if on { Repeat::Playlist } else { Repeat::Off }),
            ),
            Player::Music => (
                boolean(b"pShE"),
                get(b"pRpt")
                    .ok()
                    .and_then(|v| match &v.enumCodeValue().to_be_bytes() {
                        b"kRp1" => Some(Repeat::Track),
                        b"kAll" => Some(Repeat::Playlist),
                        b"kRpO" => Some(Repeat::Off),
                        _ => None,
                    }),
            ),
        };
        let position = get(b"pPos").ok().and_then(|v| numeric(&v));
        // A track can change between the individual property reads.
        if persistent != uid() || (persistent.is_empty() && title != text(b"pnam")) {
            return Err(Error::StaleTrack);
        }
        Ok(Some(Session {
            player: self.player.bundle().into(),
            playing: state == code(b"kPSP"),
            position: position
                .map(|v| (v * 1000.).round() as u64)
                .unwrap_or(0)
                .min(duration.unwrap_or(u64::MAX)),
            rate: 1.,
            shuffle,
            repeat,
            track: Track {
                id: format!(
                    "ae:{}:{persistent:?}:{title:?}:{artist:?}:{album:?}",
                    self.pid
                ),
                title,
                album,
                artists: (!artist.is_empty()).then_some(artist).into_iter().collect(),
                duration,
                artwork,
                uri: None,
            },
            caps: Capabilities {
                control: true,
                play: true,
                pause: true,
                next: true,
                previous: true,
                seek: duration.is_some() && position.is_some(),
                shuffle: shuffle.is_some(),
                repeat: repeat.is_some(),
            },
        }))
    }

    pub fn control(&self, cmd: Command) -> Result<()> {
        let action = match cmd {
            Command::Play => b"Play",
            Command::Pause => b"Paus",
            Command::Next => b"Next",
            Command::Previous => b"Prev",
            Command::Seek(ms) => {
                return self.set(
                    b"pPos",
                    &Descriptor::descriptorWithDouble(ms as f64 / 1000.),
                );
            }
            Command::Shuffle(enabled) => {
                let key = match self.player {
                    Player::Music => b"pShE",
                    Player::Spotify => b"pShu",
                };
                return self.set(key, &Descriptor::descriptorWithBoolean(u8::from(enabled)));
            }
            Command::Repeat(mode) => {
                let (key, value) = self.player.repeat_value(mode);
                return self.set(key, &value);
            }
        };
        let event = self.event(self.player.suite(), code(action));
        self.send(&event).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_time_units() {
        assert_eq!(Player::Spotify.duration(213_499.), Some(213_499));
        assert_eq!(Player::Music.duration(213.499), Some(213_499));
        assert_eq!(Player::Spotify.duration(0.), None);
        assert_eq!(Player::Music.duration(f64::NAN), None);
        objc2::rc::autoreleasepool(|_| {
            assert_eq!(
                numeric(&Descriptor::descriptorWithInt32(234_123)),
                Some(234_123.)
            );
            assert_eq!(numeric(&Descriptor::descriptorWithDouble(2.5)), Some(2.5));
        });
    }

    #[test]
    fn native_property_specifier_and_repeat_modes() {
        objc2::rc::autoreleasepool(|_| {
            let track = property(b"pTrk", &Descriptor::nullDescriptor()).unwrap();
            let name = property(b"pnam", &track).unwrap();
            assert_eq!(name.descriptorType(), ae::typeObjectSpecifier);
            assert_eq!(
                name.descriptorForKeyword(ae::keyAEKeyData)
                    .unwrap()
                    .typeCodeValue(),
                code(b"pnam")
            );
            assert_eq!(
                Player::Music.repeat_value(Repeat::Track).1.enumCodeValue(),
                code(b"kRp1")
            );
            assert_eq!(
                Player::Spotify
                    .repeat_value(Repeat::Playlist)
                    .1
                    .booleanValue(),
                1
            );
            assert_eq!(
                Player::Spotify.repeat_value(Repeat::Track).1.booleanValue(),
                0
            );
            assert_eq!(event_error(-1743), Error::PermissionDenied);
        });
    }
}
