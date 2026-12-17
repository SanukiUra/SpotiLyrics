//! Native behind-window blur. Album blur is always rendered by the GPU.
use spotilyrics_client::ui::Backdrop;
use winit::window::{Window, WindowId};

pub struct Controller {
    last: Option<(WindowId, i32)>,
    kind: Backdrop,
    #[cfg(target_os = "linux")]
    gnome: Option<spotilyrics_platform_linux::GnomeBackdrop>,
}
impl Controller {
    pub fn new(_wake: spotilyrics_client::Wake) -> Self {
        #[cfg(target_os = "linux")]
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_ascii_lowercase();
        #[cfg(target_os = "linux")]
        let (kind, gnome) = if desktop.split(':').any(|d| d == "gnome") {
            (
                Backdrop::GnomeExtension,
                Some(spotilyrics_platform_linux::GnomeBackdrop::connect(
                    move || _wake(),
                )),
            )
        } else if desktop.split(':').any(|d| d == "kde") {
            (Backdrop::System, None)
        } else {
            (Backdrop::Unavailable, None)
        };
        #[cfg(windows)]
        let kind = Backdrop::System;
        #[cfg(target_os = "macos")]
        let kind = Backdrop::Radius;
        Self {
            last: None,
            kind,
            #[cfg(target_os = "linux")]
            gnome,
        }
    }
    pub fn update(&mut self, window: Option<&Window>, radius: i32) -> Backdrop {
        let current = window.map(|w| (w.id(), radius));
        #[cfg(target_os = "linux")]
        if let Some(gnome) = &mut self.gnome {
            if current != self.last && self.last.map(|v| v.0) != current.map(|v| v.0) {
                gnome.update(None);
            }
            self.last = current;
            return if gnome.update(window.map(|_| radius as u32)) {
                Backdrop::Radius
            } else {
                Backdrop::GnomeExtension
            };
        }
        if self.last != current
            && let Some(window) = window
        {
            #[cfg(target_os = "linux")]
            if self.kind == Backdrop::System && !kde(window, radius > 0) {
                self.kind = Backdrop::Unavailable;
            }
            #[cfg(windows)]
            {
                self.kind = if acrylic(window, radius > 0) {
                    Backdrop::System
                } else {
                    Backdrop::Unavailable
                };
            }
            #[cfg(target_os = "macos")]
            {
                self.kind = if macos(window, radius) {
                    Backdrop::Radius
                } else {
                    Backdrop::Unavailable
                };
            }
        }
        self.last = current;
        self.kind
    }
}

#[cfg(target_os = "linux")]
fn kde(window: &Window, enable: bool) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
        wrapper::ConnectionExt as _,
    };
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let id = match handle.as_raw() {
        RawWindowHandle::Wayland(_) => {
            window.set_blur(enable);
            return true;
        }
        RawWindowHandle::Xlib(w) => w.window as u32,
        RawWindowHandle::Xcb(w) => w.window.get(),
        _ => return false,
    };
    let Ok((conn, _)) = x11rb::connect(None) else {
        return false;
    };
    let Some(atom) = conn
        .intern_atom(true, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
        .ok()
        .and_then(|r| r.reply().ok())
        .map(|r| r.atom)
        .filter(|&a| a != 0)
    else {
        return false;
    };
    let result = if enable {
        conn.change_property32(PropMode::REPLACE, id, atom, AtomEnum::CARDINAL, &[])
    } else {
        conn.delete_property(id, atom)
    };
    result.is_ok_and(|c| c.check().is_ok()) && conn.flush().is_ok()
}

#[cfg(windows)]
fn acrylic(window: &Window, enable: bool) -> bool {
    use windows::Win32::{Foundation::HWND, Graphics::Dwm::*};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    let kind = if enable {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    // SAFETY: the HWND belongs to the borrowed window on the GUI thread.
    // Unsupported DWM versions return an error instead of getting a fake blur.
    unsafe {
        DwmSetWindowAttribute(
            HWND(raw.hwnd.get() as *mut _),
            DWMWA_SYSTEMBACKDROP_TYPE,
            std::ptr::from_ref(&kind).cast(),
            size_of_val(&kind) as u32,
        )
        .is_ok()
    }
}
#[cfg(target_os = "macos")]
fn macos(window: &Window, radius: i32) -> bool {
    use objc2_app_kit::NSView;
    use std::ffi::c_void;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSMainConnectionID() -> *mut c_void;
        fn CGSSetWindowBackgroundBlurRadius(
            connection: *mut c_void,
            window: isize,
            radius: i64,
        ) -> i32;
    }
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
        return false;
    };
    // SAFETY: same CoreGraphics entry points as winit's set_blur(), but
    // preserve the chosen radius. AppKit calls stay on the event thread.
    unsafe {
        let view = &*raw.ns_view.cast::<NSView>().as_ptr();
        let Some(win) = view.window() else {
            return false;
        };
        CGSSetWindowBackgroundBlurRadius(CGSMainConnectionID(), win.windowNumber(), radius.into())
            == 0
    }
}
