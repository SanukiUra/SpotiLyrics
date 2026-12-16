//! Shared local storage for native Now Playing integrations. Artwork remains
//! private to the worker, is bounded per player and removed when it exits.
use super::{Error, Result};
use std::{cell::RefCell, collections::HashMap, fs, io::Write, path::PathBuf};
use tempfile::NamedTempFile;
use url::Url;

pub fn directory(base: &str, subdir: &str) -> Result<PathBuf> {
    let path = std::env::var_os(base)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Error::Unsupported)?
        .join(subdir)
        .join("SpotiLyrics");
    fs::create_dir_all(&path)
        .and_then(|_| NamedTempFile::new_in(&path))
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                Error::PermissionDenied
            } else {
                Error::Backend(e.to_string())
            }
        })?;
    Ok(path)
}

#[derive(Default)]
pub struct Artwork(RefCell<HashMap<String, (String, NamedTempFile)>>);
impl Artwork {
    pub const MAX: usize = 16 * 1024 * 1024;
    pub fn retain_players(&self, sessions: &[super::Session]) {
        self.0
            .borrow_mut()
            .retain(|k, _| sessions.iter().any(|s| &s.player == k));
    }
    pub fn for_track(
        &self,
        player: &str,
        id: &str,
        fetch: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<String> {
        let mut cache = self.0.borrow_mut();
        if let Some((track, file)) = cache.get(player)
            && track == id
        {
            return Url::from_file_path(file.path()).ok().map(Into::into);
        }
        let bytes = fetch().filter(|b| !b.is_empty() && b.len() <= Self::MAX)?;
        let mut output = NamedTempFile::new().ok()?;
        output.write_all(&bytes).ok()?;
        let url = Url::from_file_path(output.path()).ok()?;
        cache.insert(player.to_owned(), (id.to_owned(), output));
        Some(url.into())
    }
}
