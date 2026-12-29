//! 复用白板的逐元素栅格缓存。实例顺序就是画家顺序，不能按图集页重排半透明图形。
use crate::{Camera, FrameStats, buffer};
use wgpu::*;

pub const PAGE_SIZE: u32 = 2048;
pub const PAGES: u32 = 6;
pub const STRIDE: usize = 18;

pub struct SpriteLayer {
    pub atlas: Texture,
    camera: Buffer,
    sampler: Sampler,
    pipeline: RenderPipeline,
    bindings: BindGroup,
    instances: Buffer,
    previous: Vec<f32>,
    last_camera: Option<Camera>,
}

pub struct SpriteFrame<'a> {
    pub target: &'a TextureView,
    pub size: [f32; 2],
    pub pan: [f32; 2],
    pub zoom: f32,
    pub scale: f32,
    pub data: &'a [f32],
}

fn changed(old: &[f32], new: &[f32]) -> std::ops::Range<usize> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let mut end = new.len();
    while end > start && old.get(end - 1) == Some(&new[end - 1]) {
        end -= 1;
    }
    start..end
}

impl SpriteLayer {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        Self::with_capacity(device, format, PAGE_SIZE, PAGES, 1)
    }

    pub fn dynamic(device: &Device, format: TextureFormat) -> Self {
        Self::with_capacity(device, format, 1, 1, 1)
    }

    /// 缩小文字和图标时按像素密度选取采样级别。调用方负责上传四级图集。
    pub fn with_mipmaps(device: &Device, format: TextureFormat) -> Self {
        Self::with_capacity(device, format, 8, 1, 4)
    }

    fn texture(device: &Device, height: u32, layers: u32, levels: u32) -> Texture {
        device.create_texture(&TextureDescriptor {
            label: Some("Flow whiteboard sprites"),
            size: Extent3d {
                width: PAGE_SIZE,
                height,
                depth_or_array_layers: layers,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    fn bind(
        device: &Device,
        pipeline: &RenderPipeline,
        atlas: &Texture,
        camera: &Buffer,
        sampler: &Sampler,
    ) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("Flow whiteboard atlas"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: camera.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&atlas.create_view(
                        &TextureViewDescriptor {
                            dimension: Some(TextureViewDimension::D2Array),
                            ..Default::default()
                        },
                    )),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// 图集只在容量不足时扩展，已有区域原位复制，保持所有缓存的页号与像素坐标。
    pub fn reserve(&mut self, device: &Device, queue: &Queue, height: u32, layers: u32) {
        assert!(height <= PAGE_SIZE && layers <= PAGES);
        let old = self.atlas.size();
        // 单行纹理只用于空画布，不含需要复制的图形。
        let height = height.max(2);
        if height <= old.height && layers <= old.depth_or_array_layers {
            return;
        }
        let layers = layers.max(old.depth_or_array_layers);
        let height = if layers > 1 {
            PAGE_SIZE
        } else {
            height.max(old.height).next_power_of_two()
        };
        let levels = self.atlas.mip_level_count();
        let atlas = Self::texture(device, height, layers, levels);
        if old.height > 1 {
            let mut encoder = device.create_command_encoder(&Default::default());
            // 扩容时每一级都要复制，避免缩放到低分辨率后看不到旧图元。
            for level in 0..levels {
                let mut src = self.atlas.as_image_copy();
                let mut dst = atlas.as_image_copy();
                src.mip_level = level;
                dst.mip_level = level;
                encoder.copy_texture_to_texture(
                    src,
                    dst,
                    Extent3d {
                        width: (old.width >> level).max(1),
                        height: (old.height >> level).max(1),
                        ..old
                    },
                );
            }
            queue.submit([encoder.finish()]);
        }
        self.bindings = Self::bind(device, &self.pipeline, &atlas, &self.camera, &self.sampler);
        self.atlas = atlas;
    }

    fn with_capacity(
        device: &Device,
        format: TextureFormat,
        height: u32,
        layers: u32,
        levels: u32,
    ) -> Self {
        let module = device.create_shader_module(include_wgsl!("sprites.wgsl"));
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Flow whiteboard"),
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: Some("vs"),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: (STRIDE * size_of::<f32>()) as u64,
                    step_mode: VertexStepMode::Instance,
                    attributes: &vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x2],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &module,
                entry_point: Some("fs"),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            multisample: Default::default(),
            depth_stencil: None,
            multiview_mask: None,
            cache: None,
        });
        let atlas = Self::texture(device, height, layers, levels);
        let camera = buffer(device, size_of::<Camera>() as u64, BufferUsages::UNIFORM);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            ..Default::default()
        });
        let bindings = Self::bind(device, &pipeline, &atlas, &camera, &sampler);
        Self {
            atlas,
            sampler,
            camera,
            pipeline,
            bindings,
            instances: buffer(device, 4096, BufferUsages::VERTEX),
            previous: Vec::new(),
            last_camera: None,
        }
    }

    pub fn render(&mut self, device: &Device, queue: &Queue, frame: SpriteFrame<'_>) -> FrameStats {
        self.submit(device, queue, frame, true)
    }

    /// 相机在预取区内移动时，沿用已提交的实例缓冲，避免在 CPU 上再次比较全图。
    pub fn redraw(&mut self, device: &Device, queue: &Queue, frame: SpriteFrame<'_>) -> FrameStats {
        self.submit(device, queue, frame, false)
    }

    /// 只有图元或预取范围发生变化时才比较和上传几何数据。
    fn submit(
        &mut self,
        device: &Device,
        queue: &Queue,
        frame: SpriteFrame<'_>,
        sync: bool,
    ) -> FrameStats {
        let mut stats = FrameStats::default();
        let camera = Camera {
            pan: frame.pan,
            size: frame.size,
            zoom: frame.zoom,
            scale: frame.scale,
            selected: 0,
            segments: 0,
        };
        if self.last_camera != Some(camera) {
            queue.write_buffer(&self.camera, 0, bytemuck::bytes_of(&camera));
            self.last_camera = Some(camera);
            stats.camera_bytes = size_of::<Camera>();
        }
        if sync {
            let data = frame.data;
            let bytes = size_of_val(data) as u64;
            if bytes > self.instances.size() {
                self.instances = buffer(device, bytes.next_power_of_two(), BufferUsages::VERTEX);
                self.previous.clear();
            }
            // 拖动时端口和设备通常相隔很远。按实例块比较，避免上传首尾之间全部静态连线。
            const BLOCK: usize = STRIDE * 64;
            let range = changed(&self.previous, data);
            for start in (range.start..range.end).step_by(BLOCK) {
                let end = (start + BLOCK).min(range.end);
                let old = self.previous.get(start..end).unwrap_or(&[]);
                let diff = changed(old, &data[start..end]);
                if diff.is_empty() {
                    continue;
                }
                let first = start + diff.start;
                let last = start + diff.end;
                let part = bytemuck::cast_slice(&data[first..last]);
                queue.write_buffer(&self.instances, (first * 4) as u64, part);
                stats.geometry_bytes += part.len();
            }
            self.previous.resize(data.len(), 0.);
            self.previous[range.clone()].copy_from_slice(&data[range]);
        }
        let count = self.previous.len() / STRIDE;
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: frame.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if count != 0 {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bindings, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(..));
                pass.draw(0..6, 0..count as u32);
                stats.draw_calls = 1;
                stats.pieces_written = count;
            }
        }
        queue.submit([encoder.finish()]);
        stats
    }
}

#[test]
fn updates_only_changed_floats() {
    let a = [1., 2., 3., 4.];
    assert!(changed(&a, &a).is_empty());
    assert_eq!(changed(&a, &[1., 7., 3., 4.]), 1..2);
    assert!(changed(&a, &a[..2]).is_empty());
    assert_eq!(changed(&a[..2], &a), 2..4);
    assert_eq!(changed(&a, &[]), 0..0);
}
