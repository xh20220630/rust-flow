//! 复用白板的逐元素栅格缓存。实例顺序就是画家顺序，不能按图集页重排半透明图形。
use crate::{FrameStats, buffer};
use wgpu::*;

pub const PAGE_SIZE: u32 = 2048;
pub const PAGES: u32 = 6;
pub const STRIDE: usize = 18;
// 以固定的 18 MiB 分段绑定，避免超大画布占用超过单个 storage binding 上限。
const BATCH_ROWS: usize = 1 << 18;
const BATCH_BYTES: u64 = (BATCH_ROWS * STRIDE * size_of::<f32>()) as u64;

pub struct SpriteLayer {
    pub atlas: Texture,
    camera: Buffer,
    sampler: Sampler,
    pipeline: RenderPipeline,
    erase: Option<RenderPipeline>,
    /// WebGL2 交换链不能直接作为复制目标，按需复用绘制缓存纹理的管线。
    blitter: Option<util::TextureBlitter>,
    bindings: BindGroup,
    instances: Buffer,
    /// 非空时按连续顶点批量绘制，省去软件适配器逐实例调度数万个小矩形的开销。
    batches: Vec<BindGroup>,
    /// WebGL2 无顶点存储缓冲。用整数纹理读取相同的紧凑数据，避免每六个顶点切换一个实例。
    vertex_pages: Option<Vec<(Texture, BindGroup)>>,
    previous: Vec<f32>,
    // 两个后端均用同一个 32 字节的 uniform。选区平移不会重写每一段笔迹。
    last_camera: Option<[f32; 8]>,
    ink_offset: [f32; 2],
    ink_tile: TextureView,
}

/// 自定义画布对同一张纹理增量更新，再一次性提交给浏览器表面。
pub struct RetainedFrame<'a> {
    pub cache: &'a Texture,
    pub output: &'a Texture,
    pub patch: Option<(Origin3d, Extent3d)>,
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
    /// 移动中的笔迹只读取本次手势的绝对偏移，其他图元始终使用自身的世界坐标。
    pub fn set_ink_offset(&mut self, delta: [f32; 2]) {
        self.ink_offset = delta;
    }

    /// 笔迹缓存由当前 GPU 在另一张透明纹理上绘制，不占用文字图集，也不读回 CPU。
    pub fn set_ink_tile(&mut self, device: &Device, tile: TextureView) {
        self.ink_tile = tile;
        self.bindings = Self::bind(
            device,
            &self.pipeline,
            &self.atlas,
            &self.camera,
            &self.sampler,
            &self.ink_tile,
        );
    }

    /// 缓冲扩容时重新建立视图。每段起点按设备要求对齐，末段只绑定实际分配的字节。
    fn instance_buffer(
        device: &Device,
        pipeline: &RenderPipeline,
        bytes: u64,
        batch: bool,
    ) -> (Buffer, Vec<BindGroup>) {
        if !batch {
            return (buffer(device, bytes, BufferUsages::VERTEX), Vec::new());
        }
        let instances = buffer(device, bytes, BufferUsages::STORAGE);
        let layout = pipeline.get_bind_group_layout(1);
        let batches = (0..bytes)
            .step_by(BATCH_BYTES as usize)
            .map(|offset| {
                device.create_bind_group(&BindGroupDescriptor {
                    label: Some("Flow sprite batch"),
                    layout: &layout,
                    entries: &[BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::Buffer(BufferBinding {
                            buffer: &instances,
                            offset,
                            size: BufferSize::new(BATCH_BYTES.min(bytes - offset)),
                        }),
                    }],
                })
            })
            .collect();
        (instances, batches)
    }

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
            // WebGL2 需在创建时确定纹理目标。即便图集暂时只有一页，也要与着色器的数组采样器一致。
            texture_binding_view_dimension: Some(TextureViewDimension::D2Array),
        })
    }

    fn bind(
        device: &Device,
        pipeline: &RenderPipeline,
        atlas: &Texture,
        camera: &Buffer,
        sampler: &Sampler,
        ink_tile: &TextureView,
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
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(ink_tile),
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
        self.bindings = Self::bind(
            device,
            &self.pipeline,
            &atlas,
            &self.camera,
            &self.sampler,
            &self.ink_tile,
        );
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
        // 只改变自定义画布的提交方式。设备无法提供顶点只读存储时仍使用原实例数据。
        let limits = device.limits();
        let batch = levels > 1
            && limits.max_storage_buffers_in_vertex_stage > 0
            && limits.max_storage_buffer_binding_size >= BATCH_BYTES
            && BATCH_BYTES
                .is_multiple_of(u64::from(limits.min_storage_buffer_offset_alignment).max(1));
        let texture_batch =
            levels > 1 && !batch && limits.max_sampled_textures_per_shader_stage >= 3;
        let instance_layout = [Some(VertexBufferLayout {
            array_stride: (STRIDE * size_of::<f32>()) as u64,
            step_mode: VertexStepMode::Instance,
            attributes: &vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x2],
        })];
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Flow whiteboard"),
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: Some(if batch {
                    "batch_vs"
                } else if texture_batch {
                    "texture_vs"
                } else {
                    "vs"
                }),
                buffers: if batch || texture_batch {
                    &[]
                } else {
                    &instance_layout
                },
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
        // 只有启用多级图集的自定义场景会保留上一帧，普通白板无需创建额外管线。
        let erase = (levels > 1).then(|| {
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("Flow erase damaged rectangle"),
                layout: None,
                vertex: VertexState {
                    module: &module,
                    entry_point: Some("erase_vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(FragmentState {
                    module: &module,
                    entry_point: Some("erase_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(ColorTargetState {
                        format,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                multisample: Default::default(),
                depth_stencil: None,
                multiview_mask: None,
                cache: None,
            })
        });
        let atlas = Self::texture(device, height, layers, levels);
        let camera = buffer(device, size_of::<[f32; 8]>() as u64, BufferUsages::UNIFORM);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            ..Default::default()
        });
        // 无笔迹时只绑定单像素占位纹理，保持两个后端着色器布局一致。
        let ink_tile = device
            .create_texture(&TextureDescriptor {
                label: Some("Flow empty ink"),
                size: Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let bindings = Self::bind(device, &pipeline, &atlas, &camera, &sampler, &ink_tile);
        let (instances, batches) = Self::instance_buffer(device, &pipeline, 4096, batch);
        Self {
            atlas,
            sampler,
            camera,
            pipeline,
            erase,
            blitter: None,
            bindings,
            instances,
            batches,
            vertex_pages: texture_batch.then(Vec::new),
            previous: Vec::new(),
            last_camera: None,
            ink_offset: [0.; 2],
            ink_tile,
        }
    }

    pub fn render(&mut self, device: &Device, queue: &Queue, frame: SpriteFrame<'_>) -> FrameStats {
        self.submit(device, queue, frame, true, None)
    }

    /// 相机在预取区内移动时，沿用已提交的实例缓冲，避免在 CPU 上再次比较全图。
    pub fn redraw(&mut self, device: &Device, queue: &Queue, frame: SpriteFrame<'_>) -> FrameStats {
        self.submit(device, queue, frame, false, None)
    }

    /// 在持久表面更新可见图元。调用方提供与缓存匹配的视图，以及物理像素坐标的脏区。
    pub fn render_retained(
        &mut self,
        device: &Device,
        queue: &Queue,
        frame: SpriteFrame<'_>,
        sync: bool,
        retained: RetainedFrame<'_>,
    ) -> FrameStats {
        self.submit(device, queue, frame, sync, Some(retained))
    }

    /// 只有图元或预取范围发生变化时才比较和上传几何数据。
    fn submit(
        &mut self,
        device: &Device,
        queue: &Queue,
        frame: SpriteFrame<'_>,
        sync: bool,
        retained: Option<RetainedFrame<'_>>,
    ) -> FrameStats {
        let mut stats = FrameStats::default();
        let camera = [
            frame.pan[0],
            frame.pan[1],
            frame.size[0],
            frame.size[1],
            frame.zoom,
            frame.scale,
            self.ink_offset[0],
            self.ink_offset[1],
        ];
        if self.last_camera != Some(camera) {
            queue.write_buffer(&self.camera, 0, bytemuck::bytes_of(&camera));
            self.last_camera = Some(camera);
            stats.camera_bytes = size_of_val(&camera);
        }
        if sync && let Some(pages) = &mut self.vertex_pages {
            let data = frame.data;
            let range = changed(&self.previous, data);
            self.previous.resize(data.len(), 0.);
            self.previous[range.clone()].copy_from_slice(&data[range.clone()]);
            // 每次只写覆盖变化区间的纹理行，最后一行补齐后再恢复原始浮点数长度。
            const ROW: usize = 2048 * 2;
            const PAGE: usize = BATCH_ROWS * STRIDE;
            let n = data.len();
            self.previous.resize(n.next_multiple_of(ROW), 0.);
            for (i, start) in (0..n).step_by(PAGE).enumerate() {
                let height = (n - start).min(PAGE).div_ceil(ROW);
                let grow = pages
                    .get(i)
                    .is_none_or(|(tex, _)| (tex.height() as usize) < height);
                if grow {
                    let texture = device.create_texture(&TextureDescriptor {
                        label: Some("Flow GL vertices"),
                        size: Extent3d {
                            width: 2048,
                            height: height.next_power_of_two().min(PAGE / ROW) as u32,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: TextureDimension::D2,
                        format: TextureFormat::Rg32Uint,
                        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                        view_formats: &[],
                        texture_binding_view_dimension: None,
                    });
                    let group = device.create_bind_group(&BindGroupDescriptor {
                        label: Some("Flow GL vertex page"),
                        layout: &self.pipeline.get_bind_group_layout(1),
                        entries: &[BindGroupEntry {
                            binding: 1,
                            resource: BindingResource::TextureView(
                                &texture.create_view(&Default::default()),
                            ),
                        }],
                    });
                    if i == pages.len() {
                        pages.push((texture, group));
                    } else {
                        pages[i] = (texture, group);
                    }
                }
                if !grow && (range.is_empty() || range.start >= start + PAGE || range.end <= start)
                {
                    continue;
                }
                let top = if grow {
                    0
                } else {
                    range.start.saturating_sub(start) / ROW
                };
                let bottom = if grow {
                    height
                } else {
                    (range.end - start).div_ceil(ROW).min(height)
                };
                let bytes =
                    bytemuck::cast_slice(&self.previous[start + top * ROW..start + bottom * ROW]);
                let mut dst = pages[i].0.as_image_copy();
                dst.origin.y = top as u32;
                queue.write_texture(
                    dst,
                    bytes,
                    TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some((ROW * 4) as u32),
                        rows_per_image: None,
                    },
                    Extent3d {
                        width: 2048,
                        height: (bottom - top) as u32,
                        depth_or_array_layers: 1,
                    },
                );
                stats.geometry_bytes += bytes.len();
            }
            self.previous.truncate(n);
        } else if sync {
            let data = frame.data;
            let bytes = size_of_val(data) as u64;
            if bytes > self.instances.size() {
                (self.instances, self.batches) = Self::instance_buffer(
                    device,
                    &self.pipeline,
                    bytes.next_power_of_two(),
                    !self.batches.is_empty(),
                );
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
            let patch = retained.as_ref().and_then(|r| r.patch);
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: frame.target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: if patch.is_some() {
                            LoadOp::Load
                        } else {
                            LoadOp::Clear(Color::TRANSPARENT)
                        },
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            if let Some((origin, size)) = patch {
                // 擦除和重绘共用裁剪矩形，半透明图元跨过脏区时不会在相邻像素上反复叠加。
                pass.set_scissor_rect(origin.x, origin.y, size.width, size.height);
                pass.set_pipeline(
                    self.erase
                        .as_ref()
                        .expect("retained sprites require mipmaps"),
                );
                pass.draw(0..3, 0..1);
                stats.draw_calls += 1;
            }
            if count != 0 {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bindings, &[]);
                if let Some(pages) = &self.vertex_pages {
                    for ((_, page), start) in pages.iter().zip((0..count).step_by(BATCH_ROWS)) {
                        pass.set_bind_group(1, page, &[]);
                        pass.draw(0..(6 * BATCH_ROWS.min(count - start) as u32), 0..1);
                        stats.draw_calls += 1;
                    }
                } else if self.batches.is_empty() {
                    pass.set_vertex_buffer(0, self.instances.slice(..));
                    pass.draw(0..6, 0..count as u32);
                    stats.draw_calls += 1;
                } else {
                    // 按绑定段重置顶点序号，绝不重排同一层内的半透明图元。
                    for (batch, start) in self.batches.iter().zip((0..count).step_by(BATCH_ROWS)) {
                        pass.set_bind_group(1, batch, &[]);
                        let rows = BATCH_ROWS.min(count - start) as u32;
                        pass.draw(0..(6 * rows), 0..1);
                        stats.draw_calls += 1;
                    }
                }
                stats.pieces_written = count;
            }
        }
        // 表面在 present 后可能被回收。两个后端都把局部重绘结果保存在纹理中，只提交一次命令。
        if let Some(retained) = retained {
            if retained.output.usage().contains(TextureUsages::COPY_DST) {
                encoder.copy_texture_to_texture(
                    retained.cache.as_image_copy(),
                    retained.output.as_image_copy(),
                    retained.cache.size(),
                );
            } else {
                // GL 表面仅可作附件。将缓存一次性贴到表面，拖动时不再逐个重画所有可见图元。
                let blitter = self.blitter.get_or_insert_with(|| {
                    util::TextureBlitter::new(device, retained.output.format())
                });
                let output = retained.output.create_view(&Default::default());
                blitter.copy(device, &mut encoder, frame.target, &output);
                stats.draw_calls += 1;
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
