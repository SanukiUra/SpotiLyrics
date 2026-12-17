use super::{Scene, draw, material::Background, text::Text};
use std::time::Instant;
use wgpu as g;
struct Canvas {
    texture: g::Texture,
    binding: g::BindGroup,
    view: g::TextureView,
}
impl Canvas {
    fn new(device: &g::Device, present: &g::RenderPipeline, w: u32, h: u32) -> Self {
        let texture = draw::texture(
            device,
            "Extended color composition",
            w,
            h,
            draw::HDR,
            g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&Default::default());
        let binding = draw::group(device, present, &[g::BindingResource::TextureView(&view)]);
        Self {
            texture,
            binding,
            view,
        }
    }
}
pub struct Renderer {
    // Fields drop in declaration order. Release consumers, then the queue,
    // device and finally the surface holding the native window.
    text: Text,
    cover_panel: Option<super::cover_panel::CoverPass>,
    canvas: Canvas,
    present: g::RenderPipeline,
    pipeline: g::RenderPipeline,
    group: g::BindGroup,
    texture: g::Texture,
    background: Option<Background>,
    pyramid: Option<super::pyramid::Pyramid>,
    stream: draw::Stream,
    quads: Vec<[f32; 10]>,
    shapes: Vec<super::Shape>,
    config: g::SurfaceConfiguration,
    presented: u64,
    needs_frame: bool,
    queue: g::Queue,
    device: g::Device,
    output: Output,
}

enum Output {
    Surface(g::Surface<'static>),
    #[cfg(windows)]
    Layered(Box<super::layered::Layered>),
}

// Keep the acquired frame paired with its presenter throughout encoding.
// In particular, a readback frame is not a swapchain image to be presented.
enum Frame<'a> {
    Surface(g::SurfaceTexture, &'a g::Queue),
    #[cfg(windows)]
    Layered(&'a mut super::layered::Layered),
}
impl Drop for Renderer {
    fn drop(&mut self) {
        // Never panic in a destructor if the driver already lost the device.
        let _ = self.device.poll(g::PollType::Wait);
    }
}
fn check_size(device: &g::Device, w: u32, h: u32) -> Result<(), String> {
    let maximum = device.limits().max_texture_dimension_2d;
    if w == 0 || h == 0 || w > maximum || h > maximum {
        return Err(format!("Invalid surface {w}×{h} (limit {maximum})"));
    }
    Ok(())
}
/// One graphics context per event loop. On Wayland the Vulkan loader and
/// native presentation callbacks share a display. Destroying a second
/// instance while the first swapchain is live can invalidate those callbacks
/// (observed in vkAcquireNextImageKHR on NVIDIA). Only surfaces are per view.
#[derive(Default)]
pub struct Graphics(Option<Context>);
struct Context {
    symbols: g::TextureView,
    queue: g::Queue,
    device: g::Device,
    adapter: g::Adapter,
    instance: g::Instance,
}
impl Context {
    async fn new(
        instance: g::Instance,
        compatible_surface: Option<&g::Surface<'static>>,
    ) -> Result<Self, String> {
        let adapter = instance
            .request_adapter(&g::RequestAdapterOptions {
                compatible_surface,
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        if std::env::var_os("SPOTILYRICS_DIAGNOSTICS").is_some() {
            let info = adapter.get_info();
            eprintln!(
                "GPU: {} ({:?}) {} {}",
                info.name, info.backend, info.driver, info.driver_info
            );
        }
        let (device, queue) = adapter
            .request_device(&g::DeviceDescriptor::default())
            .await
            .map_err(|e| e.to_string())?;
        Ok(Self {
            symbols: super::symbols::upload(&device, &queue),
            instance,
            adapter,
            device,
            queue,
        })
    }
}
impl Graphics {
    pub async fn window(
        &mut self,
        target: impl Into<g::SurfaceTarget<'static>>,
        w: u32,
        h: u32,
    ) -> Result<Renderer, String> {
        self.attach(target.into(), w, h, false).await
    }
    pub async fn overlay(
        &mut self,
        target: impl Into<g::SurfaceTarget<'static>>,
        w: u32,
        h: u32,
    ) -> Result<Renderer, String> {
        self.attach(target.into(), w, h, true).await
    }
    async fn attach(
        &mut self,
        target: g::SurfaceTarget<'static>,
        w: u32,
        h: u32,
        transparent: bool,
    ) -> Result<Renderer, String> {
        let instance = self.0.as_ref().map_or_else(
            || g::Instance::new(&g::InstanceDescriptor::default().with_env()),
            |ctx| ctx.instance.clone(),
        );
        #[cfg(windows)]
        if transparent {
            // Win32 HWND swapchains discard alpha on DX12 and on most
            // Vulkan drivers. Keep the main swapchain and share its GPU.
            let ctx = match &self.0 {
                Some(ctx) => ctx,
                None => &*self.0.insert(Context::new(instance, None).await?),
            };
            check_size(&ctx.device, w, h)?;
            let layer = super::layered::Layered::new(target, &ctx.device, w, h)?;
            return Renderer::create(ctx, Output::Layered(Box::new(layer)), w, h, true);
        }
        let surface = instance.create_surface(target).map_err(|e| e.to_string())?;
        let ctx = match &self.0 {
            Some(ctx) => {
                if !ctx.adapter.is_surface_supported(&surface) {
                    return Err("该窗口不支持当前图形适配器".into());
                }
                ctx
            }
            None => &*self.0.insert(Context::new(instance, Some(&surface)).await?),
        };
        Renderer::create(ctx, Output::Surface(surface), w, h, transparent)
    }
}
impl super::Shape {
    pub(super) fn quad(self, sx: f32, sy: f32) -> [f32; 10] {
        let r = self.rect;
        [
            r.x * sx - 1.,
            r.y * sy + 1.,
            r.w * sx,
            r.h * sy,
            self.radius,
            self.alpha,
            self.paint as u8 as f32,
            self.sigma,
            r.w,
            r.h,
        ]
    }
}
pub(super) fn controls(
    device: &g::Device,
    format: g::TextureFormat,
    texture: &g::Texture,
    symbols: &g::TextureView,
) -> (g::RenderPipeline, g::BindGroup) {
    let pipeline = draw::pipeline(
        device,
        include_str!("scene.wgsl"),
        ("vs", "fs"),
        format,
        &[draw::instances(
            &g::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x2],
        )],
        Some(g::BlendState::ALPHA_BLENDING),
        false,
    );

    let sampler = device.create_sampler(&g::SamplerDescriptor {
        mag_filter: g::FilterMode::Linear,
        min_filter: g::FilterMode::Linear,
        mipmap_filter: g::FilterMode::Linear,
        ..Default::default()
    });
    let group = draw::group(
        device,
        &pipeline,
        &[
            g::BindingResource::TextureView(&texture.create_view(&Default::default())),
            g::BindingResource::Sampler(&sampler),
            g::BindingResource::TextureView(symbols),
        ],
    );
    (pipeline, group)
}
impl Renderer {
    fn create(
        ctx: &Context,
        output: Output,
        w: u32,
        h: u32,
        transparent: bool,
    ) -> Result<Self, String> {
        let device = ctx.device.clone();
        let queue = ctx.queue.clone();
        let adapter = &ctx.adapter;
        check_size(&device, w, h)?;
        let config = match &output {
            Output::Surface(surface) => {
                let mut config = surface
                    .get_default_config(adapter, w, h)
                    .ok_or("Unsupported graphics surface")?;
                if let Some(fmt) = surface
                    .get_capabilities(adapter)
                    .formats
                    .into_iter()
                    .find(|f| !f.is_srgb())
                {
                    config.format = fmt;
                }
                if transparent {
                    use g::CompositeAlphaMode::{Inherit, PostMultiplied, PreMultiplied};
                    let supported = surface.get_capabilities(adapter).alpha_modes;
                    if let Some(mode) = [PreMultiplied, Inherit, PostMultiplied]
                        .into_iter()
                        .find(|m| supported.contains(m))
                    {
                        config.alpha_mode = mode;
                    }
                }
                config.present_mode = g::PresentMode::Fifo;
                surface.configure(&device, &config);
                config
            }
            #[cfg(windows)]
            Output::Layered(layer) => layer.config(),
        };
        let present = draw::pipeline(
            &device,
            &include_str!("present.wgsl")
                .replace("SURFACE_SRGB", &config.format.is_srgb().to_string())
                .replace(
                    "STRAIGHT_ALPHA",
                    &(config.alpha_mode == g::CompositeAlphaMode::PostMultiplied).to_string(),
                ),
            ("vs", "present"),
            config.format,
            &[],
            None,
            false,
        );
        let canvas = Canvas::new(&device, &present, w, h);
        let text = Text::new(&device, draw::HDR);
        let texture = super::pyramid::atlas(&device);
        let (pipeline, group) = controls(&device, draw::HDR, &texture, &ctx.symbols);
        // Transparent lyrics never draw the fluid material or crossfade
        // between covers. Its previous album, mesh and filters belong to
        // the player window alone.
        let background =
            (!transparent).then(|| Background::new(&device, draw::HDR, &texture, [w, h]));
        let stream = draw::Stream::new(&device);
        Ok(Self {
            output,
            canvas,
            present,
            config,
            device,
            queue,
            pipeline,
            texture,
            group,
            background,
            pyramid: None,
            stream,
            quads: vec![],
            shapes: vec![],
            presented: 0,
            needs_frame: true,
            cover_panel: None,
            text,
        })
    }
    pub fn typography(&mut self) -> &mut super::Typography {
        &mut self.text.typography
    }
    pub fn artwork(&mut self, pixels: &[u8]) {
        if let Some(panel) = &mut self.cover_panel {
            panel.invalidate();
        }
        assert_eq!(pixels.len(), 1024 * 1024 * 4);
        if let Some(bg) = &mut self.background {
            bg.artwork_rendered = false;
            if self.pyramid.is_some() {
                let mut copy = self.device.create_command_encoder(&Default::default());
                super::pyramid::Pyramid::preserve(&mut copy, &self.texture, &bg.previous);
                self.queue.submit([copy.finish()]);
                bg.changed = Some(Instant::now())
            }
        }
        self.queue.write_texture(
            self.texture.as_image_copy(),
            pixels,
            g::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4096),
                rows_per_image: None,
            },
            self.texture.size(),
        );
        let mut upload = self.device.create_command_encoder(&Default::default());
        self.pyramid
            .get_or_insert_with(|| super::pyramid::Pyramid::new(&self.device, &self.texture))
            .build(&mut upload);
        self.queue.submit([upload.finish()]);
    }
    pub fn resize(&mut self, w: u32, h: u32) -> Result<(), String> {
        if self.config.width == w && self.config.height == h {
            return Ok(());
        }
        self.configure(w, h)
    }
    fn configure(&mut self, w: u32, h: u32) -> Result<(), String> {
        check_size(&self.device, w, h)?;
        self.device
            .poll(g::PollType::Wait)
            .map_err(|e| e.to_string())?;
        let mut config = self.config.clone();
        config.width = w;
        config.height = h;
        match &mut self.output {
            Output::Surface(surface) => surface.configure(&self.device, &config),
            #[cfg(windows)]
            Output::Layered(layer) => layer.resize(&self.device, w, h)?,
        }
        if (self.config.width, self.config.height) != (w, h) {
            self.shapes.clear();
            self.canvas = Canvas::new(&self.device, &self.present, w, h)
        }
        self.config = config;
        Ok(())
    }
    pub fn presented(&self) -> u64 {
        self.presented
    }
    /// True while a surface retry, an overflowing marquee, a material
    /// animation or an artwork crossfade still needs a presentation.
    pub fn needs_frame(&self) -> bool {
        self.needs_frame
    }
    pub fn draw(&mut self, scene: &Scene<'_>, pre_present: impl FnOnce()) -> Result<(), String> {
        self.needs_frame = true;
        let (width, height) = (self.config.width, self.config.height);
        let (frame, view) = match &mut self.output {
            Output::Surface(surface) => match surface.get_current_texture() {
                Ok(frame) => {
                    let view = frame.texture.create_view(&Default::default());
                    (Frame::Surface(frame, &self.queue), view)
                }
                Err(g::SurfaceError::Timeout) => return Ok(()),
                Err(g::SurfaceError::Lost | g::SurfaceError::Outdated) => {
                    self.configure(width, height)?;
                    return Ok(());
                }
                Err(e) => return Err(e.to_string()),
            },
            #[cfg(windows)]
            Output::Layered(layer) => {
                let view = layer.view();
                (Frame::Layered(layer), view)
            }
        };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut ctx = draw::Context {
            device: &self.device,
            queue: &self.queue,
            encoder: &mut encoder,
            view: &self.canvas.view,
            size: [width, height],
        };
        let mut static_revision = None;
        if let Some(style) = scene.cover_panel {
            self.cover_panel
                .get_or_insert_with(|| {
                    super::cover_panel::CoverPass::new(&self.device, &self.texture)
                })
                .paint(&mut ctx, style);
        } else {
            self.cover_panel = None;
            if !scene.transparent {
                let bg = self.background.get_or_insert_with(|| {
                    Background::new(ctx.device, draw::HDR, &self.texture, ctx.size)
                });
                bg.paint(&mut ctx, scene.time, scene.material);
                static_revision = bg.static_revision();
            }
        }
        // Positions are in physical pixels. Device resize invalidates
        // every normalized quad. In normal playback only the progress
        // fill, a pressed button or a breathing dot usually changes.
        self.quads.resize(scene.shapes.len(), [0.; 10]);
        self.shapes.truncate(scene.shapes.len());
        let (sx, sy) = (2. / width as f32, -2. / height as f32);
        for (i, shape) in scene.shapes.iter().enumerate() {
            if let Some(old) = self.shapes.get_mut(i) {
                if old == shape {
                    continue;
                }
                *old = *shape;
            } else {
                self.shapes.push(*shape);
            }
            self.quads[i] = shape.quad(sx, sy);
        }
        self.stream.write(ctx.device, ctx.queue, &self.quads);
        {
            let mut pass = draw::begin(
                ctx.encoder,
                ctx.view,
                "Player and controls",
                !scene.transparent || scene.cover_panel.is_some(),
            );
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            self.stream.range(
                &mut pass,
                0..scene.foreground.unwrap_or(self.quads.len()) as u32,
            );
        }
        self.text.paint(
            &mut ctx,
            &scene.labels,
            (scene.material.plus_lighter && !scene.transparent).then(|| super::text::Backdrop {
                texture: &self.canvas.texture,
                artwork: static_revision.map(|revision| (revision, scene.material.dpi)),
                controls: &scene.shapes[..scene.foreground.unwrap_or(scene.shapes.len())],
            }),
        )?;
        if let Some(start) = scene.foreground {
            let mut pass = draw::begin(ctx.encoder, ctx.view, "Panels", true);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            self.stream
                .range(&mut pass, start as u32..self.quads.len() as u32);
        }
        self.text.paint_front(&mut ctx);
        {
            let mut pass = draw::begin(ctx.encoder, &view, "Display transfer", false);
            pass.set_pipeline(&self.present);
            pass.set_bind_group(0, &self.canvas.binding, &[]);
            pass.draw(0..4, 0..1);
        }
        match frame {
            Frame::Surface(frame, queue) => {
                queue.submit([encoder.finish()]);
                pre_present();
                frame.present();
            }
            #[cfg(windows)]
            Frame::Layered(layer) => {
                if !layer.present(&self.device, &self.queue, encoder, pre_present)? {
                    return Ok(());
                }
            }
        }
        self.presented = self.presented.wrapping_add(1);
        self.needs_frame = self.text.scrolling || (!scene.transparent && static_revision.is_none());
        Ok(())
    }
}
