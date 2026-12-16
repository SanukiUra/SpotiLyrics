use spotilyrics_platform::{Error, Result, StoragePathsProvider, desktop::directory};
use std::{marker::PhantomData, path::PathBuf, rc::Rc};
use windows::Win32::{
    Foundation::E_ACCESSDENIED,
    System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

pub struct Paths;
impl StoragePathsProvider for Paths {
    fn configuration(&self) -> Result<PathBuf> {
        directory("APPDATA", "")
    }
    fn cache(&self) -> Result<PathBuf> {
        directory("LOCALAPPDATA", "").map(|d| d.join("Cache"))
    }
}
pub(super) fn error(e: windows::core::Error) -> Error {
    if e.code() == E_ACCESSDENIED {
        Error::PermissionDenied
    } else {
        Error::Backend(e.to_string())
    }
}
/// Must be the last field dropped, and dropped on the initializing thread.
pub(super) struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    pub fn enter() -> Result<Self> {
        // SAFETY: Each success (including S_FALSE) is balanced in Drop.
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(error)?;
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
