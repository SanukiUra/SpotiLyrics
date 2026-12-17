//! Shared controller and view for local media sessions. Only the host owns
//! a native window, platform permissions, file picker and its event loop.
pub mod art;
pub mod media;
pub mod overlay;
pub mod player;
pub mod prefs;
pub mod pulse;
pub mod ui;

/// Signal a host event loop after publishing data to a worker channel.
/// The callback may run on any thread and never touches a surface.
pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;
