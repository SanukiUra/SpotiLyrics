use super::{
    draw,
    typography::{Glyph, OVERSAMPLE, Typography},
};
use glyphon::{CacheKey, SwashContent};
use std::collections::HashMap;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::{Format, Join, Stroke};
use wgpu as g;
#[derive(Clone, Copy)]
pub(crate) struct Sprite {
    pub page: usize,
    pub color: bool,
    pub tex: [f32; 4],
    pub offset: [f32; 2],
    pub size: [f32; 2],
}
// Regular masks use one channel, outlined glyphs use two (fill and
// outer coverage). Only native color emoji need a four-channel page.
struct Page {
    texture: g::Texture,
    format: g::TextureFormat,
    shelf: [u32; 3],
}
impl Page {
    fn allocate(&mut self, w: u32, h: u32) -> Option<[u32; 2]> {
        let side = self.texture.width();
        if w > side || h > side {
            return None;
        }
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
    sprites: HashMap<(CacheKey, u16, u16, u16), Option<Sprite>>,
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
    pub fn get(&self, g: &Glyph, stroke: u16) -> Option<Sprite> {
        self.sprites
            .get(&(g.key, g.weight, g.optical, stroke))
            .copied()
            .flatten()
    }
    pub fn reserve(
        &mut self,
        glyph: &Glyph,
        stroke: u16,
        ty: &mut Typography,
        ctx: &draw::Context<'_>,
        repacked: bool,
    ) -> bool {
        let key = (glyph.key, glyph.weight, glyph.optical, stroke);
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
        let radius = f32::from(stroke) * OVERSAMPLE / 64.;
        let pad = OVERSAMPLE.ceil() as u32 + radius.ceil() as u32;
        let border = pad + 1;
        let w = p.width + 2 * border;
        let h = p.height + 2 * border;
        let side = self.side;
        if w > side || h > side {
            return false;
        }
        let color = matches!(image.content, SwashContent::Color) && stroke == 0;
        let (format, channels) = if color {
            (g::TextureFormat::Rgba8Unorm, 4)
        } else if stroke > 0 {
            (g::TextureFormat::Rg8Unorm, 2)
        } else {
            (g::TextureFormat::R8Unorm, 1)
        };
        let found = self
            .pages
            .iter_mut()
            .enumerate()
            .filter(|(_, p)| p.format == format)
            .find_map(|(i, p)| Some((i, p.allocate(w, h)?)));
        let (page, [x, y]) = if let Some(slot) = found {
            slot
        } else {
            // Discard stale entries before growing. The second pass contains
            // just the visible set, including the two runs of a marquee.
            if !repacked && self.pages.iter().any(|p| p.format == format) {
                return false;
            }
            // The two-line overlay and the picker sample have a much
            // smaller working set than the scrolling view.
            let side = if channels == 2 {
                side.min(1024.max(w).max(h))
            } else {
                side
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
                format,
                shelf: [0; 3],
            };
            let slot = next.allocate(w, h).unwrap();
            self.pages.push(next);
            (self.pages.len() - 1, slot)
        };
        let mut pixels = vec![0u8; (w * h * channels) as usize];
        for row in 0..p.height {
            let i = row as usize * p.width as usize;
            let dest = (((row + border) * w + border) * channels) as usize;
            let width = (p.width * channels) as usize;
            let out = &mut pixels[dest..dest + width];
            match (image.content, channels) {
                (SwashContent::Mask, 1) => out.copy_from_slice(&image.data[i..i + width]),
                (SwashContent::Color, 4) => out.copy_from_slice(&image.data[4 * i..4 * i + width]),
                _ => {
                    for (x, pixel) in out.chunks_exact_mut(channels as usize).enumerate() {
                        pixel[0] = match image.content {
                            SwashContent::Color => image.data[4 * (i + x) + 3],
                            SwashContent::Mask => image.data[i + x],
                            SwashContent::SubpixelMask => image.data[4 * (i + x) + 1],
                        };
                    }
                }
            }
        }
        if stroke > 0 {
            // Stroke the same variable-font path as the fill. A centered
            // stroke extends by half its width on the outside. The fill
            // mask stays intact for the moving wipe, including at joins.
            let style = Stroke {
                width: 2. * radius,
                join: Join::Round,
                ..Default::default()
            };
            if !matches!(image.content, SwashContent::Color)
                && let Some(outline) = Render::new(&[Source::Outline])
                    .format(Format::Alpha)
                    .style(style)
                    .render(&mut scaler, glyph.key.glyph_id)
            {
                let q = outline.placement;
                let dx = border as i32 + q.left - p.left;
                let dy = border as i32 + p.top - q.top;
                for (row, line) in outline
                    .data
                    .chunks_exact(q.width.max(1) as usize)
                    .enumerate()
                {
                    let y = dy + row as i32;
                    if !(1..h as i32 - 1).contains(&y) {
                        continue;
                    }
                    for (col, &alpha) in line.iter().enumerate() {
                        let x = dx + col as i32;
                        if (1..w as i32 - 1).contains(&x) {
                            pixels[((y as u32 * w + x as u32) * 2 + 1) as usize] = alpha;
                        }
                    }
                }
            } else {
                bitmap_outline(&mut pixels, w as usize, radius);
            }
            for rg in pixels.chunks_exact_mut(2) {
                // Union before bilinear sampling keeps a smooth outer edge
                // even for subpixel radii and adjacent counters.
                let (fill, line) = (u16::from(rg[0]), u16::from(rg[1]));
                rg[1] = (fill + ((255 - fill) * line + 127) / 255) as u8;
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
        let side = self.pages[page].texture.width();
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

/// Color bitmap strikes have no scalable path. Expand the alpha silhouette
/// with a round disk in the same oversampled grid. Only boundary pixels
/// can contribute to the exterior, and this runs once per cached strike.
fn bitmap_outline(rg: &mut [u8], width: usize, radius: f32) {
    let height = rg.len() / (2 * width);
    let reach = radius.ceil() as usize;
    let weights: Vec<_> = (0..=reach)
        .map(|dy| {
            (0..=reach)
                .map(|dx| {
                    let distance = (dx as f32).hypot(dy as f32);
                    (radius + 1. - distance).clamp(0., 1.)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let i = (y * width + x) * 2;
            let a = rg[i];
            if a == 0
                || [i - 2, i + 2, i - 2 * width, i + 2 * width]
                    .iter()
                    .all(|&n| rg[n] == 255)
            {
                continue;
            }
            for v in y.saturating_sub(reach).max(1)..=(y + reach).min(height - 2) {
                for u in x.saturating_sub(reach).max(1)..=(x + reach).min(width - 2) {
                    let weight = weights[y.abs_diff(v)][x.abs_diff(u)];
                    if weight > 0. && (x, y) != (u, v) {
                        let j = (v * width + u) * 2 + 1;
                        let edge = weight * f32::from(a);
                        rg[j] = rg[j].max(edge.round() as u8);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_bitmap_outline_keeps_the_sampling_gutter_clear() {
        let mut rg = vec![0u8; 11 * 11 * 2];
        rg[(5 * 11 + 5) * 2] = 255;
        bitmap_outline(&mut rg, 11, 2.5);
        let stroke = |x: usize, y: usize| rg[(y * 11 + x) * 2 + 1];
        assert_eq!(stroke(3, 5), 255);
        assert_eq!(stroke(5, 2), 128);
        assert_eq!(stroke(3, 3), stroke(7, 7));
        assert_eq!(stroke(8, 8), 0);
        assert_eq!(stroke(0, 5), 0);
    }
}
