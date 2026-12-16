//! macOS local playback sessions, Core Audio output tap and application storage.
pub const BACKEND: spotilyrics_platform::Backend = spotilyrics_platform::Backend {
    system: "macos",
    media: "Local Apple Events (Spotify, Music) / MediaRemote",
    audio: "Core Audio process tap",
    overlay: "AppKit",
};

#[cfg(target_os = "macos")]
mod audio;
#[cfg(target_os = "macos")]
mod events;
#[cfg(target_os = "macos")]
mod media;
#[cfg(target_os = "macos")]
mod remote;
#[cfg(target_os = "macos")]
pub use {audio::Monitor, media::Media};

#[cfg(target_os = "macos")]
pub struct Paths;
#[cfg(target_os = "macos")]
impl spotilyrics_platform::StoragePathsProvider for Paths {
    fn configuration(&self) -> spotilyrics_platform::Result<std::path::PathBuf> {
        spotilyrics_platform::desktop::directory("HOME", "Library/Application Support")
    }
    fn cache(&self) -> spotilyrics_platform::Result<std::path::PathBuf> {
        spotilyrics_platform::desktop::directory("HOME", "Library/Caches")
    }
}
