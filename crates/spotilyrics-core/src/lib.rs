//! Pure media values. All positions are milliseconds, including signed lyric offsets.
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    Playlist,
    Track,
}
impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Playlist,
            Self::Playlist => Self::Track,
            Self::Track => Self::Off,
        }
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub control: bool,
    pub play: bool,
    pub pause: bool,
    pub previous: bool,
    pub next: bool,
    pub seek: bool,
    pub shuffle: bool,
    pub repeat: bool,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Command {
    Play,
    Pause,
    Previous,
    Next,
    Seek(u64),
    Shuffle(bool),
    Repeat(Repeat),
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Intent {
    Toggle,
    Previous,
    Next,
    Seek(u64),
    Shuffle,
    Repeat,
}
#[derive(Debug, Default, PartialEq, Clone)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub duration: Option<u64>,
    pub artwork: Option<String>,
    pub uri: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Session {
    pub player: String,
    pub track: Track,
    pub playing: bool,
    pub position: u64,
    pub rate: f64,
    pub shuffle: Option<bool>,
    pub repeat: Option<Repeat>,
    pub caps: Capabilities,
}
impl Session {
    pub fn command(&self, i: Intent) -> Option<Command> {
        let c = self.caps;
        if !c.control {
            return None;
        }
        Some(match i {
            Intent::Toggle if self.playing && c.pause => Command::Pause,
            Intent::Toggle if !self.playing && c.play => Command::Play,
            Intent::Previous if c.previous => Command::Previous,
            Intent::Next if c.next => Command::Next,
            Intent::Seek(ms) if c.seek => Command::Seek(self.clamp_position(ms)),
            Intent::Shuffle if c.shuffle => Command::Shuffle(!self.shuffle?),
            Intent::Repeat if c.repeat => Command::Repeat(self.repeat?.next()),
            _ => return None,
        })
    }
    fn clamp_position(&self, ms: u64) -> u64 {
        ms.min(self.track.duration.unwrap_or(u64::MAX))
    }
    pub fn position_after(&self, elapsed: Duration) -> u64 {
        let change = if self.playing && self.rate.is_finite() {
            (elapsed.as_secs_f64() * 1000. * self.rate).round() as i64
        } else {
            0
        };
        self.clamp_position(self.position.saturating_add_signed(change))
    }
}
/// UTF-16 offset, length, start, end, emphasis. Same wire representation as engine/Program.cs.
pub type Segment = [i64; 5];
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Row {
    pub start: i64,
    pub end: i64,
    pub text: String,
    pub trans: String,
    pub right: bool,
    pub timing: Vec<Segment>,
    pub backing: String,
    #[serde(skip)]
    pub backing_row: Option<Box<Row>>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Sheet {
    pub source: String,
    #[serde(rename = "match")]
    pub quality: String,
    pub writer: String,
    pub rows: Vec<Row>,
}
impl Sheet {
    pub fn active(&self, ms: i64) -> Option<usize> {
        self.rows.partition_point(|r| r.start <= ms).checked_sub(1)
    }
}
pub fn byte_at_utf16(s: &str, offset: usize) -> Option<usize> {
    let mut n = 0;
    for (i, ch) in s.char_indices() {
        if n == offset {
            return Some(i);
        }
        n += ch.len_utf16();
        if n > offset {
            return None;
        }
    }
    (offset == n).then_some(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gates() {
        let mut s = Session::default();
        assert_eq!(s.command(Intent::Toggle), None);
        s.caps = Capabilities {
            play: true,
            control: true,
            seek: true,
            repeat: true,
            ..Default::default()
        };
        assert_eq!(s.command(Intent::Toggle), Some(Command::Play));
        s.playing = true;
        assert_eq!(s.command(Intent::Toggle), None);
        assert_eq!(s.command(Intent::Repeat), None);
        s.repeat = Some(Repeat::Track);
        assert_eq!(
            s.command(Intent::Repeat),
            Some(Command::Repeat(Repeat::Off))
        );
        assert_eq!(Repeat::Off.next().next(), Repeat::Track);
        s.track.duration = Some(1200);
        assert_eq!(s.command(Intent::Seek(5000)), Some(Command::Seek(1200)));
        s.caps.control = false;
        assert_eq!(s.command(Intent::Seek(1)), None)
    }
    #[test]
    fn clock() {
        let mut s = Session {
            position: 150,
            playing: true,
            rate: 1.5,
            ..Default::default()
        };
        assert_eq!(s.position_after(Duration::from_millis(200)), 450);
        s.playing = false;
        assert_eq!(s.position_after(Duration::from_secs(10)), 150)
    }
    #[test]
    fn unicode() {
        let s = "风🎵A";
        assert_eq!(byte_at_utf16(s, 2), None);
        assert_eq!(byte_at_utf16(s, 3), Some(7));
        assert_eq!(byte_at_utf16(s, 4), Some(8));
    }
}
