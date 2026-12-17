use super::{
    draw,
    typography::{Glyph, OVERSAMPLE, Typography},
};
use glyphon::{CacheKey, SwashContent};
use std::collections::HashMap;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::Format;
use wgpu as g;
#[derive(Clone, Copy)]
pub(crate) struct Sprite {
    pub page: usize,
    pub color: bool,
    pub tex: [f32; 4],
    pub offset: [f32; 2],
    pub size: [f32; 2],
}
// Alpha glyphs need only one channel. Allocate a separate RGBA page
// only when a color emoji actually appears. Pages are reused after repack.
struct Page {
    texture: g::Texture,
    color: bool,
    shelf: [u32; 3],
}
impl Page {
    fn allocate(&mut self, w: u32, h: u32) -> Option<[u32; 2]> {
        let side = self.texture.width();
        let [mut x, mut y, mut row_height] = self.shelf;
        if x + w > side {
            x = 0;
            y += row_height;
            row_height = 0;
        }
        if y + h > side {
            return None;
        }
        self.shelf = [x + w, y, row_height.max(h)];
        Some([x, y])
    }
}
pub(crate) struct Atlas {
    side: u32,
    pages: Vec<Page>,
    swash: ScaleContext,
    sprites: HashMap<(CacheKey, u16, u16), Option<Sprite>>,
}
impl Atlas {
    pub fn new(device: &g::Device) -> Self {
        Self {
            side: device.limits().max_texture_dimension_2d.min(2048),
            pages: vec![],
            swash: ScaleContext::new(),
            sprites: HashMap::new(),
        }
    }
    pub fn texture(&self, page: usize) -> Option<&g::Texture> {
        self.pages.get(page).map(|p| &p.texture)
    }
    pub fn reset(&mut self) {
        for p in &mut self.pages {
            p.shelf = [0; 3];
        }
        self.sprites.clear()
    }
    pub fn get(&self, g: &Glyph) -> Option<Sprite> {
        self.sprites
            .get(&(g.key, g.weight, g.optical))
            .copied()
            .flatten()
    }
    pub fn reserve(
        &mut self,
        glyph: &Glyph,
        ty: &mut Typography,
        ctx: &draw::Context<'_>,
        repacked: bool,
    ) -> bool {
        let key = (glyph.key, glyph.weight, glyph.optical);
        if self.sprites.contains_key(&key) {
            return true;
        }
        let Some(font) = ty.fonts.get_font(glyph.key.font_id) else {
            return true;
        };
        // A variable face can have the same pixel size and weight at
        // different display scales. Include optical size in the atlas key.
        let axes = std::iter::once(("wght", f32::from(glyph.weight)))
            .chain((glyph.optical != 0).then_some(("opsz", f32::from(glyph.optical) / 64.)));
        let mut scaler = self
            .swash
            .builder(font.as_swash())
            .size(f32::from_bits(glyph.key.font_size_bits))
            .variations(axes)
            .hint(false)
            .build();
        let Some(image) = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .render(&mut scaler, glyph.key.glyph_id) else {
            self.sprites.insert(key, None);
            return true;
        };
        let p = image.placement;
        if p.width == 0 || p.height == 0 {
            self.sprites.insert(key, None);
            return true;
        }
        // Clear the sampling gutter even after atlas reuse.
        // Rasterize the complete filter footprint, even when a subpixel
        // lift puts an outline just outside the last pixel center. One
        // outer gutter isolates bilinear taps from neighbouring sprites.
        let pad = OVERSAMPLE.ceil() as u32;
        let border = pad + 1;
        let w = p.width + 2 * border;
        let h = p.height + 2 * border;
        let side = self.side;
        if w > side || h > side {
            return false;
        }
        let color = matches!(image.content, SwashContent::Color);
        let found = self
            .pages
            .iter_mut()
            .enumerate()
            .filter(|(_, p)| p.color == color)
            .find_map(|(i, p)| Some((i, p.allocate(w, h)?)));
        let (page, [x, y]) = if let Some(slot) = found {
            slot
        } else {
            // Discard stale entries before growing. The second pass contains
            // just the visible set, including the two runs of a marquee.
            if !repacked && self.pages.iter().any(|p| p.color == color) {
                return false;
            }
            let format = if color {
                g::TextureFormat::Rgba8Unorm
            } else {
                g::TextureFormat::R8Unorm
            };
            let mut next = Page {
                texture: draw::texture(
                    ctx.device,
                    "Glyph page",
                    side,
                    side,
                    format,
                    g::TextureUsages::COPY_DST,
                ),
                color,
                shelf: [0; 3],
            };
            let slot = next.allocate(w, h).unwrap();
            self.pages.push(next);
            (self.pages.len() - 1, slot)
        };
        let channels = if color { 4 } else { 1 };
        let mut pixels = vec![0u8; (w * h * channels) as usize];
        for row in 0..p.height {
            let i = row as usize * p.width as usize;
            let dest = (((row + border) * w + border) * channels) as usize;
            let width = (p.width * channels) as usize;
            let out = &mut pixels[dest..dest + width];
            match image.content {
                SwashContent::Mask => out.copy_from_slice(&image.data[i..i + width]),
                SwashContent::Color => out.copy_from_slice(&image.data[4 * i..4 * i + width]),
                SwashContent::SubpixelMask => {
                    for (x, a) in out.iter_mut().enumerate() {
                        *a = image.data[4 * (i + x) + 1];
                    }
                }
            }
        }
        let mut copy = self.pages[page].texture.as_image_copy();
        copy.origin = g::Origin3d { x, y, z: 0 };
        ctx.queue.write_texture(
            copy,
            &pixels,
            g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * channels),
                rows_per_image: None,
            },
            g::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let tex = [x + 1, y + 1, w - 2, h - 2].map(|v| v as f32 / side as f32);
        self.sprites.insert(
            key,
            Some(Sprite {
                tex,
                page,
                color,
                offset: [
                    (p.left as f32 - pad as f32) / OVERSAMPLE,
                    -(p.top as f32 + pad as f32) / OVERSAMPLE,
                ],
                size: [(w - 2) as f32 / OVERSAMPLE, (h - 2) as f32 / OVERSAMPLE],
            }),
        );
        true
    }
}
