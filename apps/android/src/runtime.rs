use ndk::native_window::NativeWindow;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use serde_json::{Value, json};
use spotilyrics_client::{
    media, overlay,
    player::{HostAction, Player},
    prefs::{Change, Settings},
    pulse::Pulse,
    ui::{Backdrop, Frame, Panel, Repaint, Tool},
};
use spotilyrics_platform::{DesktopOverlayProvider, OverlayOptions};
use spotilyrics_platform_android::{Media, Monitor, Overlay, Paths};
use spotilyrics_render::{Graphics, Renderer};
use std::{
    path::PathBuf,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

// The owned ANativeWindow reference is held by wgpu::Surface to the end
// of device polling and swapchain destruction.
struct SurfaceWindow(NativeWindow);
impl HasWindowHandle for SurfaceWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}
impl HasDisplayHandle for SurfaceWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}
struct View {
    gpu: Renderer,
    size: (u32, u32),
    dpi: f32,
    cover_revision: Option<u64>,
    next: Repaint,
}
pub struct Runtime {
    primary: Option<View>,
    floating: Option<View>,
    graphics: Graphics,
    player: Player,
    pulse: Pulse,
    events: Vec<Value>,
    gesture: Option<(f32, f32, bool)>,
    overlay_granted: bool,
    last_height: i32,
    last_blur: Option<i32>,
    media_granted: bool,
    overlay_open: bool,
    started: bool,
    dirty: Option<Arc<AtomicBool>>,
}
fn string(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}
fn flag(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or_default()
}
impl Runtime {
    pub fn new(args: &Value, notify: Option<Weak<dyn Fn() + Send + Sync>>) -> Self {
        spotilyrics_render::set_android_font_locales(&string(args, "locales"));
        let paths = Paths {
            files: string(args, "files").into(),
            temporary: string(args, "cache").into(),
        };
        let (store, prefs) = Settings::new(&paths, flag(args, "offline"));
        let dirty = notify.as_ref().map(|_| Arc::new(AtomicBool::new(true)));
        let mut player = if let (Some(notify), Some(pending)) = (notify, dirty.clone()) {
            Player::with_wake(
                store,
                prefs,
                Arc::new(move || {
                    if !pending.swap(true, Ordering::AcqRel)
                        && let Some(callback) = notify.upgrade()
                    {
                        callback();
                    }
                }),
            )
        } else {
            // Explicit-frame hosts without a callback must keep polling.
            Player::new(store, prefs)
        };
        player.ui.clean = true;
        player.ui.tablet = Some(flag(args, "tablet"));
        if flag(args, "demo")
            && let Ok(demo) = media::demo(None)
        {
            player.preview(demo, flag(args, "paused"), args["position"].as_u64());
        } else {
            player.connect(None, None);
        }
        Self {
            primary: None,
            floating: None,
            graphics: Graphics::default(),
            player,
            pulse: Pulse::default(),
            events: vec![],
            gesture: None,
            overlay_granted: false,
            last_height: 0,
            last_blur: None,
            media_granted: false,
            overlay_open: false,
            started: false,
            dirty,
        }
    }
    fn attach(&mut self, window: Option<NativeWindow>, v: &Value) -> Result<(), String> {
        let floating = flag(v, "overlay");
        let target = if floating {
            &mut self.floating
        } else {
            &mut self.primary
        };
        let size = (
            v["w"].as_u64().unwrap_or_default() as u32,
            v["h"].as_u64().unwrap_or_default() as u32,
        );
        let dpi = (v["density"].as_f64().unwrap_or(1.) as f32).clamp(0.5, 6.);
        if size.0 == 0 || size.1 == 0 {
            *target = None;
            return Ok(());
        }
        if !floating {
            self.player.ui.tablet = Some(flag(v, "tablet"));
            self.player.ui.cancel();
        }
        if let Some(view) = target {
            view.gpu.resize(size.0, size.1)?;
            view.size = size;
            view.dpi = dpi;
        } else {
            let native = SurfaceWindow(window.ok_or("Surface 已失效")?);
            let mut gpu = if floating {
                pollster::block_on(self.graphics.overlay(native, size.0, size.1))?
            } else {
                pollster::block_on(self.graphics.window(native, size.0, size.1))?
            };
            if !floating {
                gpu.artwork(self.player.artwork());
                self.player.cover_changed = false;
            }
            *target = Some(View {
                gpu,
                size,
                dpi,
                cover_revision: None,
                next: Repaint::Now,
            });
        }
        Ok(())
    }
    fn render(&mut self) -> Result<(), String> {
        // Clear before polling. A completion racing this frame must schedule
        // another one even if it arrived just after its channel was drained.
        let dirty = self
            .dirty
            .as_ref()
            .is_none_or(|d| d.swap(false, Ordering::AcqRel));
        self.player.poll();
        self.player.ui.chrome.needs_access = !self.media_granted && !self.player.ui.chrome.preview;
        let pos = self.player.position();
        let time = self.player.time();
        let now = Instant::now();
        let playing = self.player.session.playing;
        if self.started
            && let Some(view) = &mut self.primary
            && (dirty || view.next.due(now))
        {
            if self.player.cover_changed {
                view.gpu.artwork(self.player.artwork());
                self.player.cover_changed = false;
            }
            self.player.ui.image_scale = self.pulse.scale();
            let frame = Frame {
                pos,
                time,
                dpi: view.dpi,
                size: view.size,
            };
            let scene = self.player.ui.frame(
                &self.player.session,
                &self.player.sheet,
                frame,
                view.gpu.typography(),
            );
            view.gpu.draw(&scene, || ())?;
            view.next = self
                .player
                .ui
                .repaint(playing, view.gpu.needs_frame(), time);
        }
        if let Some(view) = &mut self.floating
            && (dirty || view.next.due(now))
        {
            let preview = self.player.ui.overlay_preview();
            let prefs = preview.as_ref();
            view.gpu
                .typography()
                .configure_at_scale(prefs.fonts(), view.dpi);
            if prefs.overlay_artwork && view.cover_revision != Some(self.player.cover_revision) {
                view.gpu.artwork(self.player.artwork());
                view.cover_revision = Some(self.player.cover_revision);
            }
            let radius = if self.player.ui.chrome.backdrop == Backdrop::Radius {
                prefs.backdrop_radius()
            } else {
                0
            };
            if self.last_blur != Some(radius) {
                self.events
                    .push(json!({"op":"overlayBlur","radius":radius}));
                self.last_blur = Some(radius);
            }
            let height = overlay::logical_height(prefs) as i32;
            if height != self.last_height {
                self.events
                    .push(json!({"op":"overlaySize","height":height}));
                self.last_height = height;
            }
            let frame = Frame {
                pos: self.player.ui.position(&self.player.session, pos),
                time,
                size: view.size,
                dpi: view.dpi,
            };
            let scene = overlay::scene(&self.player.session, &self.player.sheet, prefs, frame);
            view.gpu.draw(&scene, || ())?;
            view.next = Repaint::animated(playing, view.gpu.needs_frame());
        }
        if self.dirty.is_some() {
            let next = self
                .primary
                .iter()
                .filter(|_| self.started)
                .chain(&self.floating)
                .map(|v| v.next)
                .min()
                .unwrap_or(Repaint::Idle);
            let delay = match next {
                Repaint::Now => return Ok(()),
                Repaint::At(at) => at.saturating_duration_since(Instant::now()).as_millis() as i64,
                Repaint::Idle => -1,
            };
            self.events.push(json!({"op":"idle", "delay":delay}));
        }
        Ok(())
    }
    fn toggle_overlay(&mut self, enable: bool) {
        let through = self.player.ui.prefs.overlay_click_through;
        let mut port = Overlay {
            granted: self.overlay_granted,
            events: &mut self.events,
        };
        if enable {
            if port
                .open(OverlayOptions {
                    topmost: true,
                    click_through: through,
                })
                .is_err()
            {
                self.events.push(json!({"op":"overlayPermission"}));
            }
        } else {
            port.close();
        }
    }
    fn tool(&mut self, t: Tool) {
        if let Tool::Focus(i) = t {
            let fields = &self.player.ui.chrome.query;
            self.events
                .push(json!({"op":"edit","index":i,"title":fields[0],"artist":fields[1]}));
        }
        match self.player.tool(t) {
            Some(HostAction::Open) => self
                .events
                .push(json!({"op":"file","epoch":self.player.track_epoch()})),
            Some(HostAction::MediaAccess) => self.events.push(json!({"op":"mediaPermission"})),
            Some(HostAction::Fullscreen) => {
                self.player.ui.clean = true;
                self.player.ui.chrome.fullscreen = !self.player.ui.chrome.fullscreen;
                self.events
                    .push(json!({"op":"fullscreen","enabled":self.player.ui.chrome.fullscreen}));
            }
            Some(HostAction::Overlay) => self.toggle_overlay(!self.overlay_open),
            Some(HostAction::ClickThrough(through)) => {
                self.events.push(json!({"op":"through","enabled":through}))
            }
            Some(HostAction::Bass(enable)) => {
                if !enable {
                    self.pulse.stop();
                }
                self.events.push(json!({"op":"capture","enabled":enable}));
            }
            None => (),
        }
    }
    fn touch(&mut self, v: &Value) {
        let y = v["y"].as_f64().unwrap_or_default() as f32;
        let x = v["x"].as_f64().unwrap_or_default() as f32;
        let ui = &mut self.player.ui;
        ui.pointer = (x, y);
        match v["action"].as_u64() {
            Some(0) => {
                ui.down();
                self.gesture = Some((y, y, false));
            }
            Some(2) => {
                if let Some((start, last, scroll)) = self.gesture
                    && !ui.is_dragging_control()
                    && (scroll
                        || (y - start).abs() > 8. * self.primary.as_ref().map_or(1., |v| v.dpi))
                {
                    ui.scroll(y - last, self.player.start.elapsed().as_secs_f64());
                    self.gesture = Some((start, y, true));
                }
            }
            Some(1) => {
                if self.gesture.take().is_none() {
                    return;
                }
                let cmd = ui.up(self.player.session.track.duration);
                let tool = ui.pending.take();
                ui.pointer = (-1., -1.);
                if let Some(cmd) = cmd {
                    self.player.action(cmd);
                }
                if let Some(t) = tool {
                    self.tool(t);
                }
            }
            _ => {
                ui.cancel();
                self.gesture = None;
            }
        }
    }
    pub fn handle(&mut self, v: &Value, window: Option<NativeWindow>) -> Result<(), String> {
        if v["type"] != "frame"
            && let Some(dirty) = &self.dirty
        {
            dirty.store(true, Ordering::Release);
        }
        match v["type"].as_str().unwrap_or_default() {
            "attach" => self.attach(window, v)?,
            "detach" => {
                if flag(v, "overlay") {
                    self.floating = None;
                } else {
                    self.primary = None;
                    self.player.ui.cancel();
                    self.gesture = None;
                }
            }
            "frame" => self.render()?,
            "touch" => self.touch(v),
            "insets" => {
                self.player.ui.insets = ["top", "bottom"]
                    .map(|k| v[k].as_f64().unwrap_or_default().clamp(0., 256.) as f32)
            }
            "active" => self.started = flag(v, "value"),
            "permissions" => {
                self.media_granted = flag(v, "media");
                self.overlay_granted = flag(v, "overlay");
                if flag(v, "request") && self.overlay_granted {
                    self.toggle_overlay(true);
                }
                if !self.overlay_granted && self.overlay_open {
                    self.toggle_overlay(false);
                }
            }
            "backdrop" => {
                self.player.ui.chrome.backdrop = if flag(v, "enabled") {
                    Backdrop::Radius
                } else {
                    Backdrop::Unavailable
                };
            }
            "overlay" => {
                self.overlay_open = flag(v, "open");
                self.player.ui.chrome.overlay = self.overlay_open;
                self.last_height = 0;
                self.last_blur = None;
            }
            "capturing" => {
                let enabled = flag(v, "enabled");
                if enabled {
                    self.pulse
                        .start(Box::<Monitor>::default())
                        .map_err(|e| format!("{e:?}"))?;
                } else {
                    self.pulse.stop();
                }
                if enabled != self.player.ui.prefs.bass {
                    let _ = self.player.tool(Tool::Set(Change::Bass));
                }
            }
            "import" => {
                let path = PathBuf::from(string(v, "path"));
                if v["epoch"].as_u64() == Some(self.player.track_epoch()) {
                    self.player.import(path);
                } else {
                    self.player.ui.chrome.message("曲目已经切换，请重新选择");
                }
            }
            "edit" => {
                self.player.ui.chrome.query = [string(v, "title"), string(v, "artist")];
                self.player.ui.chrome.select_all = false;
                self.tool(Tool::Search);
            }
            "back" => {
                if self.player.ui.chrome.panel != Panel::Closed {
                    self.tool(Tool::Panel(Panel::Closed));
                } else if !self.player.ui.clean {
                    self.player.ui.clean = true;
                } else if self.player.ui.chrome.fullscreen {
                    self.player.ui.chrome.fullscreen = false;
                    self.events.push(json!({"op":"fullscreen","enabled":false}));
                } else {
                    self.events.push(json!({"op":"leave"}));
                }
            }
            "message" => self.player.ui.chrome.message(string(v, "text")),
            _ => return Err("未知界面事件".into()),
        }
        Ok(())
    }
    pub fn drain(&mut self) -> Vec<Value> {
        self.events.extend(Media::commands());
        std::mem::take(&mut self.events)
    }
}
