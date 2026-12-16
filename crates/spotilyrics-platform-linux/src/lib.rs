//! Target description, not a runtime capability claim.
pub const BACKEND: spotilyrics_platform::Backend = spotilyrics_platform::Backend {
    system: "linux",
    media: "MPRIS2",
    audio: "PipeWire",
    overlay: "X11/Wayland",
};

#[cfg(target_os = "linux")]
mod mpris;
#[cfg(target_os = "linux")]
pub use mpris::Mpris;

#[cfg(target_os = "linux")]
mod paths;
#[cfg(target_os = "linux")]
pub use paths::XdgPaths;
#[cfg(target_os = "linux")]
mod monitor;
#[cfg(target_os = "linux")]
pub use monitor::Monitor;

#[cfg(target_os = "linux")]
mod backdrop;
#[cfg(target_os = "linux")]
pub use backdrop::GnomeBackdrop;
