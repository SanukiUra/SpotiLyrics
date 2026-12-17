//! Android's render HandlerThread owns the native state and a single global
//! wake callback. No borrowed Java arrays or local JNI references escape.
pub use spotilyrics_platform_android::BACKEND;
#[cfg(target_os = "android")]
mod bridge;
#[cfg(target_os = "android")]
mod runtime;
