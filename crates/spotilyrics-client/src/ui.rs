//! Frame construction and input hit testing share the same physical coordinates.
mod chrome;
mod palette;
use crate::prefs::Prefs;
use chrome::Slider;
pub use chrome::{Backdrop, Chrome, Panel, Tool};
use spotilyrics_anim::{Layout, Spring, words::PreparedSheet};
use spotilyrics_core::{Intent, Repeat, Session};
use spotilyrics_render::metrics::Geometry;
use spotilyrics_render::{
    Label, Paint, Rect, Role, Scene, Typography,
    lyrics::{LyricsStyle, LyricsView, Viewport},
};
use std::time::{Duration, Instant};

/// Hosts keep separate deadlines for the player and the floating surface.
/// Earlier work sorts first. A deadline never slides on unrelated OS events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Repaint {
    #[default]
    Now,
    At(Instant),
    Idle,
}
impl Repaint {
    pub fn after(delay: Duration) -> Self {
        if delay.is_zero() {
            Self::Now
        } else {
            Self::At(Instant::now() + delay)
        }
    }
    pub fn due(self, now: Instant) -> bool {
        self <= Self::At(now)
    }
    pub fn animated(playing: bool, render_pending: bool) -> Self {
        if playing || render_pending {
            Self::Now
        } else {
            Self::Idle
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Cover,
    Bar,
    Action(Intent),
    Tool(Tool),
    Slider(Slider),
    Palette(palette::Action),
}
impl Target {
    fn contains(self, rect: Rect, (x, y): (f32, f32)) -> bool {
        if self == Self::Palette(palette::Action::Wheel) {
            let radius = rect.w * 0.5;
            (x - rect.x - radius).hypot(y - rect.y - radius) <= radius
        } else {
            rect.contains(x, y)
        }
    }
}
#[derive(Clone, Copy)]
struct Press {
    target: Target,
    rect: Rect,
    x: f32,
    y: f32,
    time: Instant,
}
pub struct Frame {
    pub pos: u64,
    pub time: f64,
    pub size: (u32, u32),
    pub dpi: f32,
}
#[derive(Default)]
pub struct Ui {
    pub pointer: (f32, f32),
    hits: Vec<(Rect, Target)>,
    press: Option<Press>,
    palette: Option<palette::Editor>,
    release: Option<(Target, Instant, f32)>,
    lyrics: LyricsView,
    pub prefs: Prefs,
    pub chrome: Chrome,
    pub pending: Option<Tool>,
    pub lyric_area: Rect,
    pub image_scale: f32,
    pub tablet: Option<bool>,
    pub insets: [f32; 2],
    scroll_total: f32,
    pub clean: bool,
}
fn stamp(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}
fn fraction(x: f32, rect: Rect, duration: u64) -> u64 {
    (((x - rect.x) / rect.w).clamp(0., 1.) as f64 * duration as f64).round() as u64
}
impl Ui {
    pub fn repaint(&self, playing: bool, render_pending: bool, time: f64) -> Repaint {
        if playing
            || render_pending
            || self.press.is_some_and(|p| {
                p.time.elapsed() < Duration::from_millis(Spring::PRESS.settle_ms())
            })
            || self.release.is_some_and(|(_, at, _)| {
                at.elapsed() < Duration::from_millis(Spring::RELEASE.settle_ms())
            })
        {
            return Repaint::Now;
        }
        let lyrics = self
            .lyrics
            .next_update(time)
            .map_or(Repaint::Idle, Repaint::after);
        if self.clean && self.chrome.panel == Panel::Closed {
            lyrics
        } else {
            lyrics.min(self.chrome.next_update(time))
        }
    }
    /// A drag updates the floating surface without persisting hundreds of
    /// intermediate settings. Cancel restores the last committed appearance.
    pub fn overlay_preview(&self) -> std::borrow::Cow<'_, Prefs> {
        let mut value = std::borrow::Cow::Borrowed(&self.prefs);
        if let Some(Press {
            target: Target::Slider(kind @ (Slider::Blur | Slider::Stroke | Slider::Overlay)),
            rect,
            ..
        }) = self.press
        {
            value
                .to_mut()
                .change(kind.change((self.pointer.0 - rect.x) / rect.w));
        }
        if let Some(editor) = self.color_preview() {
            value.to_mut().change(editor.change());
        }
        value
    }
    pub fn reset(&mut self) {
        self.hits.clear();
        self.pending = None;
        self.press = None;
        self.release = None;
        self.lyrics.reset();
    }
    pub fn down(&mut self) {
        let (x, y) = self.pointer;
        self.press = self
            .hits
            .iter()
            .rev()
            .find(|(r, target)| target.contains(*r, self.pointer))
            .map(|&(rect, target)| Press {
                rect,
                target,
                x,
                y,
                time: Instant::now(),
            });
        self.release = None
    }
    fn pressure(&self, target: Target) -> f32 {
        if let Some(p) = self.press
            && p.target == target
        {
            return Spring::PRESS.progress(p.time.elapsed().as_secs_f64()) as f32;
        }
        if let Some((t, time, strength)) = self.release
            && t == target
        {
            return strength * (1. - Spring::RELEASE.progress(time.elapsed().as_secs_f64()) as f32);
        }
        0.
    }
    pub fn cancel(&mut self) {
        if let Some(p) = self.press {
            self.release = Some((p.target, Instant::now(), self.pressure(p.target)));
            self.press = None;
        }
    }
    pub fn up(&mut self, duration: Option<u64>) -> Option<Intent> {
        let p = self.press?;
        self.cancel();
        let (x, y) = self.pointer;
        let (dx, dy) = (x - p.x, y - p.y);
        match p.target {
            Target::Palette(action) => {
                self.finish_palette_input(action, p.rect);
                None
            }
            Target::Cover
                if dx.abs() > p.rect.w.clamp(100., 350.) * 0.25 && dx.abs() > dy.abs() =>
            {
                Some(if dx < 0. {
                    Intent::Next
                } else {
                    Intent::Previous
                })
            }
            Target::Cover if dx.hypot(dy) < 8. => Some(Intent::Toggle),
            Target::Bar => Some(Intent::Seek(fraction(x, p.rect, duration?))),
            Target::Action(i) if p.rect.contains(x, y) && dx.hypot(dy) < 8. => Some(i),
            Target::Tool(t) if p.rect.contains(x, y) && dx.hypot(dy) < 12. => {
                self.pending = Some(t);
                None
            }
            Target::Slider(kind) => {
                self.pending = Some(Tool::Set(kind.change((x - p.rect.x) / p.rect.w)));
                None
            }
            _ => None,
        }
    }
    pub fn scroll(&mut self, dy: f32, time: f64) {
        self.cancel();
        if self.chrome.panel != Panel::Closed {
            self.scroll_total += dy;
            if self.scroll_total.abs() >= 38. {
                self.chrome.page(-self.scroll_total.signum() as i32);
                self.scroll_total = 0.;
            }
        } else if self.lyric_area.contains(self.pointer.0, self.pointer.1) {
            self.lyrics.scroll(dy, time)
        }
    }
    pub fn seek(&mut self) {
        self.lyrics.seek()
    }
    pub fn follow(&mut self, time: f64) {
        self.lyrics.follow(time)
    }
    pub fn is_dragging_control(&self) -> bool {
        self.press.is_some_and(|p| {
            matches!(
                p.target,
                Target::Bar
                    | Target::Slider(_)
                    | Target::Cover
                    | Target::Palette(palette::Action::Wheel | palette::Action::Brightness)
            )
        })
    }
    pub fn hovering(&self) -> bool {
        self.hits
            .iter()
            .rev()
            .find(|(r, t)| t.contains(*r, self.pointer))
            .is_some_and(|(_, t)| !matches!(t, Target::Tool(Tool::Ignore)))
    }
    pub fn position(&self, s: &Session, actual: u64) -> u64 {
        if let Some(Press {
            target: Target::Bar,
            rect,
            ..
        }) = self.press
            && let Some(duration) = s.track.duration
        {
            return fraction(self.pointer.0, rect, duration);
        }
        actual
    }
    pub fn frame<'a>(
        &mut self,
        s: &'a Session,
        sheet: &'a PreparedSheet,
        frame: Frame,
        fonts: &mut Typography,
    ) -> Scene<'a> {
        let Frame {
            pos: actual,
            time,
            size,
            dpi,
        } = frame;
        self.chrome.fonts = fonts.available();
        if fonts.configure_at_scale(self.prefs.fonts(), dpi) {
            self.lyrics.reset();
        }
        let pos = self.position(s, actual);
        self.hits.clear();
        let mut scene = Scene {
            time,
            ..Default::default()
        };
        scene.material.dpi = dpi;
        scene.material.artwork_only = !self.prefs.motion;
        scene.material.plus_lighter = self.prefs.plus_lighter;
        scene.material.extended_color = self.prefs.extended_color;
        scene.material.image_scale = self.image_scale.max(1.);
        let grid = Geometry::player(
            size,
            dpi,
            self.tablet.unwrap_or(true),
            self.clean,
            self.insets,
        );
        let portrait = grid.mode == Layout::Portrait;
        let compact = !self.clean && !portrait && !cfg!(target_os = "android");
        let unit = grid.control_unit;
        let cover = grid.cover;
        let side = cover.w;
        let left = grid.bar.x;
        let corner = if portrait { 6. * unit } else { 10. * unit };
        self.hits.push((cover, Target::Cover));
        let mut art = cover.scaled(1. - 0.045 * self.pressure(Target::Cover));
        if let Some(Press {
            target: Target::Cover,
            x,
            ..
        }) = self.press
        {
            art.x += ((self.pointer.0 - x) * 0.24).clamp(-side * 0.2, side * 0.2)
        }
        scene.cover(art, corner, unit, portrait);
        let Rect {
            x: meta_x,
            y: meta_y,
            w: meta_w,
            h: meta_h,
        } = grid.meta;
        let meta_line = meta_h * 0.5;
        let display_title = crate::media::title(&s.track);
        let title = if !display_title.is_empty() {
            &display_title
        } else if s.player.is_empty() {
            "等待本机播放器"
        } else {
            "未知曲目"
        };
        let artist = if !s.track.artists.is_empty() {
            s.track.artists.join(" · ")
        } else if !s.player.is_empty() {
            s.player
                .trim_start_matches("org.mpris.MediaPlayer2.")
                .to_owned()
        } else {
            "SpotiLyrics".into()
        };
        let mut name = Label::new(
            title.to_owned(),
            Rect::new(meta_x, meta_y, meta_w - 36. * unit, meta_line),
            grid.title_size,
            1.,
        );
        name.role = Role::Bold;
        name.marquee = Some(time);
        scene.labels.push(name);
        let mut sub = Label::new(
            artist,
            Rect::new(meta_x, meta_y + meta_line, meta_w - 36. * unit, meta_line),
            if compact { 16. * unit } else { grid.title_size },
            0.71,
        );
        sub.role = Role::Medium;
        sub.marquee = Some(time);
        scene.labels.push(sub);
        if !self.clean {
            self.button(
                &mut scene,
                Rect::new(
                    meta_x + meta_w - 34. * unit,
                    meta_y + (meta_h - 38. * unit) * 0.5,
                    38. * unit,
                    38. * unit,
                ),
                Paint::Search,
                Tool::Panel(Panel::Search),
                self.chrome.panel == Panel::Search,
            );
        }
        if self.clean {
            let r = Rect::new(
                meta_x + meta_w - 34. * unit,
                meta_y + (meta_h - 40. * unit) * 0.5,
                40. * unit,
                40. * unit,
            );
            self.hot(r, Tool::ToggleBars);
            scene.add(r.scaled(0.71), Paint::White, 15. * unit, 0.12);
            for i in 0..3 {
                scene.add(
                    Rect::new(
                        r.x + (12. + i as f32 * 6.) * unit,
                        r.y + 18. * unit,
                        3.6 * unit,
                        3.6 * unit,
                    ),
                    Paint::White,
                    2. * unit,
                    0.90,
                );
            }
        }
        // Mobile portrait dedicates the height to lyrics. The ellipsis
        // reveals the playback strip, controls and source/translation tools.
        if !portrait || !self.clean {
            let bar_y = grid.bar.y;
            let bar_w = grid.bar.w;
            let bar = Rect::new(left, bar_y - 12. * unit, bar_w, 24. * unit);
            if s.command(Intent::Seek(0)).is_some() && s.track.duration.unwrap_or(0) > 0 {
                self.hits.push((bar, Target::Bar))
            }
            let amount = pos as f32 / s.track.duration.unwrap_or(u64::MAX).max(1) as f32;
            let thick = (if compact { 5. } else { 7. } + 4. * self.pressure(Target::Bar)) * unit;
            scene.add(
                Rect::new(left, bar_y - thick / 2., bar_w, thick),
                Paint::White,
                thick,
                0.24,
            );
            scene.add(
                Rect::new(left, bar_y - thick / 2., bar_w * amount.min(1.), thick),
                Paint::White,
                thick,
                0.94,
            );
            let times = Rect::new(left, bar_y + 8. * unit, bar_w, 19. * unit);
            let elapsed = match s.track.duration {
                Some(total) if !self.clean && bar_w >= 172. * unit => {
                    format!("{} / {}", stamp(pos), stamp(total))
                }
                _ => stamp(pos),
            };
            scene
                .labels
                .push(Label::new(elapsed, times, 13. * unit, 0.77));
            let mut remaining = Label::new(
                s.track
                    .duration
                    .map(|v| format!("−{}", stamp(v.saturating_sub(pos))))
                    .unwrap_or_else(|| "--:--".into()),
                times,
                13. * unit,
                0.77,
            );
            remaining.right = true;
            scene.labels.push(remaining);
            let icons = [
                (
                    Intent::Shuffle,
                    Paint::Shuffle,
                    22.,
                    s.shuffle == Some(true),
                ),
                (Intent::Previous, Paint::Previous, 34., false),
                (
                    Intent::Toggle,
                    if s.playing { Paint::Pause } else { Paint::Play },
                    44.,
                    false,
                ),
                (Intent::Next, Paint::Next, 34., false),
                (
                    Intent::Repeat,
                    if s.repeat == Some(Repeat::Track) {
                        Paint::RepeatOne
                    } else {
                        Paint::Repeat
                    },
                    22.,
                    matches!(s.repeat, Some(Repeat::Playlist | Repeat::Track)),
                ),
            ];
            for (n, (intent, icon, px, active)) in icons.into_iter().enumerate() {
                let x = left + bar_w * (0.061 + 0.2195 * n as f32);
                let y = grid.buttons_y;
                let target = Target::Action(intent);
                let r = Rect::new(x - 25. * unit, y - 25. * unit, 50. * unit, 50. * unit);
                let enabled = s.command(intent).is_some();
                let pressed = self.pressure(target);
                if enabled {
                    self.hits.push((r, target));
                    if r.contains(self.pointer.0, self.pointer.1) || active {
                        scene.add(
                            r.scaled(0.81),
                            Paint::White,
                            13. * unit,
                            if active { 0.27 } else { 0.09 },
                        )
                    }
                }
                scene.add(
                    r.scaled(
                        (px / 50.) * (if compact { 0.90 } else { 1. }) * (1. - 0.12 * pressed),
                    ),
                    icon,
                    0.,
                    if enabled { 0.97 } else { 0.25 },
                );
            }
        }
        let area = grid.lyrics;
        self.lyric_area = area;
        if sheet.rows.is_empty() {
            let help = if self.chrome.needs_access {
                "选择本机播放器"
            } else if self.chrome.busy {
                "正在匹配同步歌词"
            } else if s.player.is_empty() {
                "播放音乐后会自动同步"
            } else if self.chrome.offline || !self.prefs.online {
                "没有本地歌词或缓存"
            } else {
                "未找到同步歌词"
            };
            let y = area.y + area.h * 0.5;
            let mut title = Label::new(
                help,
                Rect::new(area.x, y - 66. * unit, area.w, 36. * unit),
                21. * unit,
                0.97,
            )
            .role(Role::Bold);
            title.center = true;
            scene.labels.push(title);
            let mut detail = Label::new(
                if self.chrome.needs_access {
                    "允许访问媒体会话即可同步歌词".to_owned()
                } else if self.chrome.error.is_empty() {
                    "可以拖入本地歌词文件".to_owned()
                } else {
                    self.chrome.error.clone()
                },
                Rect::new(area.x, y - 28. * unit, area.w, 22. * unit),
                13.5 * unit,
                0.70,
            );
            detail.center = true;
            detail.marquee = Some(time);
            scene.labels.push(detail);
            let (tool, label) = if self.chrome.needs_access {
                (Tool::MediaAccess, "媒体授权")
            } else if s.player.is_empty() {
                (Tool::Demo, "播放演示")
            } else {
                (Tool::Panel(Panel::Search), "手动匹配")
            };
            if !self.clean || cfg!(target_os = "android") {
                let extra = if self.chrome.needs_access {
                    (Tool::Demo, "播放演示")
                } else {
                    (Tool::Open, "导入歌词")
                };
                for (i, (action, text)) in [(tool, label), extra].into_iter().enumerate() {
                    let w = (area.w * 0.46).min(115. * unit);
                    let r = Rect::new(
                        area.x
                            + area.w * 0.5
                            + (i as f32 - 1.) * (w + 6. * unit)
                            + i as f32 * 6. * unit,
                        y + 16. * unit,
                        w,
                        38. * unit,
                    );
                    let hover = self.hot(r, action);
                    scene.add(r, Paint::White, 12. * unit, if hover { 0.23 } else { 0.11 });
                    let mut button = Label::new(text, r, 14. * unit, 0.95).role(Role::Medium);
                    button.center = true;
                    scene.labels.push(button);
                }
            }
        } else {
            let style = LyricsStyle {
                unit: dpi,
                tablet: grid.large_type,
                translations: self.prefs.translation,
                font_scale: self.prefs.size as f32 / 100.,
                blur_scale: if self.prefs.blur { 1. } else { 0. },
                traditional: self.prefs.traditional,
                syllables: self.prefs.words,
                advanced: self.prefs.advanced,
                anchor: (!portrait).then_some(cover.y + cover.h * 0.5),
            };
            let hits = self.lyrics.paint(
                &mut scene,
                fonts,
                sheet,
                Viewport {
                    area,
                    ms: self.prefs.at(pos),
                    style,
                },
            );
            if s.command(Intent::Seek(0)).is_some() {
                for hit in hits {
                    let target = Target::Action(Intent::Seek(self.prefs.seek(hit.seek_ms)));
                    let r = hit.rect;
                    let top = r.y.max(area.y);
                    let bottom = (r.y + r.h).min(area.y + area.h);
                    if bottom <= top {
                        continue;
                    }
                    let rect = Rect::new(r.x, top, r.w, bottom - top);
                    self.hits.push((rect, target));
                    let press = self.pressure(target);
                    if rect.contains(self.pointer.0, self.pointer.1) || press > 0. {
                        scene.add(
                            Rect::new(rect.x - 16. * dpi, rect.y, rect.w + 32. * dpi, rect.h),
                            Paint::White,
                            16. * dpi,
                            0.035 + press * 0.045,
                        );
                    }
                    for label in &mut scene.labels[hit.labels] {
                        label.scale *= 1. - 0.05 * press;
                        label.alpha *= 1. - 0.15 * press;
                        label.highlight *= 1. - 0.15 * press;
                    }
                }
            }
        }
        if !self.clean || self.chrome.panel != Panel::Closed {
            self.bars(&mut scene, grid, size, dpi, &s.player);
        }
        scene
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paused_frames_only_wake_for_visible_changes() {
        let mut ui = Ui::default();
        assert_eq!(ui.repaint(false, false, 5.), Repaint::Idle);
        assert_eq!(ui.repaint(true, false, 5.), Repaint::Now);
        assert_eq!(ui.repaint(false, true, 5.), Repaint::Now);
        ui.chrome.message("Saved");
        let now = Instant::now();
        let toast = ui.repaint(false, false, 5.);
        assert!(!toast.due(now));
        assert!(toast.due(now + Duration::from_secs(3)));
        ui.chrome.panel = Panel::Search;
        let cursor = ui.repaint(false, false, 5.25);
        assert!(cursor < toast);
        assert!(cursor.due(now + Duration::from_millis(500)));
    }
    fn cover(dx: f32, dy: f32) -> Option<Intent> {
        let mut ui = Ui {
            pointer: (150., 150.),
            ..Default::default()
        };
        ui.hits.push((Rect::new(0., 0., 300., 300.), Target::Cover));
        ui.down();
        ui.pointer = (150. + dx, 150. + dy);
        ui.up(None)
    }
    #[test]
    fn distinct_gestures() {
        assert_eq!(cover(3., -2.), Some(Intent::Toggle));
        assert_eq!(cover(8., 0.), None);
        assert_eq!(cover(90., 0.), Some(Intent::Previous));
        assert_eq!(cover(-90., 0.), Some(Intent::Next));
        assert_eq!(cover(90., 100.), None)
    }
    #[test]
    fn drag_is_local_until_release() {
        let mut ui = Ui {
            pointer: (21., 10.),
            ..Default::default()
        };
        ui.hits.push((Rect::new(20., 0., 200., 20.), Target::Bar));
        let mut s = Session::default();
        s.track.duration = Some(60000);
        ui.down();
        ui.pointer = (120., 10.);
        assert_eq!(ui.position(&s, 125), 30000);
        ui.pointer = (260., 10.);
        assert_eq!(ui.up(s.track.duration), Some(Intent::Seek(60000)));
        assert_eq!(ui.up(s.track.duration), None);
        assert_eq!(ui.position(&s, 125), 125);
    }
    #[test]
    fn track_changes_cancel_pending_taps() {
        let mut ui = Ui::default();
        ui.hits
            .push((Rect::new(0., 0., 300., 300.), Target::Action(Intent::Next)));
        ui.down();
        ui.reset();
        assert_eq!(ui.up(None), None);
    }
}
