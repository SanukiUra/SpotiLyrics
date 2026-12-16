use spotilyrics_platform::{Error, Result, StoragePathsProvider};
use std::{env, fs, io, path::PathBuf};

pub struct XdgPaths;
fn root(var: &str, default: &str) -> Result<PathBuf> {
    let base = env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(default))
        })
        .ok_or(Error::Unsupported)?;
    let dir = base.join("spotilyrics");
    fs::create_dir_all(&dir).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => Error::PermissionDenied,
        _ => Error::Backend(e.to_string()),
    })?;
    use rustix::fs::{Access, access};
    access(&dir, Access::WRITE_OK | Access::EXEC_OK).map_err(|_| Error::PermissionDenied)?;
    Ok(dir)
}
impl StoragePathsProvider for XdgPaths {
    fn configuration(&self) -> Result<PathBuf> {
        root("XDG_CONFIG_HOME", ".config")
    }
    fn cache(&self) -> Result<PathBuf> {
        root("XDG_CACHE_HOME", ".cache")
    }
}
