//! Android's render HandlerThread owns the complete native state. No JNI
//! objects or borrowed Java arrays are retained across calls.
pub use spotilyrics_platform_android::BACKEND;
#[cfg(target_os = "android")]
mod bridge;
#[cfg(target_os = "android")]
mod runtime;
