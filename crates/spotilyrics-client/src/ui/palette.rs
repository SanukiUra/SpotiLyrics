//! A draft stays in HSV while editing, including when the value is zero.
//! Only the final sRGB color is saved. The two windows read the same draft.
use super::{Panel, Press, Target, Tool, Ui, chrome::text};
use crate::prefs::{Change, Prefs};
use spotilyrics_render::{Label, Paint, Rect, Role, Scene};
use std::f32::consts::TAU;

const PRESETS: [u32; 10] = [
    0xffffff, 0x000000, 0xff5266, 0xff9648, 0xffdb58, 0x62e39c, 0x52d9f5, 0x508bff, 0xaf87ff,
    0xff8cd6,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    Text,
    Stroke,
}
impl Part {
    fn title(self) -> &'static str {
        match self {
            Self::Text => "文字颜色",
            Self::Stroke => "描边颜色",
        }
    }
    fn color(self, p: &Prefs) -> u32 {
        match self {
            Self::Text => p.overlay_text_color,
            Self::Stroke => p.overlay_stroke_color,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Edit(Part),
    Preset(u32),
    Wheel,
    Brightness,
    Cancel,
    Apply,
}

#[derive(Clone, Copy, Debug)]
struct Hsv {
    hue: f32,
    saturation: f32,
    value: f32,
}
impl Hsv {
    fn from_rgb(rgb: u32) -> Self {
        let [r, g, b] = [16, 8, 0].map(|shift| ((rgb >> shift) & 255) as f32 / 255.);
        let value = r.max(g).max(b);
        let range = value - r.min(g).min(b);
        let sector = if range == 0. {
            0.
        } else if r == value {
            (g - b) / range
        } else if g == value {
            2. + (b - r) / range
        } else {
            4. + (r - g) / range
        };
        Self {
            hue: (sector / 6.).rem_euclid(1.),
            saturation: if value == 0. { 0. } else { range / value },
            value,
        }
    }
    fn rgb(self) -> u32 {
        let channel = |offset: f32| {
            let primary = (((self.hue + offset).rem_euclid(1.) * 6. - 3.).abs() - 1.).clamp(0., 1.);
            (255. * self.value * (1. - self.saturation * (1. - primary))).round() as u32
        };
        channel(0.) << 16 | channel(2. / 3.) << 8 | channel(1. / 3.)
    }
    fn pick(&mut self, action: Action, r: Rect, (x, y): (f32, f32)) {
        match action {
            Action::Preset(rgb) => *self = Self::from_rgb(rgb),
            Action::Wheel => {
                let x = 2. * (x - r.x) / r.w - 1.;
                let y = 2. * (y - r.y) / r.h - 1.;
                self.hue = (y.atan2(x) / TAU).rem_euclid(1.);
                self.saturation = x.hypot(y).min(1.);
                // Selecting a hue from a black outline must give immediate feedback.
                if self.value == 0. {
                    self.value = 1.;
                }
            }
            Action::Brightness => self.value = ((x - r.x) / r.w).clamp(0., 1.),
            _ => (),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Editor {
    part: Part,
    hsv: Hsv,
}
impl Editor {
    pub(super) fn change(self) -> Change {
        let rgb = self.hsv.rgb();
        match self.part {
            Part::Text => Change::OverlayTextColor(rgb),
            Part::Stroke => Change::OverlayStrokeColor(rgb),
        }
    }
}

fn dot(scene: &mut Scene<'_>, x: f32, y: f32, radius: f32, rgb: u32) {
    let diameter = 2. * radius;
    scene.tinted(
        Rect::new(x - radius, y - radius, diameter, diameter),
        Paint::White,
        radius,
        1.,
        rgb,
    );
}
fn handle(scene: &mut Scene<'_>, x: f32, y: f32, rgb: u32, u: f32) {
    dot(scene, x, y, 10. * u, 0x191b22);
    dot(scene, x, y, 9. * u, 0xffffff);
    dot(scene, x, y, 6.5 * u, rgb);
}

impl Ui {
    pub(crate) fn dismiss_palette(&mut self) -> bool {
        if self.palette.take().is_some() {
            self.cancel();
            return true;
        }
        false
    }
    pub(super) fn color_preview(&self) -> Option<Editor> {
        if self.chrome.panel != Panel::Settings {
            return None;
        }
        let mut draft = self.palette?;
        if let Some(Press {
            target: Target::Palette(action @ (Action::Wheel | Action::Brightness)),
            rect,
            ..
        }) = self.press
        {
            draft.hsv.pick(action, rect, self.pointer);
        }
        Some(draft)
    }
    pub(super) fn finish_palette_input(&mut self, action: Action, rect: Rect) {
        let (x, y) = self.pointer;
        if !matches!(action, Action::Wheel | Action::Brightness) && !rect.contains(x, y) {
            return;
        }
        match action {
            Action::Edit(part) => {
                self.palette = Some(Editor {
                    part,
                    hsv: Hsv::from_rgb(part.color(&self.prefs)),
                })
            }
            Action::Cancel => self.palette = None,
            Action::Apply => {
                if let Some(draft) = self.palette.take() {
                    self.pending = Some(Tool::Set(draft.change()));
                }
            }
            action => {
                if let Some(draft) = &mut self.palette {
                    draft.hsv.pick(action, rect, self.pointer);
                }
            }
        }
    }
    fn palette_hit(&mut self, r: Rect, action: Action) -> bool {
        self.hits.push((r, Target::Palette(action)));
        r.contains(self.pointer.0, self.pointer.1)
    }
    pub(super) fn color_buttons(&mut self, scene: &mut Scene<'_>, row: Rect, u: f32) {
        let width = (row.w - 10. * u) * 0.5;
        let height = (row.h - 4. * u).min(42. * u);
        let center = row.y + row.h * 0.5;
        for (i, part) in [Part::Text, Part::Stroke].into_iter().enumerate() {
            let x = row.x + (width + 10. * u) * i as f32;
            let cell = Rect::new(x, center - height * 0.5, width, height);
            let hover = self.palette_hit(Rect::new(x, row.y, width, row.h), Action::Edit(part));
            scene.add(
                cell,
                Paint::White,
                11. * u,
                if hover { 0.16 } else { 0.085 },
            );
            let radius = (height * 0.30).min(10. * u);
            dot(scene, x + 21. * u, center, radius + u, 0x868991);
            dot(scene, x + 21. * u, center, radius, part.color(&self.prefs));
            text(
                scene,
                part.title(),
                Rect::new(x + 40. * u, cell.y, width - 68. * u, height),
                14. * u,
                Role::Medium,
                0.97,
                false,
            );
            scene.add(
                Rect::new(x + width - 27. * u, center - 7. * u, 14. * u, 14. * u),
                Paint::Chevron,
                0.,
                0.72,
            );
        }
    }
    pub(super) fn palette_panel(&mut self, scene: &mut Scene<'_>, r: Rect, u: f32, editor: Editor) {
        let (x, w) = (r.x + 20. * u, r.w - 40. * u);
        let hsv = editor.hsv;
        let rgb = hsv.rgb();
        let header = Rect::new(x, r.y + 5. * u, w * 0.5, 44. * u);
        text(
            scene,
            editor.part.title(),
            header,
            19. * u,
            Role::Bold,
            1.,
            false,
        );
        dot(scene, x + w - 98. * u, r.y + 27. * u, 10. * u, 0x999ba3);
        dot(scene, x + w - 98. * u, r.y + 27. * u, 9. * u, rgb);
        let mut hex = Label::new(
            format!("#{rgb:06X}"),
            Rect::new(x + w - 84. * u, header.y, 84. * u, header.h),
            15. * u,
            0.92,
        )
        .role(Role::Medium);
        hex.right = true;
        hex.foreground = true;
        scene.labels.push(hex);

        // Preview over both light and dark content even when the overlay is
        // closed. Keep the preview's font, stroke and scale tied to the draft.
        let prefs = self.overlay_preview();
        let sample_h = (r.h * 0.111).min(56. * u);
        let half = (w - 8. * u) * 0.5;
        for (i, bg) in [0x424c62, 0xe2e7f0].into_iter().enumerate() {
            let rect = Rect::new(
                x + (half + 8. * u) * i as f32,
                r.y + 52. * u,
                half,
                sample_h,
            );
            scene.tinted(rect, Paint::White, 12. * u, 1., bg);
            let size = (prefs.overlay_size as f32 * u)
                .min(sample_h * 0.55)
                .min(half * 0.202);
            let mut label = Label::new("歌词 Aa", rect, size, 1.).role(Role::Lyric);
            label.style = prefs.overlay_style(u);
            label.center = true;
            label.foreground = true;
            scene.labels.push(label);
        }
        let palette_y = r.y + 52. * u + sample_h + 6. * u;
        let pitch = w / PRESETS.len() as f32;
        let palette_h = (r.h * 0.087).min(44. * u);
        for (i, color) in PRESETS.into_iter().enumerate() {
            let cell = Rect::new(x + pitch * i as f32, palette_y, pitch, palette_h);
            let over = self.palette_hit(cell, Action::Preset(color));
            let (cx, cy) = (cell.x + 0.5 * pitch, cell.y + palette_h * 0.5);
            let radius = pitch.min(palette_h) * 0.33;
            if color == rgb || over {
                dot(
                    scene,
                    cx,
                    cy,
                    radius + 3.6 * u,
                    if color == rgb { 0xffffff } else { 0x93969c },
                );
                dot(scene, cx, cy, radius + 2. * u, 0x252733);
            } else if color == 0 {
                dot(scene, cx, cy, radius + u, 0x878991);
            }
            dot(scene, cx, cy, radius, color);
        }
        let footer = r.y + r.h - 58. * u;
        let bar = Rect::new(x + 53. * u, footer - 50. * u, w - 111. * u, 40. * u);
        let top = palette_y + palette_h + 8. * u;
        let side = (bar.y - top - 10. * u).min(w - 22. * u);
        let wheel = Rect::new(x + (w - side) * 0.5, top, side, side);
        self.palette_hit(wheel, Action::Wheel);
        scene.add(wheel, Paint::ColorWheel, side * 0.5, 1.);
        let angle = TAU * hsv.hue;
        let position = |direction: f32| side * (1. + hsv.saturation * direction) * 0.5;
        let bright = Hsv { value: 1., ..hsv }.rgb();
        handle(
            scene,
            wheel.x + position(angle.cos()),
            wheel.y + position(angle.sin()),
            bright,
            u,
        );

        self.palette_hit(bar, Action::Brightness);
        let y = bar.y + bar.h * 0.5;
        text(
            scene,
            "明度",
            Rect::new(x, bar.y, 40. * u, bar.h),
            14. * u,
            Role::Medium,
            0.92,
            false,
        );
        scene.tinted(
            Rect::new(bar.x, y - 5. * u, bar.w, 10. * u),
            Paint::Brightness,
            5. * u,
            1.,
            bright,
        );
        handle(scene, bar.x + bar.w * hsv.value, y, rgb, u);
        text(
            scene,
            format!("{:.0}%", 100. * hsv.value),
            Rect::new(x + w - 42. * u, bar.y, 46. * u, bar.h),
            13. * u,
            Role::Medium,
            0.88,
            true,
        );

        for (i, (caption, action)) in [("取消", Action::Cancel), ("确定", Action::Apply)]
            .into_iter()
            .enumerate()
        {
            let cell = Rect::new(x + i as f32 * (half + 8. * u), footer, half, 42. * u);
            let over = self.palette_hit(cell, action);
            if action == Action::Apply {
                scene.add(cell, Paint::Accent, 12. * u, if over { 1. } else { 0.94 });
            } else {
                scene.add(cell, Paint::White, 12. * u, if over { 0.18 } else { 0.1 });
            }
            let mut label = Label::new(caption, cell, 15. * u, 1.).role(Role::Medium);
            if action == Action::Apply {
                label.style.color = 0x10291e;
            }
            label.foreground = true;
            label.center = true;
            scene.labels.push(label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::chrome::Slider;

    #[test]
    fn opening_and_saving_preserves_srgb() {
        for color in PRESETS {
            assert_eq!(Hsv::from_rgb(color).rgb(), color);
        }
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(5) {
                    let color = r << 16 | g << 8 | b;
                    assert_eq!(Hsv::from_rgb(color).rgb(), color);
                }
            }
        }
    }

    #[test]
    fn palette_drags_preview_without_committing_and_cancel_restores_both_parts() {
        let mut ui = Ui::default();
        ui.chrome.panel = Panel::Settings;
        let saved = ui.prefs.clone();
        let r = Rect::new(10., 20., 100., 100.);
        ui.pointer = (60., 70.);
        ui.finish_palette_input(Action::Edit(Part::Stroke), r);
        ui.hits.push((r, Target::Palette(Action::Wheel)));
        ui.pointer = (12., 21.);
        ui.down();
        assert!(!ui.is_dragging_control());
        ui.pointer = (60., 70.);
        ui.down();
        assert!(ui.is_dragging_control());
        ui.pointer = (180., 70.);
        assert_eq!(ui.overlay_preview().overlay_stroke_color, 0xff0000);
        ui.up(None);
        ui.finish_palette_input(Action::Brightness, Rect::new(110., 60., 140., 20.));
        assert_eq!(ui.overlay_preview().overlay_stroke_color, 0x800000);
        assert_eq!(
            ui.overlay_preview().overlay_text_color,
            saved.overlay_text_color
        );
        assert_eq!(ui.prefs, saved);
        assert!(ui.pending.is_none());
        ui.pointer = (60., 70.);
        ui.finish_palette_input(Action::Cancel, r);
        assert_eq!(*ui.overlay_preview(), saved);

        ui.finish_palette_input(Action::Edit(Part::Text), r);
        ui.finish_palette_input(Action::Preset(0x123456), r);
        assert_eq!(ui.overlay_preview().overlay_text_color, 0x123456);
        assert_eq!(
            ui.overlay_preview().overlay_stroke_color,
            saved.overlay_stroke_color
        );
        ui.finish_palette_input(Action::Apply, r);
        assert_eq!(
            ui.pending.take(),
            Some(Tool::Set(Change::OverlayTextColor(0x123456)))
        );
        assert!(ui.palette.is_none());
        ui.finish_palette_input(Action::Edit(Part::Stroke), r);
        ui.finish_palette_input(Action::Preset(0x454545), r);
        assert!(ui.dismiss_palette());
        assert_eq!(*ui.overlay_preview(), saved);
        assert!(ui.pending.is_none());
    }

    #[test]
    fn overlay_sliders_preview_clamped_values_until_release() {
        for (kind, change) in [
            (Slider::Stroke, Change::OverlayStrokeWidth(40)),
            (Slider::Blur, Change::OverlayBlur(40)),
            (Slider::Overlay, Change::OverlaySize(42)),
        ] {
            let mut ui = Ui::default();
            let mut expected = ui.prefs.clone();
            expected.change(change);
            ui.hits
                .push((Rect::new(0., 0., 100., 20.), Target::Slider(kind)));
            ui.pointer = (50., 10.);
            ui.down();
            ui.pointer.0 = 150.;
            assert_eq!(*ui.overlay_preview(), expected);
            assert_eq!(ui.prefs, Prefs::default());
            ui.cancel();
            assert_eq!(*ui.overlay_preview(), ui.prefs);
            assert!(ui.pending.is_none());
            ui.pointer.0 = 50.;
            ui.down();
            ui.pointer.0 = 150.;
            ui.up(None);
            assert_eq!(ui.pending.take(), Some(Tool::Set(change)));
        }
    }

    #[test]
    fn compact_and_scaled_panels_keep_all_color_controls_reachable() {
        for (width, height, u) in [(338., 373., 1.), (832., 1030., 2.)] {
            let mut ui = Ui::default();
            ui.chrome.panel = Panel::Settings;
            let mut scene = Scene::default();
            let rect = Rect::new(10., 20., width, height);
            ui.palette_panel(
                &mut scene,
                rect,
                u,
                Editor {
                    part: Part::Text,
                    hsv: Hsv::from_rgb(0x123456),
                },
            );
            assert_eq!(ui.hits.len(), PRESETS.len() + 4);
            for (hit, target) in ui.hits.clone() {
                assert!(hit.w > 0. && hit.h > 0.);
                assert!(
                    rect.contains(hit.x, hit.y)
                        && rect.contains(hit.x + hit.w - 1., hit.y + hit.h - 1.)
                );
                ui.pointer = (hit.x + 0.5 * hit.w, hit.y + 0.5 * hit.h);
                ui.down();
                assert_eq!(ui.press.unwrap().target, target);
                ui.cancel();
            }
        }
    }
}
