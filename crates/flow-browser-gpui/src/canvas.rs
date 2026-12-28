//! 保留式流程场景的 GPUI 绘制后端。
//!
//! GPUI 通过自身的 GPU 场景渲染这些内容（Windows 上为 D3D11，Web 上为 wgpu）。
//! 关键分工在于：所有决策和缓存几何数据都位于 `flow-ui-render`，本文件只负责
//! 把可见元素转换为 GPU 绘制原语。因此平移、缩放和选择永远不会重建场景，
//! 并且只有视口内可见的节点和边才会进入绘制列表。

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::Arc,
};

use flow_core::{CubicRoute, NodeId, Point, Size};
use flow_ui_render::{
    Color, EdgeVisual, ImageFit, NodeContentVisual, NodeRenderSpec, NodeVisual,
    PORT_VISIBLE_MIN_ZOOM, RenderBounds, RenderColor, RenderNode, RenderTextAlign, SceneCache,
    Selection, Theme, Viewport,
};
use gpui::prelude::*;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, FontWeight, Hsla, Image, IntoElement,
    ObjectFit, PathBuilder, Pixels, ShapedLine, TextAlign, Window, canvas, fill, point, px, quad,
    size, transparent_black,
};

use crate::node_layout::layout_render_tree;
use crate::palette::hsla;
use crate::stress_render::{StressSummary, StressTemplates};
use crate::text_cache::{LabelRefinement, TextCache, paint_label, raster_size};
use flow_ui_render::node_layout::{
    LaidOutKind, LaidOutTree, default_image_fit, is_nowrap, text_paint_properties,
};

mod edge_layer;
mod node_layer;
mod recording;
use edge_layer::{DragEdges, StaticLayer, edge_stride, paint_segments, submit_batch};
use node_layer::NodeLayers;

// 236 × 92 的卡片在 18% 时约为 42 × 17 px，还能放下标题。再缩小时复用全景纹理。
pub(crate) const NODE_SUMMARY_ZOOM: f32 = 0.18;
pub(crate) const NODE_DETAIL_ZOOM: f32 = 0.50;
/// 压测全景缩放很低时，把边从三次贝塞尔降级为直线并跳过箭头；选中边仍保留
/// 完整曲线。
pub(crate) const EDGE_LOW_DETAIL_ZOOM: f32 = 0.32;
/// 超大压力图的全景缩放（fit-view ≈ 0.057）下，普通边再按 1/2 抽样提交；
/// 选中边始终完整绘制，放大到 0.08 以上即恢复全部边。
pub(crate) const EDGE_SAMPLING_ZOOM: f32 = 0.08;

/// 画布在窗口局部逻辑像素中的位置。手势处理器用它把窗口鼠标坐标转换为画布
/// 局部坐标。
#[derive(Debug, Clone, Copy, Default)]
pub struct CanvasMetrics {
    pub origin_x: f32,
    pub origin_y: f32,
    pub width: f32,
    pub height: f32,
}

impl CanvasMetrics {
    fn from_bounds(bounds: Bounds<Pixels>) -> Self {
        Self {
            origin_x: bounds.origin.x.as_f32(),
            origin_y: bounds.origin.y.as_f32(),
            width: bounds.size.width.as_f32(),
            height: bounds.size.height.as_f32(),
        }
    }

    pub fn size(self) -> Size {
        Size::new(self.width, self.height)
    }
}

/// 最近一次绘制的工作量统计。用于调试 HUD，以及验证裁剪和 LOD 是否确实减少了
/// 提交的工作。
#[derive(Debug, Clone, Copy, Default)]
pub struct PaintStats {
    pub visible_nodes: usize,
    pub node_batches: usize,
    pub reused_nodes: usize,
    pub visible_edges: usize,
    pub reused_edges: usize,
    pub paths_built: usize,
    pub text_lines: usize,
    pub preview_labels: bool,
    /// 最近一次绘制的 CPU 耗时（ms）。GPU 提交之外的 Rust/GPUI 工作在这里。
    pub paint_ms: f32,
    /// 平滑后的绘制耗时，用于 HUD 不被单帧抖动干扰。
    pub paint_ms_ema: f32,
    /// 与下面各项拆分对应的总耗时，空闲补绘时保留。
    pub breakdown_ms: f32,
    pub grid_ms: f32,
    pub edges_ms: f32,
    pub edge_build_ms: f32,
    pub edge_submit_ms: f32,
    pub nodes_ms: f32,
    /// 与监测面板的 P95、超预算帧数使用同一批交互间隔。
    pub frame_interval_ms: f32,
}

/// 与单帧绘制闭包共享的长期绘制缓存。
pub struct PaintResources {
    pub(crate) recorder: recording::Recorder,
    pub(crate) labels: RefCell<LabelRefinement>,
    pub text: RefCell<TextCache>,
    pub metrics: RefCell<CanvasMetrics>,
    pub last_stats: RefCell<PaintStats>,
    tree_layouts: RefCell<HashMap<NodeId, CachedRenderTree>>,
    pub(crate) stress_templates: RefCell<StressTemplates>,
    last_interaction_paint: Cell<Option<(&'static str, f64)>>,
    interaction_frames: RefCell<FrameWindow>,
    drag_frames: RefCell<DragFrames>,
    static_edges: RefCell<Option<gpui::Entity<StaticLayer>>>,
    node_layers: RefCell<NodeLayers>,
    sync_ms: Cell<f32>,
    sync_ms_ema: Cell<f32>,
}

#[derive(Default)]
struct FrameWindow {
    intervals: VecDeque<f32>,
    elapsed_ms: f64,
    last_sample: Option<f64>,
}

impl FrameWindow {
    fn push(&mut self, now: f64, interval: f32) {
        if self.intervals.len() == 120
            && let Some(old) = self.intervals.pop_front()
        {
            self.elapsed_ms -= f64::from(old);
        }
        self.elapsed_ms += f64::from(interval);
        self.intervals.push_back(interval);
        self.last_sample = Some(now);
    }

    fn mean_ms(&self) -> f32 {
        (self.elapsed_ms / self.intervals.len().max(1) as f64) as f32
    }
}

#[derive(Default)]
struct DragFrames {
    frames: FrameWindow,
    last_move: PaintStats,
}

impl DragFrames {
    fn summary(&self) -> (usize, f32, f32) {
        let mut intervals: Vec<_> = self.frames.intervals.iter().copied().collect();
        let count = intervals.len();
        if count == 0 {
            return (0, 0.0, 0.0);
        }
        let fps = 1000.0 / self.frames.mean_ms();
        let (_, p95, _) = intervals.select_nth_unstable_by(count * 95 / 100, f32::total_cmp);
        (count, fps, *p95)
    }
}

struct CachedRenderTree {
    spec: Arc<NodeRenderSpec>,
    layout: Arc<LaidOutTree>,
}

impl Default for PaintResources {
    fn default() -> Self {
        Self::new()
    }
}

impl PaintResources {
    pub fn new() -> Self {
        Self {
            text: RefCell::new(TextCache::new()),
            labels: RefCell::default(),
            recorder: recording::Recorder::default(),
            metrics: RefCell::new(CanvasMetrics::default()),
            last_stats: RefCell::new(PaintStats::default()),
            tree_layouts: RefCell::new(HashMap::new()),
            stress_templates: RefCell::default(),
            last_interaction_paint: Cell::new(None),
            interaction_frames: RefCell::default(),
            drag_frames: RefCell::default(),
            static_edges: RefCell::default(),
            node_layers: RefCell::default(),
            sync_ms: Cell::new(0.0),
            sync_ms_ema: Cell::new(0.0),
        }
    }

    /// 记录一次文档场景同步的耗时；HUD 用它区分输入/重建和绘制的成本。
    pub fn record_sync_time(&self, milliseconds: f32) {
        self.recorder.sync(milliseconds);
        self.sync_ms.set(milliseconds);
        let previous = self.sync_ms_ema.get();
        self.sync_ms_ema.set(if previous > 0.0 {
            previous * 0.8 + milliseconds * 0.2
        } else {
            milliseconds
        });
    }

    pub fn sync_time_ms(&self) -> (f32, f32) {
        (self.sync_ms.get(), self.sync_ms_ema.get())
    }

    pub fn begin_gesture(&self) {
        self.last_interaction_paint.set(None);
    }

    fn record_interval(&self, action: &'static str, now: f64) -> Option<(f32, bool)> {
        let (previous, last) = self.last_interaction_paint.replace(Some((action, now)))?;
        if action != previous {
            return None;
        }
        let interval = (now - last) as f32;
        if interval <= 0.0 || interval > 250.0 {
            return None;
        }
        let mut frames = self.interaction_frames.borrow_mut();
        let first = frames.last_sample != Some(last);
        frames.push(now, interval);
        // 以处理移动事件的绘制帧为准，亚像素位移未改变文档修订号时也与录制一致。
        if action == "dragNodes" {
            self.drag_frames.borrow_mut().frames.push(now, interval);
        }
        Some((interval, first))
    }

    pub fn start_node_drag(&self) {
        *self.drag_frames.borrow_mut() = DragFrames::default();
    }

    pub fn drag_summary(&self) -> ((usize, f32, f32), PaintStats) {
        let drag = self.drag_frames.borrow();
        (drag.summary(), drag.last_move)
    }

    pub fn frame_window(&self) -> (Vec<f32>, Option<f64>) {
        let frames = self.interaction_frames.borrow();
        (
            frames.intervals.iter().copied().collect(),
            frames.last_sample,
        )
    }

    pub fn layout_count(&self) -> usize {
        self.tree_layouts.borrow().len()
    }

    pub fn reset_scene(&self, templates: StressTemplates) {
        self.labels.replace(LabelRefinement::default());
        self.tree_layouts.borrow_mut().clear();
        self.stress_templates.replace(templates);
        self.last_stats.replace(PaintStats::default());
        self.begin_gesture();
        self.interaction_frames.replace(FrameWindow::default());
        self.drag_frames.replace(DragFrames::default());
        self.sync_ms_ema.set(0.0);
    }

    pub fn retain_layouts(&self, renders: &HashMap<NodeId, Arc<NodeRenderSpec>>) {
        self.stress_templates.borrow_mut().retain(renders);
        self.tree_layouts
            .borrow_mut()
            .retain(|id, _| renders.contains_key(id));
    }

    /// 布局按节点修订对应的 spec Arc 缓存；平移、缩放直接复用同一份逻辑布局。
    fn render_tree_layout(
        &self,
        id: NodeId,
        spec: &Arc<NodeRenderSpec>,
        window: &Window,
    ) -> Option<Arc<LaidOutTree>> {
        if spec.tree.is_none() {
            return None;
        }
        if let Some(cached) = self.tree_layouts.borrow().get(&id)
            && Arc::ptr_eq(&cached.spec, spec)
        {
            return Some(cached.layout.clone());
        }
        // 预排和可见节点共用此入口。完整树只在布局缓存未命中时临时生成。
        let expanded = self.stress_templates.borrow().expand(id, spec);
        let layout = Arc::new(
            layout_render_tree(
                expanded.as_ref().unwrap_or(spec),
                window.text_system(),
                &mut self.text.borrow_mut(),
            )
            .unwrap_or_default(),
        );
        self.tree_layouts.borrow_mut().insert(
            id,
            CachedRenderTree {
                spec: spec.clone(),
                layout: layout.clone(),
            },
        );
        Some(layout)
    }

    pub fn canvas_metrics(&self) -> CanvasMetrics {
        *self.metrics.borrow()
    }
}

/// 正在拖动创建连线时的预览信息，坐标均位于流程空间。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConnectionPreview {
    /// 连线的源节点。
    pub source: NodeId,
    /// 连线起点，即源节点的输出端口。
    pub start: Point,
    pub from_side: flow_core::Side,
    pub to_side: flow_core::Side,
    /// 当前指针位置；命中合法目标时会吸附到目标节点的输入端口。
    pub end: Point,
    /// 当前合法目标节点；未命中或目标无效时为 `None`。
    pub target: Option<NodeId>,
}

/// 绘制闭包渲染一帧所需的全部数据。克隆开销很低：场景通过 `Arc` 共享，不会
/// 复制任何逐项数据。
#[derive(Clone)]
pub struct CanvasSnapshot {
    pub scene: Arc<SceneCache>,
    pub selection: Selection,
    pub viewport: Viewport,
    pub theme: Theme,
    /// 用户框选时可选的世界空间框选矩形。
    pub marquee: Option<(Point, Point)>,
    /// 鼠标悬停在输出端口上时对应的高亮节点。
    pub hovered_output_port: Option<(NodeId, usize)>,
    /// 正在拖动创建连线时的实时预览。
    pub connection: Option<ConnectionPreview>,
    pub resources: Rc<PaintResources>,
    /// 模板绘制描述引用到的 GPUI 图片句柄；键是内联 data URL。
    pub images: Arc<HashMap<String, Arc<Image>>>,
    /// 压力图的共享模板支持轻量摘要与空闲预排。
    pub dense_lod: bool,
    pub dragging_nodes: bool,
    /// 指针/手势处于活跃状态时才采样交互帧率，避免页面空闲或启动阶段把
    /// “没有继续绘制”的间隔误报成低 FPS。
    pub interaction: Option<&'static str>,
    pub inline_stats: bool,
    pub zoom_in_anchor: Option<Point>,
}

impl CanvasSnapshot {
    pub(crate) fn zoom_preview(&self) -> bool {
        self.interaction == Some("zoom") && self.viewport.zoom >= NODE_SUMMARY_ZOOM
    }

    // 大图首次打开后，只在空闲时准备一屏卡片。指针还在工具栏时以画布中心为锚点。
    pub(crate) fn prepare_initial_detail(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<gpui::Task<()>> {
        if !self.dense_lod || self.interaction.is_some() || self.resources.layout_count() != 0 {
            return None;
        }
        let viewport = self.viewport;
        let scene = Arc::downgrade(&self.scene);
        let resources = self.resources.clone();
        Some(window.spawn(cx, async move |cx| {
            use std::time::Duration;
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let Ok(Some(region)) = cx.update(|window, _| {
                let metrics = resources.canvas_metrics();
                let mouse = window.mouse_position();
                let local = Point::new(
                    mouse.x.as_f32() - metrics.origin_x,
                    mouse.y.as_f32() - metrics.origin_y,
                );
                let anchor = if flow_core::Rect::new(Point::ZERO, metrics.size()).contains(local) {
                    local
                } else {
                    Point::new(metrics.width * 0.5, metrics.height * 0.5)
                };
                detail_viewport(viewport, anchor, true)
                    .map(|target| target.world_rect(metrics.size()))
            }) else {
                return;
            };
            let mut cards = {
                let Some(scene) = scene.upgrade() else { return };
                scene
                    .visible_nodes(region)
                    .filter_map(|node| {
                        if let NodeContentVisual::Template(spec) = &node.content {
                            Some((node.id, spec.clone()))
                        } else {
                            None
                        }
                    })
                    .take(384)
                    .collect::<Vec<_>>()
                    .into_iter()
            };
            while cards.len() > 0 {
                if cx
                    .update(|window, _| {
                        let until = crate::perf_time::now_ms() + 2.0;
                        for (id, spec) in cards.by_ref() {
                            resources.render_tree_layout(id, &spec, window);
                            if crate::perf_time::now_ms() >= until {
                                break;
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;
            }
        }))
    }
}

fn detail_viewport(mut viewport: Viewport, anchor: Point, dense: bool) -> Option<Viewport> {
    let threshold = if dense {
        NODE_DETAIL_ZOOM
    } else {
        NODE_SUMMARY_ZOOM
    };
    if viewport.zoom >= threshold {
        return None;
    }
    viewport.set_zoom_at(anchor, threshold);
    Some(viewport)
}

// 沿实际缩放锚点预排即将进入细节层的卡片。只使用当前帧的余量，不额外请求重绘。
fn prepare_detail_layouts(
    snapshot: &CanvasSnapshot,
    screen_size: Size,
    frame_started: f64,
    window: &Window,
) {
    let Some(anchor) = snapshot.zoom_in_anchor else {
        return;
    };
    let Some(target) = detail_viewport(snapshot.viewport, anchor, snapshot.dense_lod) else {
        return;
    };
    let now = crate::perf_time::now_ms();
    // 给 GPUI 合批和浏览器提交留出时间。一次节点布局不可中断，按节点检查剩余时间。
    let deadline = (frame_started + 9.0).min(now + 4.0);
    if now >= deadline {
        return;
    }
    for (index, node) in snapshot
        .scene
        .visible_nodes(target.world_rect(screen_size))
        .enumerate()
    {
        if index % 32 == 0 && crate::perf_time::now_ms() >= deadline {
            break;
        }
        let NodeContentVisual::Template(spec) = &node.content else {
            continue;
        };
        if spec.tree.is_none()
            || snapshot
                .resources
                .tree_layouts
                .borrow()
                .get(&node.id)
                .is_some_and(|cached| Arc::ptr_eq(&cached.spec, spec))
        {
            continue;
        }
        snapshot.resources.render_tree_layout(node.id, spec, window);
        if crate::perf_time::now_ms() >= deadline {
            break;
        }
    }
}

/// 构建底层 GPUI 画布元素。
pub fn flow_canvas(snapshot: CanvasSnapshot, window: &Window, cx: &mut App) -> impl IntoElement {
    let resources = snapshot.resources.clone();
    let drag = if snapshot.dragging_nodes {
        DragEdges::prepare(&snapshot, window.scale_factor(), cx)
    } else {
        None
    };
    let background = drag.as_ref().map(|d| d.layer.clone());
    resources.static_edges.replace(background.clone());
    let foreground = canvas(
        move |bounds, _window, _cx| {
            *resources.metrics.borrow_mut() = CanvasMetrics::from_bounds(bounds);
        },
        move |bounds, _state, window, cx| {
            paint_flow_canvas(&snapshot, drag.as_ref(), bounds, window, cx);
        },
    )
    .size_full();
    if let Some(background) = background {
        gpui::div()
            .relative()
            .size_full()
            .child(background.cached(gpui::StyleRefinement::default().absolute().inset_0()))
            .child(foreground)
            .into_any_element()
    } else {
        foreground.into_any_element()
    }
}

fn paint_flow_canvas(
    snapshot: &CanvasSnapshot,
    drag: Option<&DragEdges>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let metrics = CanvasMetrics::from_bounds(bounds);
    *snapshot.resources.metrics.borrow_mut() = metrics;
    // 画布是视口，不能依赖偶然发生的裁剪。显式地把所有绘制原语遮罩在画布边界
    // 内，这样放大后的节点和边绝不会溢出到标题栏或同级 HUD 上。
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        paint_flow_canvas_clipped(snapshot, drag, bounds, metrics, window, cx);
    });
}

fn paint_flow_canvas_clipped(
    snapshot: &CanvasSnapshot,
    drag: Option<&DragEdges>,
    bounds: Bounds<Pixels>,
    metrics: CanvasMetrics,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = Point::new(metrics.origin_x, metrics.origin_y);
    let screen_size = metrics.size();
    let world_rect = snapshot.viewport.world_rect(screen_size);
    let frame_started = crate::perf_time::now_ms();
    let previous = *snapshot.resources.last_stats.borrow();
    let sample = snapshot
        .interaction
        .and_then(|action| snapshot.resources.record_interval(action, frame_started));
    let mut stats = PaintStats {
        paint_ms_ema: previous.paint_ms_ema,
        frame_interval_ms: snapshot.resources.interaction_frames.borrow().mean_ms(),
        ..PaintStats::default()
    };

    if let Some(drag) = drag.filter(|d| d.size == screen_size) {
        drag.paint_moving(origin, window, cx, &mut stats);
    } else {
        let grid_started = crate::perf_time::now_ms();
        paint_grid(&snapshot.theme, snapshot.viewport, bounds, window);
        stats.grid_ms = (crate::perf_time::now_ms() - grid_started) as f32;
        paint_visible_edges(snapshot, world_rect, origin, window, cx, &mut stats);
    }

    let nodes_started = crate::perf_time::now_ms();
    let nodes = snapshot.scene.visible_nodes(world_rect);
    let plain = snapshot.viewport.zoom < NODE_SUMMARY_ZOOM;
    if plain && snapshot.dragging_nodes && previous.visible_nodes >= node_layer::MIN_BATCH {
        let visible: Vec<_> = nodes.collect();
        snapshot
            .resources
            .node_layers
            .borrow_mut()
            .paint(snapshot, &visible, origin, window, cx, &mut stats);
    } else {
        snapshot.resources.node_layers.borrow_mut().clear(window);
        if plain {
            paint_compact_nodes(snapshot, nodes, origin, window, cx, &mut stats);
        } else {
            for node in nodes {
                stats.visible_nodes += 1;
                paint_node(snapshot, node, origin, window, cx, &mut stats);
            }
        }
    }

    if let Some(connection) = snapshot.connection {
        paint_connection_preview(snapshot, &connection, origin, window);
    }

    if let Some((start, end)) = snapshot.marquee {
        paint_marquee(snapshot, start, end, origin, window);
    }
    prepare_detail_layouts(snapshot, screen_size, frame_started, window);
    {
        let mut labels = snapshot.resources.labels.borrow_mut();
        stats.preview_labels = labels.preview();
        labels.finish_frame(window);
    }
    stats.nodes_ms = (crate::perf_time::now_ms() - nodes_started) as f32;
    stats.paint_ms += (crate::perf_time::now_ms() - frame_started) as f32;
    // 空闲帧复用上一次的面板读数之前，先保留本帧实际绘制耗时。
    snapshot
        .resources
        .recorder
        .frame(snapshot, frame_started, sample.map(|(ms, _)| ms), &stats);
    stats.breakdown_ms = stats.paint_ms;
    if let Some((_, first)) = sample {
        if first {
            stats.paint_ms_ema = stats.paint_ms;
        } else {
            stats.paint_ms_ema = previous.paint_ms_ema * 0.85 + stats.paint_ms * 0.15;
        }
    } else if previous.frame_interval_ms > 0.0 {
        // 首次交互前显示实际绘制拆分，交互后保留最近一次采样。
        stats.breakdown_ms = previous.breakdown_ms;
        stats.grid_ms = previous.grid_ms;
        stats.edges_ms = previous.edges_ms;
        stats.edge_build_ms = previous.edge_build_ms;
        stats.edge_submit_ms = previous.edge_submit_ms;
        stats.nodes_ms = previous.nodes_ms;
    }

    if snapshot.interaction == Some("dragNodes") {
        snapshot.resources.drag_frames.borrow_mut().last_move = stats;
    }
    *snapshot.resources.last_stats.borrow_mut() = stats;
    // 内联检查器在绘制前读取计数。网页面板自行取样，无须为统计重画整个画布。
    if snapshot.inline_stats
        && (stats.visible_nodes != previous.visible_nodes
            || stats.visible_edges != previous.visible_edges
            || stats.text_lines != previous.text_lines
            || stats.paths_built != previous.paths_built)
    {
        window.request_animation_frame();
    }
}

fn paint_visible_edges(
    snapshot: &CanvasSnapshot,
    world_rect: flow_core::Rect,
    origin: Point,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    let started = crate::perf_time::now_ms();
    let mut unselected_edges = Vec::new();
    let mut selected_edges = Vec::new();
    let mut labels = Vec::new();
    let show_labels = snapshot.viewport.zoom >= 0.52;
    let has_selected_edges = snapshot.selection.edges().next().is_some();
    let stride = edge_stride(snapshot.viewport.zoom);
    for (index, edge) in snapshot.scene.visible_edges(world_rect).enumerate() {
        if has_selected_edges && snapshot.selection.contains_edge(edge.id) {
            selected_edges.push(edge);
        } else if index % stride == 0 {
            unselected_edges.push(edge);
        }
        if show_labels && edge.label.as_deref().is_some_and(|label| !label.is_empty()) {
            labels.push(edge);
        }
    }
    stats.visible_edges = unselected_edges.len() + selected_edges.len();
    paint_edges_batch(snapshot, &unselected_edges, origin, window, stats);
    for edge in selected_edges {
        paint_edge(snapshot, edge, true, origin, window, stats);
    }
    for edge in labels {
        paint_edge_label(snapshot, edge, origin, window, cx, stats);
    }
    stats.edges_ms = (crate::perf_time::now_ms() - started) as f32;
}

fn paint_grid(theme: &Theme, viewport: Viewport, bounds: Bounds<Pixels>, window: &mut Window) {
    let metrics = CanvasMetrics::from_bounds(bounds);
    window.paint_quad(fill(bounds, hsla(theme.background)));
    let zoom = viewport.zoom.max(0.01);
    let world = viewport.world_rect(metrics.size());

    // 保持网格线间距在 18 到 72 个逻辑像素之间。以 2 倍或 1/2 倍调整，而不是
    // 任意缩放，既能在缩放时保持网格稳定，也能避免缩小视图时生成成千上万条线。
    let mut spacing = theme.grid_size.max(1.0);
    while spacing * zoom < 18.0 {
        spacing *= 2.0;
    }
    while spacing * zoom > 72.0 {
        spacing *= 0.5;
    }
    let major_every = i64::from(theme.grid_major_every.max(1));
    let first_x = (world.min().x / spacing).floor() as i64;
    let last_x = (world.max().x / spacing).ceil() as i64;
    let first_y = (world.min().y / spacing).floor() as i64;
    let last_y = (world.max().y / spacing).ceil() as i64;

    for index in first_x..=last_x {
        let local_x = (index as f32 * spacing * zoom + viewport.x + metrics.origin_x).round();
        let colour = if index.rem_euclid(major_every) == 0 {
            theme.grid_major
        } else {
            theme.grid_line
        };
        let line = Bounds {
            origin: point(px(local_x), px(metrics.origin_y)),
            size: size(px(1.0), px(metrics.height)),
        };
        window.paint_quad(fill(line, hsla(colour)));
    }
    for index in first_y..=last_y {
        let local_y = (index as f32 * spacing * zoom + viewport.y + metrics.origin_y).round();
        let colour = if index.rem_euclid(major_every) == 0 {
            theme.grid_major
        } else {
            theme.grid_line
        };
        let line = Bounds {
            origin: point(px(metrics.origin_x), px(local_y)),
            size: size(px(metrics.width), px(1.0)),
        };
        window.paint_quad(fill(line, hsla(colour)));
    }
}

fn paint_edge(
    snapshot: &CanvasSnapshot,
    edge: &EdgeVisual,
    selected: bool,
    origin: Point,
    window: &mut Window,
    stats: &mut PaintStats,
) {
    let theme = &snapshot.theme;
    let viewport = snapshot.viewport;
    let zoom = viewport.zoom;
    let width = ((if selected {
        theme.edge_selected_width
    } else {
        edge.width
    }) * zoom)
        .max(1.0);
    let colour = if selected {
        theme.edge_selected
    } else {
        edge.color
    };

    let start = screen_point(viewport.world_to_screen(edge.route.start), origin);
    let control_a = screen_point(viewport.world_to_screen(edge.route.control_a), origin);
    let control_b = screen_point(viewport.world_to_screen(edge.route.control_b), origin);
    let end = screen_point(viewport.world_to_screen(edge.route.end), origin);

    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(point(px(start.x), px(start.y)));
    builder.cubic_bezier_to(
        point(px(end.x), px(end.y)),
        point(px(control_a.x), px(control_a.y)),
        point(px(control_b.x), px(control_b.y)),
    );
    if let Ok(path) = builder.build() {
        window.paint_path(path, hsla(colour));
        stats.paths_built += 1;
    }

    // 箭头。让箭尖停在节点外几个像素处，使端口和箭头都保持清晰；箭头与其余边
    // 几何一样随缩放比例变化。
    let arrow_length = (theme.arrow_size * zoom).clamp(4.5, 26.0);
    let arrow_half = arrow_length * 0.43;
    let direction = edge.route.end_direction();
    let direction = if direction.length() < 0.001 {
        Point::new(1.0, 0.0)
    } else {
        direction
    };
    let tip = Point::new(
        end.x - direction.x * 2.0 * zoom.max(0.4),
        end.y - direction.y * 2.0 * zoom.max(0.4),
    );
    let base = tip - direction * arrow_length;
    let perpendicular = Point::new(-direction.y, direction.x) * arrow_half;
    let mut arrow = PathBuilder::fill();
    arrow.move_to(point(px(tip.x), px(tip.y)));
    arrow.line_to(point(
        px(base.x + perpendicular.x),
        px(base.y + perpendicular.y),
    ));
    arrow.line_to(point(
        px(base.x - perpendicular.x),
        px(base.y - perpendicular.y),
    ));
    arrow.close();
    if let Ok(path) = arrow.build() {
        window.paint_path(path, hsla(colour));
        stats.paths_built += 1;
    }
}

// 对称水平曲线在中点一分为二后，若两半的控制点都落在端点之间，整条轨迹
// 就是这一段直线。短边的控制柄可能超出端点，不能只凭两端同高就替换。
fn is_horizontal_segment(route: &CubicRoute) -> bool {
    let span = route.end.x - route.start.x;
    let handle = route.control_a.x - route.start.x;
    span > 0.0
        && route.start.y == route.end.y
        && route.control_a.y == route.start.y
        && route.control_b.y == route.end.y
        && handle == route.end.x - route.control_b.x
        && (0.0..=2.0 * span).contains(&handle)
}

/// 压测缩放很小时，上千条同色、同宽的普通边如果逐条创建路径，会把一帧的
/// 主要时间花在 Rust 路径构建和提交上。这里把普通边合成一个多子路径的描边
/// 和一个多子路径的箭头填充；选中边仍由 [`paint_edge`] 单独绘制。
fn paint_edges_batch(
    snapshot: &CanvasSnapshot,
    edges: &[&EdgeVisual],
    origin: Point,
    window: &mut Window,
    stats: &mut PaintStats,
) {
    let Some(first) = edges.first().copied() else {
        return;
    };
    // 颜色或线宽不同就保留逐条路径，避免错误合并不同外观的边。
    if edges
        .iter()
        .any(|edge| edge.color != first.color || edge.width != first.width)
    {
        for edge in edges {
            paint_edge(snapshot, edge, false, origin, window, stats);
        }
        return;
    }

    let viewport = snapshot.viewport;
    let zoom = viewport.zoom;
    if zoom < EDGE_LOW_DETAIL_ZOOM {
        paint_segments(
            edges.iter().map(|edge| (edge.route.start, edge.route.end)),
            viewport,
            origin,
            first.width,
            first.color,
            window,
            stats,
        );
        return;
    }
    let started = crate::perf_time::now_ms();
    let width = (first.width * zoom).max(1.0);
    let mut stroke = PathBuilder::stroke(px(width));
    for edge in edges {
        let start = screen_point(viewport.world_to_screen(edge.route.start), origin);
        let end = screen_point(viewport.world_to_screen(edge.route.end), origin);
        stroke.move_to(point(px(start.x), px(start.y)));
        if is_horizontal_segment(&edge.route) {
            stroke.line_to(point(px(end.x), px(end.y)));
            continue;
        }
        let control_a = screen_point(viewport.world_to_screen(edge.route.control_a), origin);
        let control_b = screen_point(viewport.world_to_screen(edge.route.control_b), origin);
        stroke.cubic_bezier_to(
            point(px(end.x), px(end.y)),
            point(px(control_a.x), px(control_a.y)),
            point(px(control_b.x), px(control_b.y)),
        );
    }
    submit_batch(stroke, first.color, started, window, stats);

    let started = crate::perf_time::now_ms();
    let theme = &snapshot.theme;
    let arrow_length = (theme.arrow_size * zoom).clamp(4.5, 26.0);
    let arrow_half = arrow_length * 0.43;
    let mut arrows = PathBuilder::fill();
    for edge in edges {
        let end = screen_point(viewport.world_to_screen(edge.route.end), origin);
        let direction = edge.route.end_direction();
        let direction = if direction.length() < 0.001 {
            Point::new(1.0, 0.0)
        } else {
            direction
        };
        let tip = Point::new(
            end.x - direction.x * 2.0 * zoom.max(0.4),
            end.y - direction.y * 2.0 * zoom.max(0.4),
        );
        let base = tip - direction * arrow_length;
        let perpendicular = Point::new(-direction.y, direction.x) * arrow_half;
        arrows.move_to(point(px(tip.x), px(tip.y)));
        arrows.line_to(point(
            px(base.x + perpendicular.x),
            px(base.y + perpendicular.y),
        ));
        arrows.line_to(point(
            px(base.x - perpendicular.x),
            px(base.y - perpendicular.y),
        ));
        arrows.close();
    }
    submit_batch(arrows, first.color, started, window, stats);
}

fn paint_edge_label(
    snapshot: &CanvasSnapshot,
    edge: &EdgeVisual,
    origin: Point,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    let Some(label) = edge.label.as_deref() else {
        return;
    };
    let theme = &snapshot.theme;
    let zoom = snapshot.viewport.zoom;
    let font_size = (11.0 * zoom).clamp(9.5, 15.0);
    let line_height = font_size * 1.3;
    let line = cached_line(
        snapshot,
        window,
        label,
        font_size,
        FontWeight::MEDIUM,
        theme.edge_label_text,
    );
    let text_width = line.width().as_f32();
    let padding_x = 9.0;
    let pill_width = text_width + padding_x * 2.0;
    let pill_height = line_height + 5.0;
    let middle = screen_point(
        snapshot.viewport.world_to_screen(edge.route.midpoint()),
        origin,
    );
    let selected = snapshot.selection.contains_edge(edge.id);

    let pill = Bounds {
        origin: point(
            px((middle.x - pill_width * 0.5).round()),
            px((middle.y - pill_height * 0.5).round()),
        ),
        size: size(px(pill_width), px(pill_height)),
    };
    let border = if selected {
        theme.edge_selected
    } else {
        theme.edge_label_fill
    };
    rounded_quad(
        window,
        pill,
        pill_height * 0.5,
        Some(hsla(theme.edge_label_fill)),
        1.0,
        Some(hsla(border)),
    );
    let text_origin = point(
        px(pill.origin.x.as_f32() + padding_x),
        px(pill.origin.y.as_f32() + 2.5),
    );
    let _ = line.paint(
        text_origin,
        px(line_height),
        TextAlign::Left,
        None,
        window,
        cx,
    );
    stats.text_lines += 1;
}

// GPUI 同一图层内的图元必须互不重叠。只合并文档顺序中横向分离的连续矩形，
// 遇到换行、重叠或选中光环就结束这一批，保持任意图的遮挡关系。
fn paint_compact_nodes<'a>(
    snapshot: &CanvasSnapshot,
    nodes: impl Iterator<Item = &'a NodeVisual>,
    origin: Point,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    let mut nodes = nodes.peekable();
    while let Some(first) = nodes.next() {
        if snapshot.selection.contains_node(first.id) {
            stats.visible_nodes += 1;
            paint_node(snapshot, first, origin, window, cx, stats);
            continue;
        }
        window.paint_layer(|window| {
            let mut node = first;
            loop {
                stats.visible_nodes += 1;
                let pos = snapshot.viewport.world_to_screen(node.bounds.origin) + origin;
                let dim = node.bounds.size * snapshot.viewport.zoom;
                let card = Bounds::new(
                    point(px(pos.x), px(pos.y)),
                    size(px(dim.width), px(dim.height)),
                );
                window.paint_quad(fill(card, hsla(node.overview_fill())));
                let right = node.bounds.max().x;
                let Some(next) = nodes.next_if(|next| {
                    next.bounds.origin.x >= right && !snapshot.selection.contains_node(next.id)
                }) else {
                    break;
                };
                node = next;
            }
        });
    }
}

fn paint_node(
    snapshot: &CanvasSnapshot,
    node: &NodeVisual,
    origin: Point,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    let theme = &snapshot.theme;
    let viewport = snapshot.viewport;
    let zoom = viewport.zoom;
    let selected = snapshot.selection.contains_node(node.id);
    let top_left = viewport.world_to_screen(node.bounds.origin);
    let sx = top_left.x + origin.x;
    let sy = top_left.y + origin.y;
    let sw = node.bounds.size.width * zoom;
    let sh = node.bounds.size.height * zoom;
    let radius = (node.corner_radius * zoom).clamp(1.5, 28.0);

    if selected {
        let halo = Bounds {
            origin: point(px(sx - 5.0), px(sy - 5.0)),
            size: size(px(sw + 10.0), px(sh + 10.0)),
        };
        rounded_quad(
            window,
            halo,
            radius + 5.0,
            Some(hsla(theme.node_selected_halo)),
            0.0,
            None,
        );
    }

    let card = Bounds {
        origin: point(px(sx), px(sy)),
        size: size(px(sw), px(sh)),
    };
    if zoom < NODE_SUMMARY_ZOOM {
        window.paint_quad(fill(card, hsla(node.overview_fill())));
        return;
    }

    match &node.content {
        NodeContentVisual::BuiltinCard if zoom < NODE_DETAIL_ZOOM => {
            paint_summary(snapshot, node, card, None, window, stats);
        }
        NodeContentVisual::BuiltinCard => paint_builtin_card(snapshot, node, card, window, stats),
        NodeContentVisual::Template(spec) => {
            // 只有压力图内置的模板有摘要。SDK 的自定义内容始终按其自身的布局绘制。
            let summary = if zoom < NODE_DETAIL_ZOOM && snapshot.dense_lod {
                snapshot
                    .resources
                    .stress_templates
                    .borrow()
                    .summary(node.id, spec)
            } else {
                None
            };
            let root_screen = Point::new(sx, sy);
            if let Some(summary) = summary {
                paint_summary(snapshot, node, card, Some(summary), window, stats);
            } else if let Some(layout) =
                snapshot.resources.render_tree_layout(node.id, spec, window)
            {
                paint_render_tree(snapshot, root_screen, zoom, &layout, window, cx, stats);
            } else {
                for op in &spec.ops {
                    paint_template_op(snapshot, root_screen, zoom, op, window, cx, stats);
                }
            }
        }
    }

    if zoom >= PORT_VISIBLE_MIN_ZOOM {
        let port_radius = (theme.port_radius * zoom).clamp(2.2, 9.0);
        let port_border = (2.0 * zoom).clamp(1.1, 2.2);
        for (index, port) in node.ports.iter().enumerate() {
            let center = viewport.world_to_screen(port.position(node.bounds)) + origin;
            if snapshot.hovered_output_port == Some((node.id, index)) {
                let r = port_radius + 5.0;
                rounded_quad(
                    window,
                    Bounds::new(
                        point(px(center.x - r), px(center.y - r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    r,
                    Some(hsla(theme.connection_line.fade(0.16))),
                    1.5,
                    Some(hsla(theme.connection_line)),
                );
            }
            paint_port(
                window,
                center.x,
                center.y,
                port_radius,
                port_border,
                if port.direction == flow_core::Direction::Output {
                    node.accent
                } else {
                    theme.port_fill
                },
                node.accent,
            );
        }
    }
}

fn paint_summary(
    snapshot: &CanvasSnapshot,
    node: &NodeVisual,
    card: Bounds<Pixels>,
    custom: Option<StressSummary>,
    window: &mut Window,
    stats: &mut PaintStats,
) {
    let zoom = snapshot.viewport.zoom;
    let theme = &snapshot.theme;
    let w = card.size.width.as_f32();
    let h = card.size.height.as_f32();
    let accent = custom.as_ref().map_or(node.accent, |style| style.accent);
    let title = custom.as_ref().map_or(theme.node_text, |style| style.title);
    let detail = custom
        .as_ref()
        .map_or(theme.node_muted_text, |style| style.detail);
    let border = if snapshot.selection.contains_node(node.id) {
        theme.node_border_selected
    } else if custom.is_some() {
        accent.fade(0.32)
    } else {
        node.border
    };
    rounded_quad(
        window,
        card,
        node.corner_radius * zoom,
        Some(hsla(node.overview_fill())),
        0.75,
        Some(hsla(border)),
    );

    let inset = 12.0 * zoom;
    let width = (w - 2.0 * inset).max(0.0);
    let show_detail = zoom >= 0.32 && !node.detail.is_empty();
    let left = card.origin.x + px(inset);
    let top = card.origin.y;
    let bar_height = (4.0 * zoom).max(1.0);
    let body = if let Some(style) = custom {
        let bar = Bounds::new(
            point(left, top + px(h - inset - bar_height)),
            size(px(width), px(bar_height)),
        );
        window.paint_quad(fill(bar, hsla(accent.fade(0.15))));
        window.paint_quad(fill(
            Bounds::new(
                bar.origin,
                size(px(width * style.progress), bar.size.height),
            ),
            hsla(accent),
        ));
        h - inset - bar_height
    } else {
        h
    };

    window.with_content_mask(Some(ContentMask { bounds: card }), |window| {
        let mut label = |text: &str, color: Color, weight, font_size: f32, y: f32, height: f32| {
            let line = snapshot.resources.text.borrow_mut().summary_line(
                window,
                text,
                weight,
                snapshot.dense_lod,
            );
            // 按整行宽度缩放，避免序号跑到相邻节点上。
            let scale =
                (font_size / line.font_size.as_f32()).min(width / line.width.as_f32().max(1.0));
            paint_label(
                &line,
                Bounds::new(point(left, top + px(y)), size(px(width), px(height))),
                TextAlign::Left,
                scale,
                hsla(color),
                &mut snapshot.resources.labels.borrow_mut(),
                window,
            );
            stats.text_lines += 1;
        };
        let title_height = if show_detail { body * 0.55 } else { body };
        label(
            &node.title,
            title,
            FontWeight::SEMIBOLD,
            (zoom * 19.0).clamp(6.0, 8.5),
            0.0,
            title_height,
        );
        if show_detail {
            label(
                &node.detail,
                detail,
                FontWeight::NORMAL,
                (zoom * 14.0).max(5.5),
                title_height,
                body - title_height,
            );
        }
    });
}

fn paint_builtin_card(
    snapshot: &CanvasSnapshot,
    node: &NodeVisual,
    card: Bounds<Pixels>,
    window: &mut Window,
    stats: &mut PaintStats,
) {
    let theme = &snapshot.theme;
    let zoom = snapshot.viewport.zoom;
    let selected = snapshot.selection.contains_node(node.id);
    let sx = card.origin.x.as_f32();
    let sy = card.origin.y.as_f32();
    let sw = card.size.width.as_f32();
    let sh = card.size.height.as_f32();
    let radius = (node.corner_radius * zoom).clamp(1.5, 28.0);
    let border_width = if selected {
        (theme.node_border_width * zoom).max(1.6)
    } else {
        (theme.node_border_width * zoom).max(0.8)
    };
    // 两个带偏移的柔和四边形就足以让卡片浮起，无需真正的模糊通道。阴影在屏幕
    // 像素中的大小保持固定。
    let shadow_a = Bounds {
        origin: point(px(sx - 1.0), px(sy + 5.0)),
        size: size(px(sw + 2.0), px(sh + 2.0)),
    };
    rounded_quad(
        window,
        shadow_a,
        radius + 1.0,
        Some(hsla(theme.node_shadow.fade(0.65))),
        0.0,
        None,
    );
    let shadow_b = Bounds {
        origin: point(px(sx), px(sy + 2.0)),
        size: size(px(sw), px(sh)),
    };
    rounded_quad(
        window,
        shadow_b,
        radius,
        Some(hsla(theme.node_shadow.fade(0.55))),
        0.0,
        None,
    );

    rounded_quad(
        window,
        card,
        radius,
        Some(hsla(node.fill)),
        border_width,
        Some(hsla(if selected {
            theme.node_border_selected
        } else {
            node.border
        })),
    );

    let inset = 16.0 * zoom;
    let badge_size = 28.0 * zoom;
    let badge = Bounds {
        origin: point(px(sx + inset), px(sy + inset)),
        size: size(px(badge_size), px(badge_size)),
    };
    rounded_quad(
        window,
        badge,
        badge_size * 0.29,
        Some(hsla(node.tint)),
        0.0,
        None,
    );

    // 最小可读字号会限制文字的实际缩放比例，但不会改变排版缓存的键。
    let mut draw_label = |window: &mut Window,
                          text: &str,
                          base_size: f32,
                          display_size: f32,
                          weight,
                          color,
                          bounds,
                          align| {
        let line = snapshot.resources.text.borrow_mut().line(
            window.text_system(),
            text,
            base_size,
            weight,
            color,
        );
        paint_label(
            &line,
            bounds,
            align,
            display_size / base_size,
            hsla(color),
            &mut snapshot.resources.labels.borrow_mut(),
            window,
        );
        stats.text_lines += 1;
    };
    let mark_size = (9.0 * zoom).max(7.5);
    let mark_height = mark_size * 1.25;
    draw_label(
        window,
        &node.badge,
        9.0,
        mark_size,
        FontWeight::SEMIBOLD,
        node.accent,
        Bounds::new(
            point(
                badge.origin.x,
                badge.origin.y + px((badge_size - mark_height) * 0.5),
            ),
            size(px(badge_size), px(mark_height)),
        ),
        TextAlign::Center,
    );

    let text_x = sx + 54.0 * zoom;
    let title_size = (14.5 * zoom).max(8.5);
    let title_height = title_size * 1.28;
    draw_label(
        window,
        &node.title,
        14.5,
        title_size,
        FontWeight::SEMIBOLD,
        theme.node_text,
        Bounds::new(
            point(px(text_x), px(sy + 14.0 * zoom)),
            size(px(0.0), px(title_height)),
        ),
        TextAlign::Left,
    );

    let detail_size = (11.5 * zoom).max(7.0);
    let detail_height = detail_size * 1.3;
    draw_label(
        window,
        &node.detail,
        11.5,
        detail_size,
        FontWeight::NORMAL,
        theme.node_muted_text,
        Bounds::new(
            point(px(text_x), px(sy + 36.0 * zoom)),
            size(px(0.0), px(detail_height)),
        ),
        TextAlign::Left,
    );

    let divider_y = sy + 66.0 * zoom;
    let divider = Bounds {
        origin: point(px(sx + 16.0 * zoom), px(divider_y)),
        size: size(px((sw - 32.0 * zoom).max(0.0)), px(1.0)),
    };
    window.paint_quad(fill(divider, hsla(theme.node_border)));

    let footer_size = (9.3 * zoom).max(7.0);
    let footer_height = footer_size * 1.3;
    draw_label(
        window,
        &node.category,
        9.3,
        footer_size,
        FontWeight::SEMIBOLD,
        node.accent,
        Bounds::new(
            point(px(sx + 16.0 * zoom), px(sy + 73.0 * zoom)),
            size(px(0.0), px(footer_height)),
        ),
        TextAlign::Left,
    );
}

/// 绘制 Rust 布局产出的节点树。背景/边框先于子节点，文本的换行位置来自
/// `shape_text` 在布局宽度下的结果，因此改变 props 后会重新测量和换行。
fn paint_render_tree(
    snapshot: &CanvasSnapshot,
    root_screen: Point,
    zoom: f32,
    layout: &LaidOutTree,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    for item in &layout.items {
        match &item.kind {
            LaidOutKind::Box => {
                let style = &item.style;
                let stroke_width = style.border_width.unwrap_or(0.0);
                let has_fill = style.background_color.is_some();
                let has_stroke = stroke_width > 0.0 && style.border_color.is_some();
                if !has_fill && !has_stroke {
                    continue;
                }
                let bounds = template_bounds(root_screen, zoom, &item.bounds);
                let background = style
                    .background_color
                    .map(|color| hsla(color.to_color()))
                    .unwrap_or_else(transparent_black);
                let stroke_color = style
                    .border_color
                    .map(|color| hsla(color.to_color()))
                    .unwrap_or_else(transparent_black);
                window.paint_quad(quad(
                    bounds,
                    tree_corners(style.border_radius.unwrap_or([0.0; 4]), &item.bounds, zoom),
                    background,
                    px(stroke_width * zoom),
                    stroke_color,
                    BorderStyle::Solid,
                ));
            }
            LaidOutKind::Image(asset_id) => {
                let Some(image) = snapshot.images.get(asset_id).cloned() else {
                    continue;
                };
                let Some(render_image) = image.use_render_image(window, cx) else {
                    continue;
                };
                let bounds = template_bounds(root_screen, zoom, &item.bounds);
                let fit = item.style.object_fit.unwrap_or_else(default_image_fit);
                let image_bounds = gpui_image_fit(fit).get_bounds(bounds, render_image.size(0));
                let radii = item.style.border_radius.unwrap_or([0.0; 4]);
                let _ = window.paint_image(
                    bounds,
                    image_bounds,
                    tree_corners(radii, &item.bounds, zoom),
                    render_image,
                    0,
                    false,
                );
            }
            LaidOutKind::Text(text) => {
                let style = &item.style;
                let (font_size, line_height, text_align) = text_paint_properties(style);
                let color = style
                    .color
                    .unwrap_or(RenderColor {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                    })
                    .to_color();
                let bounds = template_bounds(root_screen, zoom, &item.bounds);
                let (shape_size, wrap_width) = if is_nowrap(style) {
                    (font_size, None)
                } else {
                    (font_size * zoom, Some((item.bounds.width * zoom).max(1.0)))
                };
                let lines = snapshot.resources.text.borrow_mut().wrapped_lines(
                    window.text_system(),
                    text,
                    shape_size,
                    wrap_width,
                    color,
                );
                let align = match text_align {
                    RenderTextAlign::Left => TextAlign::Left,
                    RenderTextAlign::Center => TextAlign::Center,
                    RenderTextAlign::Right => TextAlign::Right,
                };
                let line_height = line_height * zoom;
                let line_height_px = px(line_height);
                let mut y_offset = 0.0;
                for line in lines.iter() {
                    let origin = point(bounds.origin.x, bounds.origin.y + px(y_offset));
                    if wrap_width.is_none() {
                        paint_label(
                            &line.unwrapped_layout,
                            Bounds {
                                origin,
                                size: size(bounds.size.width, line_height_px),
                            },
                            align,
                            zoom,
                            hsla(color),
                            &mut snapshot.resources.labels.borrow_mut(),
                            window,
                        );
                    } else {
                        let _ = line.paint(origin, line_height_px, align, Some(bounds), window, cx);
                    }
                    stats.text_lines += 1;
                    y_offset += line.size(line_height_px).height.as_f32();
                }
            }
        }
    }
}

fn paint_template_op(
    snapshot: &CanvasSnapshot,
    root_screen: Point,
    zoom: f32,
    op: &RenderNode,
    window: &mut Window,
    cx: &mut App,
    stats: &mut PaintStats,
) {
    match op {
        RenderNode::Group {
            bounds,
            clip,
            children,
        } => {
            let paint_children = |window: &mut Window, cx: &mut App, stats: &mut PaintStats| {
                for child in children {
                    paint_template_op(snapshot, root_screen, zoom, child, window, cx, stats);
                }
            };
            if *clip {
                let clip_bounds = template_bounds(root_screen, zoom, bounds);
                window.with_content_mask(
                    Some(ContentMask {
                        bounds: clip_bounds,
                    }),
                    |window| {
                        paint_children(window, cx, stats);
                    },
                );
            } else {
                paint_children(window, cx, stats);
            }
        }
        RenderNode::Rect {
            bounds,
            radii,
            fill,
            stroke,
        } => {
            let bounds = template_bounds(root_screen, zoom, bounds);
            let background = fill
                .map(|color| hsla(color.to_color()))
                .unwrap_or_else(transparent_black);
            let stroke_width = stroke
                .as_ref()
                .map(|stroke| stroke.width * zoom)
                .unwrap_or(0.0);
            let stroke_color = stroke
                .as_ref()
                .map(|stroke| hsla(stroke.color.to_color()))
                .unwrap_or_else(transparent_black);
            window.paint_quad(quad(
                bounds,
                template_corners(*radii, zoom),
                background,
                px(stroke_width),
                stroke_color,
                BorderStyle::Solid,
            ));
        }
        RenderNode::Image {
            bounds,
            radii,
            asset_id,
            fit,
        } => {
            let Some(image) = snapshot.images.get(asset_id).cloned() else {
                return;
            };
            let Some(render_image) = image.use_render_image(window, cx) else {
                return;
            };
            let bounds = template_bounds(root_screen, zoom, bounds);
            let image_bounds = gpui_image_fit(*fit).get_bounds(bounds, render_image.size(0));
            let _ = window.paint_image(
                bounds,
                image_bounds,
                template_corners(*radii, zoom),
                render_image,
                0,
                false,
            );
        }
        RenderNode::Text {
            bounds,
            text,
            font_size,
            color,
            ..
        } => {
            let size = *font_size * zoom;
            let line = cached_line(
                snapshot,
                window,
                text,
                size,
                FontWeight::NORMAL,
                color.to_color(),
            );
            let origin = point(
                px(root_screen.x + bounds.x * zoom),
                px(root_screen.y + bounds.y * zoom),
            );
            let _ = line.paint(
                origin,
                px((bounds.height * zoom).max(1.0)),
                TextAlign::Left,
                None,
                window,
                cx,
            );
            stats.text_lines += 1;
        }
    }
}

fn template_bounds(root_screen: Point, zoom: f32, bounds: &RenderBounds) -> Bounds<Pixels> {
    Bounds {
        origin: point(
            px(root_screen.x + bounds.x * zoom),
            px(root_screen.y + bounds.y * zoom),
        ),
        size: size(px(bounds.width * zoom), px(bounds.height * zoom)),
    }
}

/// CSS 的 border-radius 会按短边自动收敛；Rust 布局后的图形可能很矮（例如
/// 5px 高的进度条使用 999px 的 pill 圆角），绘制前必须收敛到短边一半。
fn tree_corners(radii: [f32; 4], bounds: &RenderBounds, zoom: f32) -> Corners<Pixels> {
    let limit = bounds.width.min(bounds.height) * 0.5;
    template_corners(radii.map(|radius| radius.min(limit)), zoom)
}

fn template_corners(radii: [f32; 4], zoom: f32) -> Corners<Pixels> {
    Corners {
        top_left: px(radii[0] * zoom),
        top_right: px(radii[1] * zoom),
        bottom_right: px(radii[2] * zoom),
        bottom_left: px(radii[3] * zoom),
    }
}

fn gpui_image_fit(fit: ImageFit) -> ObjectFit {
    match fit {
        ImageFit::Fill => ObjectFit::Fill,
        ImageFit::Contain => ObjectFit::Contain,
        ImageFit::Cover => ObjectFit::Cover,
        ImageFit::None => ObjectFit::None,
        ImageFit::ScaleDown => ObjectFit::ScaleDown,
    }
}

fn paint_port(
    window: &mut Window,
    center_x: f32,
    center_y: f32,
    radius: f32,
    border_width: f32,
    fill_color: Color,
    accent: Color,
) {
    let bounds = Bounds {
        origin: point(px(center_x - radius), px(center_y - radius)),
        size: size(px(radius * 2.0), px(radius * 2.0)),
    };
    rounded_quad(
        window,
        bounds,
        radius,
        Some(hsla(fill_color)),
        border_width,
        Some(hsla(accent)),
    );
}

fn paint_connection_preview(
    snapshot: &CanvasSnapshot,
    connection: &ConnectionPreview,
    origin: Point,
    window: &mut Window,
) {
    let theme = &snapshot.theme;
    let viewport = snapshot.viewport;
    let start = screen_point(viewport.world_to_screen(connection.start), origin);
    let end = screen_point(viewport.world_to_screen(connection.end), origin);
    let curve = flow_core::route_ports(
        connection.start,
        connection.from_side,
        connection.end,
        connection.to_side,
    );
    let control_a = screen_point(viewport.world_to_screen(curve.control_a), origin);
    let control_b = screen_point(viewport.world_to_screen(curve.control_b), origin);

    let mut builder = PathBuilder::stroke(px(2.3)).dash_array(&[px(8.0), px(5.0)]);
    builder.move_to(point(px(start.x), px(start.y)));
    builder.cubic_bezier_to(
        point(px(end.x), px(end.y)),
        point(px(control_a.x), px(control_a.y)),
        point(px(control_b.x), px(control_b.y)),
    );
    if let Ok(path) = builder.build() {
        window.paint_path(path, hsla(theme.connection_line));
    }

    // 源端口的活动圆环。
    let start_ring = 5.5;
    rounded_quad(
        window,
        Bounds {
            origin: point(px(start.x - start_ring), px(start.y - start_ring)),
            size: size(px(start_ring * 2.0), px(start_ring * 2.0)),
        },
        start_ring,
        Some(hsla(theme.port_fill)),
        2.0,
        Some(hsla(theme.connection_line)),
    );

    if let Some(target_id) = connection.target
        && let Some(target) = snapshot.scene.node(target_id)
    {
        let top_left = screen_point(viewport.world_to_screen(target.bounds.origin), origin);
        let width = target.bounds.size.width * viewport.zoom;
        let height = target.bounds.size.height * viewport.zoom;
        let halo = Bounds {
            origin: point(px(top_left.x - 5.0), px(top_left.y - 5.0)),
            size: size(px(width + 10.0), px(height + 10.0)),
        };
        rounded_quad(
            window,
            halo,
            (target.corner_radius * viewport.zoom).clamp(1.5, 28.0) + 5.0,
            Some(hsla(theme.connection_line.fade(0.07))),
            2.0,
            Some(hsla(theme.connection_line)),
        );

        let port = end;
        let port_ring = 7.0;
        rounded_quad(
            window,
            Bounds {
                origin: point(px(port.x - port_ring), px(port.y - port_ring)),
                size: size(px(port_ring * 2.0), px(port_ring * 2.0)),
            },
            port_ring,
            Some(hsla(theme.connection_line.fade(0.18))),
            2.0,
            Some(hsla(theme.connection_line)),
        );
    } else {
        let end_radius = 4.2;
        rounded_quad(
            window,
            Bounds {
                origin: point(px(end.x - end_radius), px(end.y - end_radius)),
                size: size(px(end_radius * 2.0), px(end_radius * 2.0)),
            },
            end_radius,
            Some(hsla(theme.connection_line)),
            1.5,
            Some(hsla(theme.node_fill)),
        );
    }
}

fn paint_marquee(
    snapshot: &CanvasSnapshot,
    start: Point,
    end: Point,
    origin: Point,
    window: &mut Window,
) {
    let a = screen_point(snapshot.viewport.world_to_screen(start), origin);
    let b = screen_point(snapshot.viewport.world_to_screen(end), origin);
    let left = a.x.min(b.x);
    let top = a.y.min(b.y);
    let width = (a.x - b.x).abs();
    let height = (a.y - b.y).abs();
    let bounds = Bounds {
        origin: point(px(left), px(top)),
        size: size(px(width), px(height)),
    };
    let selection = snapshot.theme.selection_box;
    rounded_quad(
        window,
        bounds,
        3.0,
        Some(hsla(selection.fade(0.10))),
        1.2,
        Some(hsla(selection)),
    );
}

fn cached_line(
    snapshot: &CanvasSnapshot,
    window: &Window,
    text: &str,
    size_px: f32,
    weight: FontWeight,
    color: Color,
) -> Rc<ShapedLine> {
    snapshot.resources.text.borrow_mut().line(
        window.text_system(),
        text,
        raster_size(size_px, 1.0),
        weight,
        color,
    )
}

fn screen_point(point_in_canvas: Point, origin: Point) -> Point {
    Point::new(point_in_canvas.x + origin.x, point_in_canvas.y + origin.y)
}

#[allow(clippy::too_many_arguments)]
fn rounded_quad(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    radius: f32,
    background: Option<Hsla>,
    border_width: f32,
    border_color: Option<Hsla>,
) {
    window.paint_quad(quad(
        bounds,
        px(radius),
        background.unwrap_or_else(transparent_black),
        px(border_width),
        border_color.unwrap_or_else(transparent_black),
        BorderStyle::Solid,
    ));
}

#[cfg(test)]
mod tests {
    use super::{
        CubicRoute, PaintResources, Point, Viewport, detail_viewport, is_horizontal_segment,
    };

    #[test]
    fn projected_detail_keeps_the_pointer_world_position() {
        let viewport = Viewport::new(-245.0, 71.0, 0.15);
        let anchor = Point::new(142.0, 98.0);
        for (dense, threshold) in [(false, 0.18), (true, 0.50)] {
            let projected = detail_viewport(viewport, anchor, dense).unwrap();
            assert_eq!(projected.zoom, threshold);
            let world = viewport.screen_to_world(anchor);
            assert!(projected.world_to_screen(world).distance_to(anchor) < 0.001);
            assert!(detail_viewport(projected, anchor, dense).is_none());
        }
    }

    #[test]
    fn only_collinear_curves_confined_to_their_endpoints_are_simplified() {
        let mut route = CubicRoute::new(
            Point::new(0.0, 1.0),
            Point::new(48.0, 1.0),
            Point::new(-12.0, 1.0),
            Point::new(36.0, 1.0),
        );
        assert!(is_horizontal_segment(&route));
        route.control_a.y = 2.0;
        assert!(!is_horizontal_segment(&route));
        route.control_a.y = 1.0;
        route.end.x = 10.0;
        route.control_b.x = -38.0;
        assert!(!is_horizontal_segment(&route));
        route.end.x = -10.0;
        route.control_b.x = -58.0;
        assert!(!is_horizontal_segment(&route));
    }

    #[test]
    fn idle_gaps_and_gesture_boundaries_do_not_count_as_frames() {
        let resources = PaintResources::new();
        assert_eq!(resources.record_interval("pan", 20.0), None);
        assert_eq!(resources.record_interval("pan", 30.0), Some((10.0, true)));
        assert_eq!(resources.record_interval("pan", 42.0), Some((12.0, false)));
        assert_eq!(resources.record_interval("zoom", 85.0), None);
        assert_eq!(resources.record_interval("zoom", 350.0), None);
        assert_eq!(resources.record_interval("zoom", 358.0), Some((8.0, true)));
        resources.begin_gesture();
        assert_eq!(resources.record_interval("zoom", 370.0), None);
        assert_eq!(resources.interaction_frames.borrow().mean_ms(), 10.0);
        assert_eq!(
            resources.frame_window(),
            (vec![10.0, 12.0, 8.0], Some(358.0))
        );
    }

    #[test]
    fn frame_window_keeps_order_and_resets_with_the_document() {
        let resources = PaintResources::new();
        for i in 1..=121 {
            resources
                .interaction_frames
                .borrow_mut()
                .push(i as f64, i as f32);
        }
        let (samples, at) = resources.frame_window();
        assert_eq!(resources.interaction_frames.borrow().mean_ms(), 61.5);
        assert_eq!(
            (samples.len(), samples[0], samples[119], at),
            (120, 2.0, 121.0, Some(121.0))
        );
        resources.drag_frames.borrow_mut().last_move.reused_nodes = 42;
        assert_eq!(resources.drag_summary().1.reused_nodes, 42);
        resources.reset_scene(Default::default());
        assert_eq!(resources.frame_window(), (vec![], None));
        assert_eq!(resources.drag_summary().1.reused_nodes, 0);
    }

    #[test]
    fn drag_intervals_count_only_moved_frames_and_keep_the_last_120() {
        let resources = PaintResources::new();
        resources.record_interval("pan", 0.0);
        resources.record_interval("pan", 12.0);
        assert_eq!(resources.drag_summary().0, (0, 0.0, 0.0));
        for i in 0..=120 {
            resources.record_interval("dragNodes", 100.0 + i as f64 * 10.0);
        }
        assert_eq!(resources.drag_summary().0, (120, 100.0, 10.0));
        for i in 1..=6 {
            resources.record_interval("dragNodes", 1300.0 + i as f64 * 30.0);
        }
        let (count, fps, p95) = resources.drag_summary().0;
        assert_eq!((count, p95), (120, 30.0));
        assert!((fps - 120000.0 / 1320.0).abs() < 0.001);
        resources.record_interval("dragNodes", 2000.0);
        assert_eq!(resources.drag_summary().0, (count, fps, p95));
        resources.start_node_drag();
        assert_eq!(resources.drag_summary().0, (0, 0.0, 0.0));
    }
}
