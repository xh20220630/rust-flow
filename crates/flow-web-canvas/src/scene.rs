//! 自定义拓扑场景。宿主提供样式和世界坐标，Rust 保留实例、细分路径并裁剪视口。
//! 字形和图片只在首次出现时写入图集，平移缩放不要求重新提交场景。
use flow_design::{
    sprites::{PAGE_SIZE, PAGES, RetainedFrame, STRIDE, SpriteFrame, SpriteLayer},
    wgpu::*,
};
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;
mod ink;
mod ink_tiles;

#[derive(Clone, Copy)]
struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Bounds {
    /// 累计真实落点，旋转后的图片和弯曲的路径也按世界坐标裁剪。
    fn include(&mut self, x: f32, y: f32) {
        self.left = self.left.min(x);
        self.top = self.top.min(y);
        self.right = self.right.max(x);
        self.bottom = self.bottom.max(y);
    }
    /// 合并移动前后的包围盒，删除和移层同样需要擦除原位置。
    fn merge(target: &mut Option<Self>, bounds: Self) {
        if let Some(old) = target {
            old.include(bounds.left, bounds.top);
            old.include(bounds.right, bounds.bottom);
        } else {
            *target = Some(bounds);
        }
    }
    fn intersects(self, other: Self) -> bool {
        self.left <= other.right
            && self.right >= other.left
            && self.top <= other.bottom
            && self.bottom >= other.top
    }
    fn contains(self, other: Self) -> bool {
        self.left <= other.left
            && self.right >= other.right
            && self.top <= other.top
            && self.bottom >= other.bottom
    }
    fn expand(self, pad: f32) -> Self {
        Self {
            left: self.left - pad,
            top: self.top - pad,
            right: self.right + pad,
            bottom: self.bottom + pad,
        }
    }
}

/// 每个图元可含一个图集矩形或一条连续路径的多段几何。绘制顺序由层级和稳定槽位决定。
struct Item {
    bounds: Bounds,
    data: Vec<f32>,
    /// 只有批量矩形里的各行能独立裁剪。路径和图集的四个坐标列含义不同。
    rectangles: bool,
}

/// 缩略图每行的前四列是世界坐标和宽高，描边的像素留白由 patch 统一扩展。
fn rectangle_bounds(row: &[f32]) -> Bounds {
    Bounds {
        left: row[0],
        top: row[1],
        right: row[0] + row[2],
        bottom: row[1] + row[3],
    }
}

impl Item {
    /// 块内仅移动个别设备时，脏区只包含变化行的原位置和落点。整块刷新仍用于增删和换类型。
    fn invalidate(&self, old: &Self, damage: &mut Option<Bounds>) {
        if self.rectangles && old.rectangles && self.data.len() == old.data.len() {
            for (before, after) in old
                .data
                .chunks_exact(STRIDE)
                .zip(self.data.chunks_exact(STRIDE))
            {
                if before != after {
                    Bounds::merge(damage, rectangle_bounds(before));
                    Bounds::merge(damage, rectangle_bounds(after));
                }
            }
        } else {
            Bounds::merge(damage, old.bounds);
            Bounds::merge(damage, self.bounds);
        }
    }

    /// 先按块剔除，再逐行筛选与局部擦除范围相交的矩形，保留原有叠放顺序。
    fn append_visible(&self, area: Bounds, partial: bool, target: &mut Vec<f32>) {
        if !self.bounds.intersects(area) {
            return;
        }
        if partial && self.rectangles && !area.contains(self.bounds) {
            for row in self.data.chunks_exact(STRIDE) {
                if rectangle_bounds(row).intersects(area) {
                    target.extend_from_slice(row);
                }
            }
        } else {
            target.extend_from_slice(&self.data);
        }
    }
}

/// 透明 wgpu 表面与独立图集。每个实例仅属于当前画布，销毁不影响其他编辑器。
#[wasm_bindgen]
pub struct GpuScene {
    surface: Surface<'static>,
    config: SurfaceConfiguration,
    device: Device,
    queue: Queue,
    layer: SpriteLayer,
    graph: crate::topology::Topology,
    ink: crate::ink::Ink,
    // 仅独立的交互表面创建预览。复用相同的 wgpu 管线，不访问主表面的图元或缓存。
    preview: Option<crate::ink::Preview>,
    ink_tile: Option<ink_tiles::Tile>,
    // 0 正常合成，1 仅选区，2 仅其余图层。只分离能完整投影的连续顶层或底层笔迹。
    ink_pass: u8,
    ink_outline: Option<[f32; 4]>,
    items: BTreeMap<(i32, u32), Item>,
    instance_data: Vec<f32>,
    coverage: Option<Bounds>,
    damage: Option<Bounds>,
    cached_view: Option<[f32; 4]>,
    snapshot: Option<Texture>,
    configured: bool,
}

impl GpuScene {
    /// 避免 ResizeObserver 重报相同几何引发全图更新。
    fn set(&mut self, key: (i32, u32), item: Item) {
        if let Some(old) = self.items.get(&key) {
            if old.data == item.data {
                return;
            }
            item.invalidate(old, &mut self.damage);
        } else {
            Bounds::merge(&mut self.damage, item.bounds);
        }
        if self
            .ink_tile
            .as_ref()
            .is_some_and(|tile| tile.contains(key))
        {
            self.ink_tile = None;
        }
        self.items.insert(key, item);
    }

    /// 只为相机不变、占屏面积足够小的变更创建局部重绘区。向外取整再多留两像素覆盖抗锯齿。
    fn patch(&self, view: [f32; 4]) -> Option<(Origin3d, Extent3d, Bounds)> {
        let image = self.snapshot.as_ref()?;
        if self.cached_view != Some(view) {
            return None;
        }
        let [x, y, zoom, scale] = view;
        let bounds = self.damage?;
        let screen = |p: f32, offset: f32| (p * zoom + offset) * scale;
        let left = (screen(bounds.left, x).floor() - 2.).max(0.) as u32;
        let top = (screen(bounds.top, y).floor() - 2.).max(0.) as u32;
        let right = ((screen(bounds.right, x).ceil() + 2.) as u32).min(image.width());
        let bottom = ((screen(bounds.bottom, y).ceil() + 2.) as u32).min(image.height());
        if left >= right || top >= bottom {
            return None;
        }
        let size = Extent3d {
            width: right - left,
            height: bottom - top,
            depth_or_array_layers: 1,
        };
        if size.width * size.height * 2 > image.width() * image.height() {
            return None;
        }
        Some((
            Origin3d {
                x: left,
                y: top,
                z: 0,
            },
            size,
            bounds.expand(5. / (scale * zoom)),
        ))
    }

    /// 缓存单层透明颜色。超大视口直接绘制，限制额外显存。重新配置时不能沿用旧的图像。
    fn resize_cache(&mut self, width: u32, height: u32) {
        self.cached_view = None;
        // WebGPU 直接复制到交换链，WebGL2 以采样方式将同一份局部重绘缓存输出到表面。
        let output = if self.config.usage.contains(TextureUsages::COPY_DST) {
            TextureUsages::COPY_SRC
        } else {
            TextureUsages::TEXTURE_BINDING
        };
        self.snapshot = (width * height <= 10_000_000).then(|| {
            self.device.create_texture(&TextureDescriptor {
                label: Some("Flow retained scene"),
                size: Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: self.config.format,
                usage: output | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        });
    }
}

#[wasm_bindgen]
impl GpuScene {
    /// 指定本次尝试的唯一后端，让 SDK 在失败时能用独立画布重试，准确报告最终渲染器。
    pub async fn create(canvas: HtmlCanvasElement, webgl: bool) -> Result<Self, JsValue> {
        let backend = if webgl {
            Backends::GL
        } else {
            Backends::BROWSER_WEBGPU
        };
        let (surface, mut config, device, queue) =
            crate::gpu::open_surface(canvas, backend).await?;
        if !webgl {
            // 只有 WebGPU 支持将缓存纹理复制到交换链。WebGL2 使用浏览器默认的预乘透明画布。
            config.usage |= TextureUsages::COPY_DST;
            config.alpha_mode = CompositeAlphaMode::PreMultiplied;
        }
        let scope = device.push_error_scope(ErrorFilter::Validation);
        let layer = SpriteLayer::with_mipmaps(&device, config.format);
        if let Some(error) = scope.pop().await {
            return Err(error.to_string().into());
        }
        Ok(Self {
            surface,
            config,
            device,
            queue,
            layer,
            graph: Default::default(),
            ink: Default::default(),
            preview: None,
            ink_tile: None,
            ink_pass: 0,
            ink_outline: None,
            items: BTreeMap::new(),
            instance_data: Vec::new(),
            coverage: None,
            damage: None,
            cached_view: None,
            snapshot: None,
            configured: false,
        })
    }

    /// 上传新增的图集行。一页最多 2048 像素宽，批量写入避免每级贴图都创建外部图像和颜色转换管线。
    pub fn upload(
        &mut self,
        mut bytes: Vec<u8>,
        page: u32,
        level: u32,
        top: u32,
        bottom: u32,
    ) -> Result<(), JsValue> {
        if page >= PAGES || level >= 4 || top >= bottom || bottom > PAGE_SIZE >> level {
            return Err("无效的图集区域".into());
        }
        let width = PAGE_SIZE >> level;
        if bytes.len() != (width * 4 * (bottom - top)) as usize {
            return Err("图集像素长度不匹配".into());
        }
        // ImageData 返回直通 alpha；预乘后再做双线性插值，保证透明字形边缘不出现黑边。
        for pixel in bytes.chunks_exact_mut(4) {
            let alpha = pixel[3] as u16;
            if alpha < 255 {
                for channel in &mut pixel[..3] {
                    *channel = ((*channel as u16 * alpha + 127) / 255) as u8;
                }
            }
        }
        self.layer
            .reserve(&self.device, &self.queue, bottom << level, page + 1);
        self.queue.write_texture(
            TexelCopyTextureInfo {
                texture: &self.layer.atlas,
                mip_level: level,
                origin: Origin3d {
                    x: 0,
                    y: top,
                    z: page,
                },
                aspect: TextureAspect::All,
            },
            &bytes,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: None,
            },
            Extent3d {
                width,
                height: bottom - top,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    /// upsert 一个图片或文字实例。两个基向量允许旋转、缩放及翻转，共用白板图集协议。
    pub fn sprite(&mut self, layer: i32, id: u32, values: &[f32]) -> Result<(), JsValue> {
        if values.len() != STRIDE
            || !values.iter().all(|v| v.is_finite())
            || !(0.0..PAGES as f32).contains(&values[10])
        {
            return Err("无效的图集实例".into());
        }
        let (x, y) = (values[0], values[1]);
        let mut bounds = Bounds {
            left: x,
            top: y,
            right: x,
            bottom: y,
        };
        bounds.include(x + values[2], y + values[3]);
        bounds.include(x + values[4], y + values[5]);
        bounds.include(x + values[2] + values[4], y + values[3] + values[5]);
        self.set(
            (layer, id),
            Item {
                rectangles: false,
                bounds,
                data: values.to_vec(),
            },
        );
        Ok(())
    }

    /// 路径以四个控制点为一组，直线的两组端点重合。只细分发生变化的曲线，虚线长度跨段累加。
    pub fn path(
        &mut self,
        layer: i32,
        id: u32,
        coords: &[f32],
        style: &[f32],
    ) -> Result<(), JsValue> {
        let &[r, g, b, a, width, dash, gap] = style else {
            return Err("无效的描边样式".into());
        };
        if !coords.len().is_multiple_of(8)
            || width <= 0.
            || dash < 0.
            || gap < 0.
            || !coords.iter().chain(style).all(|v| v.is_finite())
        {
            return Err("无效的路径参数".into());
        }
        if coords.is_empty() {
            self.remove(layer, id);
            return Ok(());
        }
        let mut bounds = Bounds {
            left: coords[0],
            top: coords[1],
            right: coords[0],
            bottom: coords[1],
        };
        let mut data = Vec::with_capacity(coords.len() / 8 * STRIDE);
        let mut length = 0.;
        for p in coords.chunks_exact(8) {
            let (mut x, mut y) = (p[0], p[1]);
            bounds.include(x, y);
            let steps = if p[..2] == p[2..4] && p[4..6] == p[6..8] {
                1
            } else {
                // 弯曲程度决定分段数量。长距离的平直曲线无需按长度创建大量实例。
                let curvature = (0..4)
                    .map(|i| (p[i] - 2. * p[i + 2] + p[i + 4]).abs())
                    .fold(0_f32, f32::max);
                (curvature.sqrt() * 2.).ceil().clamp(4., 96.) as u32
            };
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let u = 1. - t;
                let coord = |k: usize| {
                    u * u * u * p[k]
                        + 3. * u * t * (u * p[k + 2] + t * p[k + 4])
                        + t * t * t * p[k + 6]
                };
                let (nx, ny) = (coord(0), coord(1));
                let (dx, dy) = (nx - x, ny - y);
                if dx == 0. && dy == 0. {
                    continue;
                }
                bounds.include(nx, ny);
                data.extend_from_slice(&[
                    x, y, dx, dy, width, length, dash, gap, 0., 0., -1., 1., r, g, b, a, 0., -1.,
                ]);
                length += dx.hypot(dy);
                (x, y) = (nx, ny);
            }
        }
        self.set(
            (layer, id),
            Item {
                rectangles: false,
                bounds: bounds.expand(width),
                data,
            },
        );
        Ok(())
    }

    /// 一批同样式的矩形共用一个槽位。调用方可按空间或区块分组，仅更新有移动的区块。
    pub fn rectangles(
        &mut self,
        layer: i32,
        id: u32,
        rows: &[f32],
        style: &[f32],
    ) -> Result<(), JsValue> {
        if !rows.len().is_multiple_of(4)
            || style.len() != 9
            || style[8] < 0.
            || !rows.iter().chain(style).all(|v| v.is_finite())
        {
            return Err("无效的矩形参数".into());
        }
        if rows.is_empty() {
            self.remove(layer, id);
            return Ok(());
        }
        let mut bounds = Bounds {
            left: rows[0],
            top: rows[1],
            right: rows[0],
            bottom: rows[1],
        };
        let mut data = Vec::with_capacity(rows.len() / 4 * STRIDE);
        for row in rows.chunks_exact(4) {
            let (x, y, w, h) = (row[0], row[1], row[2], row[3]);
            if w < 0. || h < 0. {
                return Err("矩形尺寸不能为负".into());
            }
            bounds.include(x, y);
            bounds.include(x + w, y + h);
            data.extend_from_slice(row);
            data.extend_from_slice(&style[..4]);
            data.extend_from_slice(&[style[8], 0., -2., 1.]);
            data.extend_from_slice(&style[4..8]);
            data.extend_from_slice(&[0., -1.]);
        }
        self.set(
            (layer, id),
            Item {
                bounds,
                data,
                rectangles: true,
            },
        );
        Ok(())
    }

    /// 删除单个图元。撤回临时连线或重复删除时无需重建其余场景。
    pub fn remove(&mut self, layer: i32, id: u32) {
        if let Some(old) = self.items.remove(&(layer, id)) {
            if self
                .ink_tile
                .as_ref()
                .is_some_and(|tile| tile.contains((layer, id)))
            {
                self.ink_tile = None;
            }
            self.ink.remove(id);
            Bounds::merge(&mut self.damage, old.bounds);
        }
    }

    /// 物理像素尺寸和 CSS 相机分开传入。缓冲区内的相机移动只写 uniform。
    /// 返回本帧上传的几何字节数。负值表示表面暂不可用，调用方可在下一帧重试。
    pub fn draw(
        &mut self,
        width: u32,
        height: u32,
        view: &[f32],
        interacting: bool,
    ) -> Result<i32, JsValue> {
        let &[x, y, zoom, scale] = view else {
            return Err("相机参数缺失".into());
        };
        if !view.iter().all(|v| v.is_finite())
            || zoom <= 0.
            || scale <= 0.
            || width == 0
            || height == 0
            || width.max(height) > self.device.limits().max_texture_dimension_2d
        {
            return Err("无效的画布尺寸或倍率".into());
        }
        if !self.configured || width != self.config.width || height != self.config.height {
            self.resize_cache(width, height);
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
            self.configured = true;
        } else if self.damage.is_none() && self.cached_view == Some([x, y, zoom, scale]) {
            // 重复的尺寸通知和布局回调无需重新申请浏览器绘制表面。
            return Ok(0);
        }
        use CurrentSurfaceTexture as Status;
        let frame = match self.surface.get_current_texture() {
            Status::Success(frame) => frame,
            Status::Suboptimal(frame) => {
                self.configured = false;
                frame
            }
            Status::Outdated | Status::Timeout | Status::Occluded => {
                self.configured = false;
                return Ok(-1);
            }
            _ => return Err("GPU 表面已丢失".into()),
        };
        let size = [width as f32 / scale, height as f32 / scale];
        let area = Bounds {
            left: -x / zoom,
            top: -y / zoom,
            right: (size[0] - x) / zoom,
            bottom: (size[1] - y) / zoom,
        };
        // 大幅放大时重新裁剪，避免一直携带全景中的屏外节点。滚轮微调使用预取区。
        let camera = [x, y, zoom, scale];
        if self
            .ink_tile
            .as_ref()
            .is_some_and(|tile| !tile.matches(zoom, scale, interacting))
        {
            self.ink_tile = None;
            self.coverage = None;
        }
        // 移动中的笔迹可以越过原始包围盒。相机或选区位移改变时复用实例缓冲，按新位置合成整帧。
        // 相机移动与选区截取只需要当前帧，直接呈现到表面，避免再复制一次整屏。
        // 未写入 snapshot 的帧绝不能作为下一次局部更新的底图。
        let direct = (interacting && !self.ink.strokes.is_empty()) || self.ink_pass == 1;
        let patch = if !direct && self.ink.moving.is_empty() {
            self.patch(camera)
        } else {
            None
        };
        let rebuild = self.damage.is_some()
            || self.coverage.is_none_or(|old| {
                !old.contains(area) || old.right - old.left > 3. * (area.right - area.left)
            });
        let mut tile_bytes = 0;
        if rebuild {
            // 局部更新仍按完整图层次序绘制相交图元，不会擦除相邻设备或重叠的线。
            let coverage = patch.map_or_else(|| area.expand(192. / zoom), |(_, _, bounds)| bounds);
            if patch.is_none() {
                tile_bytes = self.prepare_ink_tile(zoom, scale, coverage);
            }
            self.instance_data.clear();
            for (&key @ (_, id), item) in &self.items {
                if self.ink_pass != 0 && (self.ink_pass == 1) != self.ink.moving.contains(&id) {
                    continue;
                }
                if let Some(tile) = self.ink_tile.as_ref().filter(|t| t.contains(key)) {
                    let moving = self.ink.moving.contains(&id);
                    if moving {
                        ink::append_outline(
                            &self.ink.strokes[&id],
                            self.ink_outline,
                            &mut self.instance_data,
                        );
                    }
                    if key == tile.last {
                        tile.append(moving, &mut self.instance_data);
                    }
                    continue;
                }
                if self.ink.moving.contains(&id) {
                    ink::append_preview(
                        &self.ink.strokes[&id],
                        item,
                        self.ink_outline,
                        &mut self.instance_data,
                    );
                } else {
                    item.append_visible(coverage, patch.is_some(), &mut self.instance_data);
                }
            }
            // 小块实例不能作为后续相机移动时的全景缓冲。
            self.coverage = patch.is_none().then_some(coverage);
            self.damage = None;
        }
        let retained = self.snapshot.as_ref().filter(|_| !direct);
        let target = retained
            .unwrap_or(&frame.texture)
            .create_view(&Default::default());
        let args = SpriteFrame {
            target: &target,
            size,
            pan: [x, y],
            zoom,
            scale,
            data: &self.instance_data,
        };
        let stats = if let Some(cache) = retained {
            self.layer.render_retained(
                &self.device,
                &self.queue,
                args,
                rebuild,
                RetainedFrame {
                    cache,
                    output: &frame.texture,
                    patch: patch.map(|(origin, extent, _)| (origin, extent)),
                },
            )
        } else if rebuild {
            self.layer.render(&self.device, &self.queue, args)
        } else {
            self.layer.redraw(&self.device, &self.queue, args)
        };
        self.cached_view = (!direct).then_some(camera);
        self.queue.present(frame);
        Ok((tile_bytes + stats.geometry_bytes) as i32)
    }

    /// 最近一次提交的实例数，包含预取区域内的图片、文字与线段。
    pub fn instances(&self) -> usize {
        self.instance_data.len() / STRIDE
    }
}

/// 交互接口只传紧凑数字列。绘制缓存失效、设备主题切换均不会重排业务 ID。
#[wasm_bindgen]
impl GpuScene {
    pub fn reset_graph(&mut self) {
        self.graph = Default::default();
    }
    pub fn graph_nodes(&mut self, data: &[f32]) {
        self.graph.nodes(data);
    }
    /// 只提交临时坐标，避免拖动时重算沿途障碍与相邻设备的端口。
    pub fn graph_preview_nodes(&mut self, data: &[f32]) {
        self.graph.preview_nodes(data);
    }
    /// 接受本次手势最后一批坐标，下一次 flush 返回需重新走线的边。
    pub fn graph_finish_moves(&mut self) {
        self.graph.finish_moves();
    }
    pub fn graph_edges(&mut self, data: &[f32]) -> bool {
        self.graph.edges(data)
    }
    pub fn graph_remove(&mut self, nodes: &[u32], edges: &[u32]) {
        self.graph.remove(nodes, edges);
    }
    pub fn graph_flush(&mut self) -> Vec<u32> {
        self.graph.flush()
    }
    pub fn graph_ports(&self, id: u32) -> Vec<f32> {
        self.graph.ports(id)
    }
    pub fn graph_parts(&mut self, id: u32, parts: &[f32]) {
        self.graph.parts(id, parts);
    }
    pub fn graph_route(&mut self, id: u32, layer: i32, slot: u32, labels: &[f32]) {
        let path = self.items.get(&(layer, slot)).map_or(&[][..], |i| &i.data);
        self.graph.route(id, path, STRIDE, labels);
    }
    pub fn graph_query(&self, edges: bool, rect: &[f32], ratio: f32) -> Vec<u32> {
        let Ok(r) = rect.try_into() else {
            return Vec::new();
        };
        self.graph.query(edges, crate::topology::Rect(r), ratio)
    }
    pub fn graph_hit(&self, x: f32, y: f32, r: f32) -> Vec<u32> {
        self.graph.hit(x, y, r)
    }
    /// 查询任意设备集合内部的连接，保留当前画布选区。
    pub fn graph_internal_edges(&self, ids: &[u32]) -> Vec<u32> {
        self.graph.internal_edges(ids)
    }
    pub fn graph_selection(&mut self, ids: &[u32]) -> Vec<u32> {
        self.graph.selection(ids)
    }
    pub fn begin_drag(&mut self, id: u32, x: f32, y: f32) -> bool {
        self.graph.begin_drag(id, x, y)
    }
    pub fn drag_to(&mut self, x: f32, y: f32, end: bool) -> Vec<f32> {
        self.graph.drag_to(x, y, end)
    }
    pub fn camera(&self, args: &[f64]) -> Vec<f64> {
        args.try_into()
            .map(crate::topology::Topology::camera)
            .unwrap_or_default()
    }
    /// 获取新交换链纹理用于同步导出，避免读取浏览器已回收的上一帧。
    pub fn invalidate_frame(&mut self) {
        self.cached_view = None;
    }
}

/// 同一个缩略图块中有两台相距极远的设备，移动其一不能重绘整个块。
#[test]
fn overview_damage_is_limited_to_changed_rows() {
    let group = |x: f32| {
        let mut data = vec![0.; 2 * STRIDE];
        data[..4].copy_from_slice(&[x, 0., 100., 40.]);
        data[STRIDE..STRIDE + 4].copy_from_slice(&[10000., 0., 100., 40.]);
        let bounds = Bounds {
            left: x,
            top: 0.,
            right: 10100.,
            bottom: 40.,
        };
        Item {
            bounds,
            data,
            rectangles: true,
        }
    };
    let mut damage = None;
    let next = group(150.);
    next.invalidate(&group(0.), &mut damage);
    let area = damage.unwrap();
    assert_eq!((area.left, area.right), (0., 250.));
    let mut out = Vec::new();
    next.append_visible(area, true, &mut out);
    assert_eq!(out, next.data[..STRIDE]);
}
