//! Frame geometry and rendering. The original mesh uses normalized bottom-up positions.
mod cover_panel;
mod draw;
pub use cover_panel::CoverPanel;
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
pub use text::{Label, Sweep};
#[cfg(target_os = "android")]
pub use typography::set_android_font_locales;
pub use typography::{FontAvailability, FontOptions, Role, Typography};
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
}
#[derive(Clone, Copy, PartialEq)]
pub struct Shape {
    rect: Rect,
    paint: Paint,
    radius: f32,
    alpha: f32,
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
    pub cover_panel: Option<CoverPanel>,
}
impl Scene<'_> {
    pub fn add(&mut self, rect: Rect, paint: Paint, radius: f32, alpha: f32) {
        if rect.w > 0. && rect.h > 0. && alpha > 0. {
            self.shapes.push(Shape {
                rect,
                paint,
                radius: radius.min(rect.w.min(rect.h) * 0.5),
                alpha,
            })
        }
    }
}

#[cfg(test)]
mod probes;
