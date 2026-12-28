//! One summed-area table per SVG symbol. Evaluating the integral at the
//! four corners of a screen pixel accounts for *all* covered texels. It
//! also keeps a shrinking or fractionally positioned stroke the same weight.
use resvg::{tiny_skia, usvg};
use wgpu as g;

const COLS: usize = 10;
const ROWS: usize = 2;
const SIDE: usize = 384; // sixteen samples per vector unit
const STRIDE: usize = (SIDE + 1) * COLS;
const HEIGHT: usize = (SIDE + 1) * ROWS;

fn rasterize(side: usize) -> tiny_skia::Pixmap {
    let tree = usvg::Tree::from_str(include_str!("icons.svg"), &usvg::Options::default())
        .expect("built-in symbols");
    let mut pixmap = tiny_skia::Pixmap::new((side * COLS) as u32, (side * ROWS) as u32).unwrap();
    let transform = tiny_skia::Transform::from_scale(
        pixmap.width() as f32 / tree.size().width(),
        pixmap.height() as f32 / tree.size().height(),
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    pixmap
}
fn areas() -> Vec<u32> {
    let icons = rasterize(SIDE);
    let mut sums = vec![0; STRIDE * HEIGHT];
    // Each cell includes a zero row and column. Restarting the integral
    // per symbol keeps it independent of neighbouring artwork.
    for row in 0..ROWS {
        for col in 0..COLS {
            let origin = (row * STRIDE + col) * (SIDE + 1);
            for y in 0..SIDE {
                let start = ((row * SIDE + y) * COLS + col) * SIDE;
                let mut row_sum = 0;
                for x in 0..SIDE {
                    let p = origin + (y + 1) * STRIDE + x + 1;
                    row_sum += u32::from(icons.pixels()[start + x].alpha());
                    sums[p] = sums[p - STRIDE] + row_sum;
                    debug_assert!(sums[p] <= 1 << 24, "symbol integral loses f32 precision");
                }
            }
        }
    }
    sums
}
pub fn upload(device: &g::Device, queue: &g::Queue) -> g::TextureView {
    let texture = super::draw::texture(
        device,
        "Symbol coverage integrals",
        STRIDE as u32,
        HEIGHT as u32,
        g::TextureFormat::R32Uint,
        g::TextureUsages::COPY_DST,
    );
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&areas()),
        g::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(STRIDE as u32 * 4),
            rows_per_image: None,
        },
        texture.size(),
    );
    texture.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Paint, draw, gpu, pyramid};

    // Independent reference: integrate the original SVG rasterized at
    // double the production resolution, directly by geometric overlap.
    fn reference(src: &tiny_skia::Pixmap, icon: usize, x: f32, y: f32, size: f32) -> f32 {
        const N: usize = SIDE * 2;
        let step = N as f32 / size;
        let origin = (icon / COLS * N * COLS + icon % COLS) * N;
        let (a, b) = (x * step, y * step);
        let mut sum = 0.;
        for r in b.floor() as usize..((b + step).ceil() as usize).min(N) {
            let h = (b + step).min(r as f32 + 1.) - b.max(r as f32);
            for c in a.floor() as usize..((a + step).ceil() as usize).min(N) {
                let w = (a + step).min(c as f32 + 1.) - a.max(c as f32);
                sum += w * h * f32::from(src.pixels()[origin + r * COLS * N + c].alpha());
            }
        }
        sum / (step * step)
    }

    #[test]
    fn svg_controls_match_pixel_areas() {
        let instance = g::Instance::new(&g::InstanceDescriptor::default());
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&g::RequestAdapterOptions::default()))
        else {
            assert!(std::env::var_os("SPOTILYRICS_REQUIRE_GPU").is_none());
            return;
        };
        let (device, queue) =
            pollster::block_on(adapter.request_device(&g::DeviceDescriptor::default())).unwrap();
        let expected = rasterize(2 * SIDE);
        let format = g::TextureFormat::Rgba8Unorm;
        const CELL: u32 = 192;
        const W: u32 = CELL * 5;
        const H: u32 = CELL * 4;
        let target = draw::texture(
            &device,
            "Symbol test",
            W,
            H,
            format,
            g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
        );
        let view = target.create_view(&Default::default());
        let (pipeline, group) = gpu::controls(
            &device,
            format,
            &pyramid::atlas(&device),
            &upload(&device, &queue),
        );
        let read = device.create_buffer(&g::BufferDescriptor {
            label: Some("Control readback"),
            size: u64::from(W * H * 4),
            usage: g::BufferUsages::MAP_READ | g::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut stream = draw::Stream::new(&device);
        assert_eq!(
            usize::from(Paint::Brand as u8 - Paint::Play as u8),
            COLS * ROWS
        );
        for (dpi, pressure) in [
            (1., 1.),
            (1.25, 0.88),
            (1.5, 0.94),
            (2., 1.),
            (3., 1.),
            (3.5, 1.),
            (4., 0.96),
        ] {
            let mut scene = crate::Scene::default();
            let mut shapes = vec![];
            let icons = [
                Paint::Play,
                Paint::Pause,
                Paint::Previous,
                Paint::Next,
                Paint::Shuffle,
                Paint::Repeat,
                Paint::RepeatOne,
                Paint::Wave,
                Paint::Chevron,
                Paint::Folder,
                Paint::Desktop,
                Paint::Settings,
                Paint::Expand,
                Paint::Search,
                Paint::Translate,
                Paint::Refresh,
                Paint::Close,
                Paint::Check,
                Paint::Back,
                Paint::Collapse,
            ];
            assert_eq!(icons.len(), COLS * ROWS);
            for (id, icon) in icons.into_iter().enumerate() {
                let size = match id {
                    0 | 1 => 39.6,
                    2 | 3 => 30.6,
                    7 => 17.,
                    8 => 15.,
                    _ => 19.8,
                } * dpi
                    * pressure;
                let x = (id % 5) as f32 * CELL as f32 + (CELL as f32 - size) * 0.5 + 0.351;
                let y = (id / 5) as f32 * CELL as f32 + (CELL as f32 - size) * 0.5 + 0.627;
                scene.add(crate::Rect::new(x, y, size, size), icon, 0., 1.);
                shapes.push((x, y, size));
            }
            let quads: Vec<_> = scene
                .shapes
                .iter()
                .map(|shape| shape.quad(2. / W as f32, -2. / H as f32))
                .collect();
            stream.write(&device, &queue, &quads);
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = draw::begin(&mut encoder, &view, "Symbols", false);
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &group, &[]);
                stream.draw(&mut pass);
            }
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                g::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: g::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(4 * W),
                        rows_per_image: None,
                    },
                },
                target.size(),
            );
            queue.submit([encoder.finish()]);
            let slice = read.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(g::MapMode::Read, move |done| tx.send(done).unwrap());
            device.poll(g::PollType::Wait).unwrap();
            rx.recv().unwrap().unwrap();
            let data = slice.get_mapped_range();
            let mut worst: f32 = 0.;
            for (id, (x, y, size)) in shapes.into_iter().enumerate() {
                let (mut edges, mut abs) = (0, 0.);
                for row in y.floor() as u32 - 1..=(y + size).ceil() as u32 {
                    for col in x.floor() as u32 - 1..=(x + size).ceil() as u32 {
                        let value = f32::from(data[((row * W + col) * 4) as usize + 3]);
                        let wanted = reference(&expected, id, col as f32 - x, row as f32 - y, size);
                        abs += (wanted - value).abs();
                        if (2.0..253.0).contains(&wanted) {
                            edges += 1;
                        }
                    }
                }
                assert!(edges >= 12, "missing edges for {id}");
                let error = abs / edges as f32;
                assert!(error < 8., "symbol {id} at {dpi}x: mean error {error:.4}");
                worst = worst.max(error);
            }
            eprintln!(
                "20 SVG symbols, scale {dpi}x press {pressure:.2}, worst mean edge error {worst:.3} / 255"
            );
            drop(data);
            read.unmap();
        }
    }
}
