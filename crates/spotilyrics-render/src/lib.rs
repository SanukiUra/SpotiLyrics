//! Frame geometry and rendering. The original mesh uses normalized bottom-up positions.
mod draw;
mod gaussian;
mod material;
mod pyramid;
mod symbols;
pub use material::Material;
mod atlas;
mod gpu;
#[cfg(windows)]
mod layered;
pub mod lyrics;
pub mod mesh;
pub mod metrics;
mod presets;
mod text;
mod typography;
pub use gpu::{Graphics, Renderer};
pub use text::{Label, Sweep, TextStyle};
#[cfg(target_os = "android")]
pub use typography::set_android_font_locales;
pub use typography::{FontAvailability, FontOptions, Role, SfPro, Typography};
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
    pub fn scaled(self, scale: f32) -> Self {
        Self::new(
            self.x + self.w * (1. - scale) * 0.5,
            self.y + self.h * (1. - scale) * 0.5,
            self.w * scale,
            self.h * scale,
        )
    }
}
#[repr(u8)]
#[derive(Clone, Copy, PartialEq)]
pub enum Paint {
    White,
    Cover,
    Shadow,
    Play,
    Pause,
    Previous,
    Next,
    Shuffle,
    Repeat,
    RepeatOne,
    Wave,
    Chevron,
    Folder,
    Desktop,
    Settings,
    Expand,
    Search,
    Translate,
    Refresh,
    Close,
    Check,
    Back,
    Collapse,
    Brand,
    Panel,
    Accent,
    Dark,
    ColorWheel,
    Brightness,
}
#[derive(Clone, Copy, PartialEq)]
pub struct Shape {
    rect: Rect,
    paint: Paint,
    radius: f32,
    alpha: f32,
    sigma: f32,
    rgb: u32,
}
#[derive(Default)]
pub struct Scene<'a> {
    pub time: f64,
    pub material: Material,
    pub shapes: Vec<Shape>,
    pub labels: Vec<Label<'a>>,
    /// Shape index separating player controls from floating panels.
    pub foreground: Option<usize>,
    /// Draw onto a clear surface instead of the fluid background.
    pub transparent: bool,
    /// Whether another frame will follow this one during playback.
    pub continuous: bool,
}
impl Scene<'_> {
    pub fn add(&mut self, rect: Rect, paint: Paint, radius: f32, alpha: f32) {
        self.tinted(rect, paint, radius, alpha, 0xffffff);
    }
    /// Solid sRGB swatches and a value ramp share the rounded shape pipeline.
    pub fn tinted(&mut self, rect: Rect, paint: Paint, radius: f32, alpha: f32, rgb: u32) {
        if rect.w > 0. && rect.h > 0. && alpha > 0. {
            self.shapes.push(Shape {
                rect,
                paint,
                radius: radius.min(rect.w.min(rect.h) * 0.5),
                alpha,
                sigma: 0.,
                rgb: rgb & 0xffffff,
            })
        }
    }

    /// Share the exact same rounded outline through presses and swipes.
    /// Rect and sigma are both in physical pixels, including the DPI scale.
    pub fn cover(&mut self, rect: Rect, radius: f32, unit: f32, portrait: bool) {
        let side = rect.w.min(rect.h);
        if side <= 0. {
            return;
        }
        let (sigma, alpha) = if portrait && cfg!(target_os = "android") {
            (side * 0.018, 0.10)
        } else if portrait {
            (side * 0.025, 0.12)
        } else {
            ((side * 0.015).min(6. * unit), 0.16)
        };
        self.shapes.push(Shape {
            rect,
            paint: Paint::Shadow,
            radius: radius.min(side * 0.5),
            alpha,
            sigma,
            rgb: 0,
        });
        self.add(rect, Paint::Cover, radius, 1.);
    }
}

#[cfg(test)]
mod probes;
