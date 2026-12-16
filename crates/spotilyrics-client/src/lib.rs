//! Shared controller and view for local media sessions. Only the host owns
//! a native window, platform permissions, file picker and its event loop.
pub mod art;
pub mod media;
pub mod overlay;
pub mod player;
pub mod prefs;
pub mod pulse;
pub mod ui;
