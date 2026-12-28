//! The overlay's surface follows the same suspension and teardown rules
//! as the primary window. Dropping an overlay never ends a media session.
use spotilyrics_client::{
    overlay,
    player::Player,
    prefs::Prefs,
    ui::{Frame, Repaint},
};
use spotilyrics_platform::{DesktopOverlayProvider, Error, OverlayOptions, Result};
use spotilyrics_render::{Graphics, Renderer};
use std::sync::Arc;
use winit::{
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::ActiveEventLoop,
    window::{Window, WindowId, WindowLevel},
};

pub struct Floating {
    pub next: Repaint,
    occluded: bool,
    gpu: Option<Renderer>,
    pub window: Arc<Window>,
    size: (u32, u32),
    height: f32,
    cursor: PhysicalPosition<f64>,
    anchor: Option<PhysicalPosition<f64>>,
}
impl Floating {
    #[cfg(any(target_os = "linux", feature = "lifecycle-test"))]
    pub fn presented(&self) -> u64 {
        self.gpu.as_ref().map_or(0, Renderer::presented)
    }
    #[cfg(windows)]
    pub fn blur(&mut self, radius: i32) -> bool {
        let pixels = radius as f32 * self.window.scale_factor() as f32;
        self.gpu
            .as_mut()
            .is_some_and(|gpu| gpu.backdrop_blur(pixels))
    }
    pub fn suspend(&mut self) {
        self.gpu = None;
    }
    pub fn resume(&mut self, graphics: &mut Graphics) -> Result<()> {
        let s = self.window.inner_size();
        self.resize(graphics, (s.width, s.height))
    }
    fn resize(&mut self, graphics: &mut Graphics, size: (u32, u32)) -> Result<()> {
        self.size = size;
        let (w, h) = size;
        if w == 0 || h == 0 {
            self.suspend();
            return Ok(());
        }
        if let Some(renderer) = &mut self.gpu {
            renderer.resize(w, h).map_err(Error::Backend)?;
        } else {
            let renderer = pollster::block_on(graphics.overlay(self.window.clone(), w, h))
                .map_err(Error::Backend)?;
            self.gpu = Some(renderer);
        }
        self.window.request_redraw();
        Ok(())
    }
    pub fn through(&self, enable: bool) -> Result<()> {
        self.window
            .set_cursor_hittest(!enable)
            .map_err(|_| Error::Unsupported)
    }
    pub fn drawable(&self) -> bool {
        !self.occluded && self.gpu.is_some() && super::drawable(&self.window)
    }
    pub fn draw(&mut self, player: &Player, pos: u64, time: f64) -> Result<()> {
        let Some(renderer) = &mut self.gpu else {
            return Ok(());
        };
        let preview = player.ui.overlay_preview();
        let prefs = preview.as_ref();
        let dpi = self.window.scale_factor() as f32;
        renderer.typography().configure_at_scale(prefs.fonts(), dpi);
        let height = overlay::logical_height(prefs);
        if self.height != height {
            self.height = height;
            let _ = self
                .window
                .request_inner_size(LogicalSize::new(self.size.0 as f32 / dpi, height));
        }
        let frame = Frame {
            time,
            pos: player.ui.position(&player.session, pos),
            size: self.size,
            dpi,
        };
        let scene = overlay::scene(&player.session, &player.sheet, prefs, frame);
        renderer
            .draw(&scene, || self.window.pre_present_notify())
            .map_err(Error::Backend)?;
        // A paused Wayland overlay also needs its first frame callback so
        // that the GNOME extension can attach after the surface maps.
        let mapping = cfg!(target_os = "linux") && renderer.presented() == 1;
        self.next = Repaint::animated(player.session.playing, mapping || renderer.needs_frame());
        Ok(())
    }
    pub fn event(&mut self, event: WindowEvent, graphics: &mut Graphics) -> Result<bool> {
        match event {
            WindowEvent::Destroyed | WindowEvent::CloseRequested => return Ok(false),
            WindowEvent::Occluded(value) => self.occluded = value,
            WindowEvent::Resized(s) => self.resize(graphics, (s.width, s.height))?,
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = position;
                if let Some(p) = self.anchor
                    && let Ok(current) = self.window.outer_position()
                {
                    self.window.set_outer_position(PhysicalPosition::new(
                        current.x + (position.x - p.x).round() as i32,
                        current.y + (position.y - p.y).round() as i32,
                    ));
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => return Ok(false),
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state,
                ..
            } => {
                self.anchor = None;
                if state.is_pressed() {
                    // X11 also works with no window manager. Wayland and macOS
                    // require a native interactive drag from the pointer event.
                    if cfg!(target_os = "linux") && self.window.outer_position().is_ok() {
                        self.anchor = Some(self.cursor);
                    } else {
                        self.window.drag_window().map_err(|_| Error::Unsupported)?;
                    }
                }
            }
            WindowEvent::Focused(false) => self.anchor = None,
            _ => (),
        }
        Ok(true)
    }
}

pub struct Host<'a> {
    pub events: &'a ActiveEventLoop,
    pub prefs: &'a Prefs,
    pub graphics: &'a mut Graphics,
    pub target: &'a mut Option<Floating>,
}
impl DesktopOverlayProvider for Host<'_> {
    type Window = WindowId;
    fn open(&mut self, options: OverlayOptions) -> Result<Self::Window> {
        if let Some(overlay) = self.target {
            return Ok(overlay.window.id());
        }
        let height = overlay::logical_height(self.prefs);
        let mut attrs = super::window_attributes()
            .with_title("SpotiLyrics · 桌面歌词")
            .with_active(false)
            .with_decorations(false)
            // Windows uses a composition target or a layered bitmap for
            // alpha. Enabling winit's legacy DWM glass would add a frame.
            .with_transparent(!cfg!(windows))
            .with_resizable(true)
            .with_window_level(if options.topmost {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            })
            .with_inner_size(LogicalSize::new(820., height))
            .with_min_inner_size(LogicalSize::new(230., 48.));
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attrs = attrs.with_name("spotilyrics-overlay", "spotilyrics-overlay");
        }
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attrs = attrs.with_has_shadow(false).with_accepts_first_mouse(true);
        }
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowAttributesExtWindows;
            attrs = attrs
                .with_no_redirection_bitmap(true)
                .with_skip_taskbar(true)
                .with_undecorated_shadow(false);
        }
        if let Some(monitor) = self.events.primary_monitor() {
            let dpi = monitor.scale_factor() as f32;
            let size = monitor.size().to_logical::<f32>(dpi as f64);
            let pos = monitor.position();
            let width = (size.width - 34.).clamp(230., 820.);
            let left = (size.width - width) * 0.5;
            let top = (size.height - height - 83.).max(0.);
            attrs = attrs
                .with_inner_size(LogicalSize::new(width, height))
                .with_position(PhysicalPosition::new(
                    pos.x + (left * dpi).round() as i32,
                    pos.y + (top * dpi).round() as i32,
                ));
        }
        let window = Arc::new(
            self.events
                .create_window(attrs)
                .map_err(|e| Error::Backend(e.to_string()))?,
        );
        let id = window.id();
        let mut floating = Floating {
            next: Repaint::Now,
            occluded: false,
            gpu: None,
            window,
            size: (0, 0),
            height,
            cursor: PhysicalPosition::default(),
            anchor: None,
        };
        floating.resume(self.graphics)?;
        if options.click_through {
            floating.through(true)?;
        }
        *self.target = Some(floating);
        Ok(id)
    }
    fn close(&mut self) {
        if let Some(mut overlay) = self.target.take() {
            overlay.suspend();
        }
    }
}
