//! 复用 GPUI 的文字排版。节点标签按逻辑字号缓存，换行文本保留实际字号与宽度。

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use flow_ui_render::Color;
use gpui::{
    Bounds, ContentMask, Font, FontFallbacks, FontId, FontWeight, GlyphId, Hsla, LineLayout,
    Pixels, Point, SUBPIXEL_VARIANTS_X, ShapedLine, TextAlign, TextRun, Window, WrappedLine, font,
    point, px,
};

use crate::palette::hsla;

pub const FONT_FAMILY: &str = "IBM Plex Sans";
pub const CJK_FONT_FAMILY: &str = "Noto Sans SC";

/// 与 DOM 模板使用相同的回退顺序，避免测量和绘制时使用不同的字宽。
pub fn text_font(weight: FontWeight) -> Font {
    let mut font = font(FONT_FAMILY);
    font.weight = weight;
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![
        CJK_FONT_FAMILY.to_owned(),
        "Noto Sans Arabic".to_owned(),
        "Noto Sans Hebrew".to_owned(),
    ]));
    font
}

#[derive(PartialEq, Eq, Hash)]
struct ShapeKey {
    size: u32,
    weight: u32,
    color: [u32; 4],
    wrap_width: Option<u32>,
}

impl ShapeKey {
    fn new(size: f32, weight: FontWeight, color: Color, wrap_width: Option<f32>) -> Self {
        Self {
            size: size.to_bits(),
            weight: weight.0.to_bits(),
            color: [color.r, color.g, color.b, color.a].map(f32::to_bits),
            wrap_width: wrap_width.map(f32::to_bits),
        }
    }
}

type Entries<T> = HashMap<ShapeKey, HashMap<String, Rc<T>>>;

#[derive(Default)]
pub struct TextCache {
    lines: Entries<ShapedLine>,
    numbered_titles: HashMap<String, Arc<LineLayout>>,
    wrapped: Entries<[WrappedLine]>,
    count: usize,
}

impl TextCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entry_count(&self) -> usize {
        self.count
    }

    pub fn line(
        &mut self,
        system: &gpui::WindowTextSystem,
        text: &str,
        size_px: f32,
        weight: FontWeight,
        color: Color,
    ) -> Rc<ShapedLine> {
        let key = ShapeKey::new(size_px, weight, color, None);
        if let Some(line) = self.lines.get(&key).and_then(|entries| entries.get(text)) {
            return line.clone();
        }

        let font = text_font(weight);
        let run = TextRun {
            len: text.len(),
            font,
            color: hsla(color),
            ..TextRun::default()
        };
        let line = Rc::new(system.shape_line(text.to_owned().into(), px(size_px), &[run], None));
        self.reserve_entry();
        self.lines
            .entry(key)
            .or_default()
            .insert(text.to_owned(), line.clone());
        line
    }

    pub(crate) fn summary_line(
        &mut self,
        window: &Window,
        text: &str,
        weight: FontWeight,
        stress: bool,
    ) -> Arc<LineLayout> {
        // 摘要由 paint_label 单独着色，所有卡片共用同一套数字排版。
        let numbered = stress && weight == FontWeight::SEMIBOLD;
        if numbered && let Some(layout) = self.numbered_titles.get(text) {
            return layout.clone();
        }
        let Some(parts) = numbered
            .then(|| crate::stress_render::summary_title_parts(text))
            .flatten()
        else {
            return Arc::clone(&self.line(window.text_system(), text, 12.0, weight, Color::BLACK));
        };
        let mut layout = LineLayout {
            font_size: px(12.0),
            ..Default::default()
        };
        for part in parts {
            let line = self.line(window.text_system(), part, 12.0, weight, Color::BLACK);
            for mut run in line.runs.iter().cloned() {
                run.glyphs.translate(layout.len, layout.width);
                if let Some(last) = layout.runs.last_mut()
                    && last.font_id == run.font_id
                {
                    last.glyphs.append(&mut run.glyphs);
                } else {
                    layout.runs.push(run);
                }
            }
            layout.width += line.width();
            layout.len += part.len();
            layout.ascent = layout.ascent.max(line.ascent);
            layout.descent = layout.descent.max(line.descent);
        }
        let layout = Arc::new(layout);
        self.reserve_entry();
        self.numbered_titles.insert(text.to_owned(), layout.clone());
        layout
    }

    // 测量和绘制共用缓存，换行受亚像素宽度影响，始终保留传入的精确宽度。
    pub fn wrapped_lines(
        &mut self,
        system: &gpui::WindowTextSystem,
        text: &str,
        size: f32,
        wrap_width: Option<f32>,
        color: Color,
    ) -> Rc<[WrappedLine]> {
        let key = ShapeKey::new(size, FontWeight::NORMAL, color, wrap_width);
        if let Some(lines) = self.wrapped.get(&key).and_then(|entries| entries.get(text)) {
            return lines.clone();
        }
        let run = TextRun {
            len: text.len(),
            font: text_font(FontWeight::NORMAL),
            color: hsla(color),
            ..TextRun::default()
        };
        let Ok(lines) = system.shape_text(
            text.to_owned().into(),
            px(size),
            &[run],
            wrap_width.map(px),
            None,
        ) else {
            return Rc::from([]);
        };
        let lines: Rc<[WrappedLine]> = lines.into_vec().into();
        self.reserve_entry();
        self.wrapped
            .entry(key)
            .or_default()
            .insert(text.to_owned(), lines.clone());
        lines
    }

    fn reserve_entry(&mut self) {
        if self.count >= 4096 {
            self.lines.clear();
            self.numbered_titles.clear();
            self.wrapped.clear();
            self.count = 0;
        }
        self.count += 1;
    }
}

pub(crate) fn raster_size(size: f32, scale: f32) -> f32 {
    let units = 4.0 * scale;
    (size * units).round().max(1.0) / units
}

fn label_raster_size(size: f32, scale: f32, preview: bool) -> f32 {
    let physical = size * scale;
    if !preview || physical < 7.0 {
        return raster_size(size, scale);
    }
    // 缩放过程中大字可以复用相邻的偶数字号，尺寸偏差最多一个物理像素。
    let step = if physical >= 16.0 { 2.0 } else { 1.0 };
    (physical / step).round() * step / scale
}

const GLYPHS_PER_FRAME: usize = 32;
const UPLOAD_BUDGET_MS: f64 = 2.5;
const RECENT_GLYPHS: usize = 4096;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LabelPhase {
    #[default]
    Precise,
    Preview,
    Collect,
    Upload,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct GlyphKey {
    font: FontId,
    glyph: GlyphId,
    size: Pixels,
    variant: u8,
    emoji: bool,
    color: Hsla,
}

// 与 GPUI 0.3 的 paint_glyph 一致，恰好位于两个分档中间时向零取整。
fn variant(x: Pixels, scale: f32) -> u8 {
    let units = SUBPIXEL_VARIANTS_X as f32;
    let scaled = x.as_f32() * scale * units;
    let quantized = (scaled.abs() - 0.5).ceil().copysign(scaled) / units;
    (quantized.fract() * units) as u8
}

#[derive(Default)]
pub(crate) struct LabelRefinement {
    phase: LabelPhase,
    zoom: f32,
    scale: f32,
    // 仅用于跳过重复预热，最终绘制仍由 GPUI 校验并使用真实的图集缓存。
    recent: HashSet<GlyphKey>,
    pending: Vec<(GlyphKey, Point<Pixels>)>,
}

impl LabelRefinement {
    pub fn begin_frame(&mut self, zoom: f32, scale: f32, zoom_preview: bool, moving: bool) -> bool {
        let continuing = self.preview() && self.zoom == zoom && self.scale == scale;
        if zoom_preview || (moving && continuing) || self.zoom != zoom || self.scale != scale {
            // 被新输入打断时，未提交的部分不能当作已经预热。
            if self.scale != scale || self.recent.len() > RECENT_GLYPHS {
                self.recent.clear();
                self.pending.clear();
            } else {
                for (key, _) in self.pending.drain(..) {
                    self.recent.remove(&key);
                }
            }
            self.zoom = zoom;
            self.scale = scale;
            self.phase = if zoom_preview || continuing {
                LabelPhase::Preview
            } else {
                LabelPhase::Precise
            };
        }
        self.phase == LabelPhase::Preview
    }

    pub fn settle(&mut self) {
        if self.phase == LabelPhase::Preview {
            self.phase = LabelPhase::Collect;
        }
    }

    pub fn preview(&self) -> bool {
        self.phase != LabelPhase::Precise
    }

    fn enqueue(&mut self, key: GlyphKey, origin: Point<Pixels>) {
        if self.recent.insert(key) {
            self.pending.push((key, origin));
        }
    }

    fn upload_batch(&mut self, mut upload: impl FnMut(GlyphKey, Point<Pixels>) -> bool) {
        for _ in 0..GLYPHS_PER_FRAME {
            let Some((key, origin)) = self.pending.pop() else {
                break;
            };
            if !upload(key, origin) {
                break;
            }
        }
        self.phase = if self.pending.is_empty() {
            LabelPhase::Precise
        } else {
            LabelPhase::Upload
        };
    }

    pub fn finish_frame(&mut self, window: &mut Window) {
        if !matches!(self.phase, LabelPhase::Collect | LabelPhase::Upload) {
            return;
        }
        // GPUI 先查字形缓存并填充图集，再裁剪绘制原语。空遮罩让整屏在准备好后一次切换。
        let deadline = crate::perf_time::now_ms() + UPLOAD_BUDGET_MS;
        window.with_content_mask(
            Some(ContentMask {
                bounds: Bounds::default(),
            }),
            |window| {
                self.upload_batch(|key, origin| {
                    if key.emoji {
                        let _ = window.paint_emoji(origin, key.font, key.glyph, key.size);
                    } else {
                        let _ =
                            window.paint_glyph(origin, key.font, key.glyph, key.size, key.color);
                    }
                    crate::perf_time::now_ms() < deadline
                });
            },
        );
        window.request_animation_frame();
    }
}

fn label_origin(
    line: &LineLayout,
    bounds: Bounds<Pixels>,
    align: TextAlign,
    zoom: f32,
    scale: f32,
) -> gpui::Point<Pixels> {
    let spare = bounds.size.width - line.width * zoom;
    let x = bounds.origin.x
        + match align {
            TextAlign::Left => px(0.0),
            TextAlign::Center => spare * 0.5,
            TextAlign::Right => spare,
        };
    let y = bounds.origin.y + (bounds.size.height + (line.ascent - line.descent) * zoom) * 0.5;
    // 对齐整行的起点，让不同卡片上的同一标签复用相同的亚像素字形。
    point(px((x.as_f32() * scale).round() / scale), y)
}

/// 缩放时减少字号和亚像素字形变体，停止后恢复 1/4 物理像素精度。
/// 始终从逻辑字距计算位置，避免整行累积偏移。
pub(crate) fn paint_label(
    line: &LineLayout,
    bounds: Bounds<Pixels>,
    align: TextAlign,
    zoom: f32,
    color: Hsla,
    refinement: &mut LabelRefinement,
    window: &mut Window,
) {
    let scale = window.scale_factor();
    let baseline = label_origin(line, bounds, align, zoom, scale);
    let logical_size = line.font_size.as_f32() * zoom;
    let zoom_preview = refinement.preview();
    let size = px(label_raster_size(logical_size, scale, zoom_preview));
    // 小字号的相邻字距较窄，保留半像素位置，避免整像素取整挤压文字。
    let snap_scale = if !zoom_preview || logical_size * scale < 7.0 {
        None
    } else if logical_size * scale < 10.0 {
        Some(scale * 2.0)
    } else {
        Some(scale)
    };
    let clip = window.content_mask().bounds;
    window.paint_layer(|window| {
        for run in &line.runs {
            let extent = window.text_system().bounding_box(run.font_id, size).size;
            let precise =
                (refinement.phase == LabelPhase::Collect && snap_scale.is_some()).then(|| {
                    let size = px(raster_size(logical_size, scale));
                    (
                        size,
                        window.text_system().bounding_box(run.font_id, size).size,
                    )
                });
            for glyph in run.glyphs.iter() {
                let exact_x = baseline.x + glyph.position.x * zoom;
                let left = if let Some(units) = snap_scale {
                    px((exact_x.as_f32() * units).round() / units)
                } else {
                    exact_x
                };
                let visible = Bounds::new(point(left, bounds.origin.y), extent).intersects(&clip);
                let y = baseline.y + glyph.position.y * zoom;
                if let Some((exact_size, exact_extent)) = precise
                    && Bounds::new(point(exact_x, bounds.origin.y), exact_extent).intersects(&clip)
                {
                    let subpixel = if glyph.is_emoji {
                        0
                    } else {
                        variant(exact_x, scale)
                    };
                    if !visible
                        || size != exact_size
                        || (!glyph.is_emoji && subpixel != variant(left, scale))
                    {
                        refinement.enqueue(
                            GlyphKey {
                                font: run.font_id,
                                glyph: glyph.id,
                                size: exact_size,
                                variant: subpixel,
                                emoji: glyph.is_emoji,
                                // Web 的 CosmicTextSystem 不按颜色膨胀字形，着色在绘制时进行。
                                color: if cfg!(target_family = "wasm") {
                                    gpui::black()
                                } else {
                                    color
                                },
                            },
                            point(exact_x, y),
                        );
                    }
                }
                if !visible {
                    continue;
                }
                let origin = point(left, y);
                if glyph.is_emoji {
                    let _ = window.paint_emoji(origin, run.font_id, glyph.id, size);
                } else {
                    let _ = window.paint_glyph(origin, run.font_id, glyph.id, size, color);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: u32) -> GlyphKey {
        GlyphKey {
            font: FontId(1),
            glyph: GlyphId(id),
            size: px(13.25),
            variant: 1,
            emoji: false,
            color: Hsla::default(),
        }
    }

    #[test]
    fn glyph_variants_match_device_pixel_quarters() {
        for scale in [1.0, 1.25, 2.0] {
            for (offset, expected) in [
                (0.0, 0),
                (0.125, 0),
                (0.15, 1),
                (0.5, 2),
                (0.75, 3),
                (0.9, 0),
            ] {
                assert_eq!(variant(px((10.0 + offset) / scale), scale), expected);
            }
        }
    }

    #[test]
    fn preview_survives_a_gesture_change_and_aborts_stale_uploads() {
        let mut labels = LabelRefinement::default();
        assert!(!labels.begin_frame(1.1, 1.0, false, true));
        assert!(labels.begin_frame(1.2, 1.0, true, true));
        assert!(labels.begin_frame(1.2, 1.0, false, true));
        labels.settle();
        assert!(!labels.begin_frame(1.2, 1.0, false, false));
        for id in 0..3 {
            labels.enqueue(key(id), Point::default());
        }
        labels.upload_batch(|_, _| false);
        assert_eq!(labels.pending.len(), 2);
        assert!(labels.begin_frame(1.2, 1.0, false, true));
        assert!(labels.pending.is_empty());
        labels.settle();
        for id in 0..3 {
            labels.enqueue(key(id), Point::default());
        }
        assert_eq!(labels.pending.len(), 2);
        assert!(!labels.begin_frame(0.25, 1.0, false, true));
        assert!(!labels.preview());
        assert!(labels.pending.is_empty());
    }

    #[test]
    fn a_batch_is_bounded_and_only_the_last_one_restores_precision() {
        let mut labels = LabelRefinement::default();
        labels.begin_frame(1.2, 1.0, true, true);
        labels.settle();
        for id in 0..=GLYPHS_PER_FRAME {
            labels.enqueue(key(id as u32), Point::default());
            labels.enqueue(key(id as u32), point(px(42.25), px(15.0)));
        }
        labels.upload_batch(|_, _| true);
        assert_eq!(labels.pending.len(), 1);
        assert!(labels.preview());
        labels.upload_batch(|_, _| true);
        assert!(!labels.preview());
        labels.begin_frame(1.2, 1.0, true, true);
        labels.settle();
        labels.enqueue(key(0), Point::default());
        assert!(labels.pending.is_empty());
        labels.enqueue(
            GlyphKey {
                variant: 2,
                ..key(0)
            },
            Point::default(),
        );
        assert_eq!(labels.pending.len(), 1);
        labels.begin_frame(1.2, 2.0, false, false);
        assert!(labels.recent.is_empty() && labels.pending.is_empty());
    }

    #[test]
    fn zoom_preview_is_bounded_and_restores_precise_sizes() {
        assert_eq!(label_raster_size(7.75, 1.0, true), 8.0);
        assert_eq!(label_raster_size(7.75, 1.0, false), 7.75);
        for scale in [1.0, 1.25, 2.0] {
            for size in [6.1, 8.5, 11.75, 15.9, 17.0, 24.6, 35.18] {
                let moving = label_raster_size(size, scale, true);
                assert!((moving - size).abs() * scale <= 1.0001);
                assert_eq!(
                    label_raster_size(size, scale, false),
                    raster_size(size, scale)
                );
            }
        }
    }

    #[test]
    fn nearby_zoom_levels_share_raster_size_at_device_scale() {
        for scale in [1.0, 1.25, 2.0] {
            assert_eq!(raster_size(12.0, scale), raster_size(12.0 * 1.004, scale));
            for size in [1.33, 8.0, 9.3, 12.05, 19.87, 34.2] {
                assert!((raster_size(size, scale) - size).abs() * scale <= 0.1251);
            }
        }
    }

    #[test]
    fn label_alignment_uses_logical_metrics_and_preserves_baseline() {
        let line = LineLayout {
            width: px(20.0),
            ascent: px(9.0),
            descent: px(3.0),
            ..Default::default()
        };
        let bounds = Bounds::new(point(px(10.4), px(6.0)), gpui::size(px(70.0), px(20.0)));
        for (align, x) in [
            (TextAlign::Left, 10.5),
            (TextAlign::Center, 30.5),
            (TextAlign::Right, 50.5),
        ] {
            assert_eq!(
                label_origin(&line, bounds, align, 1.5, 2.0),
                point(px(x), px(20.5))
            );
        }
    }
}
