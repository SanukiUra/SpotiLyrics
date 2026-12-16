//! Synchronous ports for a platform worker. The render thread never waits on I/O.
pub use spotilyrics_core::{Capabilities, Command, Intent, Repeat, Session};
use std::path::PathBuf;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Unsupported,
    PermissionDenied,
    Disconnected,
    StaleTrack,
    Backend(String),
}
pub type Result<T> = std::result::Result<T, Error>;
pub trait MediaSessionProvider {
    fn sessions(&self) -> Result<Vec<Session>>;
    /// Revalidate the player, song and capabilities before changing any state.
    fn send(&self, expected: &Session, request: Intent) -> Result<()>;
}
pub struct AudioBlock<'a> {
    pub mono: &'a [f32],
    pub sample_rate: u32,
    pub end_seconds: f64,
}
pub trait AudioPulseProvider {
    fn start(&mut self, receive: Box<dyn FnMut(AudioBlock<'_>) + Send>) -> Result<()>;
    fn stop(&mut self);
}
#[derive(Clone, Copy, Debug)]
pub struct OverlayOptions {
    pub click_through: bool,
    pub topmost: bool,
}
pub trait DesktopOverlayProvider {
    type Window;
    fn open(&mut self, options: OverlayOptions) -> Result<Self::Window>;
    fn close(&mut self);
}
pub trait StoragePathsProvider {
    fn configuration(&self) -> Result<PathBuf>;
    fn cache(&self) -> Result<PathBuf>;
}
#[derive(Clone, Copy, Debug)]
pub struct Backend {
    pub system: &'static str,
    pub media: &'static str,
    pub audio: &'static str,
    pub overlay: &'static str,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub mod desktop;
