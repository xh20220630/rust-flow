//! 世界坐标常驻 GPU。宿主同步文档与场景、提供设备和目标纹理，本模块负责编码和提交画布。
mod content;
pub use content::{Bitmap, ContentSource, Label, Painter, Summary, Tile};
mod scene;
pub mod sprites;
#[cfg(test)]
mod tests;
pub use wgpu;

use bytemuck::{Pod, Zeroable};
use flow_core::{Document, NodeId, Rect, Size};
use flow_ui_render::{SceneCache, Viewport};
use scene::{World, rgba};
use std::ops::Range;
use wgpu::*;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct Camera {
    pan: [f32; 2],
    size: [f32; 2],
    zoom: f32,
    selected: u32,
    segments: u32,
    scale: f32,
}

/// 统计本次提交实际调用 write_buffer / write_texture 的源字节，非 GPU 执行时间。
#[derive(Debug, Default, Clone, Copy)]
pub struct FrameStats {
    pub camera_bytes: usize,
    pub geometry_bytes: usize,
    pub atlas_bytes: usize,
    pub style_bytes: usize,
    pub cards_written: usize,
    pub curves_written: usize,
    pub pieces_written: usize,
    pub draw_calls: u32,
    pub full_sync: bool,
}

pub struct Frame<'a> {
    pub target: &'a TextureView,
    pub viewport: Viewport,
    pub logical_size: Size,
    pub scale: f32,
    pub selected: Option<NodeId>,
}

struct Coverage {
    area: Option<Rect>,
    slots: Vec<bool>,
    scale: f32,
    uses_summary: bool,
    summary: bool,
    detail: bool,
}

impl Coverage {
    fn fits(
        &self,
        visible: Rect,
        frame: &Frame<'_>,
        world: &World,
        changes: &[Range<usize>],
    ) -> bool {
        if self.scale != frame.scale
            || self.uses_summary
                && (self.summary != (frame.viewport.zoom < 0.5)
                    || self.detail != (frame.viewport.zoom >= 0.32))
        {
            return false;
        }
        let Some(area) = self.area else {
            return true;
        };
        area.contains(visible.min())
            && area.contains(visible.max())
            && changes.iter().all(|range| {
                range
                    .clone()
                    .all(|i| self.slots[i] || !world.cards[i].rect().intersects(area))
            })
    }
}

pub struct FlowRenderer {
    device: Device,
    queue: Queue,
    format: TextureFormat,
    world: World,
    coverage: Option<Coverage>,
    camera: Buffer,
    style: Buffer,
    last_camera: Option<Camera>,
    buffers: [Buffer; 3],
    layout: BindGroupLayout,
    bindings: Option<BindGroup>,
    grid: RenderPipeline,
    edges: RenderPipeline,
    nodes: RenderPipeline,
    atlas: TextureView,
    sampler: Sampler,
    pending_atlas: usize,
}

fn buffer(device: &Device, size: u64, usage: BufferUsages) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some("flow buffer"),
        size,
        usage: usage | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn texture(device: &Device, width: u32, height: u32, format: TextureFormat) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some("flow atlas"),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn binding_layout(device: &Device) -> BindGroupLayout {
    let buffer = |binding, ty, visibility| BindGroupLayoutEntry {
        binding,
        visibility,
        ty: BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let storage = BufferBindingType::Storage { read_only: true };
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some("flow scene"),
        entries: &[
            buffer(0, BufferBindingType::Uniform, ShaderStages::VERTEX_FRAGMENT),
            buffer(1, BufferBindingType::Uniform, ShaderStages::VERTEX_FRAGMENT),
            buffer(2, storage, ShaderStages::VERTEX),
            buffer(3, storage, ShaderStages::VERTEX),
            buffer(4, storage, ShaderStages::VERTEX),
            BindGroupLayoutEntry {
                binding: 5,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Texture {
                    sample_type: TextureSampleType::Float { filterable: true },
                    view_dimension: TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            BindGroupLayoutEntry {
                binding: 6,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Sampler(SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn write<T: Pod>(queue: &Queue, buffer: &Buffer, data: &[T], ranges: &[Range<usize>]) -> usize {
    let mut count = 0;
    for range in ranges {
        if range.is_empty() {
            continue;
        }
        let bytes = bytemuck::cast_slice(&data[range.clone()]);
        queue.write_buffer(buffer, (range.start * size_of::<T>()) as u64, bytes);
        count += range.len();
    }
    count
}

impl FlowRenderer {
    /// 需要顶点着色器可读的三个 storage buffer。Web 宿主使用 WebGPU。
    pub fn new(device: &Device, queue: &Queue, format: TextureFormat) -> Self {
        let layout = binding_layout(device);
        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("flow pipeline layout"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let module = device.create_shader_module(include_wgsl!("canvas.wgsl"));
        let pipeline = |vs: &str, fs: &str| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(vs),
                layout: Some(&pipeline_layout),
                vertex: VertexState {
                    module: &module,
                    entry_point: Some(vs),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    targets: &[Some(ColorTargetState {
                        format,
                        blend: Some(BlendState::ALPHA_BLENDING),
                        write_mask: ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        Self {
            device: device.clone(),
            queue: queue.clone(),
            format,
            world: World::default(),
            coverage: None,
            camera: buffer(device, size_of::<Camera>() as u64, BufferUsages::UNIFORM),
            style: buffer(device, 32, BufferUsages::UNIFORM),
            last_camera: None,
            buffers: std::array::from_fn(|_| buffer(device, 64, BufferUsages::STORAGE)),
            layout,
            bindings: None,
            grid: pipeline("grid_vs", "grid_fs"),
            edges: pipeline("edge_vs", "edge_fs"),
            nodes: pipeline("node_vs", "node_fs"),
            atlas: texture(device, 1, 1, TextureFormat::R8Unorm).create_view(&Default::default()),
            sampler: device.create_sampler(&SamplerDescriptor {
                mag_filter: FilterMode::Linear,
                min_filter: FilterMode::Linear,
                ..Default::default()
            }),
            pending_atlas: 0,
        }
    }

    /// 单通道字形遮罩，每行 16 格，每格 48×48，按字符顺序从左到右排列。
    pub fn set_glyph_atlas(&mut self, chars: &str, alpha: &[u8]) -> Result<(), &'static str> {
        let width = 16 * 48;
        let height = chars.chars().count().div_ceil(16) * 48;
        if height == 0
            || height > self.device.limits().max_texture_dimension_2d as usize
            || alpha.len() != width * height
        {
            return Err("字形图集尺寸无效");
        }
        let atlas = texture(
            &self.device,
            width as u32,
            height as u32,
            TextureFormat::R8Unorm,
        );
        self.queue.write_texture(
            atlas.as_image_copy(),
            alpha,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width as u32),
                rows_per_image: None,
            },
            atlas.size(),
        );
        self.atlas = atlas.create_view(&Default::default());
        self.pending_atlas += alpha.len();
        self.world.rich = false;
        self.world.atlas.0 = chars
            .chars()
            .enumerate()
            .map(|(i, c)| (c, i as u32))
            .collect();
        self.world.invalidate();
        self.bindings = None;
        Ok(())
    }

    fn reserve(&mut self) -> Result<(), &'static str> {
        let sizes = [
            size_of_val(&self.world.cards[..]),
            size_of_val(&self.world.curves[..]),
            size_of_val(&self.world.pieces[..]),
        ];
        let limits = self.device.limits();
        let max = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        for (b, size) in self.buffers.iter_mut().zip(sizes) {
            let n = size as u64;
            if n > max {
                self.world.invalidate();
                return Err("画布实例数据超过设备缓冲区上限");
            }
            if n > b.size() {
                *b = buffer(
                    &self.device,
                    n.next_power_of_two().min(max),
                    BufferUsages::STORAGE,
                );
                self.bindings = None;
            }
        }
        if self.bindings.is_none() {
            self.bindings = Some(self.device.create_bind_group(&BindGroupDescriptor {
                label: Some("flow resident scene"),
                layout: &self.layout,
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: self.camera.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: self.style.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: self.buffers[0].as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: self.buffers[1].as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 4,
                        resource: self.buffers[2].as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 5,
                        resource: BindingResource::TextureView(&self.atlas),
                    },
                    BindGroupEntry {
                        binding: 6,
                        resource: BindingResource::Sampler(&self.sampler),
                    },
                ],
            }));
        }
        Ok(())
    }

    pub fn render(
        &mut self,
        doc: &Document,
        scene: &SceneCache,
        frame: Frame<'_>,
    ) -> Result<FrameStats, String> {
        self.draw(doc, scene, frame, None)
    }

    /// 可见内容驻留在缓冲区。更换外部图片、字体后调用 invalidate_content。
    pub fn render_with_content(
        &mut self,
        doc: &Document,
        scene: &SceneCache,
        frame: Frame<'_>,
        source: &mut dyn ContentSource,
    ) -> Result<FrameStats, String> {
        self.draw(doc, scene, frame, Some(source))
    }

    pub fn invalidate_content(&mut self) {
        self.world.invalidate();
    }

    fn draw(
        &mut self,
        doc: &Document,
        scene: &SceneCache,
        frame: Frame<'_>,
        source: Option<&mut dyn ContentSource>,
    ) -> Result<FrameStats, String> {
        let view = frame.viewport;
        let size = frame.logical_size;
        if ![size.width, size.height, view.zoom, frame.scale]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.)
            || !view.x.is_finite()
            || !view.y.is_finite()
        {
            return Err("无效的画布尺寸或视口".into());
        }
        if self.world.rich != source.is_some() {
            self.world.rich = source.is_some();
            self.world.invalidate();
            self.world.atlas.0.clear();
        }
        let mut writes = self.world.sync(doc, scene)?;
        if writes.pieces {
            self.coverage = None;
        }
        let visible = view.world_rect(size);
        if let Some(source) = source
            && view.zoom >= 0.18
            && !self
                .coverage
                .as_ref()
                .is_some_and(|c| c.fits(visible, &frame, &self.world, &writes.cards))
        {
            // 大图保留一圈预取区。全景直接读取 Card，不为几千个不可读的节点做排版。
            let area = (doc.nodes().len() > 512).then(|| visible.expand(192. / view.zoom));
            let mut coverage = Coverage {
                area,
                scale: frame.scale,
                slots: vec![false; doc.nodes().len()],
                uses_summary: false,
                summary: view.zoom < 0.5,
                detail: view.zoom >= 0.32,
            };
            let painter = Painter::build(
                doc,
                scene,
                scene.synced_theme(doc).unwrap(),
                source,
                &mut coverage,
            )
            .inspect_err(|_| self.world.invalidate())?;
            let a = painter.atlas;
            if a.height > 0 {
                let atlas = texture(&self.device, a.width, a.height, TextureFormat::Rgba8Unorm);
                self.queue.write_texture(
                    atlas.as_image_copy(),
                    &a.rgba,
                    TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(a.width * 4),
                        rows_per_image: None,
                    },
                    atlas.size(),
                );
                self.atlas = atlas.create_view(&Default::default());
                self.pending_atlas += a.rgba.len();
                self.bindings = None;
            }
            self.world.pieces = painter.pieces;
            self.coverage = Some(coverage);
            writes.pieces = true;
        }
        if writes.pieces {
            self.reserve()?;
        }
        let q = &self.queue;
        let world = &self.world;
        let mut stats = FrameStats {
            full_sync: writes.full,
            atlas_bytes: std::mem::take(&mut self.pending_atlas),
            ..Default::default()
        };
        if writes.full {
            let theme = scene.synced_theme(doc).unwrap();
            let style = [
                rgba(theme.background),
                rgba(theme.grid_line),
                rgba(theme.grid_major),
                rgba(theme.node_border_selected),
                theme.grid_size.to_bits(),
                theme.grid_major_every,
                matches!(
                    self.format,
                    TextureFormat::Rgba8UnormSrgb | TextureFormat::Bgra8UnormSrgb
                ) as u32,
                rgba(theme.node_shadow),
            ];
            q.write_buffer(&self.style, 0, bytemuck::cast_slice(&style));
            stats.style_bytes = size_of_val(&style);
        }
        stats.cards_written = write(q, &self.buffers[0], &world.cards, &writes.cards);
        stats.curves_written = write(q, &self.buffers[1], &world.curves, &writes.curves);
        if writes.pieces {
            stats.pieces_written = write(
                q,
                &self.buffers[2],
                &world.pieces,
                std::slice::from_ref(&(0..world.pieces.len())),
            );
        }
        stats.geometry_bytes = stats.cards_written * size_of::<scene::Card>()
            + stats.curves_written * size_of::<scene::Curve>()
            + stats.pieces_written * size_of::<scene::Piece>();
        let camera = Camera {
            pan: [view.x, view.y],
            size: [size.width, size.height],
            zoom: view.zoom,
            scale: frame.scale,
            selected: frame
                .selected
                .and_then(|id| doc.node_slot(id))
                .map_or(u32::MAX, |slot| slot as u32),
            segments: if view.zoom < 0.32 {
                1
            } else if view.zoom < 1.0 {
                16
            } else {
                32
            },
        };
        if self.last_camera != Some(camera) {
            q.write_buffer(&self.camera, 0, bytemuck::bytes_of(&camera));
            self.last_camera = Some(camera);
            stats.camera_bytes = size_of::<Camera>();
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("flow canvas"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: frame.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::WHITE),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, self.bindings.as_ref().unwrap(), &[]);
            pass.set_pipeline(&self.grid);
            pass.draw(0..3, 0..1);
            stats.draw_calls = 1;
            if !world.curves.is_empty() {
                pass.set_pipeline(&self.edges);
                let arrow = if camera.segments == 1 { 0 } else { 3 };
                pass.draw(0..camera.segments * 6 + arrow, 0..world.curves.len() as u32);
                stats.draw_calls += 1;
            }
            if !world.cards.is_empty() {
                pass.set_pipeline(&self.nodes);
                let count = if view.zoom < 0.18 {
                    world.cards.len()
                } else {
                    world.pieces.len()
                };
                pass.draw(0..6, 0..count as u32);
                stats.draw_calls += 1;
            }
        }
        q.submit([encoder.finish()]);
        Ok(stats)
    }
}
