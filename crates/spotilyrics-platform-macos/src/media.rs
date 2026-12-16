//! Keep each supported player selectable, even while a browser owns Now Playing.
use super::{
    events::{Player, Source},
    remote::Remote,
};
use objc2::rc::autoreleasepool;
use spotilyrics_core::{Intent, Session};
use spotilyrics_platform::{Error, MediaSessionProvider, Result, desktop::Artwork};

pub struct Media {
    remote: Option<Remote>,
    covers: Artwork,
    local: [Source; 2],
}

fn merge(sessions: &mut Vec<Session>, fallback: Session) {
    if let Some(app) = sessions.iter_mut().find(|s| s.player == fallback.player) {
        if app.track.title == fallback.track.title
            && app.track.artists == fallback.track.artists
            && let Some(file) = fallback.track.artwork
        {
            app.track.artwork = Some(file);
        }
    } else {
        sessions.push(fallback);
    }
}

fn validate(
    expected: &Session,
    current: Session,
    intent: Intent,
) -> Result<spotilyrics_core::Command> {
    if current.player != expected.player || current.track.id != expected.track.id {
        return Err(Error::StaleTrack);
    }
    current.command(intent).ok_or(Error::Unsupported)
}

impl Media {
    pub fn connect() -> Result<Self> {
        Ok(Self {
            remote: Remote::open(),
            covers: Artwork::default(),
            local: Player::ALL.map(Source::new),
        })
    }
}

impl MediaSessionProvider for Media {
    fn sessions(&self) -> Result<Vec<Session>> {
        autoreleasepool(|_| {
            let mut sessions = Vec::new();
            let mut denied = false;
            // MediaRemote is optional on newer systems. Prefer the PID-bound
            // commands even when the global player happens to be the same.
            let fallback = self
                .remote
                .as_ref()
                .and_then(|r| r.read(Some(&self.covers)));
            for source in &self.local {
                match source.read() {
                    Ok(Some(session)) => sessions.push(session),
                    Err(Error::PermissionDenied) => denied = true,
                    Err(e) if std::env::var_os("SPOTILYRICS_DIAGNOSTICS").is_some() => {
                        eprintln!("Local {:?} session: {e:?}", source.player);
                    }
                    _ => (),
                }
            }
            if let Some(session) = fallback {
                merge(&mut sessions, session);
            }
            self.covers.retain_players(&sessions);
            if sessions.is_empty() && denied {
                return Err(Error::PermissionDenied);
            }
            Ok(sessions)
        })
    }

    fn send(&self, expected: &Session, request: Intent) -> Result<()> {
        autoreleasepool(|_| {
            if expected.track.id.starts_with("ae:") {
                let app = self
                    .local
                    .iter()
                    .find(|a| a.player.bundle() == expected.player)
                    .ok_or(Error::Disconnected)?
                    .running()?
                    .ok_or(Error::Disconnected)?;
                let current = app.read()?.ok_or(Error::Disconnected)?;
                app.control(validate(expected, current, request)?)
            } else {
                let remote = self.remote.as_ref().ok_or(Error::Disconnected)?;
                let current = remote.read(None).ok_or(Error::Disconnected)?;
                remote.send(validate(expected, current, request)?)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deduplicate_but_never_redirect() {
        let mut app = Session {
            player: Player::Spotify.bundle().into(),
            ..Default::default()
        };
        app.track.id = "ae:original".into();
        app.track.title = "test".into();
        app.caps.control = true;
        app.caps.play = true;
        let mut fallback = app.clone();
        fallback.track.id = "remote".into();
        fallback.track.artwork = Some("file:///art".into());
        let mut list = vec![app.clone()];
        merge(&mut list, fallback.clone());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].track.id, app.track.id);
        assert_eq!(list[0].track.artwork, fallback.track.artwork);
        assert_eq!(
            validate(&app, fallback.clone(), Intent::Toggle),
            Err(Error::StaleTrack)
        );
        fallback.player = "browser".into();
        fallback.track.id = app.track.id.clone();
        assert_eq!(
            validate(&app, fallback.clone(), Intent::Toggle),
            Err(Error::StaleTrack)
        );
        merge(&mut list, fallback);
        assert_eq!(list.len(), 2);
        assert_eq!(
            validate(&app, app.clone(), Intent::Toggle),
            Ok(spotilyrics_core::Command::Play)
        );
    }
}
