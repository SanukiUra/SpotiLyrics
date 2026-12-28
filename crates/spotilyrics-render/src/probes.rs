//! Read back the actual WGSL result. Useful on both a real GPU and lavapipe.
use super::{Label, Rect, Role, Sweep, draw, text::Text};
use spotilyrics_anim::words::Pose;
use spotilyrics_core::Row;
use wgpu as g;
const W: u32 = 256;
const H: u32 = 96;
const BYTES: u64 = (W * H * 4) as u64;

/// Read the same BGRA bytes that a layered window or a transparent surface
/// receives. Background alpha must stay independent of glyphs and bloom.
#[test]
fn overlay_alpha() {
    let instance = g::Instance::new(&g::InstanceDescriptor::default());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&g::RequestAdapterOptions::default()))
    else {
        assert!(std::env::var_os("SPOTILYRICS_REQUIRE_GPU").is_none());
        return;
    };
    let (device, queue) =
        pollster::block_on(adapter.request_device(&g::DeviceDescriptor::default())).unwrap();
    let input = draw::texture(
        &device,
        "Overlay input",
        5,
        1,
        g::TextureFormat::Rgba8Unorm,
        g::TextureUsages::COPY_DST,
    );
    // Clear, half-opacity tint, white glyph, additive glow, opaque tint.
    let samples = [
        [0_u8; 4],
        [12, 24, 48, 128],
        [255; 4],
        [40, 20, 10, 0],
        [12, 24, 48, 255],
    ];
    queue.write_texture(
        input.as_image_copy(),
        samples.as_flattened(),
        Default::default(),
        input.size(),
    );
    let fmt = g::TextureFormat::Bgra8Unorm;
    let output = draw::texture(
        &device,
        "Layered BGRA",
        5,
        1,
        fmt,
        g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
    );
    let src = input.create_view(&Default::default());
    let dst = output.create_view(&Default::default());
    let read = device.create_buffer(&g::BufferDescriptor {
        label: Some("Overlay alpha readback"),
        size: 20,
        usage: g::BufferUsages::MAP_READ | g::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    for straight in [false, true] {
        let pass = draw::pipeline(
            &device,
            &include_str!("present.wgsl")
                .replace("SURFACE_SRGB", "false")
                .replace("STRAIGHT_ALPHA", &straight.to_string()),
            ("vs", "present"),
            fmt,
            &[],
            None,
            false,
        );
        let group = draw::group(&device, &pass, &[g::BindingResource::TextureView(&src)]);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut draw = draw::begin(&mut encoder, &dst, "Read overlay", false);
            draw.set_pipeline(&pass);
            draw.set_bind_group(0, &group, &[]);
            draw.draw(0..4, 0..1);
        }
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            g::TexelCopyBufferInfo {
                buffer: &read,
                layout: Default::default(),
            },
            output.size(),
        );
        queue.submit([encoder.finish()]);
        let slice = read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(g::MapMode::Read, move |done| tx.send(done).unwrap());
        device.poll(g::PollType::Wait).unwrap();
        rx.recv().unwrap().unwrap();
        {
            let pixels = slice.get_mapped_range();
            let expected: [[u8; 4]; 5] = if straight {
                [
                    [0; 4],
                    [96, 48, 24, 128],
                    [255; 4],
                    [64, 128, 255, 40],
                    [48, 24, 12, 255],
                ]
            } else {
                [
                    [0; 4],
                    [48, 24, 12, 128],
                    [255; 4],
                    [10, 20, 40, 40],
                    [48, 24, 12, 255],
                ]
            };
            for (pixel, channels) in pixels.chunks_exact(4).zip(expected) {
                assert_eq!(pixel[3], channels[3]);
                assert!(
                    pixel.iter().zip(channels).all(|(&a, b)| a.abs_diff(b) <= 1),
                    "straight={straight}, BGRA {pixel:?}, expected {channels:?}"
                );
            }
        }
        read.unmap();
    }
}

fn read_channel(
    device: &g::Device,
    queue: &g::Queue,
    mut encoder: g::CommandEncoder,
    target: &g::Texture,
    read: &g::Buffer,
    channel: usize,
) -> Vec<u8> {
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        g::TexelCopyBufferInfo {
            buffer: read,
            layout: g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 4),
                rows_per_image: Some(H),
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
    let result: Vec<_> = slice
        .get_mapped_range()
        .chunks_exact(4)
        .map(|p| p[channel])
        .collect();
    read.unmap();
    result
}

#[test]
fn cover_shadow_is_centered_and_follows_the_rounded_edge() {
    let instance = g::Instance::new(&g::InstanceDescriptor::default());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&g::RequestAdapterOptions::default()))
    else {
        assert!(std::env::var_os("SPOTILYRICS_REQUIRE_GPU").is_none());
        return;
    };
    let (device, queue) =
        pollster::block_on(adapter.request_device(&g::DeviceDescriptor::default())).unwrap();
    let format = g::TextureFormat::Rgba8Unorm;
    let target = draw::texture(
        &device,
        "Shadow",
        W,
        H,
        format,
        g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
    );
    let view = target.create_view(&Default::default());
    let read = device.create_buffer(&g::BufferDescriptor {
        label: Some("Shadow readback"),
        size: BYTES,
        usage: g::BufferUsages::MAP_READ | g::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let (pipeline, group) = super::gpu::controls(
        &device,
        format,
        &super::pyramid::atlas(&device),
        &super::symbols::upload(&device, &queue),
    );
    let mut stream = draw::Stream::new(&device);
    for portrait in [true, false] {
        let mut scene = super::Scene::default();
        scene.cover(Rect::new(96., 16., 64., 64.), 8., 1., portrait);
        let [shadow, cover] = scene.shapes[..] else {
            panic!("expected one shadow and one cover")
        };
        assert_eq!(shadow.rect, cover.rect);
        assert_eq!(shadow.radius, cover.radius);
        let quad = shadow.quad(2. / W as f32, -2. / H as f32);
        stream.write(&device, &queue, &[quad]);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = draw::begin(&mut encoder, &view, "Shadow", false);
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            stream.draw(&mut pass);
        }
        let pixels = read_channel(&device, &queue, encoder, &target, &read, 3);
        let alpha = |x: usize, y: usize| pixels[y * W as usize + x];
        for d in 0..10 {
            let z = (d as f32 + 0.5) / shadow.sigma;
            let expected = (255. * shadow.alpha * (-0.5 * z * z).exp()).round() as u8;
            for sample in [
                alpha(95 - d, 48),
                alpha(160 + d, 48),
                alpha(128, 15 - d),
                alpha(128, 80 + d),
            ] {
                assert!(
                    sample.abs_diff(expected) <= 1,
                    "at {d}: {sample} vs {expected}"
                );
            }
        }
        assert!(alpha(128, 15) > 20);
        assert!(alpha(95, 15) < alpha(128, 15) / 4);
    }
}

fn text_probe() -> Option<(g::Device, g::Queue, g::Texture, g::Buffer)> {
    let instance = g::Instance::new(&g::InstanceDescriptor::default());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&g::RequestAdapterOptions::default()))
    else {
        assert!(
            std::env::var_os("SPOTILYRICS_REQUIRE_GPU").is_none(),
            "GPU test requested but no adapter was found"
        );
        eprintln!("No headless GPU available");
        return None;
    };
    eprintln!("Testing {:?}", adapter.get_info());
    let (device, queue) =
        pollster::block_on(adapter.request_device(&g::DeviceDescriptor::default())).unwrap();
    let target = draw::texture(
        &device,
        "Sample",
        W,
        H,
        g::TextureFormat::Rgba8Unorm,
        g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
    );
    let read = device.create_buffer(&g::BufferDescriptor {
        label: Some("Probe readback"),
        size: BYTES,
        usage: g::BufferUsages::MAP_READ | g::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    Some((device, queue, target, read))
}

#[test]
fn stationary_neighbors_survive_moving_wipe() {
    let Some((device, queue, target, read)) = text_probe() else {
        return;
    };
    let view = target.create_view(&Default::default());
    let row = Row {
        text: "MMMM".into(),
        timing: vec![[0, 4, 0, 10000, 0]],
        ..Default::default()
    };
    let new_text = || Text::new(&device, g::TextureFormat::Rgba8Unorm);
    let render = |text: &mut Text, ms, sigma| {
        let mut encoder = device.create_command_encoder(&Default::default());
        drop(draw::begin(&mut encoder, &view, "Clear", false));
        let mut ctx = draw::Context {
            device: &device,
            queue: &queue,
            encoder: &mut encoder,
            view: &view,
            size: [W, H],
        };
        let mut labels = [0., 32., 64.].map(|y| {
            let mut l =
                Label::new(&row.text, Rect::new(10., y, 232., 32.), 23., 0.4).role(Role::Lyric);
            l.blur = 2.;
            l
        });
        labels[1].sweep = Sweep::at(&row, ms);
        labels[1].blur = sigma;
        text.paint(&mut ctx, &labels, None).unwrap();
        read_channel(&device, &queue, encoder, &target, &read, 0)
    };
    let mut text = new_text();
    let before = render(&mut text, 1200, 1.);
    assert_eq!(text.filtered_tiles(), 3);
    let after = render(&mut text, 8500, 1.);
    assert_eq!(text.filtered_tiles(), 1);
    assert_ne!(before, after);
    assert_eq!(after, render(&mut new_text(), 8500, 1.));
    assert_eq!(after, render(&mut text, 8500, 1.));
    assert_eq!(text.filtered_tiles(), 0);
    let changed = render(&mut text, 9000, 2.5);
    assert_eq!(text.filtered_tiles(), 3);
    assert_eq!(changed, render(&mut new_text(), 9000, 2.5));
    let sharp = render(&mut text, 1200, 0.);
    assert_eq!(text.filtered_tiles(), 2);
    let swept = render(&mut text, 9000, 0.);
    assert_ne!(sharp, swept);
    assert_eq!(text.filtered_tiles(), 0);
    assert_eq!(swept, render(&mut new_text(), 9000, 0.));
}

#[test]
fn sample_actual_wipes_and_blur() {
    let Some((device, queue, target, read)) = text_probe() else {
        return;
    };
    let view = target.create_view(&Default::default());
    let mut text = Text::new(&device, g::TextureFormat::Rgba8Unorm);
    eprintln!("Font selection {:?}", text.typography.families());
    let row = Row {
        text: "MMMM".into(),
        timing: vec![[0, 4, 0, 10000, 0]],
        ..Default::default()
    };
    let mut render = |row: &Row, ms, blur, glow, fade, dx: f32, gray: Option<u8>| {
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut ctx = draw::Context {
            device: &device,
            queue: &queue,
            encoder: &mut encoder,
            view: &view,
            size: [W, H],
        };
        if let Some(value) = gray {
            let level = f64::from(value) / 255.;
            drop(ctx.encoder.begin_render_pass(&g::RenderPassDescriptor {
                label: Some("Coverage backdrop"),
                color_attachments: &[Some(g::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: g::Operations {
                        load: g::LoadOp::Clear(g::Color {
                            r: level,
                            g: level,
                            b: level,
                            a: 1.,
                        }),
                        store: g::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
        } else {
            drop(draw::begin(ctx.encoder, &view, "Clear", false));
        }
        let mut label = Label::new(
            row.text.as_str(),
            Rect::new(12. + dx, 4., 232., 88.),
            48.,
            0.20,
        )
        .role(Role::Lyric);
        label.clip = Some(Rect::new(-25., 0., 304., 96.));
        label.fade = [fade * H as f32; 2];
        label.blur = blur;
        label.sweep = Sweep::at(row, ms);
        if glow > 0. {
            label.poses.push(Pose {
                bytes: 0..4,
                word: 0..4,
                lift: 0.,
                scale: 1.,
                glow,
            });
        }
        text.paint(
            &mut ctx,
            &[label],
            gray.map(|_| super::text::Backdrop {
                texture: &target,
                artwork: None,
                controls: &[],
            }),
        )
        .unwrap();
        read_channel(&device, &queue, encoder, &target, &read, 0)
    };
    let mut probe = |ms, blur, glow, fade| render(&row, ms, blur, glow, fade, 0., None);
    let total = |a: &[u8]| a.iter().map(|x| u64::from(*x)).sum::<u64>();
    let clear = probe(0, 0., 0., 0.);
    let lit = probe(10000, 0., 0., 0.);
    let soft = probe(10000, 4., 0., 0.);
    let shine = probe(10000, 0., 0.6, 0.);
    let masked = probe(10000, 0., 0., 0.5);
    assert!(total(&lit) > 4 * total(&clear));
    assert!(soft.iter().max() < lit.iter().max());
    assert!(total(&soft).abs_diff(total(&lit)) < total(&lit) / 50);
    assert!(lit.iter().zip(&shine).any(|(&a, &b)| a == 0 && b > 20));
    assert!(total(&masked) < total(&lit));
    // These six playhead positions differ by less than half a physical pixel
    // in total. A screen-space i32 clip could yield at most two different frames.
    let mut levels = vec![];
    for ms in (3750..=3775).step_by(5) {
        let next = probe(ms, 0., 0., 0.);
        levels.push(total(&next));
    }
    eprintln!("Subpixel luminance {levels:?}");
    assert!(levels.windows(2).all(|w| w[0] < w[1]));
    // Compare the covered fraction on black and light gray. Clipping a
    // partially covered white glyph after addition loses this invariance.
    let mixed = Row {
        text: "V光の한".into(),
        timing: vec![[0, 4, 0, 1000, 0]],
        ..Default::default()
    };
    let mut areas = Vec::new();
    for i in 0..=16 {
        let dx = i as f32 / 16.;
        let dark = render(&mixed, 1000, 0., 0., 0., dx, Some(0));
        let light = render(&mixed, 1000, 0., 0., 0., dx, Some(153));
        let mut edge = 0;
        for (&d, &l) in dark.iter().zip(&light) {
            if (10..245).contains(&d) {
                edge += 1;
            }
            assert!((f32::from(l) - 153. - 0.4 * f32::from(d)).abs() <= 1.5);
        }
        assert!(edge > 80);
        areas.push(total(&dark));
    }
    let span = areas.iter().max().unwrap() - areas.iter().min().unwrap();
    let drift = span as f64 / areas[0] as f64;
    eprintln!("Mixed glyph coverage variation {drift:.6}");
    assert!(drift < 0.002);
}

/// Exercise the real material passes with a high-frequency cover. Measure a
/// patch's temporal second difference: steady panning has near-zero curvature,
/// while shimmering lines produce alternating light/dark impulses.
#[test]
fn fluid_background() {
    use super::{Material, material::Background};
    let instance = g::Instance::new(&g::InstanceDescriptor::default());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&g::RequestAdapterOptions::default()))
    else {
        assert!(std::env::var_os("SPOTILYRICS_REQUIRE_GPU").is_none());
        return;
    };
    eprintln!("Material test on {:?}", adapter.get_info());
    let (device, queue) =
        pollster::block_on(adapter.request_device(&g::DeviceDescriptor::default())).unwrap();
    let file = std::env::var_os("SPOTILYRICS_PROBE_COVER");
    let artwork = if let Some(file) = &file {
        image::open(file)
            .unwrap()
            .resize_to_fill(768, 768, image::imageops::FilterType::Lanczos3)
            .into_rgba8()
    } else {
        image::RgbaImage::from_fn(768, 768, |x, y| {
            let value = if ((x / 2 + y / 3) % 2 == 0) ^ ((x / 7 + y / 9) % 2 == 0) {
                245
            } else {
                10
            };
            image::Rgba([value, value, value, 255])
        })
    };
    let atlas = super::pyramid::atlas(&device);
    let mut upload = device.create_command_encoder(&Default::default());
    super::pyramid::Pyramid::new(&device, &atlas).build(&mut upload);
    queue.write_texture(
        atlas.as_image_copy(),
        &artwork,
        g::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(768 * 4),
            rows_per_image: Some(768),
        },
        g::Extent3d {
            width: 768,
            height: 768,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([upload.finish()]);
    let full = std::env::var_os("SPOTILYRICS_MEASURE").is_some();
    let cases = if full {
        &[
            (1100, 730, 60),
            (1100, 730, 144),
            (1700, 940, 60),
            (440, 780, 60),
        ][..]
    } else {
        &[(750, 480, 60)][..]
    };
    for &(w, h, fps) in cases {
        let format = g::TextureFormat::Rgba8Unorm;
        let target = draw::texture(
            &device,
            "Temporal test",
            w,
            h,
            format,
            g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
        );
        let view = target.create_view(&Default::default());
        let stride = (w * 4).next_multiple_of(256);
        let read = device.create_buffer(&g::BufferDescriptor {
            label: Some("Readback"),
            size: u64::from(stride * h),
            usage: g::BufferUsages::MAP_READ | g::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let canvas = draw::target(&device, "HDR canvas", w, h);
        let present = draw::pipeline(
            &device,
            &include_str!("present.wgsl")
                .replace("SURFACE_SRGB", "false")
                .replace("STRAIGHT_ALPHA", "false"),
            ("vs", "present"),
            format,
            &[],
            None,
            false,
        );
        let group = draw::group(
            &device,
            &present,
            &[g::BindingResource::TextureView(&canvas)],
        );
        let mut bg = Background::new(&device, draw::HDR, &atlas, [w, h]);
        let mut history = Vec::<Vec<f64>>::new();
        let mut jumps = Vec::<f64>::new();
        let mut deviations = Vec::<f64>::new();
        let len = if full { 180 } else { 18 };
        for frame in 0..len {
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut ctx = draw::Context {
                device: &device,
                queue: &queue,
                encoder: &mut encoder,
                view: &canvas,
                size: [w, h],
            };
            bg.paint(
                &mut ctx,
                7. + f64::from(frame) / f64::from(fps),
                Material::default(),
            );
            {
                let mut pass = draw::begin(&mut encoder, &view, "Tone map", false);
                pass.set_pipeline(&present);
                pass.set_bind_group(0, &group, &[]);
                pass.draw(0..4, 0..1);
            }
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                g::TexelCopyBufferInfo {
                    buffer: &read,
                    layout: g::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: Some(h),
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
            let pixels = slice.get_mapped_range();
            let mut patches = Vec::new();
            for y in (0..h - 16).step_by(64) {
                for x in (0..w - 16).step_by(64) {
                    let mut sum = 0.;
                    for j in 0..8 {
                        for i in 0..8 {
                            let p = ((y + j * 2) * stride + (x + i * 2) * 4) as usize;
                            sum += 0.2126 * f64::from(pixels[p])
                                + 0.7152 * f64::from(pixels[p + 1])
                                + 0.0722 * f64::from(pixels[p + 2]);
                        }
                    }
                    patches.push(sum / 64.);
                }
            }
            drop(pixels);
            read.unmap();
            if let [.., prev, last] = &history[..] {
                for ((a, b), c) in patches.iter().zip(last).zip(prev) {
                    jumps.push((a - b).abs());
                    deviations.push((a - 2. * b + c).abs());
                }
            }
            history.push(patches);
        }
        let stats = |samples: &mut [f64]| {
            samples.sort_unstable_by(f64::total_cmp);
            let rms = (samples.iter().map(|x| x * x).sum::<f64>() / samples.len() as f64).sqrt();
            [
                rms,
                samples[samples.len() * 99 / 100],
                samples[samples.len() - 1],
            ]
        };
        let differences = stats(&mut jumps);
        let flicker = stats(&mut deviations);
        eprintln!(
            "{w}x{h} {fps}Hz temporal difference {differences:.3?}, curvature {flicker:.3?} (RMS, p99, max)"
        );
        if file.is_none() {
            assert!(history[0].iter().any(|v| *v > 30.));
            assert!(differences[0] > 0., "background must remain animated");
            assert!(
                flicker[0] < 0.4 && flicker[1] < 1.25,
                "temporal aliasing in motion"
            );
        }
    }
}

/// A full-resolution CJK phone and an unbounded title/overlay stress
/// different dimensions of the glyph cache. Only visible cells should live.
/// Render a second frame with the same atlas to catch repack omissions.
#[test]
fn high_density_wrapping_and_unbounded_strips() {
    let instance = g::Instance::new(&g::InstanceDescriptor::default());
    let Ok(adapter) =
        pollster::block_on(instance.request_adapter(&g::RequestAdapterOptions::default()))
    else {
        assert!(std::env::var_os("SPOTILYRICS_REQUIRE_GPU").is_none());
        return;
    };
    let (device, queue) =
        pollster::block_on(adapter.request_device(&g::DeviceDescriptor::default())).unwrap();
    let mut text = Text::new(&device, draw::HDR);
    let w = 1280;
    let h = 2600;
    let view = draw::target(&device, "CJK viewport", w, h);
    let lyrics = (0x4e00..0x5200)
        .filter_map(char::from_u32)
        .collect::<String>();
    let content = Rect::new(40., 0., 1200., h as f32);
    let height = text
        .typography
        .height(&lyrics, Role::Lyric, 128., content.w);
    assert!(height > content.h);
    let mut label =
        Label::new(&lyrics, Rect::new(40., 0., 1200., height), 128., 1.).role(Role::Lyric);
    label.clip = Some(content);
    let mut title = Label::new(&lyrics, Rect::new(40., 0., 1200., 180.), 94., 1.).role(Role::Bold);
    title.marquee = Some(38.);
    let mut strip =
        Label::new(&lyrics, Rect::new(40., 180., 1200., 230.), 112., 1.).role(Role::Lyric);
    strip.marquee = Some(4.);
    strip.strip = true;
    for mut labels in [vec![label], vec![strip, title]] {
        let initial = text.blur_count;
        let ink = text.ink_count;
        let before = text.replays();
        for i in 0..5 {
            if i == 2 {
                labels[0].alpha = 0.43;
            }
            if i == 3 {
                labels[0].blur = 1.5;
            }

            let mut encoder = device.create_command_encoder(&Default::default());
            let mut ctx = draw::Context {
                device: &device,
                queue: &queue,
                encoder: &mut encoder,
                view: &view,
                size: [w, h],
            };
            text.paint(&mut ctx, &labels, None).unwrap();
            queue.submit([encoder.finish()]);
            device.poll(g::PollType::Wait).unwrap();
            assert_eq!(text.ink_count, ink + [1, 1, 2, 3, 3][i], "frame {i}");
            assert_eq!(text.blur_count, initial + [0, 0, 0, 1, 1][i], "frame {i}");
        }
        assert!(
            text.replays() > before,
            "static glyph batches were not reused"
        );
    }
}

#[test]
fn overlay_alpha_stroke_is_outside_the_unchanged_timed_fill() {
    use super::TextStyle;
    let Some((device, queue, target, read)) = text_probe() else {
        return;
    };
    let view = target.create_view(&Default::default());
    let mut text = Text::new(&device, g::TextureFormat::Rgba8Unorm);
    let row = Row {
        text: "Mo水M".to_owned(),
        timing: vec![[0, 4, 0, 1000, 0]],
        ..Default::default()
    };
    let mut render = |width: f32, now, color, stroke_color, channel, foreground| {
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut ctx = draw::Context {
            device: &device,
            queue: &queue,
            encoder: &mut encoder,
            view: &view,
            size: [W, H],
        };
        drop(draw::begin(
            ctx.encoder,
            &view,
            "Clear floating lyrics",
            false,
        ));
        let mut label = Label::new(
            row.text.as_str(),
            Rect::new(12., 4., 232., 88.),
            43.,
            if foreground { 1. } else { 0.35 },
        )
        .role(Role::Lyric);
        label.strip = true;
        label.center = true;
        label.style = TextStyle {
            color,
            stroke_color,
            stroke_width: width,
        };
        label.foreground = foreground;
        if !foreground {
            label.sweep = Sweep::at(&row, now);
        }
        text.paint(&mut ctx, &[label], None).unwrap();
        text.paint_front(&mut ctx);
        read_channel(&device, &queue, encoder, &target, &read, channel)
    };
    let red = 0xff0000;
    let blue = 0x0000ff;
    let plain = render(0., 500, red, blue, 0, false);
    let outlined = render(2.5, 500, red, blue, 0, false);
    let outline = render(2.5, 500, red, blue, 2, false);
    let thin = render(0.7, 500, red, blue, 2, false);
    let zero = render(0., 500, red, blue, 2, false);
    let alpha = render(2.5, 500, red, blue, 3, false);
    let sum = |v: &[u8]| v.iter().map(|&x| u64::from(x)).sum::<u64>();
    assert_eq!(sum(&zero), 0);
    assert!(sum(&thin) > 1000 && sum(&outline) > sum(&thin) * 2);
    assert!(
        plain
            .iter()
            .zip(&outlined)
            .all(|(a, b)| a.abs_diff(*b) <= 2)
    );
    assert!(
        outline
            .iter()
            .zip(&plain)
            .all(|(&o, &p)| u16::from(o) + u16::from(p) <= 256)
    );
    for ((&f, &s), &a) in outlined.iter().zip(&outline).zip(&alpha) {
        assert!(a.abs_diff(f.saturating_add(s)) <= 1);
    }
    assert_eq!(outline, render(2.5, 1000, red, blue, 2, false));
    assert_eq!(outline, render(2.5, 500, blue, red, 0, false));
    assert!(sum(&render(2.5, 1000, red, blue, 0, false)) > sum(&plain));
    assert!(sum(&render(2.5, 0, blue, red, 0, true)) > 1000);
    assert_eq!(sum(&render(2.5, 0, 0x00ff00, blue, 0, true)), 0);
    assert_eq!(sum(&render(0., 0, 0, blue, 2, true)), 0);
}
