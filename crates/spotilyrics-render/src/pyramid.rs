//! Build an area-filtered mip chain once per artwork upload. Both the
//! player and background choose a footprint-dependent level. Monochrome
//! controls use an independent coverage texture shared by all windows.
use super::draw;
use wgpu as g;

// 768px cover becomes 12px at level 6. Its boundary stays aligned to a
// texel at every level, so no sprite or transparent gutter leaks into it.
const LEVELS: u32 = 7;
const FORMAT: g::TextureFormat = g::TextureFormat::Rgba8Unorm;

pub fn atlas(device: &g::Device) -> g::Texture {
    device.create_texture(&g::TextureDescriptor {
        label: Some("Artwork and symbols"),
        size: g::Extent3d {
            width: 1024,
            height: 1024,
            depth_or_array_layers: 1,
        },
        mip_level_count: LEVELS,
        sample_count: 1,
        dimension: g::TextureDimension::D2,
        format: FORMAT,
        usage: g::TextureUsages::COPY_DST
            | g::TextureUsages::COPY_SRC
            | g::TextureUsages::TEXTURE_BINDING
            | g::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    })
}
pub struct Pyramid {
    reduce: g::RenderPipeline,
    passes: Vec<(g::BindGroup, g::TextureView)>,
}
impl Pyramid {
    pub fn new(device: &g::Device, atlas: &g::Texture) -> Self {
        let reduce = draw::pipeline(
            device,
            include_str!("pyramid.wgsl"),
            ("vs", "downsample"),
            FORMAT,
            &[],
            None,
            false,
        );
        let view = |level| {
            atlas.create_view(&g::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let sampler = draw::linear(device);
        let passes = (1..LEVELS)
            .map(|level| {
                let group = draw::group(
                    device,
                    &reduce,
                    &[
                        g::BindingResource::TextureView(&view(level - 1)),
                        g::BindingResource::Sampler(&sampler),
                    ],
                );
                (group, view(level))
            })
            .collect();
        Self { reduce, passes }
    }
    pub fn build(&self, encoder: &mut g::CommandEncoder) {
        for (source, output) in &self.passes {
            let mut pass = draw::begin(encoder, output, "Artwork prefilter", false);
            pass.set_pipeline(&self.reduce);
            pass.set_bind_group(0, source, &[]);
            pass.draw(0..4, 0..1);
        }
    }
    pub fn preserve(encoder: &mut g::CommandEncoder, current: &g::Texture, previous: &g::Texture) {
        for level in 0..LEVELS {
            let mut from = current.as_image_copy();
            let mut to = previous.as_image_copy();
            from.mip_level = level;
            to.mip_level = level;
            let side = 1024 >> level;
            encoder.copy_texture_to_texture(
                from,
                to,
                g::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}
