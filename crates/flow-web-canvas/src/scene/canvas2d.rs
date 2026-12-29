//! 自定义场景的 Canvas 2D 后端。复用已排序的 Rust 图元和命中几何，不重建业务节点或连线。
use super::{Bounds, Item, PAGES, STRIDE, rectangle_bounds};
use flow_design::wgpu::{Extent3d, Origin3d};
use std::collections::BTreeMap;
use wasm_bindgen::JsValue;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, js_sys::Array};

/// 每个场景独占一个 2D 上下文。页号与 WebGPU 图集一致，字形和图片可直接裁切使用。
pub(super) struct CanvasTarget {
    ctx: CanvasRenderingContext2d,
    pages: Vec<Option<HtmlCanvasElement>>,
    pub(super) instances: usize,
}

/// 图元使用未预乘且归一化的 RGBA，交由浏览器做透明混合。
fn color(rgba: &[f32]) -> String {
    let byte = |v: f32| (v * 255.).round() as u8;
    format!(
        "rgba({},{},{},{})",
        byte(rgba[0]),
        byte(rgba[1]),
        byte(rgba[2]),
        rgba[3]
    )
}

impl CanvasTarget {
    /// 离屏图集按需注册，首次绘制纯色缩略图无需分配任何图集像素。
    pub(super) fn new(ctx: CanvasRenderingContext2d) -> Self {
        Self {
            ctx,
            pages: vec![None; PAGES as usize],
            instances: 0,
        }
    }

    /// 主题切换后宿主重建图集，同页号覆盖旧引用。
    pub(super) fn set_page(&mut self, page: u32, canvas: HtmlCanvasElement) -> Result<(), JsValue> {
        let entry = self.pages.get_mut(page as usize).ok_or("图集页号越界")?;
        *entry = Some(canvas);
        Ok(())
    }

    /// 先按物理像素裁剪和清除，再设置世界坐标变换。出错时还原裁剪区，以便下一帧能完整重试。
    pub(super) fn draw(
        &mut self,
        items: &BTreeMap<(i32, u32), Item>,
        ([x, y, zoom, dpr], width, height): ([f32; 4], u32, u32),
        area: Bounds,
        patch: Option<(Origin3d, Extent3d, Bounds)>,
    ) -> Result<(), JsValue> {
        let ctx = &self.ctx;
        ctx.save();
        let result = (|| {
            ctx.reset_transform()?;
            let visible = if let Some((origin, extent, bounds)) = patch {
                let (left, top) = (origin.x as f64, origin.y as f64);
                let (w, h) = (extent.width as f64, extent.height as f64);
                ctx.begin_path();
                ctx.rect(left, top, w, h);
                ctx.clip();
                ctx.clear_rect(left, top, w, h);
                bounds
            } else {
                ctx.clear_rect(0., 0., width as f64, height as f64);
                area.expand(5. / (zoom * dpr))
            };
            let factor = (zoom * dpr) as f64;
            ctx.set_transform(factor, 0., 0., factor, (x * dpr) as f64, (y * dpr) as f64)?;
            ctx.set_line_join("round");
            let mut instances = 0;
            let mut dash = [0., 0.];
            for item in items.values() {
                if item.data.is_empty() || !item.bounds.intersects(visible) {
                    continue;
                }
                if item.rectangles {
                    // 虚线只作用于路径，矩形轮廓始终使用实线。
                    set_dash(ctx, &mut dash, [0., 0.])?;
                    instances += rectangles(ctx, &item.data, visible, zoom);
                } else if item.data[10] < 0. {
                    set_dash(ctx, &mut dash, [item.data[6], item.data[7]])?;
                    path(ctx, &item.data);
                    instances += item.data.len() / STRIDE;
                } else {
                    self.sprite(&item.data)?;
                    instances += 1;
                }
            }
            Ok::<_, JsValue>(instances)
        })();
        ctx.restore();
        self.instances = result?;
        Ok(())
    }

    /// 常规节点直接裁切图集。旋转标签、翻转图片沿用图元的两个基向量，独立处理透明度。
    fn sprite(&self, row: &[f32]) -> Result<(), JsValue> {
        let ctx = &self.ctx;
        let page = self.pages[row[10] as usize].as_ref().ok_or("缺少图集页")?;
        let (x, y, w, h) = (row[0] as f64, row[1] as f64, row[2] as f64, row[5] as f64);
        let transform = row[3] != 0. || row[4] != 0. || w < 0. || h < 0.;
        if transform {
            ctx.save();
            if let Err(error) = ctx.transform(w, row[3] as f64, row[4] as f64, h, x, y) {
                ctx.restore();
                return Err(error);
            }
        }
        if row[11] != 1. {
            ctx.set_global_alpha(row[11].clamp(0., 1.) as f64);
        }
        let (dx, dy, dw, dh) = if transform {
            (0., 0., 1., 1.)
        } else {
            (x, y, w, h)
        };
        let result = ctx
            .draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(
                page,
                row[6] as f64,
                row[7] as f64,
                row[8] as f64,
                row[9] as f64,
                dx,
                dy,
                dw,
                dh,
            );
        if transform {
            ctx.restore();
        } else if row[11] != 1. {
            ctx.set_global_alpha(1.);
        }
        result
    }
}

/// 只在虚实线切换或间距改变时跨 WASM 边界更新描边参数。
fn set_dash(
    ctx: &CanvasRenderingContext2d,
    old: &mut [f32; 2],
    next: [f32; 2],
) -> Result<(), JsValue> {
    if *old != next {
        let values = Array::new();
        if next[0] > 0. && next[1] > 0. {
            values.push(&next[0].into());
            values.push(&next[1].into());
        }
        ctx.set_line_dash(&values)?;
        *old = next;
    }
    Ok(())
}

/// 绘制与命中检测共用的折线和细分曲线，连续段合并描边以保持拐点处的虚线相位。
fn path(ctx: &CanvasRenderingContext2d, data: &[f32]) {
    ctx.set_line_width(data[4] as f64);
    ctx.set_stroke_style_str(&color(&data[12..16]));
    ctx.begin_path();
    let mut last = None;
    for row in data.chunks_exact(STRIDE) {
        if last != Some((row[0], row[1])) {
            ctx.move_to(row[0] as f64, row[1] as f64);
        }
        let end = (row[0] + row[2], row[1] + row[3]);
        ctx.line_to(end.0 as f64, end.1 as f64);
        last = Some(end);
    }
    ctx.stroke();
}

/// 每块缩略图共用一套填充和描边样式。边框宽度以 CSS 像素指定，不随世界坐标缩放。
fn rectangles(ctx: &CanvasRenderingContext2d, data: &[f32], visible: Bounds, zoom: f32) -> usize {
    ctx.set_fill_style_str(&color(&data[4..8]));
    if data[8] > 0. {
        ctx.set_line_width((data[8] / zoom) as f64);
        ctx.set_stroke_style_str(&color(&data[12..16]));
    }
    let mut count = 0;
    for row in data.chunks_exact(STRIDE) {
        if !rectangle_bounds(row).intersects(visible) {
            continue;
        }
        let (x, y, w, h) = (row[0] as f64, row[1] as f64, row[2] as f64, row[3] as f64);
        ctx.fill_rect(x, y, w, h);
        if data[8] > 0. {
            ctx.stroke_rect(x, y, w, h);
        }
        count += 1;
    }
    count
}
