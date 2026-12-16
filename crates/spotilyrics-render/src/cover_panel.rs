//! Rounded transparent album-art background for desktop lyrics. Crop and
//! convolve only when the image, size or blur changes. Opacity is applied
//! after convolution, independently from the glyph and highlight passes.
use super::{draw, gaussian::Filter};
use wgpu::{
    self as g,
    BindingResource::{Sampler, TextureView},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverPanel {
    pub opacity: f32,
    pub sigma: f32,
    pub corner: f32,
}
pub(super) struct CoverPass {
    crop: g::RenderPipeline,
    display: g::RenderPipeline,
    image: g::BindGroup,
    result: g::BindGroup,
    uniform: g::Buffer,
    filter: Filter,
    last: Option<[f32; 4]>,
    size: [u32; 2],
}
impl CoverPass {
    pub fn new(device: &g::Device, texture: &g::Texture) -> Self {
        let pipeline = |name| {
            draw::pipeline(
                device,
                include_str!("cover_panel.wgsl"),
                ("vs", name),
                draw::HDR,
                &[],
                None,
                false,
            )
        };
        let crop = pipeline("crop");
        let display = pipeline("panel");
        let uniform = draw::uniform(device, "Cover panel", &[0f32; 4]);
        let filter = Filter::new(device, [1, 1]);
        let sampler = device.create_sampler(&g::SamplerDescriptor {
            mag_filter: g::FilterMode::Linear,
            min_filter: g::FilterMode::Linear,
            mipmap_filter: g::FilterMode::Linear,
            ..Default::default()
        });
        let bind = |p: &g::RenderPipeline, v: &g::TextureView| {
            draw::group(
                device,
                p,
                &[
                    TextureView(v),
                    Sampler(&sampler),
                    uniform.as_entire_binding(),
                ],
            )
        };
        let image = bind(&crop, &texture.create_view(&Default::default()));
        let result = bind(&display, &filter.output);
        Self {
            crop,
            display,
            uniform,
            filter,
            image,
            result,
            last: None,
            size: [0, 0],
        }
    }
    pub fn invalidate(&mut self) {
        self.size = [0, 0];
    }
    pub fn paint(&mut self, ctx: &mut draw::Context<'_>, style: CoverPanel) -> bool {
        let [w, h] = ctx.size;
        let params = [
            w as f32,
            h as f32,
            style.corner.min(w.min(h) as f32 * 0.5),
            style.opacity.clamp(0., 1.),
        ];
        if self.last != Some(params) {
            ctx.queue
                .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&params));
            self.last = Some(params);
        }
        // Keep the whole Gaussian support even on dense displays. The crop
        // pass includes an area-prefilter for the reduced resolution.
        let scale = (style.sigma / 16.).ceil().max(1.) as u32;
        let size = [w.div_ceil(scale), h.div_ceil(scale)];
        let resized = size != self.filter.size;
        if resized {
            self.filter.resize(ctx.device, size);
            self.result = draw::group(
                ctx.device,
                &self.display,
                &[
                    TextureView(&self.filter.output),
                    Sampler(&draw::linear(ctx.device)),
                    self.uniform.as_entire_binding(),
                ],
            );
        }
        let dirty = resized || self.size != ctx.size;
        if dirty {
            let mut pass =
                draw::begin(ctx.encoder, &self.filter.input, "Desktop cover crop", false);
            pass.set_pipeline(&self.crop);
            pass.set_bind_group(0, &self.image, &[]);
            pass.draw(0..4, 0..1);
            self.size = ctx.size;
        }
        self.filter.tile(
            [0., 0., size[0] as f32, size[1] as f32],
            style.sigma / scale as f32,
            None,
        );
        let computed = self.filter.run(ctx.device, ctx.queue, ctx.encoder, dirty);
        let mut pass = draw::begin(ctx.encoder, ctx.view, "Rounded desktop cover", false);
        pass.set_pipeline(&self.display);
        pass.set_bind_group(0, &self.result, &[]);
        pass.draw(0..4, 0..1);
        computed
    }
}
