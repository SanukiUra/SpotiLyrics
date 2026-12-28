//! Control panels draw into the same logical-point coordinate system as the
//! underlying player. Each actionable cell owns its hit rectangle.
use super::{Target, Ui};
use crate::prefs::Change;
use spotilyrics_lyrics::online::{Candidate, Source};
use spotilyrics_render::{Label, Paint, Rect, Role, Scene, metrics::Geometry};
use std::time::Instant;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    #[default]
    Closed,
    Players,
    Settings,
    Search,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    MediaAccess,
    ToggleBars,
    Panel(Panel),
    PickPlayer(usize),
    Auto,
    Demo,
    Open,
    Desktop,
    Fullscreen,
    Refresh,
    Follow,
    Set(Change),
    Tab(usize),
    Focus(usize),
    Clear(usize),
    Search,
    SearchSource,
    Pick(usize),
    Page(i32),
    Ignore,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slider {
    Main,
    Overlay,
    Blur,
    Stroke,
}
impl Slider {
    pub fn change(self, t: f32) -> Change {
        let v = t.clamp(0., 1.);
        match self {
            Self::Main => Change::Size(65 + 5 * (v * 17.).round() as i32),
            Self::Overlay => Change::OverlaySize(18 + (24. * v).round() as i32),
            Self::Blur => Change::OverlayBlur((40. * v).round() as i32),
            Self::Stroke => Change::OverlayStrokeWidth((40. * v).round() as i32),
        }
    }
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Unavailable,
    GnomeExtension,
    System,
    Radius,
}
#[derive(Default)]
pub struct Chrome {
    pub offline: bool,
    pub overlay: bool,
    pub backdrop: Backdrop,
    pub fonts: spotilyrics_render::FontAvailability,
    pub fullscreen: bool,
    pub panel: Panel,
    pub players: Vec<String>,
    pub player: Option<String>,
    pub preview: bool,
    pub demo: bool,
    pub needs_access: bool,
    pub status: String,
    pub error: String,
    pub busy: bool,
    pub tab: usize,
    pub query: [String; 2],
    pub focus: usize,
    pub select_all: bool,
    pub preedit: String,
    pub results: Vec<Candidate>,
    pub provider: Option<Source>,
    pub searching: bool,
    pub description: String,
    pub page: usize,
    pub pages: usize,
    pub input_rect: Rect,
    toast: Option<(Instant, String)>,
}
impl Chrome {
    pub(super) fn next_update(&self, time: f64) -> super::Repaint {
        let mut next = super::Repaint::Idle;
        if let Some((when, _)) = &self.toast {
            // The final quarter second of the toast fades out.
            next = super::Repaint::after(
                std::time::Duration::from_millis(2550).saturating_sub(when.elapsed()),
            );
        }
        if self.editing() {
            let blink = std::time::Duration::from_secs_f64(0.5 - time.rem_euclid(0.5));
            next = next.min(super::Repaint::after(blink));
        }
        next
    }
    pub fn message(&mut self, text: impl Into<String>) {
        self.toast = Some((Instant::now(), text.into()));
    }
    pub fn editing(&self) -> bool {
        self.panel == Panel::Search
    }
    pub fn edit(&mut self, text: &str) {
        if !self.editing() {
            return;
        }
        let field = &mut self.query[self.focus];
        if self.select_all {
            field.clear();
            self.select_all = false;
        }
        field.extend(
            text.chars()
                .filter(|c| !c.is_control())
                .take(250usize.saturating_sub(field.chars().count())),
        );
        self.preedit.clear();
    }
    pub fn erase(&mut self) {
        if self.select_all {
            self.edit("")
        } else {
            self.query[self.focus].pop();
        }
    }
    pub fn focus(&mut self, index: usize) {
        self.focus = index.min(1);
        self.select_all = true;
        self.preedit.clear();
    }
    pub fn page(&mut self, step: i32) {
        self.page = self
            .page
            .saturating_add_signed(step as isize)
            .min(self.pages.saturating_sub(1));
    }
    pub fn select_source(&mut self) {
        self.provider = match self.provider {
            None => Some(Source::ALL[0]),
            Some(v) => Source::ALL.get(v as usize + 1).copied(),
        };
        self.results.clear();
        self.page = 0;
        self.description.clear();
    }
}
fn player_name(raw: &str) -> String {
    #[cfg(target_os = "macos")]
    match raw {
        "com.spotify.client" => return "Spotify".into(),
        "com.apple.Music" => return "Apple Music".into(),
        _ => (),
    }
    raw.trim_start_matches("org.mpris.MediaPlayer2.").to_owned()
}
pub(super) fn text(
    scene: &mut Scene<'_>,
    val: impl Into<String>,
    rect: Rect,
    size: f32,
    role: Role,
    opacity: f32,
    center: bool,
) {
    let mut l = Label::new(val.into(), rect, size, opacity).role(role);
    l.center = center;
    l.foreground = scene.foreground.is_some();
    scene.labels.push(l);
}
fn icon(scene: &mut Scene<'_>, r: Rect, paint: Paint, size: f32, alpha: f32) {
    let x = r.x + (r.w - size) * 0.5;
    let y = r.y + (r.h - size) * 0.5;
    scene.add(Rect::new(x, y, size, size), paint, 0., alpha)
}
impl Ui {
    pub(super) fn hot(&mut self, rect: Rect, action: Tool) -> bool {
        self.hits.push((rect, Target::Tool(action)));
        rect.contains(self.pointer.0, self.pointer.1)
    }
    pub(super) fn button(
        &mut self,
        scene: &mut Scene<'_>,
        rect: Rect,
        paint: Paint,
        action: Tool,
        active: bool,
    ) {
        let over = self.hot(rect, action);
        if over || active {
            scene.add(
                rect,
                Paint::White,
                rect.h * 0.28,
                if active { 0.19 } else { 0.105 },
            )
        }
        let p = self.pressure(Target::Tool(action));
        icon(
            scene,
            rect,
            paint,
            rect.h * 0.535 * (1. - 0.12 * p),
            if over || active { 1. } else { 0.85 },
        );
    }
    pub(super) fn bars(
        &mut self,
        scene: &mut Scene<'_>,
        grid: Geometry,
        size: (u32, u32),
        dpi: f32,
        player: &str,
    ) {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let u = grid.control_unit;
        let margin = if w >= 720. * dpi {
            (w * 0.05).clamp(34. * u, 72. * u)
        } else {
            14. * u
        };
        let center = (28. + self.insets[0]) * dpi;
        let big = w >= 636. * dpi;
        if big {
            scene.add(
                Rect::new(margin, center - 13. * u, 26. * u, 26. * u),
                Paint::Brand,
                6. * u,
                1.,
            );
            text(
                scene,
                "SpotiLyrics",
                Rect::new(margin + 34. * u, center - 16. * u, 136. * u, 32. * u),
                19. * u,
                Role::Bold,
                1.,
                false,
            );
        }
        let right = w - margin;
        let cap = right - 170. * u;
        let pw = if big {
            (w * 0.2)
                .clamp(146. * u, 214. * u)
                .min((w - 2. * margin - 345. * u).max(132. * u))
        } else {
            (cap - margin).min(175. * u)
        };
        let pill = Rect::new(
            if big { (w - pw) * 0.5 } else { margin },
            center - 16. * u,
            pw,
            32. * u,
        );
        let over = self.hot(pill, Tool::Panel(Panel::Players));
        scene.add(pill, Paint::White, 16. * u, if over { 0.16 } else { 0.095 });
        icon(
            scene,
            Rect::new(pill.x + 7. * u, pill.y, 24. * u, pill.h),
            Paint::Wave,
            17. * u,
            0.87,
        );
        let label = if self.chrome.preview {
            "本地预览".into()
        } else if !player.is_empty() {
            player_name(player)
        } else {
            self.chrome
                .player
                .as_deref()
                .map(player_name)
                .unwrap_or("自动选择".into())
        };
        text(
            scene,
            label,
            Rect::new(pill.x + 34. * u, pill.y, pill.w - 60. * u, pill.h),
            13. * u,
            Role::Medium,
            0.94,
            true,
        );
        icon(
            scene,
            Rect::new(pill.x + pill.w - 28. * u, pill.y, 22. * u, pill.h),
            Paint::Chevron,
            15. * u,
            0.83,
        );
        let full = self.chrome.fullscreen;
        for (i, (paint, action, active)) in [
            (Paint::Folder, Tool::Open, false),
            (Paint::Desktop, Tool::Desktop, self.chrome.overlay),
            (
                Paint::Settings,
                Tool::Panel(Panel::Settings),
                self.chrome.panel == Panel::Settings,
            ),
            (
                if full { Paint::Collapse } else { Paint::Expand },
                Tool::Fullscreen,
                full,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            self.button(
                scene,
                Rect::new(
                    right - (4 - i) as f32 * 41. * u,
                    center - 19. * u,
                    38. * u,
                    38. * u,
                ),
                paint,
                action,
                active,
            );
        }
        let a = grid.lyrics;
        let y = a.y + a.h + 6. * u;
        let right = a.x + a.w;
        self.button(
            scene,
            Rect::new(right - 37. * u, y, 37. * u, 37. * u),
            Paint::Refresh,
            Tool::Refresh,
            self.chrome.busy,
        );
        self.button(
            scene,
            Rect::new(right - 79. * u, y, 37. * u, 37. * u),
            Paint::Translate,
            Tool::Set(Change::Translation),
            self.prefs.translation,
        );
        if self.lyrics.browsing() {
            let limit = right - 174. * u;
            let rect = Rect::new(limit, y + 3. * u, 80. * u, 31. * u);
            let hover = self.hot(rect, Tool::Follow);
            scene.add(rect, Paint::White, 14. * u, if hover { 0.22 } else { 0.12 });
            text(scene, "回到当前", rect, 13. * u, Role::Medium, 1., true);
        }
        if self.chrome.panel != Panel::Closed {
            scene.foreground = Some(scene.shapes.len());
            // A tap outside closes the panel without activating controls below.
            self.hits.clear();
            self.hot(Rect::new(0., 0., w, h), Tool::Panel(Panel::Closed));
            scene.add(
                Rect::new(0., 0., w, h),
                Paint::Dark,
                0.,
                if self.chrome.panel == Panel::Players {
                    0.16
                } else {
                    0.40
                },
            );
            let safe_top = self.insets[0] * dpi;
            let safe_h = (h - safe_top - self.insets[1] * dpi).max(1.);
            let scale = dpi.min(w / 362.).min(safe_h / 405.);
            let width = (w - 24. * scale).min(416. * scale);
            let available = safe_h - 32. * scale;
            let panel_height = match self.chrome.panel {
                Panel::Settings => 515.,
                Panel::Search => 584.,
                Panel::Players => ((self.chrome.players.len().min(6)
                    + 2
                    + usize::from(cfg!(target_os = "android")))
                    as f32
                    * 43.
                    + 66.)
                    .min(404.),
                Panel::Closed => 0.,
            };
            let px = if self.chrome.panel == Panel::Players {
                (pill.x + pill.w * 0.5 - width * 0.5).max(10. * scale)
            } else if big {
                right - width
            } else {
                (w - width) * 0.5
            };
            let ph = (panel_height * scale).min(available);
            let py = if self.chrome.panel == Panel::Players {
                (pill.y + pill.h + 6. * scale).min(safe_top + safe_h - ph - 12. * scale)
            } else {
                safe_top + ((safe_h - ph) * 0.5).min(66. * scale)
            };
            self.panel(scene, Rect::new(px, py, width, ph), scale);
        }
        if let Some((when, content)) = &self.chrome.toast {
            let t = when.elapsed().as_secs_f32();
            if t < 2.8 {
                let alpha = ((2.8 - t) * 4.).clamp(0., 1.);
                scene.foreground.get_or_insert(scene.shapes.len());
                let width = (w - 24. * dpi)
                    .min((content.chars().count() as f32 * 15. + 40.).clamp(156., 500.) * dpi);
                let r = Rect::new(
                    (w - width) * 0.5,
                    h - self.insets[1] * dpi - 69. * u,
                    width,
                    40. * u,
                );
                scene.add(r, Paint::Dark, 18. * u, 0.94 * alpha);
                text(
                    scene,
                    content.clone(),
                    r,
                    14. * u,
                    Role::Medium,
                    alpha,
                    true,
                );
            } else {
                self.chrome.toast = None
            }
        }
    }
    fn panel(&mut self, scene: &mut Scene<'_>, r: Rect, u: f32) {
        self.hot(r, Tool::Ignore);
        scene.add(r, Paint::Panel, 23. * u, 0.979);
        if let Some(editor) = self.color_preview() {
            self.palette_panel(scene, r, u, editor);
            return;
        }
        let (x, y, w) = (r.x + 20. * u, r.y, r.w - 40. * u);
        let title = match self.chrome.panel {
            Panel::Players => "本机播放器",
            Panel::Settings => "歌词设置",
            Panel::Search => "手动匹配歌词",
            Panel::Closed => return,
        };
        text(
            scene,
            title,
            Rect::new(x, y + 5. * u, w - 38. * u, 46. * u),
            19. * u,
            Role::Bold,
            1.,
            false,
        );
        self.button(
            scene,
            Rect::new(x + w - 28. * u, y + 11. * u, 34. * u, 34. * u),
            Paint::Close,
            Tool::Panel(Panel::Closed),
            false,
        );
        let content = Rect::new(x, y + 55. * u, w, r.h - 66. * u);
        match self.chrome.panel {
            Panel::Players => self.player_list(scene, content, u),
            Panel::Settings => self.settings(scene, content, u),
            Panel::Search => self.search(scene, content, u),
            Panel::Closed => (),
        }
    }
    fn player_list(&mut self, scene: &mut Scene<'_>, r: Rect, u: f32) {
        let count = self.chrome.players.len() + 2 + usize::from(cfg!(target_os = "android"));
        let visible = ((r.h / (43. * u)).round() as usize).max(1);
        let rows = if count > visible {
            visible.saturating_sub(1).max(1)
        } else {
            visible
        };
        let start = self.paging(scene, r, u, count, rows);
        for (i, n) in (start..count).take(rows).enumerate() {
            let (name, action, selected) = match n {
                0 => (
                    "自动选择".to_owned(),
                    Tool::Auto,
                    !self.chrome.preview && self.chrome.player.is_none(),
                ),
                1 => ("本地演示".to_owned(), Tool::Demo, self.chrome.preview),
                _ if cfg!(target_os = "android") && n == count - 1 => {
                    ("系统媒体授权".into(), Tool::MediaAccess, false)
                }
                _ => {
                    let name = &self.chrome.players[n - 2];
                    (
                        player_name(name),
                        Tool::PickPlayer(n - 2),
                        self.chrome.player.as_deref() == Some(name),
                    )
                }
            };
            let row = Rect::new(r.x, r.y + 43. * u * i as f32, r.w, 40. * u);
            let hover = self.hot(row, action);
            if hover || selected {
                scene.add(row, Paint::White, 10. * u, if hover { 0.13 } else { 0.07 });
            }
            text(
                scene,
                name,
                Rect::new(row.x + 10. * u, row.y, row.w - 50. * u, row.h),
                15. * u,
                Role::Medium,
                0.93,
                false,
            );
            if selected {
                icon(
                    scene,
                    Rect::new(row.x + row.w - 36. * u, row.y, 36. * u, row.h),
                    Paint::Check,
                    18. * u,
                    0.9,
                );
            }
        }
    }
    fn font_settings(&mut self, scene: &mut Scene<'_>, r: Rect, u: f32) {
        let found = self.chrome.fonts;
        let selected = self.prefs.fonts().effective(found);
        let options = [
            (
                "西文字体",
                found.western_label(),
                found.sf_pro.is_some(),
                selected.system_western,
            ),
            (
                "中日韩字体",
                "PingFang",
                found.pingfang,
                selected.system_cjk,
            ),
        ];
        let row = ((r.h - 53. * u) / 3.).min(132. * u);
        let gap = 8. * u;
        let width = (r.w - gap) * 0.5;
        for (i, (title, family, installed, system)) in options.into_iter().enumerate() {
            let y = r.y + 46. * u + i as f32 * row;
            text(
                scene,
                title,
                Rect::new(r.x + 2. * u, y, r.w, row * 0.31),
                15. * u,
                Role::Bold,
                0.96,
                false,
            );
            for (col, label) in [family, "系统字体"].into_iter().enumerate() {
                let is_system = col == 1;
                let disabled = !is_system && !installed;
                let current = is_system == system;
                let rect = Rect::new(
                    r.x + col as f32 * (width + gap),
                    y + row * 0.34,
                    width,
                    (row * 0.42).min(45. * u),
                );
                let action = if disabled {
                    Tool::Ignore
                } else if i == 0 {
                    Tool::Set(Change::SystemWestern(is_system))
                } else {
                    Tool::Set(Change::SystemCjk(is_system))
                };
                let hover = self.hot(rect, action);
                let opacity = if disabled {
                    0.035
                } else if current {
                    0.17
                } else if hover {
                    0.12
                } else {
                    0.065
                };
                scene.add(rect, Paint::White, 11. * u, opacity);
                let alpha = if disabled {
                    0.35
                } else if current {
                    1.
                } else {
                    0.76
                };
                let inset = if current { 10. * u } else { 0. };
                text(
                    scene,
                    label,
                    Rect::new(rect.x + 4. * u, rect.y, rect.w - inset - 8. * u, rect.h),
                    14. * u,
                    Role::Medium,
                    alpha,
                    true,
                );
                if current {
                    icon(
                        scene,
                        Rect::new(rect.x + rect.w - 30. * u, rect.y, 26. * u, rect.h),
                        Paint::Check,
                        15. * u,
                        0.92,
                    );
                }
                if disabled {
                    text(
                        scene,
                        "系统检测不到该字体",
                        Rect::new(rect.x, rect.y + rect.h, rect.w, row * 0.245),
                        12. * u,
                        Role::Regular,
                        0.62,
                        true,
                    );
                }
            }
        }
        let y = r.y + 47. * u + 2. * row;
        let sample = Rect::new(r.x, y, r.w, row * 0.83);
        scene.add(sample, Paint::Dark, 14. * u, 0.45);
        for (line, value, role, size, opacity) in [
            (0., "SpotiLyrics   01:23", Role::Bold, 23., 0.97),
            (1., "歌词　歌詞　かし　가사", Role::Medium, 17., 0.76),
        ] {
            text(
                scene,
                value,
                Rect::new(r.x, y + row * (0.10 + line * 0.32), r.w, row * 0.32),
                size * u,
                role,
                opacity,
                true,
            );
        }
    }

    fn settings(&mut self, scene: &mut Scene<'_>, r: Rect, u: f32) {
        use Change::*;
        let tabs = Rect::new(r.x, r.y, r.w, 36. * u);
        scene.add(tabs, Paint::Dark, 11. * u, 0.65);
        let labels = ["歌词", "动效", "桌面", "字体"];
        let w = r.w / labels.len() as f32;
        for (i, label) in labels.into_iter().enumerate() {
            let cell = Rect::new(r.x + i as f32 * w, r.y, w, tabs.h);
            let active = self.chrome.tab == i;
            let hover = self.hot(cell, Tool::Tab(i));
            if active || hover {
                scene.add(
                    cell.scaled(0.95),
                    Paint::White,
                    9. * u,
                    if active { 0.16 } else { 0.06 },
                );
            }
            text(
                scene,
                label,
                cell,
                14. * u,
                Role::Medium,
                if active { 1. } else { 0.70 },
                true,
            );
        }
        if self.chrome.tab == 3 {
            self.font_settings(scene, r, u);
            return;
        }
        let p = self.overlay_preview().into_owned();
        let online = p.online && !self.chrome.offline;
        let (rows, notes): (&[_], [_; 2]) = match self.chrome.tab {
            0 => (
                &[
                    ("在线匹配与封面", Online, online),
                    ("歌词来源", Preferred, false),
                    ("逐字高亮", Words, p.words),
                    ("显示译文", Translation, p.translation),
                    ("偏好繁体中文", Traditional, p.traditional),
                    ("歌词字号", Size(p.size), false),
                    ("歌词提前量", Offset(0), false),
                ],
                if self.chrome.offline {
                    ["已由 --offline 禁用网络。", "只读取本地文件和已有缓存。"]
                } else {
                    [
                        "优先读取同名歌词。联网匹配会发送歌名、",
                        "歌手、专辑和时长。点击提前量可归零。",
                    ]
                },
            ),
            1 => (
                &[
                    ("动态背景", Motion, p.motion),
                    ("广色域混色", Color, p.extended_color),
                    ("系统低音律动", Bass, p.bass),
                    ("远处歌词模糊", Blur, p.blur),
                    ("弹簧滚动", Advanced, p.advanced),
                    ("高光叠加", Light, p.plus_lighter),
                ],
                ["律动仅在本机分析系统输出的低频。", "音频不会保存或上传。"],
            ),
            _ => (
                &[
                    ("桌面歌词", SecondLine, self.chrome.overlay),
                    ("显示第二行", SecondLine, p.second_line),
                    (
                        if cfg!(target_os = "android") {
                            "触摸穿透"
                        } else {
                            "鼠标穿透"
                        },
                        ClickThrough,
                        p.overlay_click_through,
                    ),
                    ("桌面字号", OverlaySize(p.overlay_size), false),
                    if self.chrome.backdrop == Backdrop::System {
                        ("高斯模糊", SystemBlur, p.overlay_blur > 0)
                    } else {
                        ("高斯模糊", OverlayBlur(p.overlay_blur), false)
                    },
                    (
                        "描边粗细",
                        OverlayStrokeWidth(p.overlay_stroke_width),
                        false,
                    ),
                ],
                if self.chrome.backdrop == Backdrop::GnomeExtension {
                    [
                        "启用 SpotiLyrics GNOME 扩展后可调节模糊。",
                        "背景保持透明。",
                    ]
                } else if self.chrome.backdrop == Backdrop::Unavailable {
                    ["当前系统未提供窗口后方模糊。", "背景保持透明。"]
                } else if self.chrome.backdrop == Backdrop::System {
                    ["模糊强度由系统控制。", "关闭后背景完全透明。"]
                } else if cfg!(target_os = "android") {
                    [
                        "拖动悬浮窗改变位置，双击关闭。",
                        "开启穿透后，请在这里关闭桌面歌词。",
                    ]
                } else {
                    [
                        "拖动悬浮窗改变位置，右键关闭。",
                        "开启穿透后，可在主窗口按 D 关闭。",
                    ]
                },
            ),
        };
        let height = ((r.h - 104. * u) / 7.).min(50. * u);
        for (i, (label, c, active)) in rows.iter().copied().enumerate() {
            let row = Rect::new(r.x, r.y + 44. * u + height * i as f32, r.w, height);
            let disabled = c == Online && self.chrome.offline
                || matches!(c, OverlayBlur(_)) && self.chrome.backdrop != Backdrop::Radius;
            let act = if self.chrome.tab == 2 && i == 0 {
                Tool::Desktop
            } else if disabled {
                Tool::Ignore
            } else {
                Tool::Set(c)
            };
            let over = self.hot(row, act);
            if over && !disabled {
                scene.add(row, Paint::White, 8. * u, 0.05);
            }
            let alpha = if disabled { 0.4 } else { 0.96 };
            text(
                scene,
                label,
                Rect::new(row.x + 2. * u, row.y, row.w * 0.54, height),
                14.5 * u,
                Role::Medium,
                alpha,
                false,
            );
            let end = r.x + r.w - 4. * u;
            let center = row.y + height * 0.5;
            match c {
                Preferred => {
                    let label = Source::parse(&p.preferred).map_or_else(
                        || "跨源最佳匹配".to_owned(),
                        |s| format!("{}优先", s.name()),
                    );
                    let mut l = Label::new(
                        label,
                        Rect::new(end - 174. * u, row.y, 152. * u, height),
                        14. * u,
                        0.76,
                    )
                    .role(Role::Medium);
                    l.right = true;
                    l.foreground = true;
                    scene.labels.push(l);
                    icon(
                        scene,
                        Rect::new(end - 18. * u, row.y, 20. * u, height),
                        Paint::Chevron,
                        15. * u,
                        0.75,
                    );
                }
                Size(n) | OverlaySize(n) | OverlayBlur(n) | OverlayStrokeWidth(n) => {
                    let (kind, value, fraction) = match c {
                        Size(_) => (Slider::Main, format!("{n}%"), (n - 65) as f32 / 85.),
                        OverlayBlur(_) => (Slider::Blur, format!("{n} px"), n as f32 / 40.),
                        OverlayStrokeWidth(_) => (
                            Slider::Stroke,
                            format!("{:.1} px", n as f32 / 10.),
                            n as f32 / 40.,
                        ),
                        _ => (Slider::Overlay, format!("{n} px"), (n - 18) as f32 / 24.),
                    };
                    let track = Rect::new(end - r.w * 0.53, row.y, r.w * 0.53 - 55. * u, height);
                    if !disabled {
                        self.hits.push((track, Target::Slider(kind)));
                    }
                    let f = if disabled {
                        0.
                    } else if let Some(press) =
                        self.press.filter(|p| p.target == Target::Slider(kind))
                    {
                        ((self.pointer.0 - press.rect.x) / press.rect.w).clamp(0., 1.)
                    } else {
                        fraction
                    };
                    let value = if disabled {
                        "不可用".to_owned()
                    } else if f != fraction {
                        match kind.change(f) {
                            Size(v) => format!("{v}%"),
                            OverlayStrokeWidth(v) => format!("{:.1} px", v as f32 / 10.),
                            OverlaySize(v) | OverlayBlur(v) => format!("{v} px"),
                            _ => value,
                        }
                    } else {
                        value
                    };
                    let x = track.x + track.w * f;
                    scene.add(
                        Rect::new(track.x, center - 2. * u, track.w, 4. * u),
                        Paint::White,
                        2. * u,
                        0.2 * alpha,
                    );
                    scene.add(
                        Rect::new(track.x, center - 2. * u, x - track.x, 4. * u),
                        Paint::Accent,
                        2. * u,
                        0.95,
                    );
                    scene.add(
                        Rect::new(x - 7. * u, center - 7. * u, 14. * u, 14. * u),
                        Paint::White,
                        7. * u,
                        alpha,
                    );
                    text(
                        scene,
                        value,
                        Rect::new(end - 46. * u, row.y, 48. * u, height),
                        13.5 * u,
                        Role::Medium,
                        0.94 * alpha,
                        true,
                    );
                }
                Offset(_) => {
                    for (x, w, d, value) in [
                        (134., 32., -100, "−".into()),
                        (99., 64., 0, format!("{:+.1} s", p.offset as f32 / 1000.)),
                        (32., 32., 100, "＋".into()),
                    ] {
                        let cell = Rect::new(end - x * u, center - 14. * u, w * u, 28. * u);
                        let hover = self.hot(cell, Tool::Set(Offset(d)));
                        scene.add(cell, Paint::White, 8. * u, if hover { 0.19 } else { 0.09 });
                        text(
                            scene,
                            value,
                            cell,
                            if d == 0 { 13. * u } else { 17. * u },
                            Role::Medium,
                            0.95,
                            true,
                        );
                    }
                }
                _ => {
                    let r = Rect::new(end - 40. * u, center - 11. * u, 40. * u, 22. * u);
                    scene.add(
                        r,
                        if active { Paint::Accent } else { Paint::White },
                        11. * u,
                        if active { 0.96 } else { 0.21 },
                    );
                    scene.add(
                        Rect::new(
                            r.x + if active { 21. * u } else { 3. * u },
                            center - 8. * u,
                            16. * u,
                            16. * u,
                        ),
                        Paint::White,
                        8. * u,
                        alpha,
                    );
                }
            }
        }
        if self.chrome.tab == 2 {
            self.color_buttons(
                scene,
                Rect::new(r.x, r.y + 44. * u + height * 6., r.w, height),
                u,
            );
        }
        for (n, note) in notes.into_iter().enumerate() {
            text(
                scene,
                note,
                Rect::new(
                    r.x + 2. * u,
                    r.y + r.h - 48. * u + n as f32 * 20. * u,
                    r.w,
                    20. * u,
                ),
                12.25 * u,
                Role::Regular,
                0.63,
                false,
            );
        }
    }
    fn paging(
        &mut self,
        scene: &mut Scene<'_>,
        r: Rect,
        u: f32,
        count: usize,
        rows: usize,
    ) -> usize {
        self.chrome.pages = count.div_ceil(rows).max(1);
        self.chrome.page = self.chrome.page.min(self.chrome.pages - 1);
        if self.chrome.pages > 1 {
            let y = r.y + r.h - 31. * u;
            let cx = r.x + r.w * 0.5;
            for (i, name) in [(-1, "上一页"), (1, "下一页")] {
                let cell = Rect::new(cx + i as f32 * 85. * u - 37. * u, y, 74. * u, 29. * u);
                let over = self.hot(cell, Tool::Page(i));
                scene.add(cell, Paint::White, 10. * u, if over { 0.16 } else { 0.07 });
                text(scene, name, cell, 12.5 * u, Role::Medium, 0.9, true);
            }
            text(
                scene,
                format!("{} / {}", self.chrome.page + 1, self.chrome.pages),
                Rect::new(cx - 44. * u, y, 88. * u, 29. * u),
                13. * u,
                Role::Medium,
                0.7,
                true,
            );
        }
        self.chrome.page * rows
    }
    fn search(&mut self, scene: &mut Scene<'_>, r: Rect, u: f32) {
        for (i, name) in ["歌名", "歌手"].into_iter().enumerate() {
            let row = Rect::new(r.x, r.y + i as f32 * 44. * u, r.w, 38. * u);
            self.hot(row, Tool::Focus(i));
            let active = self.chrome.focus == i;
            scene.add(row, Paint::White, 10. * u, if active { 0.14 } else { 0.06 });
            text(
                scene,
                name,
                Rect::new(row.x + 11. * u, row.y, 42. * u, row.h),
                13. * u,
                Role::Medium,
                0.69,
                false,
            );
            let edit = Rect::new(row.x + 55. * u, row.y, row.w - 95. * u, row.h);
            let mut value = self.chrome.query[i].clone();
            if active {
                self.chrome.input_rect = edit;
                value.push_str(&self.chrome.preedit);
                if self.chrome.select_all && !value.is_empty() {
                    scene.add(edit.scaled(0.97), Paint::Accent, 5. * u, 0.16);
                } else if ((scene.time * 2.) as u64).is_multiple_of(2) {
                    value.push('│');
                }
                scene.add(
                    Rect::new(edit.x, row.y + row.h - u, edit.w, u),
                    Paint::Accent,
                    u,
                    0.97,
                );
            }
            let mut l = Label::new(value, edit, 15. * u, 1.).role(Role::Medium);
            l.tail = true;
            l.foreground = true;
            scene.labels.push(l);
            self.button(
                scene,
                Rect::new(row.x + row.w - 34. * u, row.y + 4. * u, 30. * u, 30. * u),
                Paint::Close,
                Tool::Clear(i),
                false,
            );
        }
        for (i, (label, act)) in [
            (
                self.chrome.provider.map_or("全部来源", Source::name),
                Tool::SearchSource,
            ),
            ("搜索歌词", Tool::Search),
        ]
        .into_iter()
        .enumerate()
        {
            let cell = Rect::new(
                r.x + i as f32 * (r.w + 8. * u) * 0.5,
                r.y + 89. * u,
                (r.w - 8. * u) * 0.5,
                35. * u,
            );
            let over = self.hot(cell, act);
            scene.add(
                cell,
                if i == 1 { Paint::Accent } else { Paint::White },
                11. * u,
                if i == 1 {
                    if over { 0.8 } else { 0.58 }
                } else if over {
                    0.15
                } else {
                    0.1
                },
            );
            text(scene, label, cell, 14. * u, Role::Medium, 1., true);
            if i == 0 {
                icon(
                    scene,
                    Rect::new(cell.x + cell.w - 27. * u, cell.y, 20. * u, cell.h),
                    Paint::Chevron,
                    15. * u,
                    0.79,
                );
            }
        }
        let summary = if self.chrome.searching || self.chrome.busy {
            "正在搜索同步歌词…"
        } else if !self.chrome.description.is_empty() {
            &self.chrome.description
        } else if !self.chrome.status.is_empty() {
            &self.chrome.status
        } else if self.chrome.offline || !self.prefs.online {
            "离线模式下可导入本地歌词"
        } else if cfg!(target_os = "android") {
            "点按输入框填写歌名和歌手"
        } else {
            "输入歌名后按回车搜索，可补充歌手名"
        };
        let mut desc = Label::new(
            summary.to_owned(),
            Rect::new(r.x, r.y + 125. * u, r.w, 30. * u),
            13. * u,
            0.74,
        );
        desc.marquee = Some(scene.time);
        desc.foreground = true;
        scene.labels.push(desc);
        let room = r.h - 155. * u;
        let count = self.chrome.results.len();
        let mut rows = (room / (54. * u)) as usize;
        if rows < count {
            rows = ((room - 37. * u) / (54. * u)) as usize;
        }
        let rows = rows.max(1);
        let start = self.paging(scene, r, u, count, rows);
        for (i, idx) in (start..count).take(rows).enumerate() {
            let row = Rect::new(r.x, r.y + (155. + 54. * i as f32) * u, r.w, 51. * u);
            let over = self.hot(row, Tool::Pick(idx));
            scene.add(row, Paint::White, 10. * u, if over { 0.13 } else { 0.045 });
            let c = &self.chrome.results[idx];
            let duration = super::stamp(c.duration);
            let mut name = Label::new(
                c.title.clone(),
                Rect::new(r.x + 10. * u, row.y + 3. * u, r.w - 138. * u, 23. * u),
                15. * u,
                1.,
            )
            .role(Role::Bold);
            name.foreground = true;
            name.marquee = over.then_some(scene.time);
            scene.labels.push(name);
            let mut credit = Label::new(
                format!("{}  ·  {duration}", c.source.name()),
                Rect::new(r.x + r.w - 138. * u, row.y + 4. * u, 128. * u, 21. * u),
                12. * u,
                0.87,
            );
            credit.foreground = true;
            credit.right = true;
            scene.labels.push(credit);
            let mut desc = Label::new(
                format!("{}    {}", c.artists.join(" / "), c.album),
                Rect::new(r.x + 10. * u, row.y + 25. * u, r.w - 20. * u, 20. * u),
                12.5 * u,
                0.67,
            );
            desc.foreground = true;
            desc.marquee = over.then_some(scene.time);
            scene.labels.push(desc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spotilyrics_render::{FontAvailability, SfPro};
    #[test]
    fn desktop_blur_control_follows_the_compositor() {
        for backdrop in [
            Backdrop::Radius,
            Backdrop::System,
            Backdrop::GnomeExtension,
            Backdrop::Unavailable,
        ] {
            let mut ui = Ui::default();
            ui.chrome.tab = 2;
            ui.chrome.backdrop = backdrop;
            ui.prefs.overlay_blur = 23;
            let mut scene = Scene::default();
            ui.settings(&mut scene, Rect::new(0., 0., 376., 449.), 1.);
            let blur = scene
                .labels
                .iter()
                .find(|l| l.content == "高斯模糊")
                .unwrap();
            let disabled = matches!(backdrop, Backdrop::GnomeExtension | Backdrop::Unavailable);
            assert_eq!(blur.alpha < 0.5, disabled);
            assert_eq!(
                ui.hits
                    .iter()
                    .any(|(_, t)| *t == Target::Slider(Slider::Blur)),
                backdrop == Backdrop::Radius
            );
            assert_eq!(
                ui.hits
                    .iter()
                    .any(|(_, t)| *t == Target::Tool(Tool::Set(Change::SystemBlur))),
                backdrop == Backdrop::System
            );
            assert!(
                ui.hits
                    .iter()
                    .any(|(_, t)| *t == Target::Slider(Slider::Stroke))
            );
        }
    }
    #[test]
    fn unavailable_font_options_are_dimmed_and_inert_for_every_profile() {
        for sf_pro in [
            None,
            Some(SfPro::Display),
            Some(SfPro::Text),
            Some(SfPro::Standard),
            Some(SfPro::System),
            Some(SfPro::Rounded),
        ] {
            for pingfang in [false, true] {
                let mut ui = Ui::default();
                ui.chrome.tab = 3;
                ui.chrome.fonts = FontAvailability { sf_pro, pingfang };
                let mut scene = Scene::default();
                ui.settings(&mut scene, Rect::new(0., 0., 376., 449.), 1.);
                let hints: Vec<_> = scene
                    .labels
                    .iter()
                    .filter(|l| l.content == "系统检测不到该字体")
                    .collect();
                assert_eq!(
                    hints.len(),
                    usize::from(sf_pro.is_none()) + usize::from(!pingfang)
                );
                for (title, installed, change) in [
                    (
                        ui.chrome.fonts.western_label(),
                        sf_pro.is_some(),
                        Change::SystemWestern(false),
                    ),
                    ("PingFang", pingfang, Change::SystemCjk(false)),
                ] {
                    let button = scene.labels.iter().find(|l| l.content == title).unwrap();
                    assert_eq!(button.alpha < 0.5, !installed);
                    let r = button.rect;
                    if !installed {
                        assert!(
                            hints
                                .iter()
                                .any(|hint| (hint.rect.y - r.y - r.h).abs() < 0.1)
                        );
                    }
                    ui.pointer = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                    ui.down();
                    ui.up(None);
                    assert_eq!(
                        ui.pending.take(),
                        Some(if installed {
                            Tool::Set(change)
                        } else {
                            Tool::Ignore
                        })
                    );
                }
            }
        }
    }
}
