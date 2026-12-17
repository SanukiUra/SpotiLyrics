use super::draw::{self, Stream};
use bytemuck::{Pod, Zeroable};
use wgpu::{
    self as g,
    BindingResource::{Sampler, TextureView},
};

#[repr(C)]
#[derive(Clone, Copy, Zeroable, Pod)]
struct Kernel {
    parameters: [f32; 4],
    pairs: [[f32; 4]; 40],
}
impl Kernel {
    fn new(sigma: f32) -> Self {
        let mut kernel = Self::zeroed();
        kernel.parameters[0] = 1.;
        if sigma < 0.1 {
            return kernel;
        }
        let radius = (3.6 * sigma).round().clamp(1., 160.) as usize;
        let weight = |x: usize| (-0.5 * (x as f64 / sigma as f64).powi(2)).exp();
        let norm = 1. + 2. * (1..=radius).map(weight).sum::<f64>();
        kernel.parameters = [(1. / norm) as f32, radius.div_ceil(2) as f32, sigma, 0.];
        for (i, x) in (1..=radius).step_by(2).enumerate() {
            let (a, b) = (weight(x), if x < radius { weight(x + 1) } else { 0. });
            let slot = &mut kernel.pairs[i / 2];
            let base = (i % 2) * 2;
            slot[base] = (x as f64 + b / (a + b)) as f32;
            slot[base + 1] = ((a + b) / norm) as f32;
        }
        kernel
    }
}
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Bank {
    size_and_axis: [f32; 4],
    table: [Kernel; 16],
}

pub struct Filter {
    pub input: g::TextureView,
    temp: g::TextureView,
    pub output: g::TextureView,
    pub size: [u32; 2],
    pipeline: g::RenderPipeline,
    passes: [(g::Buffer, g::BindGroup); 2],
    stream: Stream,
    tiles: Vec<[f32; 6]>,
    dirty: Vec<u32>,
    #[cfg(test)]
    pub(crate) filtered_tiles: usize,
    sigmas: Vec<f32>,
    uploaded: Vec<f32>,
    kernels: [Kernel; 16],
}
impl Filter {
    pub fn new(device: &g::Device, size: [u32; 2]) -> Self {
        let input = draw::target(device, "Gaussian input", size[0], size[1]);
        let temp = draw::target(device, "Gaussian temporary", size[0], size[1]);
        let output = draw::target(device, "Gaussian output", size[0], size[1]);
        let pipeline = draw::pipeline(
            device,
            include_str!("gaussian.wgsl"),
            ("vs", "fs"),
            draw::HDR,
            &[draw::instances(
                &g::vertex_attr_array![0=>Float32x4,1=>Float32x2],
            )],
            None,
            false,
        );
        let sampler = draw::linear(device);
        let passes = [&input, &temp].map(|source| {
            let params = draw::uniform(device, "Gaussian coefficients", &Bank::zeroed());
            let group = draw::group(
                device,
                &pipeline,
                &[
                    TextureView(source),
                    Sampler(&sampler),
                    params.as_entire_binding(),
                ],
            );
            (params, group)
        });
        Self {
            input,
            temp,
            output,
            size,
            pipeline,
            passes,
            stream: Stream::new(device),
            tiles: vec![],
            dirty: vec![],
            #[cfg(test)]
            filtered_tiles: 0,
            sigmas: vec![],
            uploaded: vec![],
            kernels: [Kernel::zeroed(); 16],
        }
    }
    pub fn resize(&mut self, device: &g::Device, size: [u32; 2]) {
        if self.size == size {
            return;
        }
        let [w, h] = size;
        self.input = draw::target(device, "Gaussian input", w, h);
        self.temp = draw::target(device, "Gaussian temporary", w, h);
        self.output = draw::target(device, "Gaussian output", w, h);
        self.size = size;
        self.uploaded.clear();
        let sampler = draw::linear(device);
        for ((params, group), source) in self.passes.iter_mut().zip([&self.input, &self.temp]) {
            *group = draw::group(
                device,
                &self.pipeline,
                &[
                    TextureView(source),
                    Sampler(&sampler),
                    params.as_entire_binding(),
                ],
            );
        }
    }
    fn kernel(&mut self, sigma: f32) -> f32 {
        if let Some(i) = self.sigmas.iter().position(|x| *x == sigma) {
            return i as f32;
        }
        let i = self.sigmas.len();
        if i >= 16 {
            return self
                .sigmas
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (**a - sigma).abs().total_cmp(&(**b - sigma).abs()))
                .unwrap()
                .0 as f32;
        }
        if self.kernels[i].parameters[2] != sigma || self.kernels[i].parameters[0] == 0. {
            self.kernels[i] = Kernel::new(sigma)
        }
        self.sigmas.push(sigma);
        i as f32
    }
    pub fn tile(&mut self, rect: [f32; 4], sigma: f32, glow: Option<f32>) {
        self.tile_with_reuse(rect, sigma, glow, false);
    }
    /// Reuse is valid only for identical source pixels in the same atlas
    /// rectangle. A change to the packing or kernel bank invalidates all tiles.
    pub fn tile_with_reuse(&mut self, rect: [f32; 4], sigma: f32, glow: Option<f32>, reuse: bool) {
        if !reuse {
            self.dirty.push(self.tiles.len() as u32);
        }
        let k = self.kernel(sigma);
        let g = glow.map_or(-1., |v| self.kernel(v));
        self.tiles.push([rect[0], rect[1], rect[2], rect[3], k, g])
    }
    pub fn run(
        &mut self,
        device: &g::Device,
        queue: &g::Queue,
        encoder: &mut g::CommandEncoder,
        input_changed: bool,
    ) -> bool {
        let tiles_changed = self.stream.write(device, queue, &self.tiles);
        let coefficients_changed = self.sigmas != self.uploaded;
        let rebuild = tiles_changed || coefficients_changed;
        #[cfg(test)]
        {
            self.filtered_tiles = 0;
        }
        if self.tiles.is_empty() {
            self.uploaded.clear();
            return false;
        }
        if !rebuild && (!input_changed || self.dirty.is_empty()) {
            self.sigmas.clear();
            self.tiles.clear();
            self.dirty.clear();
            return false;
        }
        let partial = !rebuild && self.dirty.len() < self.tiles.len();
        #[cfg(test)]
        {
            self.filtered_tiles = if partial {
                self.dirty.len()
            } else {
                self.tiles.len()
            };
        }
        let [w, h] = self.size.map(|x| x as f32);
        for (i, target) in [&self.temp, &self.output].into_iter().enumerate() {
            let (params, group) = &self.passes[i];
            let axis = if i == 0 {
                [w, h, 1. / w, 0.]
            } else {
                [w, h, 0., 1. / h]
            };
            if coefficients_changed {
                let bank = Bank {
                    size_and_axis: axis,
                    table: self.kernels,
                };
                let bytes = bytemuck::bytes_of(&bank);
                queue.write_buffer(
                    params,
                    0,
                    &bytes[..16 + self.sigmas.len() * size_of::<Kernel>()],
                );
            }
            // Each tap is clamped to its tile. The second pass only reads
            // freshly drawn horizontal strips, so only the final image needs
            // a load when the rest of the lyrics are stationary.
            let mut pass = draw::begin(
                encoder,
                target,
                "Separable Gaussian blur",
                partial && i == 1,
            );
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            if partial {
                for &index in &self.dirty {
                    self.stream.range(&mut pass, index..index + 1);
                }
            } else {
                self.stream.draw(&mut pass);
            }
        }
        std::mem::swap(&mut self.sigmas, &mut self.uploaded);
        self.sigmas.clear();
        self.tiles.clear();
        self.dirty.clear();
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hlsl_42_5_kernel() {
        let k = Kernel::new(42.5);
        assert_eq!(k.parameters[1], 77.);
        assert!((k.parameters[0] - 0.009389732).abs() < 1e-8);
        assert!((k.pairs[0][0] - 1.4997923).abs() < 1e-6);
        assert_eq!(k.pairs[38][0], 153.);
        assert!(
            (k.parameters[0] + 2. * k.pairs.iter().map(|p| p[1] + p[3]).sum::<f32>() - 1.).abs()
                < 1e-6
        )
    }
}
