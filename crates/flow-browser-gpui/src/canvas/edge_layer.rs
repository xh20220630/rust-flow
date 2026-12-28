use super::{
    CanvasMetrics, CanvasSnapshot, EDGE_LOW_DETAIL_ZOOM, EDGE_SAMPLING_ZOOM, PaintStats,
    paint_grid, screen_point,
};
use crate::{palette::hsla, perf_time::now_ms};
use flow_core::{Point, Rect, Size};
use flow_ui_render::{Color, Theme, Viewport};
use gpui::prelude::*;
use gpui::{
    App, ContentMask, Context, Entity, FillOptions, FillRule, PathBuilder, PathStyle, Window,
    canvas, point, px,
};
use std::{cell::Cell, rc::Rc};

const MIN_STATIC_EDGES: usize = 512;
type Segment = (Point, Point);

pub(super) fn edge_stride(zoom: f32) -> usize {
    if zoom < EDGE_SAMPLING_ZOOM { 2 } else { 1 }
}

// 只持有绘图输入。持有整份 SceneCache 会使下一次拖动的 Arc::make_mut 复制整个场景。
#[derive(PartialEq)]
struct LayerInput {
    viewport: Viewport,
    size: Size,
    scale_factor: f32,
    theme: Theme,
    segments: Vec<Segment>,
}

pub(super) struct StaticLayer {
    input: Rc<LayerInput>,
    painted: Rc<Cell<PaintStats>>,
}

impl Render for StaticLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let input = self.input.clone();
        let painted = self.painted.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let metrics = CanvasMetrics::from_bounds(bounds);
                if metrics.size() != input.size {
                    return;
                }
                let started = now_ms();
                let mut stats = PaintStats::default();
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    paint_grid(&input.theme, input.viewport, bounds, window);
                    let grid_done = now_ms();
                    stats.grid_ms = (grid_done - started) as f32;
                    paint_segments(
                        input.segments.iter().copied(),
                        input.viewport,
                        Point::new(metrics.origin_x, metrics.origin_y),
                        input.theme.edge_width,
                        input.theme.edge,
                        window,
                        &mut stats,
                    );
                    stats.edges_ms = (now_ms() - grid_done) as f32;
                });
                painted.set(stats);
            },
        )
        .size_full()
    }
}

pub(super) struct DragEdges {
    pub layer: Entity<StaticLayer>,
    pub size: Size,
    moving: Vec<Segment>,
    prepare_ms: f32,
}

impl LayerInput {
    fn split(snapshot: &CanvasSnapshot, scale_factor: f32) -> Option<(Self, Vec<Segment>)> {
        let viewport = snapshot.viewport;
        if viewport.zoom >= EDGE_LOW_DETAIL_ZOOM
            || snapshot.scene.last_sync().edges_total < MIN_STATIC_EDGES
            || snapshot.selection.edges().next().is_some()
            || snapshot.theme.edge.a != 1.0
        {
            return None;
        }
        let size = snapshot.resources.canvas_metrics().size();
        let mut segments = Vec::new();
        let mut moving = Vec::new();
        // 先按原可见顺序抽样，再拆分；拖动跨越视口边界时抽样奇偶性可能改变。
        for edge in snapshot
            .scene
            .visible_edges(viewport.world_rect(size))
            .step_by(edge_stride(viewport.zoom))
        {
            if edge.color != snapshot.theme.edge || edge.width != snapshot.theme.edge_width {
                return None;
            }
            let segment = (edge.route.start, edge.route.end);
            if snapshot.selection.contains_node(edge.source)
                || snapshot.selection.contains_node(edge.target)
            {
                moving.push(segment);
            } else {
                segments.push(segment);
            }
        }
        if segments.len() < MIN_STATIC_EDGES {
            return None;
        }
        let input = LayerInput {
            viewport,
            size,
            scale_factor,
            theme: snapshot.theme.clone(),
            segments,
        };
        Some((input, moving))
    }
}

impl DragEdges {
    pub fn prepare(snapshot: &CanvasSnapshot, scale_factor: f32, cx: &mut App) -> Option<Self> {
        // 小视口只走常规绘制，避免为达不到缓存阈值的局部视图重复查询空间索引。
        if snapshot.resources.last_stats.borrow().visible_edges < MIN_STATIC_EDGES {
            return None;
        }
        let started = now_ms();
        let (input, moving) = LayerInput::split(snapshot, scale_factor)?;
        let size = input.size;
        let cached = snapshot.resources.static_edges.borrow();
        let layer = match cached.as_ref() {
            Some(layer) if *layer.read(cx).input == input => layer.clone(),
            _ => cx.new(|_| StaticLayer {
                input: Rc::new(input),
                painted: Rc::default(),
            }),
        };
        Some(Self {
            layer,
            size,
            moving,
            prepare_ms: (now_ms() - started) as f32,
        })
    }

    pub fn paint_moving(
        &self,
        origin: Point,
        window: &mut Window,
        cx: &App,
        stats: &mut PaintStats,
    ) {
        let layer = self.layer.read(cx);
        let input = &layer.input;
        // GPUI 回放缓存视图时直接复制带分块数据的绘制原语，不再进入上面的 paint 闭包。
        let background = layer.painted.get();
        layer.painted.set(PaintStats {
            paths_built: background.paths_built,
            reused_edges: input.segments.len(),
            ..PaintStats::default()
        });
        stats.grid_ms = background.grid_ms;
        stats.edges_ms = background.edges_ms + self.prepare_ms;
        stats.edge_build_ms = background.edge_build_ms;
        stats.edge_submit_ms = background.edge_submit_ms;
        stats.reused_edges = background.reused_edges;
        stats.paths_built = background.paths_built;
        stats.paint_ms = stats.grid_ms + stats.edges_ms;
        stats.visible_edges = input.segments.len() + self.moving.len();
        let started = now_ms();
        paint_segments(
            self.moving.iter().copied(),
            input.viewport,
            origin,
            input.theme.edge_width,
            input.theme.edge,
            window,
            stats,
        );
        stats.edges_ms += (now_ms() - started) as f32;
    }
}

pub(super) fn paint_segments(
    segments: impl ExactSizeIterator<Item = Segment>,
    viewport: Viewport,
    origin: Point,
    width: f32,
    color: Color,
    window: &mut Window,
    stats: &mut PaintStats,
) {
    if segments.len() == 0 {
        return;
    }
    let started = now_ms();
    let width = (width * viewport.zoom).max(1.0);
    let mask = CanvasMetrics::from_bounds(window.content_mask().bounds);
    // GPUI 先对整条路径分块再剔除遮罩外的块。预裁剪时给线宽和抗锯齿各留出余量。
    let clip = Rect::new(Point::new(mask.origin_x, mask.origin_y), mask.size())
        .expand(width * 0.5 + 1.0 / window.scale_factor());
    // 独立直线只有平头端点，无须通用描边器计算接头。非零绕组让交叉处保持实心。
    let mut stroke = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }));
    let mut has_line = false;
    for (start, end) in segments {
        let start = screen_point(viewport.world_to_screen(start), origin);
        let end = screen_point(viewport.world_to_screen(end), origin);
        let Some((a, b)) = clip_segment(start, end, clip) else {
            continue;
        };
        let [p, q, r, s] = segment_outline(a, b, width);
        stroke.move_to(point(px(p.x), px(p.y)));
        stroke.line_to(point(px(q.x), px(q.y)));
        stroke.line_to(point(px(r.x), px(r.y)));
        stroke.line_to(point(px(s.x), px(s.y)));
        stroke.close();
        has_line = true;
    }
    if has_line {
        submit_batch(stroke, color, started, window, stats);
    }
}

fn segment_outline(a: Point, b: Point, width: f32) -> [Point; 4] {
    let direction = (b - a).normalized();
    let normal = Point::new(-direction.y, direction.x) * (width * 0.5);
    [a + normal, a - normal, b - normal, b + normal]
}

fn clip_segment(start: Point, end: Point, clip: Rect) -> Option<Segment> {
    if start == end {
        return None;
    }
    if clip.contains(start) && clip.contains(end) {
        return Some((start, end));
    }
    // Liang–Barsky 参数裁剪。超长跨屏线段在 f32 下会丢掉靠近视口的低位。
    let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
    let (min, max) = (clip.min(), clip.max());
    for (a, b, low, high) in [
        (start.x, end.x, min.x, max.x),
        (start.y, end.y, min.y, max.y),
    ] {
        if !a.is_finite() || !b.is_finite() || a.max(b) < low || a.min(b) > high {
            return None;
        }
        if a == b {
            continue;
        }
        let delta = f64::from(b) - f64::from(a);
        let t0 = (f64::from(low) - f64::from(a)) / delta;
        let t1 = (f64::from(high) - f64::from(a)) / delta;
        enter = enter.max(t0.min(t1));
        exit = exit.min(t0.max(t1));
        if enter >= exit {
            return None;
        }
    }
    let at = |t: f64| {
        let lerp = |a: f32, b: f32| (f64::from(a) * (1.0 - t) + f64::from(b) * t) as f32;
        Point::new(lerp(start.x, end.x), lerp(start.y, end.y))
    };
    Some((at(enter), at(exit)))
}

pub(super) fn submit_batch(
    builder: PathBuilder,
    color: Color,
    started: f64,
    window: &mut Window,
    stats: &mut PaintStats,
) {
    if let Ok(path) = builder.build() {
        let built = now_ms();
        stats.edge_build_ms += (built - started) as f32;
        window.paint_path(path, hsla(color));
        stats.edge_submit_ms += (now_ms() - built) as f32;
        stats.paths_built += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{canvas::PaintResources, demo_documents::stress_document};
    use flow_core::{EdgeId, NodeId};
    use flow_ui_render::{SceneCache, Selection};
    use std::sync::Arc;

    #[test]
    fn straight_strokes_have_flat_caps_and_consistent_winding() {
        for d in [
            Point::new(4.0, 0.0),
            Point::new(0.0, -3.0),
            Point::new(-3.0, 4.0),
        ] {
            let [a, b, c, d2] = segment_outline(Point::ZERO, d, 1.5);
            assert!((a.distance_to(b) - 1.5).abs() < 1e-5);
            assert!((a + b).length() < 1e-5);
            assert!(((c + d2) * 0.5 - d).length() < 1e-5);
            assert!((b.x - a.x) * d.y - (b.y - a.y) * d.x > 0.0);
            assert!((a.x * d.x + a.y * d.y).abs() < 1e-5);
        }
    }

    #[test]
    fn clipping_limits_long_lines_and_keeps_direction() {
        let clip = Rect::new(Point::ZERO, Size::new(100.0, 50.0));
        let a = Point::new(1.0e9, 25.0);
        let b = Point::new(-1.0e9, 25.0);
        let (from, to) = clip_segment(a, b, clip).unwrap();
        assert!(from.distance_to(Point::new(100.0, 25.0)) < 0.001);
        assert!(to.distance_to(Point::new(0.0, 25.0)) < 0.001);
        assert_eq!(
            clip_segment(Point::new(-50.0, -50.0), Point::new(150.0, 150.0), clip),
            Some((Point::ZERO, Point::new(50.0, 50.0)))
        );
        let inside = Point::new(24.0, 26.0);
        assert_eq!(
            clip_segment(inside, Point::ZERO, clip),
            Some((inside, Point::ZERO))
        );
        assert!(clip_segment(inside, inside, clip).is_none());
        assert!(clip_segment(Point::new(-2.0, 0.0), Point::new(-2.0, 60.0), clip).is_none());
        assert!(clip_segment(Point::new(90.0, -20.0), Point::new(120.0, 5.0), clip).is_none());
    }

    #[test]
    fn sampling_precedes_partition_and_only_static_changes_invalidate_the_layer() {
        let mut document = stress_document();
        let theme = Theme::default();
        let mut scene = SceneCache::new();
        scene.sync(&document, &theme);
        let resources = Rc::new(PaintResources::new());
        let size = Size::new(1136.0, 836.0);
        *resources.metrics.borrow_mut() = CanvasMetrics {
            width: size.width,
            height: size.height,
            ..CanvasMetrics::default()
        };
        let mut snapshot = CanvasSnapshot {
            scene: Arc::new(scene),
            selection: Selection::default(),
            viewport: Viewport::fit(document.bounds().unwrap(), size, 70.0),
            theme,
            marquee: None,
            hovered_output_port: None,
            connection: None,
            resources,
            images: Arc::default(),
            dense_lod: true,
            dragging_nodes: true,
            interaction: Some("dragNodes"),
            inline_stats: false,
            zoom_in_anchor: None,
        };
        snapshot.selection.select_node(NodeId(1));
        let (original, moving) = LayerInput::split(&snapshot, 1.0).unwrap();
        assert_eq!((original.segments.len(), moving.len()), (1883, 1));
        document.move_node(NodeId(1), Point::new(100.0, 72.0));
        Arc::make_mut(&mut snapshot.scene).sync(&document, &snapshot.theme);
        let (after, moved) = LayerInput::split(&snapshot, 1.0).unwrap();
        assert!(original == after);
        assert_ne!(moving, moved);
        assert!(original != LayerInput::split(&snapshot, 2.0).unwrap().0);
        document.move_node(NodeId(2), Point::new(340.0, 90.0));
        Arc::make_mut(&mut snapshot.scene).sync(&document, &snapshot.theme);
        assert!(original != LayerInput::split(&snapshot, 1.0).unwrap().0);
        snapshot.selection.add_node(NodeId(2));
        let (layer, moving) = LayerInput::split(&snapshot, 1.0).unwrap();
        assert_eq!(moving.len(), 2);
        assert_eq!(layer.segments.len() + moving.len(), 1884);
        snapshot.viewport.zoom = EDGE_SAMPLING_ZOOM;
        let (layer, moving) = LayerInput::split(&snapshot, 1.0).unwrap();
        let world = snapshot.viewport.world_rect(size);
        assert_eq!(
            layer.segments.len() + moving.len(),
            snapshot.scene.visible_edges(world).count()
        );
        snapshot.selection.select_edge(EdgeId(1));
        assert!(LayerInput::split(&snapshot, 1.0).is_none());
        snapshot.selection.select_node(NodeId(1));
        snapshot.viewport.zoom = EDGE_LOW_DETAIL_ZOOM;
        assert!(LayerInput::split(&snapshot, 1.0).is_none());
    }
}
