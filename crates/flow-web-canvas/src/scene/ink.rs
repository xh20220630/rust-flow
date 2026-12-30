//! WASM 笔迹入口。图元与交互模型在同一调用中替换，避免图像和命中使用不同版本的几何。
use super::{Bounds, GpuScene, Item, STRIDE};
use crate::{ink::Stroke, topology::Rect};
use wasm_bindgen::prelude::*;

/// 按现有图层顺序追加选中边界和图元。只在选区变化时设置移动标记，不改变原始实例。
pub(super) fn append_preview(
    stroke: &Stroke,
    item: &Item,
    outline: Option<[f32; 4]>,
    data: &mut Vec<f32>,
) {
    append_outline(stroke, outline, data);
    let start = data.len();
    data.extend_from_slice(&item.data);
    for row in data[start..].as_chunks_mut::<STRIDE>().0 {
        row[16] = 3.;
    }
}

/// 选框不烘焙进笔迹纹理，拖动和取消都可以复用先前的缓存。
pub(super) fn append_outline(stroke: &Stroke, outline: Option<[f32; 4]>, data: &mut Vec<f32>) {
    if let Some([r, g, b, a]) = outline {
        for i in 0..4 {
            let [x, y] = stroke.corners[i];
            let [u, v] = stroke.corners[(i + 1) % 4];
            data.extend_from_slice(&[
                x,
                y,
                u - x,
                v - y,
                1.,
                0.,
                0.,
                0.,
                0.,
                0.,
                -1.,
                1.,
                r,
                g,
                b,
                a,
                3.,
                -1.,
            ]);
        }
    }
}

#[wasm_bindgen]
impl GpuScene {
    /// 局部点列和百万分比缺口按笔提交。尺寸、颜色和交互开关由 npm 绑定统一打包。
    pub fn ink_set(
        &mut self,
        layer: i32,
        id: u32,
        points: &[f64],
        cuts: &[u32],
        options: &[f64],
    ) -> Result<(), JsValue> {
        let (stroke, data) =
            Stroke::build(layer, points, cuts, options).map_err(JsValue::from_str)?;
        let [left, top, right, bottom] = stroke.bounds.0;
        let mut bounds = Bounds {
            left,
            top,
            right,
            bottom,
        };
        for row in data.as_chunks::<STRIDE>().0 {
            bounds.include(row[0], row[1]);
            bounds.include(row[0] + row[2], row[1] + row[3]);
        }
        self.ink.set(id, stroke);
        // 线宽以屏幕像素计。额外包围边覆盖低倍率画笔和手绘复描，防止局部清除留下残影。
        self.set(
            (layer, id),
            Item {
                bounds: bounds.expand(8. * options[11] as f32),
                data,
                rectangles: false,
            },
        );
        Ok(())
    }

    /// 点选、矩形选择和扫擦均返回 SDK 槽位，宿主无须传回原始笔迹。
    pub fn ink_hit(&self, x: f32, y: f32, radius: f32) -> u32 {
        self.ink.hit(x, y, radius)
    }
    pub fn ink_query(&self, area: &[f32], percent: f32) -> Vec<u32> {
        let Ok(rect) = area.try_into() else {
            return Vec::new();
        };
        self.ink.query(Rect(rect), percent)
    }
    pub fn ink_erase(&self, points: &[f64], diameter: f64, zoom: f64) -> Vec<u32> {
        self.ink.erase(points, diameter, zoom)
    }
    /// 一次处理对象橡皮本帧轨迹，返回世界坐标和该位置最上方的笔迹槽位。
    pub fn ink_objects(&self, points: &[f64], zoom: f64) -> Vec<f64> {
        self.ink.objects(points, zoom)
    }

    /// 设置本次平移的稳定槽位。结束或取消时传空数组，保存的位移由宿主确认后重新提交。
    pub fn ink_group(&mut self, ids: &[u32], color: &[f32]) {
        self.ink_pass = 0;
        self.ink.moving.clear();
        self.ink.moving.extend(
            ids.iter()
                .filter(|id| self.ink.strokes.contains_key(id))
                .copied(),
        );
        // 只有部分成员进入选区时，不能把未选笔迹一起平移。
        if let Some(tile) = &self.ink_tile {
            let first = self.ink.moving.contains(&tile.first.1);
            if self
                .items
                .range(tile.first..=tile.last)
                .any(|((_, id), _)| self.ink.moving.contains(id) != first)
            {
                self.ink_tile = None;
            }
        }
        self.ink_outline = color.try_into().ok();
        self.ink_shift(0., 0.);
        self.coverage = None;
        self.cached_view = None;
    }
    /// 只更新相机常量和反向命中偏移，无需逐点上传或逐笔移动 DOM。
    pub fn ink_shift(&mut self, x: f32, y: f32) {
        if self.ink.offset != [x, y] {
            self.ink.offset = [x, y];
            self.layer.set_ink_offset([x, y]);
            if self.ink_pass != 2 {
                self.cached_view = None;
            }
        }
    }

    /// 只在整组选区位于绘制列表最底层且全部落在上次相机内时分离。其余情况继续按原顺序逐帧合成。
    pub fn ink_pass(&mut self, pass: u8, camera: &[f32]) -> bool {
        if pass == 1 {
            // 建组已使上一帧失效。用宿主即将提交的相机判定是否能完整截取选区。
            let &[x, y, zoom, dpr] = camera else {
                return false;
            };
            let area = Bounds {
                left: -x / zoom,
                top: -y / zoom,
                right: (self.config.width as f32 / dpr - x) / zoom,
                bottom: (self.config.height as f32 / dpr - y) / zoom,
            };
            let n = self.ink.moving.len();
            if n == 0
                || self.items.iter().take(n).any(|((_, id), item)| {
                    !self.ink.moving.contains(id) || !area.contains(item.bounds)
                })
            {
                return false;
            }
        }
        self.ink_pass = pass;
        self.coverage = None;
        self.cached_view = None;
        true
    }
}
