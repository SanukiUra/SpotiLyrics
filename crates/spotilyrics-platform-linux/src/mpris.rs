//! Blocking MPRIS client. Only call from the platform worker.
use spotilyrics_core::Track;
use spotilyrics_platform::{
    Capabilities, Command, Error, Intent, MediaSessionProvider, Repeat, Result, Session,
};
use std::collections::HashMap;
use zbus::{
    blocking::{Connection, Proxy, fdo::DBusProxy},
    zvariant::{ObjectPath, OwnedValue, Value},
};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPS: &str = "org.freedesktop.DBus.Properties";
const PREFIX: &str = "org.mpris.MediaPlayer2.";
type Properties = HashMap<String, OwnedValue>;
fn backend(e: zbus::Error) -> Error {
    match &e {
        zbus::Error::MethodError(name, _, _) if name.ends_with(".AccessDenied") => {
            Error::PermissionDenied
        }
        zbus::Error::MethodError(name, _, _)
            if name.ends_with(".ServiceUnknown") || name.ends_with(".NameHasNoOwner") =>
        {
            Error::Disconnected
        }
        _ => Error::Backend(e.to_string()),
    }
}
fn take<T: TryFrom<OwnedValue>>(props: &mut Properties, k: &str) -> Option<T> {
    props.remove(k)?.try_into().ok()
}
fn writable(xml: &str) -> (bool, bool) {
    let Ok(doc) = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    ) else {
        return (false, false);
    };
    let can_set = |name| {
        doc.descendants().any(|n| {
            n.has_tag_name("property")
                && n.attribute("name") == Some(name)
                && n.attribute("access") == Some("readwrite")
                && n.parent().and_then(|p| p.attribute("name")) == Some(PLAYER)
        })
    };
    (can_set("Shuffle"), can_set("LoopStatus"))
}
// The MPRIS spec uses x (signed microseconds) and o (object path).
// Some local clients expose t and s instead. Accept both wire formats,
// including 32-bit values, without reinterpreting negative durations.
fn milliseconds(value: Option<&OwnedValue>) -> Option<u64> {
    let micros = match &**value? {
        Value::I64(us) => u64::try_from(*us).ok()?,
        Value::U64(us) => *us,
        Value::I32(us) => u64::try_from(*us).ok()?,
        Value::U32(us) => u64::from(*us),
        _ => return None,
    };
    (micros <= i64::MAX as u64).then_some(micros / 1000)
}
const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";
fn track_id(value: Option<&OwnedValue>) -> Option<String> {
    match &**value? {
        Value::ObjectPath(id) => Some(id.to_string()),
        Value::Str(id) => Some(id.to_string()),
        _ => None,
    }
}
fn seek_micros(amount: u64) -> i64 {
    i64::try_from(amount.saturating_mul(1000)).unwrap_or(i64::MAX)
}
fn decode(name: &str, mut p: Properties, access: (bool, bool)) -> Session {
    let mut m = take::<Properties>(&mut p, "Metadata").unwrap_or_default();
    let id = track_id(m.get("mpris:trackid")).unwrap_or_default();
    let no_track = id == NO_TRACK;
    let track = Track {
        id,
        title: take(&mut m, "xesam:title").unwrap_or_default(),
        artists: take(&mut m, "xesam:artist").unwrap_or_default(),
        album: take(&mut m, "xesam:album").unwrap_or_default(),
        uri: take(&mut m, "xesam:url"),
        artwork: take(&mut m, "mpris:artUrl"),
        duration: milliseconds(m.get("mpris:length")).filter(|ms| *ms > 0),
    };
    let shuffle = take(&mut p, "Shuffle");
    let repeat = match take::<String>(&mut p, "LoopStatus").as_deref() {
        Some("None") => Some(Repeat::Off),
        Some("Playlist") => Some(Repeat::Playlist),
        Some("Track") => Some(Repeat::Track),
        _ => None,
    };
    let mut can = |k| take(&mut p, k).unwrap_or(false);
    let caps = Capabilities {
        control: can("CanControl"),
        play: can("CanPlay"),
        pause: can("CanPause"),
        previous: can("CanGoPrevious"),
        next: can("CanGoNext"),
        seek: can("CanSeek")
            && !no_track
            && (!track.id.is_empty() || !track.title.is_empty() || track.uri.is_some()),
        shuffle: access.0 && shuffle.is_some(),
        repeat: access.1 && repeat.is_some(),
    };
    Session {
        player: name.into(),
        track,
        caps,
        shuffle,
        repeat,
        position: milliseconds(p.get("Position")).unwrap_or_default(),
        rate: take(&mut p, "Rate").unwrap_or(1.),
        playing: take::<String>(&mut p, "PlaybackStatus").as_deref() == Some("Playing"),
    }
}
pub struct Mpris(Connection);
impl Mpris {
    pub fn connect() -> Result<Self> {
        zbus::blocking::connection::Builder::session()
            .map_err(backend)?
            .method_timeout(std::time::Duration::from_millis(1500))
            .build()
            .map(Self)
            .map_err(backend)
    }
    fn read(&self, name: &str) -> Result<Session> {
        if !name.starts_with(PREFIX) {
            return Err(Error::Unsupported);
        }
        let proxy = Proxy::new(&self.0, name, PATH, PROPS).map_err(backend)?;
        let properties: Properties = proxy.call("GetAll", &(PLAYER,)).map_err(backend)?;
        let access = if properties.contains_key("Shuffle") || properties.contains_key("LoopStatus")
        {
            proxy
                .introspect()
                .map(|xml| writable(&xml))
                .unwrap_or_default()
        } else {
            (false, false)
        };
        Ok(decode(name, properties, access))
    }
}
impl MediaSessionProvider for Mpris {
    fn sessions(&self) -> Result<Vec<Session>> {
        let dbus = DBusProxy::new(&self.0).map_err(backend)?;
        let names = dbus.list_names().map_err(|_| Error::Disconnected)?;
        // A disappearing player must not hide the other players on the bus.
        let mut sessions: Vec<_> = names
            .iter()
            .filter(|n| n.starts_with(PREFIX))
            .filter_map(|n| self.read(n).ok())
            .collect();
        sessions.sort_by(|a, b| b.playing.cmp(&a.playing).then(a.player.cmp(&b.player)));
        Ok(sessions)
    }
    fn send(&self, expected: &Session, request: Intent) -> Result<()> {
        let name = expected.player.as_str();
        let fresh = self.read(name)?;
        if fresh.track.id != expected.track.id
            || fresh.track.uri != expected.track.uri
            || fresh.track.title != expected.track.title
            || fresh.track.artists != expected.track.artists
            || fresh.track.album != expected.track.album
        {
            return Err(Error::StaleTrack);
        }
        let command = fresh.command(request).ok_or(Error::Unsupported)?;
        let proxy = Proxy::new(&self.0, name, PATH, PLAYER).map_err(backend)?;
        let set = |key: &str, value: Value<'_>| {
            Proxy::new(&self.0, name, PATH, PROPS)?.call::<_, _, ()>("Set", &(PLAYER, key, value))
        };
        match command {
            Command::Play => proxy.call("Play", &()),
            Command::Pause => proxy.call("Pause", &()),
            Command::Previous => proxy.call("Previous", &()),
            Command::Next => proxy.call("Next", &()),
            Command::Seek(ms) => {
                let us = seek_micros(ms);
                if let Ok(id) = ObjectPath::try_from(fresh.track.id.as_str()) {
                    proxy.call("SetPosition", &(id, us))
                } else {
                    // Without a valid object path MPRIS only supports relative
                    // seeking. Use the position from the revalidated snapshot.
                    proxy.call("Seek", &(us - seek_micros(fresh.position),))
                }
            }
            Command::Shuffle(v) => set("Shuffle", v.into()),
            Command::Repeat(v) => set(
                "LoopStatus",
                match v {
                    Repeat::Off => "None",
                    Repeat::Playlist => "Playlist",
                    Repeat::Track => "Track",
                }
                .into(),
            ),
        }
        .map_err(backend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_and_unsigned_lengths_and_string_track_paths() {
        let path = "/local/track/8";
        for (duration, id) in [
            (
                OwnedValue::from(124222000i64),
                OwnedValue::from(ObjectPath::try_from(path).unwrap()),
            ),
            (
                OwnedValue::from(124222000u64),
                OwnedValue::from(zbus::zvariant::Str::from(path)),
            ),
        ] {
            let metadata = Properties::from([
                ("mpris:trackid".into(), id),
                ("mpris:length".into(), duration),
            ]);
            let props = Properties::from([
                ("Metadata".into(), metadata.into()),
                ("Position".into(), 96400000u64.into()),
                ("CanSeek".into(), true.into()),
                ("CanControl".into(), true.into()),
            ]);
            let s = decode("test", props, (false, false));
            assert_eq!(s.track.duration, Some(124222));
            assert_eq!(s.position, 96400);
            assert_eq!(s.track.id, path);
            assert_eq!(s.command(Intent::Seek(200000)), Some(Command::Seek(124222)));
        }
        assert_eq!(milliseconds(Some(&OwnedValue::from(-1i64))), None);
        assert_eq!(milliseconds(Some(&OwnedValue::from(u64::MAX))), None);
        assert_eq!(
            milliseconds(Some(&OwnedValue::from(65000000u32))),
            Some(65000)
        );
    }
    #[test]
    fn only_writable_player_properties() {
        let xml = r#"<node><interface name="org.mpris.MediaPlayer2.Player"><property name="Shuffle" access="read"/><property name="LoopStatus" access="readwrite"/></interface><interface name="other"><property name="Shuffle" access="readwrite"/></interface></node>"#;
        assert_eq!(writable(xml), (false, true));
        assert_eq!(writable("broken"), (false, false));
    }
}
