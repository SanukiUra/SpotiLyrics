//! The Windows session and audio workers each own their WinRT apartment.
pub const BACKEND: spotilyrics_platform::Backend = spotilyrics_platform::Backend {
    system: "windows",
    media: "GSMTC",
    audio: "WASAPI loopback",
    overlay: "Win32",
};
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod runtime;
#[cfg(any(windows, test))]
mod samples;
#[cfg(windows)]
pub use {audio::Monitor, media::Media, runtime::Paths};
