use super::{draw, gaussian::Filter, mesh};
use std::{
    hash::{BuildHasher, RandomState},
    time::Instant,
};
use wgpu::{
    self as g,
    BindingResource::{Sampler, TextureView},
};
#[derive(Clone, Copy, Debug)]
pub struct Material {
    pub image_scale: f32,
    pub rotation_speed: f32,
    pub blur_scale: f32,
    pub render_scale: f32,
    pub plus_lighter: bool,
    pub artwork_only: bool,
    pub dpi: f32,
    pub extended_color: bool,
    pub dark: bool,
}
impl Default for Material {
    fn default() -> Self {
        Self {
            image_scale: 1.,
            rotation_speed: 1.,
            blur_scale: 1.,
            render_scale: if cfg!(target_os = "android") { 0.5 } else { 1. },
            plus_lighter: true,
            artwork_only: false,
            dpi: 1.,
            extended_color: !cfg!(target_os = "android"),
            dark: false,
        }
    }
}
struct Grid {
    points: g::Buffer,
    indices: g::Buffer,
    count: u32,
}
impl Grid {
    fn new(device: &g::Device, portrait: bool, preset: usize) -> Self {
        let data = mesh::create(portrait, preset, None, 2);
        Self {
            points: draw::buffer(device, "Lattice", &data.points, g::BufferUsages::VERTEX),
            indices: draw::buffer(
                device,
                "Mesh triangles",
                &data.indices,
                g::BufferUsages::INDEX,
            ),
            count: data.indices.len() as u32,
        }
    }
}
pub struct Background {
    grids: [Grid; 2],
    rotate: g::RenderPipeline,
    finish: g::RenderPipeline,
    uniforms: g::Buffer,
    images: g::BindGroup,
    surface: g::BindGroup,
    filter: Filter,
    pub previous: g::Texture,
    pub pyramid: super::pyramid::Pyramid,
    pub changed: Option<Instant>,
    pub initialized: bool,
    pub(super) artwork_rendered: bool,
    revision: u64,
}
fn dimensions([w, h]: [u32; 2], m: Material) -> [u32; 2] {
    if m.artwork_only {
        return [230; 2];
    }
    let factor = m.render_scale.clamp(0.125, 1.) / (4. * (80. / 42.5 * m.blur_scale).max(1.));
    [w, h].map(|x| ((x as f32 * factor).round_ties_even() as u32).max(64))
}
impl Background {
    pub fn new(
        device: &g::Device,
        format: g::TextureFormat,
        atlas: &g::Texture,
        screen: [u32; 2],
    ) -> Self {
        let shader =
            include_str!("material.wgsl").replace("SURFACE_SRGB", &format.is_srgb().to_string());
        let rotate = draw::pipeline(
            device,
            &shader,
            ("rotation", "blend"),
            draw::HDR,
            &[],
            Some(g::BlendState::ALPHA_BLENDING),
            false,
        );
        let finish = draw::pipeline(
            device,
            &shader,
            ("pinch", "finish"),
            format,
            &[g::VertexBufferLayout {
                array_stride: 24,
                step_mode: g::VertexStepMode::Vertex,
                attributes: &g::vertex_attr_array![0=>Float32x4,1=>Float32x2],
            }],
            None,
            true,
        );
        let previous = super::pyramid::atlas(device);
        let pyramid = super::pyramid::Pyramid::new(device, atlas);
        let uniforms = draw::uniform(device, "Material timing", &[0f32; 8]);
        let sampler = device.create_sampler(&g::SamplerDescriptor {
            mag_filter: g::FilterMode::Linear,
            min_filter: g::FilterMode::Linear,
            mipmap_filter: g::FilterMode::Linear,
            ..Default::default()
        });
        let images = draw::group(
            device,
            &rotate,
            &[
                TextureView(&atlas.create_view(&Default::default())),
                Sampler(&sampler),
                uniforms.as_entire_binding(),
                TextureView(&previous.create_view(&Default::default())),
            ],
        );
        let filter = Filter::new(device, dimensions(screen, Material::default()));
        let surface = draw::group(
            device,
            &finish,
            &[
                TextureView(&filter.output),
                Sampler(&sampler),
                uniforms.as_entire_binding(),
            ],
        );
        // SelectPresetSlot chooses independently for each orientation, once per view.
        let seed = RandomState::new();
        let grids = [false, true].map(|portrait| {
            let slot = if cfg!(test) {
                0
            } else {
                (seed.hash_one(portrait) % 5) as usize
            };
            Grid::new(device, portrait, slot)
        });
        Self {
            grids,
            rotate,
            finish,
            uniforms,
            images,
            surface,
            filter,
            previous,
            pyramid,
            changed: None,
            initialized: false,
            artwork_rendered: false,
            revision: 0,
        }
    }
    /// Only a settled static cover has a stable, time-independent output.
    pub fn static_revision(&self) -> Option<u64> {
        self.artwork_rendered.then_some(self.revision)
    }
    pub fn paint(&mut self, ctx: &mut draw::Context<'_>, time: f64, m: Material) {
        let [w, h] = ctx.size.map(|x| x as f32);
        let size = dimensions(ctx.size, m);
        if size != self.filter.size {
            self.artwork_rendered = false;
            self.filter.resize(ctx.device, size);
            self.surface = draw::group(
                ctx.device,
                &self.finish,
                &[
                    TextureView(&self.filter.output),
                    Sampler(&draw::linear(ctx.device)),
                    self.uniforms.as_entire_binding(),
                ],
            );
        }
        let [sw, sh] = size.map(|x| x as f32);
        let progress = self
            .changed
            .map_or(1., |t| (t.elapsed().as_secs_f32() / 0.9).min(1.));
        let portrait = w <= h;
        let crop = w.max(h) + 160. * m.dpi;
        let data = [
            time as f32,
            progress * progress * (3. - 2. * progress),
            w / h,
            m.rotation_speed,
            if m.artwork_only {
                w / crop
            } else {
                m.image_scale
            },
            if m.artwork_only {
                h / crop
            } else if portrait {
                0.92
            } else {
                1.
            },
            if m.dark { 1. / 15. } else { 0. },
            if m.artwork_only {
                -2.
            } else if m.extended_color && m.plus_lighter {
                1.
            } else if cfg!(target_os = "android") {
                -1.
            } else {
                0.
            },
        ];
        ctx.queue
            .write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&data));
        if !m.artwork_only || !self.artwork_rendered || progress < 1. {
            {
                let mut pass = draw::begin(
                    ctx.encoder,
                    &self.filter.input,
                    "Artwork fill and three moving layers",
                    false,
                );
                pass.set_pipeline(&self.rotate);
                pass.set_bind_group(0, &self.images, &[]);
                pass.draw(0..4, 0..if m.artwork_only { 1 } else { 4 });
            }
            let sigma = if m.artwork_only {
                0.4 * 25. + 0.6
            } else {
                (170. * m.blur_scale * (sw / w).min(sh / h)).max(0.01)
            };
            self.filter.tile([0., 0., sw, sh], sigma, None);
            self.filter.run(ctx.device, ctx.queue, ctx.encoder, true);
            self.revision = self.revision.wrapping_add(1);
            self.artwork_rendered = m.artwork_only && progress >= 1.;
        }
        let grid = &self.grids[usize::from(portrait)];
        let mut pass = draw::begin(ctx.encoder, ctx.view, "Pinch and material", false);
        pass.set_pipeline(&self.finish);
        pass.set_bind_group(0, &self.surface, &[]);
        pass.set_vertex_buffer(0, grid.points.slice(..));
        pass.set_index_buffer(grid.indices.slice(..), g::IndexFormat::Uint16);
        pass.draw_indexed(0..grid.count, 0, 0..1)
    }
}
