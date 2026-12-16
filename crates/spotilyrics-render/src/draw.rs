//! Small retained wgpu resources shared by the material, typography and UI passes.
use bytemuck::{Pod, bytes_of, cast_slice};
use wgpu::{self as g, util::DeviceExt};
pub const HDR: g::TextureFormat = g::TextureFormat::Rgba16Float;

pub fn texture(
    device: &g::Device,
    label: &str,
    w: u32,
    h: u32,
    format: g::TextureFormat,
    usage: g::TextureUsages,
) -> g::Texture {
    device.create_texture(&g::TextureDescriptor {
        label: Some(label),
        size: g::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: g::TextureDimension::D2,
        format,
        usage: usage | g::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}
pub fn target(device: &g::Device, label: &str, w: u32, h: u32) -> g::TextureView {
    texture(
        device,
        label,
        w,
        h,
        HDR,
        g::TextureUsages::RENDER_ATTACHMENT,
    )
    .create_view(&Default::default())
}
pub fn linear(device: &g::Device) -> g::Sampler {
    device.create_sampler(&g::SamplerDescriptor {
        mag_filter: g::FilterMode::Linear,
        min_filter: g::FilterMode::Linear,
        ..Default::default()
    })
}
pub fn buffer<T: Pod>(
    device: &g::Device,
    label: &str,
    data: &[T],
    usage: g::BufferUsages,
) -> g::Buffer {
    device.create_buffer_init(&g::util::BufferInitDescriptor {
        label: Some(label),
        contents: cast_slice(data),
        usage,
    })
}
pub fn uniform<T: Pod>(device: &g::Device, label: &str, value: &T) -> g::Buffer {
    buffer(
        device,
        label,
        bytes_of(value),
        g::BufferUsages::UNIFORM | g::BufferUsages::COPY_DST,
    )
}
fn changed_range(old: &[u8], next: &[u8]) -> Option<std::ops::Range<usize>> {
    // Queue writes require both offset and size to be multiples of 4.
    let align = g::COPY_BUFFER_ALIGNMENT as usize;
    debug_assert!(old.len().is_multiple_of(align) && next.len().is_multiple_of(align));
    let shared = old.len().min(next.len());
    if old[..shared] == next[..shared] {
        return (shared < next.len()).then_some(shared..next.len());
    }
    let first = old
        .chunks_exact(align)
        .zip(next.chunks_exact(align))
        .position(|(a, b)| a != b)
        .unwrap()
        * align;
    let last = if next.len() > shared {
        next.len()
    } else {
        let unchanged = old[..shared]
            .rchunks_exact(align)
            .zip(next.rchunks_exact(align))
            .take_while(|(a, b)| a == b)
            .count();
        shared - unchanged * align
    };
    Some(first..last)
}

#[test]
fn ranged_stream_uploads_preserve_aligned_changes() {
    let mut pixels = [1u8; 20];
    let same = pixels;
    assert_eq!(changed_range(&[], &pixels), Some(0..20));
    assert_eq!(changed_range(&pixels, &same), None);
    assert_eq!(changed_range(&pixels, &same[..12]), None);
    assert_eq!(changed_range(&pixels[..12], &same), Some(12..20));
    pixels[5] = 0;
    assert_eq!(changed_range(&same, &pixels), Some(4..8));
    pixels[15] = 0;
    assert_eq!(changed_range(&same, &pixels), Some(4..16));
    assert_eq!(changed_range(&same, &pixels[..12]), Some(4..8));
    assert_eq!(changed_range(&same[..8], &pixels), Some(4..20));
}

pub struct Stream {
    pub gpu: g::Buffer,
    capacity: u64,
    pub count: u32,
    uploaded: Vec<u8>,
}
impl Stream {
    pub fn new(device: &g::Device) -> Self {
        Self {
            gpu: Self::allocate(device, 4096),
            capacity: 4096,
            count: 0,
            uploaded: vec![],
        }
    }
    fn allocate(device: &g::Device, size: u64) -> g::Buffer {
        device.create_buffer(&g::BufferDescriptor {
            label: Some("Retained instances"),
            size,
            usage: g::BufferUsages::COPY_DST | g::BufferUsages::VERTEX,
            mapped_at_creation: false,
        })
    }
    /// Keep an exact CPU mirror. A moving progress bar can update one
    /// contiguous subrange, and a stationary batch needs no staging copy.
    /// Return true for a count change even if the prefix is already in VRAM.
    pub fn write<T: Pod>(&mut self, device: &g::Device, queue: &g::Queue, items: &[T]) -> bool {
        let count = items.len() as u32;
        let changed = self.count != count;
        self.count = count;
        let data: &[u8] = cast_slice(items);
        if data.len() as u64 > self.capacity {
            self.capacity = data.len().next_power_of_two() as u64;
            self.gpu = Self::allocate(device, self.capacity);
            self.uploaded.clear();
        }
        if let Some(range) = changed_range(&self.uploaded, data) {
            queue.write_buffer(&self.gpu, range.start as u64, &data[range.clone()]);
            self.uploaded.resize(data.len(), 0);
            self.uploaded[range.clone()].copy_from_slice(&data[range]);
            true
        } else {
            self.uploaded.truncate(data.len());
            changed
        }
    }
    pub fn draw(&self, pass: &mut g::RenderPass<'_>) {
        self.range(pass, 0..self.count);
    }
    pub fn range(&self, pass: &mut g::RenderPass<'_>, range: std::ops::Range<u32>) {
        if !range.is_empty() && range.end <= self.count {
            pass.set_vertex_buffer(0, self.gpu.slice(..));
            pass.draw(0..4, range);
        }
    }
}
pub fn group(
    device: &g::Device,
    pipeline: &g::RenderPipeline,
    resources: &[g::BindingResource<'_>],
) -> g::BindGroup {
    let entries: Vec<_> = resources
        .iter()
        .cloned()
        .enumerate()
        .map(|(binding, resource)| g::BindGroupEntry {
            binding: binding as u32,
            resource,
        })
        .collect();
    device.create_bind_group(&g::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}
pub fn begin<'a>(
    encoder: &'a mut g::CommandEncoder,
    target: &g::TextureView,
    label: &str,
    load: bool,
) -> g::RenderPass<'a> {
    encoder.begin_render_pass(&g::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(g::RenderPassColorAttachment {
            view: target,
            resolve_target: None,
            ops: g::Operations {
                load: if load {
                    g::LoadOp::Load
                } else {
                    g::LoadOp::Clear(g::Color::TRANSPARENT)
                },
                store: g::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}
pub fn instances(attrs: &[g::VertexAttribute]) -> g::VertexBufferLayout<'_> {
    g::VertexBufferLayout {
        array_stride: attrs.iter().map(|a| a.format.size()).sum(),
        step_mode: g::VertexStepMode::Instance,
        attributes: attrs,
    }
}
pub fn pipeline(
    device: &g::Device,
    source: &str,
    entry: (&str, &str),
    format: g::TextureFormat,
    buffers: &[g::VertexBufferLayout<'_>],
    blend: Option<g::BlendState>,
    indexed: bool,
) -> g::RenderPipeline {
    let shader = device.create_shader_module(g::ShaderModuleDescriptor {
        label: Some(entry.1),
        source: g::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&g::RenderPipelineDescriptor {
        label: Some(entry.1),
        layout: None,
        vertex: g::VertexState {
            module: &shader,
            entry_point: Some(entry.0),
            compilation_options: Default::default(),
            buffers,
        },
        fragment: Some(g::FragmentState {
            module: &shader,
            entry_point: Some(entry.1),
            compilation_options: Default::default(),
            targets: &[Some(g::ColorTargetState {
                format,
                blend,
                write_mask: g::ColorWrites::ALL,
            })],
        }),
        primitive: g::PrimitiveState {
            topology: if indexed {
                g::PrimitiveTopology::TriangleList
            } else {
                g::PrimitiveTopology::TriangleStrip
            },
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}
pub struct Context<'a> {
    pub device: &'a g::Device,
    pub queue: &'a g::Queue,
    pub encoder: &'a mut g::CommandEncoder,
    pub view: &'a g::TextureView,
    pub size: [u32; 2],
}
