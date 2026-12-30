//! 在当前设备上合成密集笔迹。每个缓存块只覆盖绘制列表中连续且同向移动的一组笔迹。
//! 原始路径仍常驻 WASM。相机交互可临时投影现有纹理，稳定帧按实际像素密度重建。
use super::{Bounds, GpuScene, STRIDE, SpriteFrame};
use flow_design::wgpu::*;

type Key = (i32, u32);
const MIN_SEGMENTS: usize = 2048;
const PIXEL_BUDGET: u32 = 8_000_000;

pub(super) struct Tile {
    pub first: Key,
    pub last: Key,
    bounds: Bounds,
    count: usize,
    zoom: f32,
    scale: f32,
}

impl Tile {
    /// 真实图元之间不得插入其他物体，哪怕它只是临时显示的图标。
    pub fn contains(&self, key: Key) -> bool {
        self.first <= key && key <= self.last
    }
    /// 同一缩放手势只投影已有纹理。按倍率设阈值会在快速滚轮跨界时重新提交整组线段。
    /// 像素比变化仍立即失效，静态画面和导出严格匹配倍率，恢复笔宽、虚线与抗锯齿。
    pub fn matches(&self, zoom: f32, scale: f32, interacting: bool) -> bool {
        self.scale == scale && (interacting || self.zoom == zoom)
    }
    /// 在同一层次用一个矩形替代密集线段，当前选区的位移由 shader 读取。
    pub fn append(&self, moving: bool, out: &mut Vec<f32>) {
        let b = self.bounds;
        out.extend_from_slice(&[
            b.left,
            b.top,
            b.right - b.left,
            b.bottom - b.top,
            0.,
            0.,
            0.,
            0.,
            0.,
            0.,
            -3.,
            1.,
            0.,
            0.,
            0.,
            0.,
            if moving { 3. } else { 0. },
            -1.,
        ]);
    }
}

impl GpuScene {
    /// 只缓存最大的连续组，限制额外显存。跨层、超大或稀疏的其余笔迹保留原生矢量实例。
    pub(super) fn prepare_ink_tile(&mut self, zoom: f32, scale: f32, coverage: Bounds) -> usize {
        if self.ink.strokes.is_empty() || self.ink_tile.is_some() {
            return 0;
        }
        let mut best: Option<Tile> = None;
        let mut current: Option<Tile> = None;
        let mut moving = false;
        for (&key, item) in &self.items {
            let id = key.1;
            let next = self.ink.moving.contains(&id);
            let eligible = self.ink.strokes.get(&id).is_some_and(|s| s.interactive)
                && (next || item.bounds.intersects(coverage));
            if !eligible || moving != next {
                if let Some(run) = current.take() {
                    if best.as_ref().is_none_or(|b| b.count < run.count) {
                        best = Some(run);
                    }
                }
                if !eligible {
                    continue;
                }
            }
            moving = next;
            let run = current.get_or_insert(Tile {
                first: key,
                last: key,
                bounds: item.bounds,
                count: 0,
                zoom,
                scale,
            });
            run.last = key;
            run.bounds.include(item.bounds.left, item.bounds.top);
            run.bounds.include(item.bounds.right, item.bounds.bottom);
            run.count += item.data.len() / STRIDE;
        }
        let Some(mut tile) = best.into_iter().chain(current).max_by_key(|t| t.count) else {
            return 0;
        };
        if tile.count < MIN_SEGMENTS {
            return 0;
        }
        let factor = zoom * scale;
        let b = &mut tile.bounds;
        b.left = (b.left * factor).floor() / factor;
        b.top = (b.top * factor).floor() / factor;
        let width = ((b.right - b.left) * factor).ceil() as u32;
        let height = ((b.bottom - b.top) * factor).ceil() as u32;
        if width == 0
            || height == 0
            || width.max(height) > self.device.limits().max_texture_dimension_2d
            || width.saturating_mul(height) > PIXEL_BUDGET
        {
            return 0;
        }
        b.right = b.left + width as f32 / factor;
        b.bottom = b.top + height as f32 / factor;
        // 每次写入新纹理，绑定的旧缓存只读，避免在 GL 和 WebGPU 上同时读写同一个附件。
        let target = self
            .device
            .create_texture(&TextureDescriptor {
                label: Some("Flow retained ink"),
                format: self.config.format,
                size: Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        self.instance_data.clear();
        for (_, item) in self.items.range(tile.first..=tile.last) {
            self.instance_data.extend_from_slice(&item.data);
        }
        // 同一队列先合成原始笔迹，再把其纹理提交到主场景，不创建另一套设备、上下文或 CPU 位图。
        let stats = self.layer.render(
            &self.device,
            &self.queue,
            SpriteFrame {
                target: &target,
                size: [width as f32 / scale, height as f32 / scale],
                pan: [-b.left * zoom, -b.top * zoom],
                zoom,
                scale,
                data: &self.instance_data,
            },
        );
        self.layer.set_ink_tile(&self.device, target);
        self.ink_tile = Some(tile);
        stats.geometry_bytes
    }
}

/// 大幅滚轮缩放期间不跨倍率重建，停止后必须恢复准确的屏幕笔宽。
#[test]
fn interactive_zoom_keeps_the_original_texture_until_settled() {
    let tile = Tile {
        first: (0, 1),
        last: (0, 1),
        bounds: Bounds {
            left: 0.,
            top: 0.,
            right: 256.,
            bottom: 128.,
        },
        count: MIN_SEGMENTS,
        zoom: 1.,
        scale: 2.,
    };
    for zoom in [0.2, 0.49, 2.1, 4.] {
        assert!(tile.matches(zoom, 2., true));
        assert!(!tile.matches(zoom, 2., false));
        assert!(!tile.matches(zoom, 1., true));
    }
    assert!(tile.matches(1., 2., false));
}
