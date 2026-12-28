mod backdrop;
mod float;
mod output;
mod picker;
use picker::Picker;
use spotilyrics_client::{
    media,
    player::{HostAction, Player},
    prefs::{Change, Prefs, Settings},
    ui::{Frame, Panel, Repaint, Tool},
};
use spotilyrics_core::Intent;
use spotilyrics_platform::{DesktopOverlayProvider, OverlayOptions};
use spotilyrics_render::{Graphics, Renderer};
use std::{path::PathBuf, sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition, PhysicalSize},
    event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    platform::run_on_demand::EventLoopExtRunOnDemand,
    window::{CursorIcon, Fullscreen, Window, WindowId},
};

const HELP: &str = "SpotiLyrics
  spotilyrics                          自动跟随本机播放器
  spotilyrics --version                显示构建版本及系统
  spotilyrics --list                   列出本机媒体会话
  spotilyrics --fonts                  检查各字重实际使用的字体
  spotilyrics --diagnostics            报告版本、字体、会话能力，不打印歌曲信息
  spotilyrics --player vlc [--lyrics 路径]  指定播放器或完整服务名
  spotilyrics --demo [--paused] [--position-ms 毫秒]  静音演示
  spotilyrics --lyrics 路径              按歌词时间轴静音预览
  --offline   禁用歌词和封面联网请求    --desktop   同时打开桌面歌词
  --mobile    隐藏桌面工具栏，保留移动版布局
空格 播停   ←/→ 跳转 5 秒   N/P 下首/上首   S 随机   R 循环
T 译文   [ / ] 歌词提前量   D 桌面歌词   Shift+D 演示/自动
Ctrl+O 导入   Ctrl+F 手动匹配   Ctrl+R 重新匹配   Ctrl+, 歌词设置
F11 全屏   H 工具栏   Esc 返回或退出
可拖入本地歌词，点击歌词跳转，点击封面播停或横划切歌。播放仅控制本机会话。";

fn window_attributes() -> winit::window::WindowAttributes {
    let attrs = Window::default_attributes();
    // Both Linux backends use the same application name field. Do not
    // inherit the legacy alias from argv[0] or the launching terminal.
    #[cfg(target_os = "linux")]
    let attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(
        attrs,
        "spotilyrics",
        "spotilyrics",
    );
    attrs
}

// WM_SIZE may keep a nonzero client rectangle for a minimized HWND.
// Do not drive visible lyrics from a window that Windows won't repaint.
fn drawable(window: &Window) -> bool {
    !cfg!(windows) || window.is_minimized() != Some(true)
}

struct App {
    wake: spotilyrics_client::Wake,
    next: Repaint,
    occluded: bool,
    // Drop consumers and wait for their queues while display handles are valid.
    gpu: Option<Renderer>,
    overlay: Option<float::Floating>,
    backdrop: backdrop::Controller,
    graphics: Graphics,
    window: Option<Arc<Window>>,
    player: Player,
    pulse: output::Output,
    picker: Option<Picker>,
    modifiers: ModifiersState,
    touch: Option<(u64, f32, f32, bool)>,
    size: (u32, u32),
    desktop: bool,
    error: Option<String>,
    #[cfg(feature = "lifecycle-test")]
    frames: u32,
    #[cfg(feature = "lifecycle-test")]
    overlay_test: Option<OverlayTest>,
}
impl App {
    fn invalidate(&mut self) {
        self.next = Repaint::Now;
        if let Some(overlay) = &mut self.overlay {
            overlay.next = Repaint::Now;
        }
    }
    fn shutdown(&mut self) {
        self.player.ui.cancel();
        self.gpu = None;
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.suspend();
        }
        self.graphics = Graphics::default();
        self.overlay = None;
        self.window = None;
        self.pulse.stop();
    }
    fn exit(&mut self, events: &ActiveEventLoop) {
        self.shutdown();
        events.exit();
    }
    fn fail(&mut self, events: &ActiveEventLoop, e: String) {
        self.error = Some(e);
        self.exit(events);
    }
    fn resize(&mut self, size: (u32, u32)) -> Result<(), String> {
        self.player.ui.cancel();
        self.size = size;
        let (w, h) = size;
        if w == 0 || h == 0 {
            self.gpu = None;
            return Ok(());
        }
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.resize(w, h)?;
        } else if let Some(window) = self.window.as_ref() {
            let mut gpu = pollster::block_on(self.graphics.window(window.clone(), w, h))?;
            gpu.artwork(self.player.artwork());
            self.player.cover_changed = false;
            self.gpu = Some(gpu);
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
        Ok(())
    }
    fn overlay(&mut self, events: &ActiveEventLoop, enable: bool) {
        self.invalidate();
        let options = OverlayOptions {
            click_through: self.player.ui.prefs.overlay_click_through,
            topmost: true,
        };
        let mut host = float::Host {
            events,
            prefs: &self.player.ui.prefs,
            target: &mut self.overlay,
            graphics: &mut self.graphics,
        };
        if !enable {
            host.close();
            // The main surface can be minimized. Stop any pending attempts
            // to attach the old backdrop without waiting for another frame.
            self.backdrop.update(None, 0);
        } else if let Err(e) = host.open(options) {
            self.player
                .ui
                .chrome
                .message(format!("桌面歌词不可用 {e:?}"));
        }
        self.player.ui.chrome.overlay = self.overlay.is_some();
        self.desktop = self.overlay.is_some();
    }
    fn audio(&mut self, enable: bool) {
        if !enable {
            self.pulse.stop();
            return;
        }
        #[cfg(target_os = "linux")]
        let backend = spotilyrics_platform_linux::Monitor::default();
        #[cfg(target_os = "windows")]
        let backend = spotilyrics_platform_windows::Monitor::default();
        #[cfg(target_os = "macos")]
        let backend = spotilyrics_platform_macos::Monitor::default();
        self.pulse.start(Box::new(backend), self.wake.clone());
    }
    fn poll_audio(&mut self) {
        if let Err(e) = self.pulse.poll() {
            if self.player.ui.prefs.bass {
                let _ = self.player.tool(Tool::Set(Change::Bass));
            }
            self.player
                .ui
                .chrome
                .message(format!("无法监听系统输出 {e:?}"));
        }
        self.player.ui.image_scale = self.pulse.scale();
    }
    fn tool(&mut self, events: &ActiveEventLoop, tool: Tool) {
        match self.player.tool(tool) {
            Some(HostAction::MediaAccess) => self
                .player
                .ui
                .chrome
                .message("请在系统隐私设置中允许媒体访问"),
            Some(HostAction::Fullscreen) => {
                if let Some(window) = &self.window {
                    let enable = window.fullscreen().is_none();
                    window.set_fullscreen(enable.then_some(Fullscreen::Borderless(None)));
                    self.player.ui.chrome.fullscreen = enable;
                }
            }
            Some(HostAction::Overlay) => self.overlay(events, self.overlay.is_none()),
            Some(HostAction::ClickThrough(enable)) => {
                if let Some(overlay) = &self.overlay
                    && overlay.through(enable).is_err()
                {
                    self.player.ui.chrome.message("当前窗口系统不支持鼠标穿透");
                    if enable {
                        let _ = self.player.tool(Tool::Set(Change::ClickThrough));
                    }
                }
            }
            Some(HostAction::Bass(enable)) => self.audio(enable),
            Some(HostAction::Open) => {
                if self.picker.is_none() {
                    self.picker = Some(Picker::start(self.player.track_epoch(), self.wake.clone()));
                }
            }
            None => (),
        }
        if let Some(w) = &self.window {
            w.set_ime_allowed(self.player.ui.chrome.editing());
        }
    }
    fn poll(&mut self, drawing_overlay: bool) {
        self.player.poll();
        // A main-window redraw may precede the first Wayland frame callback.
        // Only the floating surface knows that its first buffer was mapped.
        if !cfg!(target_os = "linux") || drawing_overlay || self.overlay.is_none() {
            let radius = self.player.ui.overlay_preview().overlay_blur;
            let capability = self.backdrop.update(self.overlay.as_mut(), radius);
            if self.player.ui.chrome.backdrop != capability {
                self.player.ui.chrome.backdrop = capability;
                // The paused settings panel might already have rendered on
                // the main callback before the compositor became available.
                self.next = Repaint::Now;
            }
        }
        if let Some((epoch, path)) = Picker::take(&mut self.picker) {
            if epoch == self.player.track_epoch() {
                self.player.import(path);
            } else {
                self.player.ui.chrome.message("曲目已切换，请重新选择歌词");
            }
        }
        self.poll_audio();
    }
    fn main_drawable(&self) -> bool {
        !self.occluded && self.gpu.is_some() && self.window.as_ref().is_some_and(|w| drawable(w))
    }
    fn redraw(&mut self, events: &ActiveEventLoop, floating: bool) {
        // On Windows, winit interrupts its PeekMessage loop after each
        // WM_PAINT. Re-invalidating both HWNDs in AboutToWait lets the
        // topmost overlay win forever. Whichever HWND wakes us, submit the
        // visible pair at one playback timestamp. On other systems each
        // compositor callback belongs to its own surface (notably Wayland).
        let now = Instant::now();
        let main = (!floating || cfg!(windows) && self.next.due(now)) && self.main_drawable();
        let overlay = self
            .overlay
            .as_ref()
            .is_some_and(|o| (floating || cfg!(windows) && o.next.due(now)) && o.drawable());
        if !main && !overlay {
            return;
        }
        self.poll(overlay);
        let (pos, time) = (self.player.position(), self.player.time());
        if main && let Err(e) = self.draw(pos, time) {
            return self.fail(events, e);
        }
        if overlay
            && let Some(view) = &mut self.overlay
            && let Err(e) = view.draw(&self.player, pos, time)
        {
            self.player
                .ui
                .chrome
                .message(format!("桌面歌词已关闭 {e:?}"));
            self.overlay(events, false);
        }
        #[cfg(windows)]
        if overlay && !main {
            // The overlay has no swapchain of its own. While the main
            // window is minimized, pace its updates with the desktop compositor.
            // SAFETY: DwmFlush takes no handles and runs on the GUI thread.
            let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
        }
        #[cfg(feature = "lifecycle-test")]
        if self.overlay_test.is_some() {
            if overlay {
                assert!(self.overlay.is_some(), "overlay failed");
            }
            self.test_overlay(events, overlay);
        }
    }
    fn draw(&mut self, pos: u64, time: f64) -> Result<(), String> {
        let (Some(gpu), Some(w)) = (&mut self.gpu, &self.window) else {
            return Ok(());
        };
        if self.player.cover_changed {
            gpu.artwork(self.player.artwork());
            self.player.cover_changed = false;
        }
        let frame = Frame {
            pos,
            time,
            size: self.size,
            dpi: w.scale_factor() as f32,
        };
        let scene = self.player.ui.frame(
            &self.player.session,
            &self.player.sheet,
            frame,
            gpu.typography(),
        );
        if self.player.ui.chrome.editing() {
            let r = self.player.ui.chrome.input_rect;
            w.set_ime_cursor_area(PhysicalPosition::new(r.x, r.y), PhysicalSize::new(r.w, r.h));
        }
        gpu.draw(&scene, || w.pre_present_notify())?;
        self.next = self
            .player
            .ui
            .repaint(self.player.session.playing, gpu.needs_frame(), time);
        Ok(())
    }
    fn pointer_up(&mut self, events: &ActiveEventLoop) {
        if let Some(i) = self.player.ui.up(self.player.session.track.duration) {
            self.player.action(i);
        }
        if let Some(cmd) = self.player.ui.pending.take() {
            self.tool(events, cmd);
        }
    }
    fn keyboard(&mut self, events: &ActiveEventLoop, key: KeyEvent) {
        let PhysicalKey::Code(code) = key.physical_key else {
            return;
        };
        let ctrl = self.modifiers.control_key() || self.modifiers.super_key();
        if code == KeyCode::Escape {
            if key.repeat {
                return;
            }
            if self.player.ui.chrome.panel != Panel::Closed {
                self.tool(events, Tool::Panel(Panel::Closed));
            } else if self.player.ui.chrome.fullscreen {
                self.tool(events, Tool::Fullscreen);
            } else {
                self.exit(events);
            }
            return;
        }
        if self.player.ui.chrome.editing() {
            match code {
                KeyCode::Enter | KeyCode::NumpadEnter
                    if self.player.ui.chrome.preedit.is_empty() =>
                {
                    self.tool(events, Tool::Search)
                }
                KeyCode::Tab => self.tool(events, Tool::Focus(1 - self.player.ui.chrome.focus)),
                KeyCode::Backspace | KeyCode::Delete => self.player.ui.chrome.erase(),
                KeyCode::KeyA if ctrl => self.player.ui.chrome.select_all = true,
                KeyCode::PageDown => self.tool(events, Tool::Page(1)),
                KeyCode::PageUp => self.tool(events, Tool::Page(-1)),
                _ if !ctrl => {
                    if let Some(s) = key.text
                        && !s.chars().any(char::is_control)
                    {
                        self.player.ui.chrome.edit(&s)
                    }
                }
                _ => (),
            }
            return;
        }
        if key.repeat
            && !matches!(
                code,
                KeyCode::ArrowLeft
                    | KeyCode::ArrowRight
                    | KeyCode::BracketLeft
                    | KeyCode::BracketRight
            )
        {
            return;
        }
        let p = &mut self.player;
        match code {
            KeyCode::KeyO if ctrl => self.tool(events, Tool::Open),
            KeyCode::KeyR if ctrl => self.tool(events, Tool::Refresh),
            KeyCode::KeyF if ctrl => self.tool(events, Tool::Panel(Panel::Search)),
            KeyCode::Comma if ctrl => self.tool(events, Tool::Panel(Panel::Settings)),
            KeyCode::KeyH => p.ui.clean = !p.ui.clean,
            KeyCode::Space => p.action(Intent::Toggle),
            KeyCode::KeyN => p.action(Intent::Next),
            KeyCode::KeyP => p.action(Intent::Previous),
            KeyCode::KeyS => p.action(Intent::Shuffle),
            KeyCode::KeyR => p.action(Intent::Repeat),
            KeyCode::ArrowRight => p.action(Intent::Seek(p.position().saturating_add(5000))),
            KeyCode::ArrowLeft => p.action(Intent::Seek(p.position().saturating_sub(5000))),
            KeyCode::KeyT => self.tool(events, Tool::Set(Change::Translation)),
            KeyCode::KeyD if self.modifiers.shift_key() => {
                let action = if p.ui.chrome.preview {
                    Tool::Auto
                } else {
                    Tool::Demo
                };
                self.tool(events, action);
            }
            KeyCode::KeyD => self.tool(events, Tool::Desktop),
            KeyCode::BracketLeft => self.tool(events, Tool::Set(Change::Offset(-100))),
            KeyCode::BracketRight => self.tool(events, Tool::Set(Change::Offset(100))),
            KeyCode::F11 => self.tool(events, Tool::Fullscreen),
            _ => (),
        }
    }
}
#[cfg(feature = "lifecycle-test")]
struct OverlayTest {
    round: u32,
    last_present: u64,
    #[cfg(windows)]
    main_at_open: u64,
    frames: u32,
    count: u32,
}

#[cfg(feature = "lifecycle-test")]
impl App {
    // Use real surfaces and compositor callbacks. Count frames on the overlay
    // while open, since a compositor can stop the covered main surface.
    fn test_overlay(&mut self, events: &ActiveEventLoop, floating: bool) {
        if self.overlay.is_some() != floating {
            return;
        }
        let Some(run) = self.overlay_test.as_mut() else {
            return;
        };
        let serial = if let Some(view) = self.overlay.as_ref() {
            view.presented()
        } else {
            self.gpu.as_ref().map_or(0, Renderer::presented)
        };
        if serial == run.last_present || serial == 0 {
            return;
        }
        run.last_present = serial;
        run.frames += 1;
        if run.frames < 4 {
            return;
        }
        run.frames = 0;
        run.last_present = 0;
        if floating {
            #[cfg(windows)]
            {
                let frames = self.gpu.as_ref().unwrap().presented() - run.main_at_open;
                assert!(frames >= 2, "the topmost window starved the main HWND");
                eprintln!("dual presentation: main={frames}, overlay={serial}");
            }
            run.round += 1;
            eprintln!("closing overlay {}", run.round);
            if run.round % 3 == 0 {
                self.tool(events, Tool::Desktop);
            } else {
                let id = self.overlay.as_ref().unwrap().window.id();
                self.window_event(events, id, WindowEvent::CloseRequested);
            }
            assert!(self.overlay.is_none());
        } else if run.round == run.count {
            eprintln!("main still presenting after {} overlays", run.round);
            self.exit(events);
        } else {
            #[cfg(windows)]
            {
                run.main_at_open = serial;
            }
            self.tool(events, Tool::Desktop);
            assert!(self.overlay.is_some(), "failed to open overlay");
        }
    }
}

impl ApplicationHandler for App {
    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        self.invalidate();
    }
    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.invalidate();
        if self.window.is_none() {
            let icon = winit::window::Icon::from_rgba(
                spotilyrics_client::art::icon(96).into_raw(),
                96,
                96,
            )
            .ok();
            let attrs = window_attributes()
                .with_window_icon(icon)
                .with_title("SpotiLyrics")
                .with_inner_size(LogicalSize::new(1100, 730))
                .with_min_inner_size(LogicalSize::new(360, 400));
            #[cfg(feature = "lifecycle-test")]
            let attrs = if self.overlay_test.is_some() {
                attrs.with_active(false)
            } else {
                attrs
            };
            match events.create_window(attrs) {
                Ok(window) => self.window = Some(Arc::new(window)),
                Err(e) => return self.fail(events, e.to_string()),
            }
            self.player.restart_clock();
        }
        let s = self.window.as_ref().unwrap().inner_size();
        if let Err(e) = self.resize((s.width, s.height)) {
            return self.fail(events, e);
        }
        if let Some(overlay) = &mut self.overlay {
            if overlay.resume(&mut self.graphics).is_err() {
                self.overlay(events, false);
            }
        } else if self.desktop {
            self.overlay(events, true);
        }
        self.audio(self.player.ui.prefs.bass);
    }
    fn suspended(&mut self, _: &ActiveEventLoop) {
        self.gpu = None;
        if let Some(overlay) = &mut self.overlay {
            overlay.suspend();
        }
        self.pulse.stop();
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.shutdown();
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        let mut deadline = Repaint::Idle;
        let mut schedule = |window: &Window, next: Repaint| {
            if next.due(now) {
                window.request_redraw();
                true
            } else {
                deadline = deadline.min(next);
                false
            }
        };
        let mut paired = false;
        if let Some(window) = &self.window
            && self.main_drawable()
        {
            // One WM_PAINT paces the pair. A minimized/suspended main
            // yields immediately to the always-on-top HWND.
            paired = schedule(window, self.next) && cfg!(windows);
        }
        if !paired
            && let Some(overlay) = &self.overlay
            && overlay.drawable()
        {
            schedule(&overlay.window, overlay.next);
        }
        events.set_control_flow(match deadline {
            Repaint::At(at) => ControlFlow::WaitUntil(at),
            _ => ControlFlow::Wait,
        });
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if matches!(
            event,
            WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::Occluded(_)
                | WindowEvent::Focused(_)
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::Ime(_)
                | WindowEvent::DroppedFile(_)
                | WindowEvent::MouseInput { .. }
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::CursorMoved { .. }
                | WindowEvent::Touch(_)
                | WindowEvent::MouseWheel { .. }
        ) {
            self.invalidate();
        }
        if self.overlay.as_ref().is_some_and(|o| o.window.id() == id) {
            if matches!(event, WindowEvent::RedrawRequested) {
                return self.redraw(events, true);
            }
            if let WindowEvent::KeyboardInput { event: key, .. } = &event
                && key.state.is_pressed()
            {
                if matches!(
                    key.physical_key,
                    PhysicalKey::Code(KeyCode::Escape | KeyCode::KeyD)
                ) {
                    self.overlay(events, false);
                } else {
                    self.keyboard(events, key.clone());
                }
                return;
            }
            if let Some(overlay) = &mut self.overlay {
                match overlay.event(event, &mut self.graphics) {
                    Ok(true) => (),
                    result => {
                        if let Err(e) = result {
                            self.player
                                .ui
                                .chrome
                                .message(format!("桌面歌词已关闭 {e:?}"));
                        }
                        self.overlay(events, false);
                    }
                }
            }
            return;
        }
        if self.window.as_ref().is_none_or(|w| w.id() != id) {
            return;
        }
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => self.exit(events),
            WindowEvent::Occluded(hidden) => self.occluded = hidden,
            WindowEvent::Resized(size) => {
                if let Err(e) = self.resize((size.width, size.height)) {
                    self.fail(events, e);
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw(events, false);
                #[cfg(feature = "lifecycle-test")]
                if self.gpu.is_some() && std::env::var_os("SPOTILYRICS_LIFECYCLE_TEST").is_some() {
                    self.frames += 1;
                    if self.frames == 4 {
                        let size = self.size;
                        self.resize((0, 0)).expect("zero-size suspension");
                        assert!(self.gpu.is_none() && self.window.is_some());
                        self.resize(size).expect("restore");
                    }
                    if self.frames == 9 {
                        self.exit(events)
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.keyboard(events, event)
            }
            WindowEvent::ModifiersChanged(state) => self.modifiers = state.state(),
            WindowEvent::Ime(Ime::Commit(s)) => self.player.ui.chrome.edit(&s),
            WindowEvent::Ime(Ime::Preedit(s, _)) => self.player.ui.chrome.preedit = s,
            WindowEvent::DroppedFile(path) => self.player.import(path),
            WindowEvent::Focused(false) => {
                self.player.ui.cancel();
                self.touch = None;
                self.modifiers = ModifiersState::empty();
            }
            WindowEvent::CursorLeft { .. } => {
                if !self.player.ui.is_dragging_control() {
                    self.player.ui.pointer = (-1., -1.);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.player.ui.pointer = (position.x as f32, position.y as f32);
                let cursor = if self.player.ui.hovering() {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Default
                };
                if let Some(w) = &self.window {
                    w.set_cursor(cursor);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dpi = self.window.as_ref().map_or(1., |w| w.scale_factor() as f32);
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, rows) => rows * 56. * dpi,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                self.player.ui.scroll(dy, self.player.time());
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => self.player.ui.down(),
                ElementState::Released => self.pointer_up(events),
            },
            WindowEvent::Touch(touch) => {
                let (x, y) = (touch.location.x as f32, touch.location.y as f32);
                if self.touch.is_some_and(|(id, ..)| id != touch.id) {
                    return;
                }
                self.player.ui.pointer = (x, y);
                match touch.phase {
                    TouchPhase::Started => {
                        self.touch = Some((touch.id, y, y, false));
                        self.player.ui.down();
                    }
                    TouchPhase::Moved => {
                        if let Some((id, start, last, moved)) = self.touch
                            && !self.player.ui.is_dragging_control()
                            && (moved || (y - start).abs() > 7.)
                        {
                            self.player.ui.scroll(y - last, self.player.time());
                            self.touch = Some((id, start, y, true));
                        }
                    }
                    TouchPhase::Ended => {
                        self.touch = None;
                        self.pointer_up(events);
                    }
                    TouchPhase::Cancelled => {
                        self.touch = None;
                        self.player.ui.cancel();
                    }
                }
            }
            _ => (),
        }
    }
}

fn settings(offline: bool) -> (Settings, Prefs) {
    #[cfg(target_os = "linux")]
    let paths = spotilyrics_platform_linux::XdgPaths;
    #[cfg(target_os = "windows")]
    let paths = spotilyrics_platform_windows::Paths;
    #[cfg(target_os = "macos")]
    let paths = spotilyrics_platform_macos::Paths;
    Settings::new(&paths, offline)
}
fn version() -> String {
    format!(
        "SpotiLyrics {} {} ({}-{})",
        env!("CARGO_PKG_VERSION"),
        option_env!("SPOTILYRICS_BUILD_ID").unwrap_or("local"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}
// Consumers such as head can close the pipe after the first line.
fn report(lines: impl IntoIterator<Item = impl std::fmt::Display>) -> Result<(), String> {
    use std::io::{self, Write};
    let mut out = io::stdout().lock();
    for line in lines {
        if let Err(err) = writeln!(out, "{line}") {
            return if err.kind() == io::ErrorKind::BrokenPipe {
                Ok(())
            } else {
                Err(err.to_string())
            };
        }
    }
    Ok(())
}
pub fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut demo, mut player, mut lyrics) = (false, None, None);
    let mut initial_ms = None;
    let mut paused = false;
    let (mut offline, mut desktop, mut mobile) = (false, false, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return report([HELP]),
            "--version" | "-V" => return report([version()]),
            "--fonts" | "--diagnostics" => {
                let (_, prefs) = settings(true);
                let mut fonts = spotilyrics_render::Typography::default();
                fonts.configure(prefs.fonts());
                let mut rows = fonts.diagnostics();
                if arg == "--diagnostics" {
                    rows.insert(0, version());
                    rows.extend(media::diagnostics()?);
                }
                return report(rows);
            }
            "--list" => return report(media::list()?),
            "--player" => player = Some(args.next().ok_or("--player 需要播放器名称")?),
            "--lyrics" => {
                lyrics = Some(PathBuf::from(
                    args.next().ok_or("--lyrics 需要歌词文件路径")?,
                ))
            }
            "--demo" => demo = true,
            "--paused" => paused = true,
            "--position-ms" => {
                initial_ms = Some(
                    args.next()
                        .ok_or("--position-ms 需要毫秒数")?
                        .parse::<u64>()
                        .map_err(|_| "起始进度无效")?,
                )
            }
            "--offline" => offline = true,
            "--desktop" => desktop = true,
            "--mobile" => mobile = true,
            _ => return Err(format!("未知参数 {arg}\n{HELP}")),
        }
    }
    if demo && player.is_some() {
        return Err("--demo 与 --player 不能同时使用".into());
    }
    let mut event_loop = EventLoop::new().map_err(|e| e.to_string())?;

    let (store, prefs) = settings(offline);
    let proxy = event_loop.create_proxy();
    let wake: spotilyrics_client::Wake = Arc::new(move || {
        let _ = proxy.send_event(());
    });
    let mut controller = Player::with_wake(store, prefs, wake.clone());
    controller.ui.clean = mobile;
    if demo || (lyrics.is_some() && player.is_none()) {
        controller.preview(media::demo(lyrics.as_deref())?, paused, initial_ms);
    } else {
        if paused || initial_ms.is_some() {
            return Err("指定初始进度和暂停仅适用于 --demo 或 --lyrics 本地预览".into());
        }
        let fixed = lyrics.as_deref().map(media::read).transpose()?;
        controller.connect(player, fixed);
    }
    let mut app = App {
        next: Repaint::Now,
        occluded: false,
        wake: wake.clone(),
        gpu: None,
        overlay: None,
        backdrop: backdrop::Controller::new(wake),
        graphics: Graphics::default(),
        window: None,
        player: controller,
        pulse: output::Output::default(),
        picker: None,
        modifiers: ModifiersState::empty(),
        touch: None,
        size: (0, 0),
        desktop,
        error: None,
        #[cfg(feature = "lifecycle-test")]
        frames: 0,
        #[cfg(feature = "lifecycle-test")]
        overlay_test: std::env::var("SPOTILYRICS_OVERLAY_TEST")
            .ok()
            .map(|n| OverlayTest {
                frames: 0,
                round: 0,
                last_present: 0,
                #[cfg(windows)]
                main_at_open: 0,
                count: n.parse().expect("overlay cycles"),
            }),
    };
    // run_app consumes the event loop. Keeping it here also covers errors that
    // bypass the normal Exiting callback (in particular EGL on Wayland).
    let result = event_loop.run_app_on_demand(&mut app);
    app.shutdown();
    result.map_err(|e| e.to_string())?;
    app.error.map_or(Ok(()), Err)
}
