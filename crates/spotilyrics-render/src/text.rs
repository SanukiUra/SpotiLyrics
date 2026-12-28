use super::{
    Rect, Role, Typography,
    atlas::Atlas,
    draw,
    gaussian::Filter,
    typography::{Glyph, Paragraph},
};
use spotilyrics_anim::words::{Pose, shine_anchor};
use spotilyrics_core::{Row, Segment};
use std::{borrow::Cow, sync::Arc};
use wgpu::{
    self as g,
    BindingResource::{Sampler, TextureView},
};
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep<'a> {
    timing: &'a [Segment],
    now: i64,
}
impl<'a> Sweep<'a> {
    pub fn at(row: &'a Row, now: i64) -> Option<Self> {
        (!row.timing.is_empty()).then_some(Self {
            timing: &row.timing,
            now,
        })
    }
    /// Match native timed segments. Trim trailing whitespace, hold at the
    /// previous visible edge during gaps and interpolate through the space
    /// when the next segment starts. Overlapping segments never dim a glyph
    /// that another segment has already illuminated.
    fn distance(self, layout: &Paragraph, text: &str) -> f32 {
        let stops = layout.stops(text);
        let last = stops.len() - 1;
        let mut complete = 0usize;
        let mut edge = 0f32;
        for &[offset, len, start, end, _] in self.timing {
            if len <= 0 || offset < 0 || self.now < start {
                continue;
            }
            let from = (offset as usize).min(last);
            let to = stops[(offset.saturating_add(len) as usize).min(last)].visible;
            if to <= from {
                continue;
            }
            if self.now >= end {
                complete = complete.max(to);
                edge = edge.max(stops[to].x);
            } else {
                let start_x = stops[if complete > 0 && complete <= from {
                    complete
                } else {
                    from
                }]
                .x;
                let fraction =
                    self.now.saturating_sub(start) as f64 / end.saturating_sub(start).max(1) as f64;
                edge = edge.max(start_x + (stops[to].x - start_x) * fraction.clamp(0., 1.) as f32);
            }
        }
        if complete > 0 && complete >= stops[last].visible {
            layout.advance
        } else {
            edge
        }
    }
}
/// sRGB colors in 0xRRGGBB, with an outward stroke in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub color: u32,
    pub stroke_color: u32,
    pub stroke_width: f32,
}
impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: 0xffffff,
            stroke_color: 0,
            stroke_width: 0.,
        }
    }
}
impl TextStyle {
    // Atlas keys include width, but a color change only updates the
    // compositor. All 24-bit RGB values fit exactly in f32 attributes.
    fn stroke(self) -> u16 {
        (self.stroke_width.clamp(0., 32.) * 64.).round() as u16
    }
    fn colors(self) -> [f32; 2] {
        [self.color, self.stroke_color].map(|rgb| (rgb & 0xffffff) as f32)
    }
}

pub struct Label<'a> {
    pub content: Cow<'a, str>,
    pub rect: Rect,
    pub size: f32,
    pub role: Role,
    pub style: TextStyle,
    pub alpha: f32,
    pub highlight: f32,
    pub right: bool,
    pub center: bool,
    pub tail: bool,
    pub strip: bool,
    pub foreground: bool,
    pub scale: f32,
    pub blur: f32,
    pub unit: f32,
    /// Top and bottom gradient heights, in physical pixels.
    pub fade: [f32; 2],
    pub sweep: Option<Sweep<'a>>,
    pub poses: Vec<Pose>,
    pub marquee: Option<f64>,
    pub clip: Option<Rect>,
}
impl<'a> Label<'a> {
    pub fn new(content: impl Into<Cow<'a, str>>, rect: Rect, size: f32, alpha: f32) -> Self {
        Self {
            content: content.into(),
            rect,
            size,
            role: Role::Regular,
            style: TextStyle::default(),
            alpha,
            highlight: 1.,
            right: false,
            center: false,
            tail: false,
            strip: false,
            foreground: false,
            scale: 1.,
            blur: 0.,
            unit: 1.,
            fade: [0.; 2],
            sweep: None,
            poses: vec![],
            marquee: None,
            clip: None,
        }
    }
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }
}
struct Tile {
    screen: [f32; 4],
    storage: [f32; 4],
    glow: Option<f32>,
}
struct Prepared<'a> {
    label: &'a Label<'a>,
    layout: Arc<Paragraph>,
    clip: [f32; 4],
    tile: Option<Tile>,
    edge: Option<f32>,
    offsets: [Option<f32>; 2],
}
impl Prepared<'_> {
    fn x(&self, g: &Glyph) -> f32 {
        let label = self.label;
        let (r, edge, scale) = (label.rect, self.edge, label.scale);
        r.x + if label.strip && g.line_width * scale > r.w {
            let overflow = g.line_width * scale - r.w;
            let shift = edge
                .map_or_else(
                    || {
                        label.marquee.map_or(0., |time| {
                            -spotilyrics_anim::marquee(
                                g.line_width.into(),
                                r.w.into(),
                                scale.into(),
                                0.,
                                false,
                                time,
                            ) as f32
                        })
                    },
                    |p| p * scale - r.w * 0.5,
                )
                .clamp(0., overflow);
            if g.rtl { shift - overflow } else { -shift }
        } else if label.center {
            (r.w - g.line_width * scale) * 0.5
        } else if label.right || (label.tail && g.line_width * scale > r.w) {
            r.w - g.line_width * scale
        } else {
            0.
        }
    }
    fn resident(&self, g: &Glyph) -> bool {
        // Include bearing, scale, lift and blur bleed, while excluding
        // offscreen runs of long paragraphs and horizontal overlay strips.
        let l = self.label;
        let scale = l.scale;
        let y = l.rect.y + (l.rect.h - self.layout.height * scale) * 0.5 + g.baseline * scale;
        let [left, top, right, bottom] = self.tile.as_ref().map_or(self.clip, |t| {
            let [x, y, w, h] = t.screen;
            [x, y, x + w, y + h]
        });
        let pad = l.size * 1.8;
        if y < top - pad || y > bottom + pad {
            return false;
        }
        let x = self.x(g) + g.x * scale;
        self.offsets
            .into_iter()
            .flatten()
            .any(|dx| x + dx + g.advance * scale >= left - pad && x + dx <= right + pad)
    }
}
fn limits(r: Rect, screen: [u32; 2]) -> Option<[f32; 4]> {
    let [w, h] = screen.map(|x| x as f32);
    let clip = [
        r.x.max(0.),
        r.y.max(0.),
        (r.x + r.w).min(w),
        (r.y + r.h).min(h),
    ];
    (clip[0] < clip[2] && clip[1] < clip[3]).then_some(clip)
}
fn ndc([x, y, w, h]: [f32; 4], size: [u32; 2]) -> [f32; 4] {
    let sx = 2. / size[0] as f32;
    let sy = -2. / size[1] as f32;
    [x * sx - 1., y * sy + 1., w * sx, h * sy]
}
type Instance = [f32; 21];
type Run = (usize, std::ops::Range<u32>);

/// Previous-frame instance data for one static paragraph. Atlas addressing is
/// valid until a repack, and a retained Arc cannot alias a different layout.
struct Block {
    layout: Arc<Paragraph>,
    placement: Placement,
    glyphs: Vec<(usize, Instance)>,
}
#[derive(PartialEq)]
struct Placement {
    size: [u32; 2],
    delta: [f32; 2],
    clip: [f32; 4],
    dx: f32,
    rect: Rect,
    scale: f32,
    alpha: f32,
    highlight: f32,
    unit: f32,
    align: [bool; 4],
    style: TextStyle,
}
struct LayoutPass {
    pipeline: g::RenderPipeline,
    groups: Vec<g::BindGroup>,
    buffer: draw::Stream,
    items: Vec<Instance>,
    runs: Vec<Run>,
    previous_runs: Vec<Run>,
    blocks: Vec<Block>,
    used: usize,
    recording: Option<usize>,
    valid: bool,
    #[cfg(test)]
    replays: usize,
}
impl LayoutPass {
    fn new(device: &g::Device, format: g::TextureFormat, ink: bool) -> Self {
        let attrs = g::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x2,4=>Float32x4,5=>Float32x3];
        let max = g::BlendComponent {
            src_factor: g::BlendFactor::One,
            dst_factor: g::BlendFactor::One,
            operation: g::BlendOperation::Max,
        };
        let blend = if ink {
            g::BlendState {
                color: max,
                alpha: max,
            }
        } else {
            g::BlendState::ALPHA_BLENDING
        };
        let pipeline = draw::pipeline(
            device,
            include_str!("ink.wgsl"),
            ("vs", if ink { "ink" } else { "controls" }),
            format,
            &[draw::instances(&attrs)],
            Some(blend),
            false,
        );
        Self {
            pipeline,
            groups: vec![],
            buffer: draw::Stream::new(device),
            items: vec![],
            runs: vec![],
            previous_runs: vec![],
            blocks: vec![],
            used: 0,
            recording: None,
            valid: false,
            #[cfg(test)]
            replays: 0,
        }
    }
    fn invalidate(&mut self) {
        self.valid = false;
        self.blocks.clear();
        self.used = 0;
        self.recording = None;
    }
    fn replay(
        &mut self,
        item: &Prepared<'_>,
        size: [u32; 2],
        delta: [f32; 2],
        clip: [f32; 4],
        dx: f32,
    ) -> bool {
        self.recording = None;
        let l = item.label;
        if item.edge.is_some()
            || !l.poses.is_empty()
            || (l.strip && l.marquee.is_some() && item.layout.width * l.scale > l.rect.w)
        {
            return false;
        }
        let placement = Placement {
            size,
            delta,
            clip,
            dx,
            rect: l.rect,
            scale: l.scale,
            alpha: l.alpha,
            highlight: l.highlight,
            unit: l.unit,
            align: [l.center, l.right, l.tail, l.strip],
            style: l.style,
        };
        let i = self.used;
        self.used += 1;
        if let Some(block) = self.blocks.get_mut(i) {
            if placement == block.placement && Arc::ptr_eq(&item.layout, &block.layout) {
                let cached = std::mem::take(&mut block.glyphs);
                for &(page, glyph) in &cached {
                    self.push(page, glyph);
                }
                self.blocks[i].glyphs = cached;
                #[cfg(test)]
                {
                    self.replays += 1;
                }
                return true;
            }
            block.layout = item.layout.clone();
            block.placement = placement;
            block.glyphs.clear();
        } else {
            self.blocks.push(Block {
                layout: item.layout.clone(),
                placement,
                glyphs: vec![],
            });
        }
        self.recording = Some(i);
        false
    }
    // Consecutive glyphs sharing a page can be submitted together. Preserve
    // draw order for combining marks, overlapping scripts and color emoji.
    fn push(&mut self, page: usize, item: Instance) {
        if let Some(slot) = self.recording {
            self.blocks[slot].glyphs.push((page, item));
        }
        let i = self.items.len() as u32;
        if let Some((previous, range)) = self.runs.last_mut()
            && *previous == page
        {
            range.end = i + 1;
        } else {
            self.runs.push((page, i..i + 1));
        }
        self.items.push(item);
    }
    fn paint(
        &mut self,
        ctx: &mut draw::Context<'_>,
        atlas: &Atlas,
        target: &g::TextureView,
        load: bool,
    ) -> bool {
        self.blocks.truncate(self.used);
        self.used = 0;
        self.recording = None;
        let changed = self.buffer.write(ctx.device, ctx.queue, &self.items);
        self.items.clear();
        // The separate ink target outlives the swapchain frame. Control
        // passes paint over a fresh background and must always be drawn.
        if !load && self.valid && !changed && self.runs == self.previous_runs {
            self.runs.clear();
            return false;
        }
        while let Some(texture) = atlas.texture(self.groups.len()) {
            self.groups.push(draw::group(
                ctx.device,
                &self.pipeline,
                &[
                    TextureView(&texture.create_view(&Default::default())),
                    Sampler(&draw::linear(ctx.device)),
                ],
            ));
        }
        let mut pass = draw::begin(ctx.encoder, target, "Glyph planes", load);
        pass.set_pipeline(&self.pipeline);
        for (page, range) in &self.runs {
            pass.set_bind_group(0, &self.groups[*page], &[]);
            self.buffer.range(&mut pass, range.clone());
        }
        std::mem::swap(&mut self.previous_runs, &mut self.runs);
        self.runs.clear();
        self.valid = true;
        true
    }
}
#[derive(Clone, Copy)]
pub(super) struct Backdrop<'a> {
    pub texture: &'a g::Texture,
    pub artwork: Option<(u64, f32)>,
    pub controls: &'a [super::Shape],
}
#[derive(Default)]
struct Snapshot {
    artwork: Option<(u64, f32)>,
    size: [u32; 2],
    bounds: [u32; 4],
    controls: Vec<super::Shape>,
}
impl Snapshot {
    /// PlusLighter reads pixels before labels and panels. A moving progress
    /// bar outside that rectangle must not invalidate the snapshot.
    fn update(
        &mut self,
        artwork: Option<(u64, f32)>,
        size: [u32; 2],
        bounds: [u32; 4],
        controls: &[super::Shape],
    ) -> bool {
        if artwork.is_none() {
            self.artwork = None;
            return true;
        }
        let [left, top, right, bottom] = bounds.map(|v| v as f32);
        let visible = controls.iter().filter(|shape| {
            let r = shape.rect;
            // Include the antialias fringe and Gaussian support in scene.wgsl.
            let bleed = 1. + 3. * shape.sigma;
            r.x - bleed < right
                && r.y - bleed < bottom
                && r.x + r.w + bleed > left
                && r.y + r.h + bleed > top
        });
        if self.artwork == artwork
            && self.size == size
            && self.bounds == bounds
            && visible.clone().eq(&self.controls)
        {
            return false;
        }
        self.artwork = artwork;
        self.size = size;
        self.bounds = bounds;
        self.controls.clear();
        self.controls.extend(visible.copied());
        true
    }
}
struct Layer {
    filter: Filter,
    backdrop: g::Texture,
    snapshot: Snapshot,
    group: g::BindGroup,
    viewport: [u32; 2],
}

fn reclaim_after_resize(
    old: [u32; 2],
    current: [u32; 2],
    allocated: [u32; 2],
    needed: [u32; 2],
) -> bool {
    // A short lyric, a gap or a disappearing translation must not cause
    // reallocation on the next word. Reclaim only after a real resize and
    // leave enough headroom for adjacent lines within the same viewport.
    let area = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h);
    old != current && area(allocated) >= 2 * area(needed)
}
pub struct Text {
    pub(crate) scrolling: bool,
    pub typography: Typography,
    atlas: Atlas,
    regular: LayoutPass,
    front: LayoutPass,
    ink: LayoutPass,
    composite: g::RenderPipeline,
    buffer: draw::Stream,
    quads: Vec<[f32; 20]>,
    layer: Option<Layer>,
    #[cfg(test)]
    pub(crate) blur_count: usize,
    #[cfg(test)]
    pub(crate) ink_count: usize,
}
impl Text {
    pub fn new(device: &g::Device, format: g::TextureFormat) -> Self {
        let atlas = Atlas::new(device);
        let regular = LayoutPass::new(device, format, false);
        let front = LayoutPass::new(device, format, false);
        let ink = LayoutPass::new(device, draw::HDR, true);
        let attrs =
            g::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x4,3=>Float32x4,4=>Float32x4];
        let composite = draw::pipeline(
            device,
            include_str!("composite.wgsl"),
            ("vs", "compose"),
            format,
            &[draw::instances(&attrs)],
            Some(g::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            false,
        );
        Self {
            typography: Typography::default(),
            scrolling: false,
            atlas,
            regular,
            front,
            ink,
            composite,
            buffer: draw::Stream::new(device),
            quads: vec![],
            layer: None,
            #[cfg(test)]
            blur_count: 0,
            #[cfg(test)]
            ink_count: 0,
        }
    }
    fn prepare<'a>(
        &mut self,
        ctx: &mut draw::Context<'_>,
        labels: &'a [Label<'a>],
        canvas: Option<Backdrop<'_>>,
    ) -> Result<(Vec<Prepared<'a>>, [f32; 2]), String> {
        self.scrolling = false;
        let mut items = Vec::new();
        let mut width = 0u32;
        let mut height = 0u32;
        let mut x = 0u32;
        let mut y = 0u32;
        let maximum = ctx.device.limits().max_texture_dimension_2d;
        for label in labels {
            let r = label.rect;
            let Some(clip) = limits(label.clip.unwrap_or(r), ctx.size) else {
                continue;
            };
            if r.w <= 0. || r.h <= 0. || r.y + r.h + 64. < clip[1] || r.y - 64. > clip[3] {
                continue;
            }
            let is_lyric = label.role.lyric() && !label.foreground;
            let layout = self.typography.shape(
                &label.content,
                label.role,
                label.size,
                (is_lyric && !label.strip).then_some(r.w),
            );
            let tile = if is_lyric {
                let glow = label
                    .poses
                    .iter()
                    .any(|p| p.glow > 0.)
                    .then_some(5. * label.unit);
                let pad = (4. * label.blur.max(glow.unwrap_or(0.))
                    + label.size * 0.35
                    + label.style.stroke_width)
                    .ceil();
                let left = (r.x - pad).max(clip[0] - pad).floor();
                let top = (r.y - pad).max(clip[1] - pad).floor();
                let tw = ((r.x + r.w + pad).min(clip[2] + pad) - left).ceil() as u32;
                let th = ((r.y + r.h + pad).min(clip[3] + pad) - top).ceil() as u32;
                if tw == 0 || th == 0 {
                    continue;
                }
                if y + th > maximum {
                    x = width;
                    y = 0
                }
                if x + tw > maximum || th > maximum {
                    return Err("Lyrics layer exceeds GPU texture dimensions".into());
                }
                let storage = [x, y, tw, th].map(|v| v as f32);
                width = width.max(x + tw);
                y += th;
                height = height.max(y);
                Some(Tile {
                    screen: [left, top, tw as f32, th as f32],
                    storage,
                    glow,
                })
            } else {
                None
            };
            let edge = label.sweep.map(|s| s.distance(&layout, &label.content));
            let offsets = if let Some(t) = label.marquee
                && !is_lyric
                && layout.width > r.w
            {
                self.scrolling |= layout.width.round() > r.w.round();
                let dx = spotilyrics_anim::marquee(
                    layout.width.into(),
                    r.w.into(),
                    1.,
                    0.,
                    layout.rtl,
                    t,
                ) as f32;
                let step = (layout.width + 40.) * if layout.rtl { -1. } else { 1. };
                [Some(dx + step), Some(dx)]
            } else {
                [Some(0.), None]
            };
            items.push(Prepared {
                label,
                edge,
                offsets,
                layout,
                clip,
                tile,
            })
        }
        // Only the visible lyric rectangle needs a background for
        // coverage-correct additive blending. Reuse it across frames.
        let mut bounds = [ctx.size[0], ctx.size[1], 0, 0];
        if canvas.is_some() {
            for item in items.iter().filter(|item| item.tile.is_some()) {
                let [l, t, r, b] = item.clip;
                bounds[0] = bounds[0].min(l.floor() as u32);
                bounds[1] = bounds[1].min(t.floor() as u32);
                bounds[2] = bounds[2].max(r.ceil() as u32);
                bounds[3] = bounds[3].max(b.ceil() as u32);
            }
        }
        let [left, top, right, bottom] = bounds;
        let back_size = [
            right.saturating_sub(left).max(1),
            bottom.saturating_sub(top).max(1),
        ];
        let back_format = canvas.map_or(draw::HDR, |c| c.texture.format());
        let size = [
            width.next_multiple_of(64).min(maximum),
            height.next_multiple_of(128).min(maximum),
        ];
        if width == 0 && self.layer.as_ref().is_some_and(|l| l.viewport != ctx.size) {
            self.layer = None;
        }
        if width > 0
            && self.layer.as_ref().is_none_or(|l| {
                l.filter.size[0] < width
                    || l.filter.size[1] < height
                    || reclaim_after_resize(l.viewport, ctx.size, l.filter.size, size)
                    || l.backdrop.width() < back_size[0]
                    || l.backdrop.height() < back_size[1]
                    || (canvas.is_none() && l.backdrop.width() > 1)
                    || reclaim_after_resize(
                        l.viewport,
                        ctx.size,
                        [l.backdrop.width(), l.backdrop.height()],
                        back_size,
                    )
                    || l.backdrop.format() != back_format
            })
        {
            let filter = if let Some(mut layer) = self.layer.take() {
                layer.filter.resize(ctx.device, size);
                layer.filter
            } else {
                Filter::new(ctx.device, size)
            };
            let backdrop = draw::texture(
                ctx.device,
                "Lyrics backdrop",
                back_size[0],
                back_size[1],
                back_format,
                g::TextureUsages::COPY_DST,
            );
            let group = draw::group(
                ctx.device,
                &self.composite,
                &[
                    TextureView(&filter.output),
                    Sampler(&draw::linear(ctx.device)),
                    TextureView(&backdrop.create_view(&Default::default())),
                    TextureView(&filter.input),
                ],
            );
            self.ink.valid = false;
            self.layer = Some(Layer {
                filter,
                group,
                backdrop,
                snapshot: Snapshot::default(),
                viewport: ctx.size,
            })
        }
        if width > 0
            && let (Some(source), Some(layer)) = (canvas, &mut self.layer)
            && layer
                .snapshot
                .update(source.artwork, ctx.size, bounds, source.controls)
        {
            let mut from = source.texture.as_image_copy();
            from.origin = g::Origin3d {
                x: left,
                y: top,
                z: 0,
            };
            ctx.encoder.copy_texture_to_texture(
                from,
                layer.backdrop.as_image_copy(),
                g::Extent3d {
                    width: back_size[0],
                    height: back_size[1],
                    depth_or_array_layers: 1,
                },
            );
        }
        for attempt in 0..2 {
            if items.iter().all(|item| {
                item.layout
                    .glyphs
                    .iter()
                    .filter(|g| item.resident(g))
                    .all(|g| {
                        self.atlas.reserve(
                            g,
                            item.label.style.stroke(),
                            &mut self.typography,
                            ctx,
                            attempt > 0,
                        )
                    })
            }) {
                return Ok((items, [left as f32, top as f32]));
            }
            if attempt == 0 {
                self.atlas.reset();
                self.ink.invalidate();
                self.regular.invalidate();
                self.front.invalidate();
            }
        }
        Err("Glyph exceeds the maximum page dimensions".into())
    }
    pub fn paint(
        &mut self,
        ctx: &mut draw::Context<'_>,
        labels: &[Label<'_>],
        canvas: Option<Backdrop<'_>>,
    ) -> Result<(), String> {
        let (items, origin) = self.prepare(ctx, labels, canvas)?;
        self.quads.clear();
        for item in &items {
            let l = item.label;
            if let (Some(tile), Some(layer)) = (&item.tile, &mut self.layer) {
                let dim = layer.filter.size;
                let [sw, sh] = dim.map(|x| x as f32);
                let [left, top, w, h] = ndc(tile.screen, ctx.size);
                let [x, y, tw, th] = tile.storage;
                let [a, b, c, d] = item.clip;
                let [top_fade, bottom_fade] = l.fade;
                // Identity passes only copy the HDR ink. In particular, an
                // ordinary moving wipe must not rerun its neighbors' blur.
                let filtered = l.blur > 0. || tile.glow.is_some();
                let fade_scale = ((d - b) / (top_fade + bottom_fade).max(1.)).min(1.);
                let [color, stroke] = l.style.colors();
                self.quads.push([
                    left,
                    top,
                    w,
                    h,
                    x / sw,
                    y / sh,
                    tw / sw,
                    th / sh,
                    a,
                    b,
                    c,
                    d,
                    top_fade * fade_scale,
                    bottom_fade * fade_scale,
                    f32::from(canvas.is_some()),
                    f32::from(filtered),
                    origin[0],
                    origin[1],
                    color,
                    stroke,
                ]);
                let replayed = emit(
                    &self.atlas,
                    &mut self.ink,
                    item,
                    dim,
                    [x - tile.screen[0], y - tile.screen[1]],
                    [x, y, x + tw, y + th],
                    0.,
                );
                if filtered {
                    layer
                        .filter
                        .tile_with_reuse(tile.storage, l.blur, tile.glow, replayed);
                }
            } else {
                let output = if l.foreground {
                    &mut self.front
                } else {
                    &mut self.regular
                };
                for dx in item.offsets.into_iter().flatten() {
                    emit(&self.atlas, output, item, ctx.size, [0.; 2], item.clip, dx);
                }
            }
        }
        if !self.quads.is_empty()
            && let Some(layer) = &mut self.layer
        {
            let changed = self.ink.paint(ctx, &self.atlas, &layer.filter.input, false);
            #[cfg(test)]
            if changed {
                self.ink_count += 1;
            }
            let _filtered = layer
                .filter
                .run(ctx.device, ctx.queue, ctx.encoder, changed);
            #[cfg(test)]
            if _filtered {
                self.blur_count += 1;
            }
            self.buffer.write(ctx.device, ctx.queue, &self.quads);
            let mut pass = draw::begin(ctx.encoder, ctx.view, "Feathered lyric viewport", true);
            pass.set_pipeline(&self.composite);
            pass.set_bind_group(0, &layer.group, &[]);
            self.buffer.draw(&mut pass)
        }
        if !self.regular.items.is_empty() || self.regular.used > 0 {
            self.regular.paint(ctx, &self.atlas, ctx.view, true);
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn filtered_tiles(&self) -> usize {
        self.layer.as_ref().unwrap().filter.filtered_tiles
    }
    #[cfg(test)]
    pub(crate) fn replays(&self) -> usize {
        self.regular.replays + self.front.replays + self.ink.replays
    }
    pub fn paint_front(&mut self, ctx: &mut draw::Context<'_>) {
        if !self.front.items.is_empty() || self.front.used > 0 {
            self.front.paint(ctx, &self.atlas, ctx.view, true);
        }
    }
}
fn glyph_anchor(g: &Glyph, p: &Paragraph, pose: &Pose) -> f32 {
    let mut left = g.x;
    let mut right = g.x + g.advance;
    let mut count = 0;
    for a in p.glyphs.iter().filter(|a| {
        a.start >= pose.word.start && a.end <= pose.word.end && a.baseline == g.baseline
    }) {
        left = left.min(a.x);
        right = right.max(a.x + a.advance);
        count += 1
    }
    shine_anchor(g.x - left, g.advance, right - left, count)
}
fn emit(
    atlas: &Atlas,
    out: &mut LayoutPass,
    item: &Prepared<'_>,
    size: [u32; 2],
    delta: [f32; 2],
    clip: [f32; 4],
    dx: f32,
) -> bool {
    if out.replay(item, size, delta, clip, dx) {
        return true;
    }
    let (label, p) = (item.label, &item.layout);
    let r = label.rect;
    let scale = label.scale;
    let edge = item.edge;
    let origin_y = delta[1] + r.y + (r.h - p.height * scale) * 0.5;
    let [color, stroke] = label.style.colors();
    for g in &p.glyphs {
        let Some(sprite) = atlas.get(g, label.style.stroke()) else {
            continue;
        };
        let mut move_y = 0.;
        let mut move_x = 0.;
        let mut glow = 0.;
        let mut expansion = 1.;
        let i = label.poses.partition_point(|v| v.bytes.end <= g.start);
        if let Some(pose) = label.poses.get(i).filter(|v| v.bytes.start <= g.start) {
            move_y = -pose.lift * label.unit;
            glow = pose.glow;
            expansion = pose.scale;
            if expansion != 1. {
                move_x = (1. - expansion) * g.advance * glyph_anchor(g, p, pose);
            }
        }
        let origin_x = delta[0] + item.x(g) + dx;
        let bearing = (sprite.offset[0] + g.offset) * expansion + move_x;
        let x = origin_x + (g.x + bearing) * scale;
        let y = origin_y + (g.baseline + sprite.offset[1] * expansion) * scale + move_y;
        let [w, h] = sprite.size.map(|v| v * expansion * scale);
        if x + w <= clip[0] || y + h <= clip[1] || x >= clip[2] || y >= clip[3] {
            continue;
        }
        let [x, y, wnd, hnd] = ndc([x, y, w, h], size);
        let [u, v, du, dv] = sprite.tex;
        // Feather grows from zero at entry and shrinks at the end,
        // preventing a sudden patch of light on the first/last frame.
        let feather = edge.map_or(0., |d| {
            (10. * label.unit)
                .min(g.line_width * 0.5)
                .min(d)
                .min(p.advance - d)
                .max(0.)
        });
        let (a, b) = match edge {
            Some(distance) if distance >= p.advance => (65536., 65536.),
            Some(distance) if distance > 0. => {
                let local = distance - g.before;
                let start = if g.rtl {
                    local - g.advance + bearing
                } else {
                    local - bearing
                } * scale;
                (start, start + if g.rtl { w } else { -w })
            }
            _ => (-65536., -65536.),
        };
        let [l, t, r, bottom] = clip;
        out.push(
            sprite.page,
            [
                x,
                y,
                wnd,
                hnd,
                u,
                v,
                du,
                dv,
                a,
                b,
                feather,
                glow,
                label.alpha,
                label.highlight,
                l,
                t,
                r,
                bottom,
                f32::from(sprite.color),
                color,
                stroke,
            ],
        )
    }
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_layers_shrink_after_a_resize_but_not_between_lines() {
        let large = [2560, 1440];
        let small = [640, 480];
        let allocated = [1408, 2304];
        assert!(reclaim_after_resize(large, small, allocated, [640, 896]));
        assert!(!reclaim_after_resize(large, large, allocated, [640, 896]));
        assert!(!reclaim_after_resize(
            large,
            [2480, 1420],
            allocated,
            [1344, 2176]
        ));
    }
    #[test]
    fn backdrop_tracks_only_pixels_below_the_lyrics() {
        use crate::{Paint, Scene};
        let mut snapshot = Snapshot::default();
        let size = [800, 600];
        let bounds = [400, 60, 795, 580];
        let cover = Some((9, 1.));
        let mut scene = Scene::default();
        scene.add(Rect::new(20., 500., 128., 4.), Paint::White, 1., 0.7);
        assert!(snapshot.update(cover, size, bounds, &scene.shapes));
        scene.shapes[0].rect.w += 40.;
        assert!(!snapshot.update(cover, size, bounds, &scene.shapes));
        // The cover ends before the lyrics but the shadow extends into them.
        scene.cover(Rect::new(80., 85., 315., 315.), 5., 1., false);
        assert!(snapshot.update(cover, size, bounds, &scene.shapes));
        assert_eq!(snapshot.controls.len(), 1);
        scene.shapes[1].alpha += 0.05;
        assert!(snapshot.update(cover, size, bounds, &scene.shapes));
        assert!(!snapshot.update(cover, size, bounds, &scene.shapes));
        assert!(snapshot.update(cover, size, bounds, &[]));
        assert!(snapshot.update(Some((10, 1.)), size, bounds, &[]));
        assert!(snapshot.update(cover, size, bounds, &[]));
        assert!(snapshot.update(Some((9, 1.5)), size, bounds, &[]));
        assert!(snapshot.update(cover, [900, 600], bounds, &[]));
        assert!(snapshot.update(cover, size, bounds, &[]));
        assert!(snapshot.update(cover, size, [420, 60, 795, 580], &[]));
        assert!(snapshot.update(None, size, bounds, &[]));
        assert!(snapshot.update(None, size, bounds, &[]));
        assert!(snapshot.update(cover, size, bounds, &[]));
    }
    #[test]
    fn non_bmp_syllables_use_cluster_boundaries() {
        let row = Row {
            text: "海🎵岸".into(),
            timing: vec![[1, 2, 100, 300, 0], [3, 1, 300, 400, 0]],
            ..Default::default()
        };
        let mut ty = Typography::default();
        let p = ty.shape(&row.text, Role::Lyric, 36., None);
        let x = |ms| Sweep::at(&row, ms).unwrap().distance(&p, &row.text);
        let stops = p.stops(&row.text);
        assert_eq!(x(90), 0.);
        assert!((x(200) - (stops[1].x + stops[3].x) * 0.5).abs() < 0.001);
        assert_eq!(x(300), stops[3].x);
        assert_eq!(x(600), p.advance);
    }
    #[test]
    fn holds_over_gaps_then_interpolates_through_spaces() {
        let row = Row {
            text: "A  BC ".into(),
            timing: vec![[0, 3, 0, 100, 0], [3, 1, 300, 500, 0], [4, 2, 500, 750, 0]],
            ..Default::default()
        };
        let mut ty = Typography::default();
        let p = ty.shape(&row.text, Role::Lyric, 36., None);
        let stops = p.stops(&row.text);
        let x = |ms| Sweep::at(&row, ms).unwrap().distance(&p, &row.text);
        for ms in [100, 110, 299, 300] {
            assert_eq!(x(ms), stops[1].x);
        }
        assert!((x(400) - (stops[1].x + stops[4].x) * 0.5).abs() < 0.001);
        assert_eq!(x(750), p.advance);
        assert_eq!(x(30), stops[1].x * 0.3);
    }
    #[test]
    fn overlapping_segments_advance_without_reversing() {
        let row = Row {
            text: "ABC".into(),
            timing: vec![[0, 1, 0, 900, 0], [1, 1, 400, 600, 0], [2, 1, 750, 950, 0]],
            ..Default::default()
        };
        let mut ty = Typography::default();
        let p = ty.shape(&row.text, Role::Lyric, 36., None);
        let x = |ms| Sweep::at(&row, ms).unwrap().distance(&p, &row.text);
        for ms in 1..=960 {
            assert!(x(ms) >= x(ms - 1), "backward at {ms}");
        }
        assert_eq!(x(600), p.stops(&row.text)[2].x);
        assert_eq!(x(950), p.advance);
    }
}
