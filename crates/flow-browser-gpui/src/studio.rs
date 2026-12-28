//! 交互式展示页面的宿主。它持有编辑器状态，把 GPUI 输入转换为视口和文档操作，
//! 并组织围绕场景渲染器的界面外壳。

use std::{collections::HashMap, rc::Rc, sync::Arc};

use crate::{board::Board, editing::History};
use flow_core::{Direction, Document, NodeId, NodeKind, Point, Rect, Size};
use flow_ui_render::{
    HitTarget, NodeRenderSpec, PORT_VISIBLE_MIN_ZOOM, SceneCache, Selection, Theme, Viewport,
};
use gpui::prelude::*;
use gpui::{
    Context, Div, FocusHandle, FontWeight, Image, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PinchEvent, Render, ScrollDelta, ScrollEvent, Window, div, px,
    rgb,
};

use crate::canvas::{
    CanvasSnapshot, ConnectionPreview, EDGE_LOW_DETAIL_ZOOM, EDGE_SAMPLING_ZOOM, NODE_DETAIL_ZOOM,
    NODE_SUMMARY_ZOOM, PaintResources, flow_canvas,
};
use crate::demo_documents::{starter_document, stress_document};
use crate::node_types::{NodeTypeRegistry, SdkNodeMeta};
use crate::palette::hsla;
use crate::stress_render::StressTemplates;
use crate::text_cache::text_font;
use crate::wheel_zoom::WheelZoom;

const INK: u32 = 0x171a23;
const MUTED: u32 = 0x7b8397;
const FAINT: u32 = 0x9aa1b2;
const BORDER: u32 = 0xe6e8f0;
const SOFT: u32 = 0xf6f7fb;
const ACCENT: u32 = 0x5b5cf0;
const WHITE: u32 = 0xffffff;
const GREEN: u32 = 0x10a67f;

const HEADER_HEIGHT: f32 = 64.0;
const SIDEBAR_WIDTH: f32 = 304.0;
const PORT_HIT_RADIUS: f32 = 11.0;
const CONNECTION_DROP_TOLERANCE: f32 = 14.0;
const FALLBACK_CANVAS: Size = Size {
    width: 1136.0,
    height: 836.0,
};

pub(crate) enum Gesture {
    Pan {
        last_local: Point,
    },
    DragNodes {
        start_world: Point,
        anchors: Vec<(flow_core::NodeId, Point)>,
        pending_delta: Option<Point>,
    },
    Marquee {
        start_world: Point,
        current_world: Point,
    },
    Connecting {
        source: NodeId,
        port: usize,
        pointer_world: Point,
    },
}

struct Header(gpui::WeakEntity<FlowStudio>);

impl Render for Header {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0.upgrade().map_or_else(div, |studio| {
            studio.update(cx, |studio, cx| studio.render_header(cx))
        })
    }
}

/// 流程展示页的有状态 GPUI 视图。
pub struct FlowStudio {
    pub(crate) document: Document,
    pub(crate) scene: Arc<SceneCache>,
    synced_document_revision: u64,
    theme: Theme,
    pub(crate) viewport: Viewport,
    pub(crate) selection: Selection,
    pub(crate) gesture: Option<Gesture>,
    pub(crate) hovered_output_port: Option<(NodeId, usize)>,
    pub(crate) history: History,
    pub(crate) clipboard: Option<(crate::editing::Removed, u32)>,
    pub(crate) edit_version: u64,
    pub(crate) last_selection: Selection,
    pub(crate) last_viewport: Viewport,
    pub(crate) saved_board: Option<(Board, History)>,
    #[cfg(not(target_family = "wasm"))]
    file_status: Option<String>,
    pub(crate) resources: Rc<PaintResources>,
    /// 多次输入合并为一帧，松手和界面补绘不产生交互样本。
    sample_pending: Option<&'static str>,
    zoom_in_anchor: Option<Point>,
    wheel_zoom: Option<WheelZoom>,
    idle_render: Option<gpui::Task<()>>,
    label_deadline: Option<f64>,
    pub(crate) stress_mode: bool,
    pub(crate) added_counter: u32,
    pub(crate) node_types: NodeTypeRegistry,
    pub(crate) sdk_nodes: HashMap<flow_core::NodeId, SdkNodeMeta>,
    pub(crate) sdk_node_ids: HashMap<String, flow_core::NodeId>,
    pub(crate) next_sdk_node: u64,
    /// 浏览器转换层生成的模板绘制描述（派生数据，不进入 Document）。
    pub(crate) node_renders: Arc<HashMap<NodeId, Arc<NodeRenderSpec>>>,
    /// 模板绘制描述中引用的图片描述；具体解码与纹理缓存由 GPUI 资产系统完成。
    pub(crate) image_sources: Arc<HashMap<String, Arc<Image>>>,
    focus_handle: FocusHandle,
    header: Option<(bool, gpui::Entity<Header>)>,
    #[cfg(target_family = "wasm")]
    monitor: Option<Rc<crate::web_bridge::MonitorSlot>>,
    #[cfg(target_family = "wasm")]
    monitor_open: bool,
}

impl FlowStudio {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let document = starter_document();
        let theme = Theme::default();
        let mut scene = SceneCache::new();
        scene.sync(&document, &theme);
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let mut studio = Self {
            synced_document_revision: document.revision(),
            document,
            scene: Arc::new(scene),
            theme,
            viewport: Viewport::default(),
            selection: Selection::default(),
            gesture: None,
            hovered_output_port: None,
            clipboard: None,
            history: History::default(),
            edit_version: 0,
            last_selection: Selection::default(),
            last_viewport: Viewport::default(),
            saved_board: None,
            #[cfg(not(target_family = "wasm"))]
            file_status: None,
            resources: Rc::new(PaintResources::new()),
            sample_pending: None,
            zoom_in_anchor: None,
            wheel_zoom: None,
            idle_render: None,
            label_deadline: None,
            stress_mode: false,
            added_counter: 0,
            node_types: NodeTypeRegistry::default(),
            sdk_nodes: HashMap::new(),
            sdk_node_ids: HashMap::new(),
            next_sdk_node: 1,
            node_renders: Arc::new(HashMap::new()),
            image_sources: Arc::new(HashMap::new()),
            focus_handle,
            header: None,
            #[cfg(target_family = "wasm")]
            monitor: crate::web_bridge::MonitorSlot::find(),
            #[cfg(target_family = "wasm")]
            monitor_open: true,
        };
        let view = window.viewport_size();
        let window_size = Size::new(view.width.as_f32(), view.height.as_f32());
        // 首帧布局前 GPUI Web 的 viewport_size 仍是原生窗口的启动尺寸。
        #[cfg(target_family = "wasm")]
        let window_size = web_sys::window()
            .and_then(|web| {
                Some(Size::new(
                    web.inner_width().ok()?.as_f64()? as f32,
                    web.inner_height().ok()?.as_f64()? as f32,
                ))
            })
            .unwrap_or(window_size);
        let available = Size::new(
            window_size.width - SIDEBAR_WIDTH,
            window_size.height - HEADER_HEIGHT,
        );
        studio.viewport = Viewport::fit(
            studio
                .document
                .bounds()
                .unwrap_or(Rect::new(Point::ZERO, FALLBACK_CANVAS)),
            if available.width > 0.0 && available.height > 0.0 {
                available
            } else {
                FALLBACK_CANVAS
            },
            70.0,
        );
        #[cfg(target_family = "wasm")]
        crate::web_bridge::install(cx.to_async(), cx.entity());
        studio
    }

    pub(crate) fn flush_node_drag(&mut self) {
        let Some(Gesture::DragNodes {
            anchors,
            pending_delta,
            ..
        }) = &mut self.gesture
        else {
            return;
        };
        let Some(delta) = pending_delta.take() else {
            return;
        };
        for &(id, anchor) in anchors.iter() {
            self.document.move_node(id, anchor + delta);
        }
    }

    pub(crate) fn ensure_scene_synced(&mut self) {
        self.flush_node_drag();
        if self.synced_document_revision != self.document.revision() {
            self.sync_scene();
        }
    }

    fn sync_scene(&mut self) {
        let started = crate::perf_time::now_ms();
        let scene = Arc::make_mut(&mut self.scene);
        scene.sync_with_renders(&self.document, &self.theme, &self.node_renders);
        self.synced_document_revision = self.document.revision();
        self.resources
            .record_sync_time((crate::perf_time::now_ms() - started) as f32);
    }

    pub(crate) fn canvas_size(&self) -> Size {
        let metrics = self.resources.canvas_metrics();
        if metrics.width > 8.0 && metrics.height > 8.0 {
            metrics.size()
        } else {
            FALLBACK_CANVAS
        }
    }

    fn local_from_window(&self, position: gpui::Point<gpui::Pixels>) -> Point {
        let metrics = self.resources.canvas_metrics();
        let origin_x = if metrics.width > 0.0 {
            metrics.origin_x
        } else {
            0.0
        };
        let origin_y = if metrics.height > 0.0 {
            metrics.origin_y
        } else {
            HEADER_HEIGHT
        };
        Point::new(
            position.x.as_f32() - origin_x,
            position.y.as_f32() - origin_y,
        )
    }

    pub(crate) fn fit_to_content(&mut self) {
        self.wheel_zoom = None;
        self.resources.recorder.mark("fitView");
        if let Some(bounds) = self.document.bounds() {
            self.viewport = Viewport::fit(bounds.expand(8.0), self.canvas_size(), 70.0);
        }
    }

    fn zoom_by(&mut self, factor: f32, cx: &mut Context<Self>) {
        self.resources
            .recorder
            .mark(if factor > 1.0 { "zoomIn" } else { "zoomOut" });
        let canvas = self.canvas_size();
        self.zoom_at(Point::new(canvas.width * 0.5, canvas.height * 0.5), factor);
        cx.notify();
    }

    fn zoom_at(&mut self, local: Point, factor: f32) {
        self.wheel_zoom = None;
        let before = self.viewport.zoom;
        self.viewport.zoom_at(local, factor);
        self.zoom_in_anchor = (self.viewport.zoom > before).then_some(local);
    }

    fn add_step(&mut self, cx: &mut Context<Self>) {
        self.resources.recorder.mark("addNode");
        let canvas = self.canvas_size();
        let center = self
            .viewport
            .screen_to_world(Point::new(canvas.width * 0.5, canvas.height * 0.5));
        let jitter = (self.added_counter % 5) as f32 * 18.0;
        self.added_counter += 1;
        let title = format!("新步骤 {}", self.added_counter);
        let id = self.document.add_node(
            NodeKind::Action,
            title,
            "待配置",
            Point::new(center.x - 118.0 + jitter, center.y - 49.0 + jitter),
            Size::new(236.0, 98.0),
        );
        self.new_node(id);
        cx.notify();
    }

    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        self.resources.recorder.mark("deleteSelection");
        self.remove_items(
            self.selection.nodes().collect(),
            self.selection.edges().collect(),
        );
        cx.notify();
    }

    fn toggle_stress(&mut self, cx: &mut Context<Self>) {
        self.finish_drag();
        if let Some((original, history)) = self.saved_board.take() {
            self.resources.recorder.mark("demo");
            self.stress_mode = false;
            self.exchange_board(original);
            self.history = history;
        } else {
            self.resources.recorder.mark("stress");
            let document = stress_document();
            self.resources.recorder.mark("documentReady");
            let templates = StressTemplates::new(&document);
            let renders = Arc::new(templates.roots());
            self.resources.recorder.mark("templatesReady");
            self.stress_mode = true;
            let original = self.exchange_board(Board {
                document,
                templates,
                renders,
                ..Board::empty()
            });
            self.saved_board = Some((original, std::mem::take(&mut self.history)));
            self.fit_to_content();
        }
        self.changed("switch");
        cx.notify();
    }

    pub(crate) fn reset_scene(&mut self, templates: StressTemplates) {
        self.wheel_zoom = None;
        self.idle_render = None;
        self.label_deadline = None;
        self.resources.reset_scene(templates);
        self.sample_pending = None;
        self.zoom_in_anchor = None;
        self.resources.recorder.mark("resetScene");
        Arc::make_mut(&mut self.scene).clear();
        // 不同文档可能恰好具有相同修订号。
        self.sync_scene();
    }

    fn defer_label_refinement(&mut self, moving: bool, cx: &mut Context<Self>) {
        const SETTLE_MS: f64 = 36.0;
        // 只有输入延后截止时间。其他组件的重绘不能一直阻止文字恢复。
        if let Some(deadline) = &mut self.label_deadline {
            if moving {
                *deadline = crate::perf_time::now_ms() + SETTLE_MS;
            }
            return;
        }
        self.label_deadline = Some(crate::perf_time::now_ms() + SETTLE_MS);
        self.idle_render = Some(cx.spawn(async move |this, cx| {
            let mut delay = SETTLE_MS;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay.ceil() as u64))
                    .await;
                let Ok(Some(remaining)) = this.update(cx, |studio, cx| {
                    let remaining = studio.label_deadline? - crate::perf_time::now_ms();
                    if remaining > 0.0 {
                        return Some(remaining);
                    }
                    studio.label_deadline = None;
                    studio.resources.labels.borrow_mut().settle();
                    cx.notify();
                    None
                }) else {
                    break;
                };
                delay = remaining;
            }
        }));
    }

    #[cfg(not(target_family = "wasm"))]
    fn desktop_file(&mut self, save: bool, cx: &mut Context<Self>) {
        if save {
            let file = cx.prompt_for_new_path(
                &std::env::current_dir().unwrap_or_default(),
                Some("canvas.flow.json"),
            );
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(path))) = file.await {
                    let _ = this.update(cx, |studio, cx| {
                        let result = studio
                            .export_document()
                            .and_then(|text| std::fs::write(path, text).map_err(|e| e.to_string()));
                        studio.file_status =
                            Some(result.err().unwrap_or_else(|| "已保存画布".into()));
                        cx.notify();
                    });
                }
            })
            .detach();
        } else {
            let file = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("打开画布".into()),
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(paths))) = file.await
                    && let Some(path) = paths.first()
                {
                    let _ = this.update(cx, |studio, cx| {
                        let result = std::fs::read_to_string(path)
                            .map_err(|e| e.to_string())
                            .and_then(|text| studio.import_document(&text));
                        studio.file_status =
                            Some(result.err().unwrap_or_else(|| "已打开画布，可撤销".into()));
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if !matches!(key.key.as_str(), "delete" | "backspace" | "del" | "escape")
            && !(key.modifiers.control || key.modifiers.platform)
        {
            return;
        }
        self.finish_drag();
        if key.modifiers.control || key.modifiers.platform {
            match key.key.as_str() {
                "c" | "x" => {
                    self.copy_selection(key.key == "x");
                    cx.notify();
                    return;
                }
                "v" => {
                    let _ = self.paste_selection();
                    cx.notify();
                    return;
                }
                "z" | "y" => {
                    self.history_step(key.key == "y" || key.modifiers.shift);
                    cx.notify();
                    return;
                }
                #[cfg(not(target_family = "wasm"))]
                "s" | "o" => {
                    self.desktop_file(key.key == "s", cx);
                    return;
                }
                _ => {}
            }
        }
        match event.keystroke.key.as_str() {
            "delete" | "backspace" | "del" => self.delete_selection(cx),
            "escape" => {
                self.wheel_zoom = None;
                self.gesture = None;
                self.hovered_output_port = None;
                self.selection.clear();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta = match event.delta {
            ScrollDelta::Pixels(delta) => Point::new(delta.x.as_f32(), delta.y.as_f32()),
            ScrollDelta::Lines(delta) => Point::new(delta.x * 26.0, delta.y * 26.0),
        };
        if event.modifiers.control || event.modifiers.platform {
            let step = (-delta.y * 0.003).clamp(-0.35, 0.35);
            if !step.is_finite() || step == 0.0 {
                return;
            }
            let local = self.local_from_window(event.position);
            let pending = self.wheel_zoom.as_ref();
            let (previous, target) = WheelZoom::target(pending, self.viewport, step);
            self.resources.recorder.wheel_zoom(target);
            if target == previous {
                return;
            }
            if self.gesture.is_none()
                && !cx.reduce_motion()
                && WheelZoom::should_animate(pending, step)
            {
                if pending.is_none() {
                    self.resources.begin_gesture();
                }
                self.wheel_zoom = WheelZoom::retarget(
                    pending,
                    self.viewport,
                    local,
                    target,
                    crate::perf_time::now_ms(),
                );
            } else {
                self.wheel_zoom = None;
                self.zoom_in_anchor = (target > self.viewport.zoom).then_some(local);
                self.viewport.set_zoom_at(local, target);
                self.sample_pending = Some("zoom");
            }
        } else {
            self.wheel_zoom = None;
            self.sample_pending = Some("pan");
            // 与 Figma 一致，触控板或滚轮的滚动用于平移内容。
            self.viewport.pan_by(Point::new(-delta.x, -delta.y));
        }
        cx.notify();
    }

    fn on_pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        let local = self.local_from_window(event.position);
        let factor = (1.0 + event.delta).clamp(0.5, 2.0);
        let before = self.viewport.zoom;
        self.zoom_at(local, factor);
        if self.viewport.zoom != before {
            self.sample_pending = Some("zoom");
            cx.notify();
        }
    }

    fn on_pointer_down(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        shift: bool,
        button: MouseButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_drag();
        self.wheel_zoom = None;
        self.resources.begin_gesture();
        self.resources.recorder.mark("pointerDown");
        window.focus(&self.focus_handle, cx);
        self.ensure_scene_synced();
        let local = self.local_from_window(position);
        let world = self.viewport.screen_to_world(local);

        if button == MouseButton::Middle {
            self.gesture = Some(Gesture::Pan { last_local: local });
            cx.notify();
            return;
        }
        if button != MouseButton::Left {
            return;
        }

        if self.viewport.zoom >= PORT_VISIBLE_MIN_ZOOM
            && let Some((source, port)) = self.scene.port_at(
                world,
                PORT_HIT_RADIUS / self.viewport.zoom,
                Direction::Output,
                None,
            )
        {
            self.selection.select_node(source);
            self.hovered_output_port = Some((source, port));
            self.gesture = Some(Gesture::Connecting {
                source,
                port,
                pointer_world: world,
            });
            cx.notify();
            return;
        }

        match self.scene.hit_test(world, self.viewport.zoom) {
            Some(HitTarget::Node(id)) => {
                self.event("node:click", serde_json::json!({"id":self.node_alias(id)}));
                if shift {
                    self.selection.toggle_node(id);
                } else if !self.selection.contains_node(id) {
                    self.selection.select_node(id);
                }
                if self.selection.contains_node(id) {
                    self.resources.start_node_drag();
                    let anchors = self
                        .selection
                        .nodes()
                        .filter_map(|node_id| {
                            self.document
                                .node(node_id)
                                .map(|node| (node_id, node.position))
                        })
                        .collect();
                    self.gesture = Some(Gesture::DragNodes {
                        start_world: world,
                        anchors,
                        pending_delta: None,
                    });
                } else {
                    self.gesture = None;
                }
            }
            Some(HitTarget::Edge(id)) => {
                self.event("edge:click", serde_json::json!({"id":id.to_string()}));
                if shift {
                    self.selection.toggle_edge(id);
                } else {
                    self.selection.select_edge(id);
                }
                self.gesture = None;
            }
            None => {
                if shift {
                    self.gesture = Some(Gesture::Marquee {
                        start_world: world,
                        current_world: world,
                    });
                } else {
                    self.selection.clear();
                    self.gesture = Some(Gesture::Pan { last_local: local });
                }
            }
        }
        cx.notify();
    }

    fn on_pointer_move(&mut self, position: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let local = self.local_from_window(position);
        let world = self.viewport.screen_to_world(local);

        let Some(mut gesture) = self.gesture.take() else {
            let hovered = if self.viewport.zoom >= PORT_VISIBLE_MIN_ZOOM {
                self.scene.port_at(
                    world,
                    PORT_HIT_RADIUS / self.viewport.zoom,
                    Direction::Output,
                    None,
                )
            } else {
                None
            };
            if hovered != self.hovered_output_port {
                self.hovered_output_port = hovered;
                cx.notify();
            }
            return;
        };

        self.sample_pending = Some(match gesture {
            Gesture::Pan { .. } => "pan",
            Gesture::DragNodes { .. } => "dragNodes",
            Gesture::Marquee { .. } => "marquee",
            Gesture::Connecting { .. } => "connect",
        });
        match &mut gesture {
            Gesture::Pan { last_local } => {
                let delta = local - *last_local;
                *last_local = local;
                self.viewport.pan_by(delta);
            }
            Gesture::DragNodes {
                start_world,
                pending_delta,
                ..
            } => {
                // 位移相对按下时的锚点。帧内只保留最后一次，回到起点时零位移也有效。
                *pending_delta = Some(world - *start_world);
            }
            Gesture::Marquee { current_world, .. } => {
                *current_world = world;
            }
            Gesture::Connecting { pointer_world, .. } => {
                *pointer_world = world;
            }
        }
        self.gesture = Some(gesture);
        cx.notify();
    }

    fn on_pointer_up(&mut self, cx: &mut Context<Self>) {
        self.ensure_scene_synced();
        if matches!(self.gesture, Some(Gesture::DragNodes { .. })) {
            self.resources.recorder.mark("pointerUp");
            self.finish_drag();
            cx.notify();
            return;
        }
        let Some(gesture) = self.gesture.take() else {
            return;
        };
        self.resources.recorder.mark("pointerUp");
        match gesture {
            Gesture::Connecting {
                source,
                port,
                pointer_world,
            } => {
                self.hovered_output_port = None;
                if let Some((target, from, to)) = self.drop_target(source, port, pointer_world) {
                    let _ = self.connect_ports(source, target, Some(&from), Some(&to), None, true);
                }
            }
            Gesture::Marquee {
                start_world,
                current_world,
            } => {
                let start_local = self.viewport.world_to_screen(start_world);
                let end_local = self.viewport.world_to_screen(current_world);
                let screen_rect = Rect::from_points(start_local, end_local);
                if screen_rect.size.width >= 2.0 || screen_rect.size.height >= 2.0 {
                    let world_rect = Rect::from_min_max(
                        self.viewport
                            .screen_to_world(Point::new(screen_rect.min().x, screen_rect.min().y)),
                        self.viewport
                            .screen_to_world(Point::new(screen_rect.max().x, screen_rect.max().y)),
                    );
                    let hits = self.scene.nodes_in_rect(world_rect);
                    for id in hits {
                        self.selection.add_node(id);
                    }
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn marquee_overlay(&self) -> Option<(Point, Point)> {
        match &self.gesture {
            Some(Gesture::Marquee {
                start_world,
                current_world,
            }) => Some((*start_world, *current_world)),
            _ => None,
        }
    }

    fn drop_target(
        &self,
        source: NodeId,
        port: usize,
        pointer: Point,
    ) -> Option<(NodeId, String, String)> {
        let (target, index) = self.scene.port_at(
            pointer,
            CONNECTION_DROP_TOLERANCE / self.viewport.zoom,
            Direction::Input,
            Some(source),
        )?;
        let from = &self.scene.node(source)?.ports.get(port)?.id;
        let to = &self.scene.node(target)?.ports.get(index)?.id;
        self.document
            .check_connection(source, target, Some(from), Some(to))
            .ok()?;
        Some((target, from.clone(), to.clone()))
    }

    fn connection_preview(&self) -> Option<ConnectionPreview> {
        let Gesture::Connecting {
            source,
            port,
            pointer_world,
        } = self.gesture.as_ref()?
        else {
            return None;
        };
        let n = self.scene.node(*source)?;
        let from = n.ports.get(*port)?;
        let dest = self
            .drop_target(*source, *port, *pointer_world)
            .and_then(|(id, _, to)| {
                let target = self.scene.node(id)?;
                let p = target.ports.iter().find(|p| p.id == to)?;
                Some((id, p.position(target.bounds), p.side))
            });
        Some(ConnectionPreview {
            source: *source,
            start: from.position(n.bounds),
            from_side: from.side,
            to_side: dest.map_or(flow_core::Side::Left, |v| v.2),
            end: dest.map_or(*pointer_world, |v| v.1),
            target: dest.map(|v| v.0),
        })
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        let add_button = chrome_button("+  添加步骤", false)
            .id("add-step")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.add_step(cx)));
        let delete_button = chrome_button("删除", false)
            .id("delete-selection")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.delete_selection(cx)));
        let stress_button = chrome_button(
            if self.stress_mode {
                "返回画布"
            } else {
                "压力测试"
            },
            true,
        )
        .id("toggle-stress")
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.toggle_stress(cx)));

        div()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px(px(22.0))
            .bg(rgb(WHITE))
            .border_b(px(1.0))
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(13.0))
                    .child(
                        div()
                            .w(px(34.0))
                            .h(px(34.0))
                            .rounded(px(10.0))
                            .bg(rgb(ACCENT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(17.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(WHITE))
                            .child("F"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(INK))
                                    .child("Flow Studio"),
                            )
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(FAINT))
                                    .child("原生画布"),
                            ),
                    )
                    .child(div().w(px(1.0)).h(px(24.0)).bg(rgb(BORDER)).mx(px(4.0)))
                    .when(!cfg!(target_family = "wasm"), |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(13.0))
                                .text_color(rgb(MUTED))
                                .child(if self.stress_mode {
                                    "性能演练场"
                                } else {
                                    "我的画布"
                                })
                                .child(div().text_color(rgb(0xc0c5d1)).child("/"))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(INK))
                                        .child("工作流"),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .h(px(34.0))
                            .px(px(11.0))
                            .rounded(px(10.0))
                            .bg(rgb(0xf4f8f6))
                            .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(GREEN)))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0x29866d))
                                    .child("RUST 渲染器"),
                            ),
                    )
                    .child(delete_button)
                    .child(add_button)
                    .child(stress_button),
            )
    }

    fn render_zoom_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let minus = zoom_button("−")
            .id("zoom-out")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.0 / 1.2, cx)));
        let plus = zoom_button("+")
            .id("zoom-in")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.zoom_by(1.2, cx)));
        let fit = div()
            .id("fit-view")
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .h(px(30.0))
            .px(px(11.0))
            .rounded(px(7.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(INK))
            .child("适应画布")
            .on_click(cx.listener(|this, _, _, cx| {
                this.fit_to_content();
                cx.notify();
            }));

        div()
            .id("zoom-bar")
            .occlude()
            .flex()
            .items_center()
            .gap(px(1.0))
            .h(px(38.0))
            .px(px(4.0))
            .rounded(px(11.0))
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(BORDER))
            .shadow_sm()
            .child(minus)
            .child(
                div()
                    .w(px(52.0))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK))
                    .child(format!("{:.0}%", self.viewport.zoom * 100.0)),
            )
            .child(plus)
            .child(div().w(px(1.0)).h(px(18.0)).bg(rgb(BORDER)).mx(px(4.0)))
            .child(fit)
    }

    fn render_selection_section(&self) -> Div {
        if self.selection.len() == 1
            && let Some(id) = self.selection.nodes().next()
        {
            let node = self.document.node(id).expect("selected node exists");
            let visual = self.scene.node(node.id);
            let kind_label = visual
                .map(|visual| visual.category.clone())
                .unwrap_or_else(|| node.kind.label().to_owned());
            let mark = visual
                .map(|visual| visual.badge.clone())
                .unwrap_or_else(|| node.kind.mark().to_owned());
            let accent = hsla(
                visual
                    .map(|visual| visual.accent)
                    .unwrap_or_else(|| self.theme.node_accent(node.kind)),
            );
            let tint = hsla(
                visual
                    .map(|visual| visual.tint)
                    .unwrap_or_else(|| self.theme.node_tint(node.kind)),
            );
            let connections = self.document.incident_edges(node.id).len();
            return div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .child(
                            div()
                                .w(px(42.0))
                                .h(px(42.0))
                                .flex_none()
                                .rounded(px(12.0))
                                .bg(tint)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .child(mark),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK))
                                        .child(node.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent)
                                        .child(kind_label),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED))
                        .child(node.detail.clone()),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w(px(0.0)).child(property_tile(
                            "位置",
                            format!("{:.0}, {:.0}", node.position.x, node.position.y),
                        )))
                        .child(div().flex_1().min_w(px(0.0)).child(property_tile(
                            "尺寸",
                            format!("{:.0} × {:.0}", node.size.width, node.size.height),
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(property_tile("图层", node.id.to_string())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(property_tile("连线", format!("{connections} 条连接"))),
                        ),
                );
        }

        if self.selection.len() == 1
            && let Some(id) = self.selection.edges().next()
        {
            let edge = self.document.edge(id).expect("selected edge exists");
            let source = self
                .document
                .node(edge.source)
                .map(|node| node.title.clone())
                .unwrap_or_else(|| "缺少源节点".to_string());
            let target = self
                .document
                .node(edge.target)
                .map(|node| node.title.clone())
                .unwrap_or_else(|| "缺少目标节点".to_string());
            let label = edge.label.clone().unwrap_or_else(|| "无标签".to_string());
            return div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(11.0))
                        .child(
                            div()
                                .w(px(42.0))
                                .h(px(42.0))
                                .flex_none()
                                .rounded(px(12.0))
                                .bg(rgb(0xefecff))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(ACCENT))
                                .child("↗"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK))
                                        .child("贝塞尔连线"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(ACCENT))
                                        .child("连线"),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(rgb(SOFT))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(INK))
                                .child(source),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(FAINT))
                                .child("↓  三次贝塞尔 · 2 个控制点"),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(INK))
                                .child(target),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(property_tile("图层", edge.id.to_string())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(property_tile("标签", label)),
                        ),
                );
        }

        if self.selection.len() > 1 {
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(28.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK))
                        .child(format!("{}", self.selection.len())),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK))
                        .child("项已选中"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED))
                        .child("拖动任意已选节点可整体移动；按住 Shift 点击可增减选中项。"),
                );
        }

        let (title, description, badge) = if self.stress_mode {
            let node_count = self.document.nodes().len();
            (
                "性能演练场",
                format!(
                    "{node_count} 个节点（其中 {} 个使用 VNode 自定义样式）与 {} 条连线。放大到 {:.0}% 可见标题和进度，达到 {:.0}% 可查看完整自定义卡片。",
                    crate::stress_render::custom_stress_node_count(node_count),
                    self.document.edges().len(),
                    NODE_SUMMARY_ZOOM * 100.0,
                    NODE_DETAIL_ZOOM * 100.0
                ),
                "压力测试",
            )
        } else {
            (
                "客户线索接入",
                "一个处理潜在客户的小型自动化流程。每个节点都只是场景数据，渲染器从不持有业务状态。".to_owned(),
                "演示",
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(11.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(19.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(INK))
                            .child(title),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(rgb(0xf0f1ff))
                            .text_size(px(9.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ACCENT))
                            .child(badge),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED))
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(div().flex_1().child(stat_tile(
                        "节点",
                        format!("{}", self.document.nodes().len()),
                    )))
                    .child(div().flex_1().child(stat_tile(
                        "连线",
                        format!("{}", self.document.edges().len()),
                    ))),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(FAINT))
                    .child("选择一个节点或连线查看详情。"),
            )
    }

    pub(crate) fn detail_level(&self) -> &'static str {
        if self.viewport.zoom < EDGE_SAMPLING_ZOOM {
            "全景 LOD · 节点简绘 · 边抽样 1/2"
        } else if self.viewport.zoom < NODE_SUMMARY_ZOOM {
            "全景 LOD · 节点简绘 · 直线边"
        } else if self.viewport.zoom < EDGE_LOW_DETAIL_ZOOM {
            "节点标题 · 直线边"
        } else if self.viewport.zoom < NODE_DETAIL_ZOOM {
            "节点摘要"
        } else {
            "完整细节"
        }
    }

    fn render_renderer_section(&self) -> Div {
        let paint = *self.resources.last_stats.borrow();
        let (_, sync_ema) = self.resources.sync_time_ms();
        let scene = self.scene.last_sync();
        let fps = if paint.frame_interval_ms > 0.0 {
            1000.0 / paint.frame_interval_ms
        } else {
            0.0
        };
        let (status, status_color, status_bg) = if fps <= 0.0 {
            ("等待交互", 0x7b8397, 0xf1f3f8)
        } else if fps >= 45.0 {
            ("流畅", 0x0f8b6d, 0xe8f8f2)
        } else if fps >= 25.0 {
            ("略慢", 0xb7790a, 0xfff4de)
        } else {
            ("卡顿", 0xcb3f3f, 0xffebeb)
        };
        let budget_ms = 1000.0 / 60.0;
        let budget_ratio = (paint.paint_ms_ema / budget_ms).clamp(0.0, 1.0);
        let budget_color = if paint.paint_ms_ema <= budget_ms * 0.65 {
            0x10a67f
        } else if paint.paint_ms_ema <= budget_ms {
            0xe09a2f
        } else {
            0xd94c4c
        };
        let rebuilt =
            scene.nodes_rebuilt + scene.edges_rebuilt + scene.nodes_removed + scene.edges_removed;
        let reused = scene.nodes_reused + scene.edges_reused;
        let total = scene.nodes_total + scene.edges_total;
        let reuse_percent = if total > 0 {
            reused as f32 / total as f32 * 100.0
        } else {
            0.0
        };
        let level = self.detail_level();
        let fps_text = if fps > 0.0 {
            format!("{fps:.0}")
        } else {
            "—".to_owned()
        };
        let paint_ema_text = if paint.paint_ms_ema > 0.0 {
            format!("{:.1}", paint.paint_ms_ema)
        } else {
            "—".to_owned()
        };
        let breakdown_text = if paint.paint_ms_ema > 0.0 {
            format!(
                "节点 {:.1} · 连线 {:.1} · 网格 {:.1} ms",
                paint.nodes_ms, paint.edges_ms, paint.grid_ms
            )
        } else {
            "—".to_owned()
        };
        let budget_fill = (236.0 * budget_ratio).max(2.0);
        let bar_color = rgb(budget_color);
        let status_tint = rgb(status_bg);

        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_title("性能监测"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(status_tint)
                            .child(
                                div()
                                    .w(px(5.0))
                                    .h(px(5.0))
                                    .rounded_full()
                                    .bg(rgb(status_color)),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(status_color))
                                    .child(status),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(performance_tile("交互帧率", fps_text, "FPS"))
                    .child(performance_tile("绘制耗时", paint_ema_text.clone(), "ms")),
            )
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(10.0))
                    .bg(rgb(SOFT))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(INK))
                                    .child("帧预算占用"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(rgb(MUTED))
                                    .child(format!("{paint_ema_text} / {:.1} ms", budget_ms)),
                            ),
                    )
                    .child(
                        div()
                            .w(px(236.0))
                            .h(px(5.0))
                            .rounded_full()
                            .bg(rgb(0xe6ebf3))
                            .child(
                                div()
                                    .w(px(budget_fill))
                                    .h(px(5.0))
                                    .rounded_full()
                                    .bg(bar_color),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.5))
                            .text_color(rgb(FAINT))
                            .child("目标 60 FPS；拖动时实时刷新，静止后保留最后一次采样。"),
                    ),
            )
            .child(info_row("绘制拆分", breakdown_text))
            .child(info_row(
                "场景同步",
                format!("{sync_ema:.2} ms · 重建 {rebuilt} 项"),
            ))
            .child(info_row(
                "缓存复用",
                format!("{reused} / {total} · {reuse_percent:.1}%"),
            ))
            .child(info_row(
                "视口裁剪",
                format!(
                    "{} / {} 节点 · {} / {} 连线",
                    paint.visible_nodes, scene.nodes_total, paint.visible_edges, scene.edges_total
                ),
            ))
            .child(info_row(
                "绘制输出",
                format!(
                    "{} 文本行 · {} 路径对象",
                    paint.text_lines, paint.paths_built
                ),
            ))
            .child(info_row("细节级别", level.to_owned()))
    }

    #[cfg(target_family = "wasm")]
    fn render_sidebar(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(slot) = self.monitor.clone() else {
            return div()
                .flex_none()
                .w(px(SIDEBAR_WIDTH))
                .h_full()
                .child(self.render_inspector())
                .into_any_element();
        };
        let mut tabs = div()
            .flex_none()
            .flex()
            .mx(px(16.))
            .mt(px(14.))
            .mb(px(4.))
            .bg(rgb(0xf1f3f8))
            .rounded(px(10.))
            .p(px(3.))
            .gap(px(3.));
        for (name, monitor) in [("性能监测", true), ("检查器", false)] {
            let active = self.monitor_open == monitor;
            tabs = tabs.child(
                div()
                    .id(name)
                    .flex_1()
                    .h(px(31.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(active, |tab| tab.bg(rgb(WHITE)).shadow_sm())
                    .when(!active, |tab| tab.hover(|style| style.bg(rgb(0xe7eaf2))))
                    .text_color(rgb(if active { 0x4848d8 } else { 0x606980 }))
                    .cursor_pointer()
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.monitor_open != monitor {
                            this.monitor_open = monitor;
                            if !monitor && let Some(slot) = &this.monitor {
                                slot.hide();
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        let body = if self.monitor_open {
            gpui::canvas(move |bounds, _, _| slot.place(bounds), |_, _, _, _| ())
                .size_full()
                .into_any_element()
        } else {
            self.render_inspector().into_any_element()
        };
        div()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .border_l(px(1.))
            .border_color(rgb(BORDER))
            .bg(rgb(WHITE))
            .child(tabs)
            .child(div().flex_1().min_h(px(0.)).child(body))
            .into_any_element()
    }

    fn render_inspector(&self) -> impl IntoElement {
        #[cfg(target_family = "wasm")]
        let inline_stats = self.monitor.is_none();
        #[cfg(not(target_family = "wasm"))]
        let inline_stats = true;
        div()
            .id("inspector-scroll")
            .overflow_y_scroll()
            .w_full()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .p(px(22.0))
                    .bg(rgb(WHITE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(section_title("检查器"))
                            .child(div().text_size(px(10.0)).text_color(rgb(FAINT)).child(
                                if self.selection.is_empty() {
                                    "画布"
                                } else {
                                    "所选"
                                },
                            )),
                    )
                    .child(self.render_selection_section())
                    .child(div().w_full().h(px(1.0)).bg(rgb(0xedf0f5)))
                    .when(inline_stats, |panel| {
                        panel.child(self.render_renderer_section())
                    })
                    .child(
                        div()
                            .mt_auto()
                            .flex()
                            .flex_col()
                            .gap(px(9.0))
                            .p(px(13.0))
                            .rounded(px(12.0))
                            .bg(rgb(SOFT))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .child(tip_row("拖拽", "平移画布"))
                            .child(tip_row("Ctrl + 滚轮", "以指针为中心缩放"))
                            .child(tip_row("Shift + 拖拽", "框选"))
                            .child(tip_row("端口 → 节点", "拖出新连线"))
                            .child(tip_row("删除键", "删除所选")),
                    ),
            )
    }

    fn render_hud(&self, cx: &mut Context<Self>) -> Div {
        let live_badge = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .px(px(12.0))
            .rounded_full()
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(BORDER))
            .shadow_sm()
            .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(GREEN)))
            .child({
                let paint = *self.resources.last_stats.borrow();
                let fps = if paint.frame_interval_ms > 0.0 {
                    format!("  ·  {:.0} FPS", 1000.0 / paint.frame_interval_ms)
                } else {
                    String::new()
                };
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK))
                    .child(format!(
                        "实时画布  ·  {} 个节点  ·  {} 条连线{fps}",
                        self.document.nodes().len(),
                        self.document.edges().len()
                    ))
            });

        let hint = div()
            .h(px(30.0))
            .px(px(11.0))
            .flex()
            .items_center()
            .rounded(px(9.0))
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(BORDER))
            .text_size(px(10.5))
            .text_color(rgb(MUTED))
            .child("拖拽平移  ·  Ctrl / Cmd + 滚轮缩放");

        #[cfg(not(target_family = "wasm"))]
        let hint_text = self
            .file_status
            .clone()
            .unwrap_or_else(|| "Ctrl+O 打开画布  ·  Ctrl+S 保存画布".into());
        #[cfg(target_family = "wasm")]
        let hint_text = "从实心输出端口拖到空心输入端口";
        let connect_hint = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .h(px(30.0))
            .px(px(11.0))
            .rounded_full()
            .bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(BORDER))
            .shadow_sm()
            .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(ACCENT)))
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(INK))
                    .child(hint_text),
            );

        div()
            .absolute()
            .inset_0()
            .p(px(18.0))
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(live_badge)
                    .child(connect_hint),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(self.render_zoom_bar(cx))
                    .child(hint),
            )
    }
}

impl Render for FlowStudio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_scene_synced();
        if let Some(motion) = &mut self.wheel_zoom {
            let before = self.viewport.zoom;
            let finished = motion.advance(&mut self.viewport, crate::perf_time::now_ms());
            if self.viewport.zoom != before {
                self.sample_pending = Some("zoom");
                self.zoom_in_anchor = (self.viewport.zoom > before).then_some(motion.anchor);
            }
            if finished {
                self.wheel_zoom = None;
            }
        }
        self.publish_view();
        let snapshot = CanvasSnapshot {
            scene: self.scene.clone(),
            selection: self.selection.clone(),
            viewport: self.viewport,
            theme: self.theme.clone(),
            marquee: self.marquee_overlay(),
            hovered_output_port: self.hovered_output_port,
            connection: self.connection_preview(),
            resources: self.resources.clone(),
            images: self.image_sources.clone(),
            dense_lod: self.stress_mode || !self.resources.stress_templates.borrow().is_empty(),
            dragging_nodes: matches!(self.gesture, Some(Gesture::DragNodes { .. })),
            interaction: self.sample_pending.take(),
            #[cfg(target_family = "wasm")]
            inline_stats: self.monitor.is_none(),
            #[cfg(not(target_family = "wasm"))]
            inline_stats: true,
            zoom_in_anchor: self.zoom_in_anchor.take(),
        };
        let defer_labels = self.resources.labels.borrow_mut().begin_frame(
            snapshot.viewport.zoom,
            window.scale_factor(),
            snapshot.zoom_preview(),
            snapshot.interaction.is_some(),
        );
        if self.wheel_zoom.is_some() {
            window.request_animation_frame();
            self.label_deadline = None;
            self.idle_render = None;
        } else if defer_labels {
            self.defer_label_refinement(snapshot.interaction.is_some(), cx);
        } else {
            self.label_deadline = None;
            self.idle_render = if self.gesture.is_none() {
                snapshot.prepare_initial_detail(window, cx)
            } else {
                None
            };
        }

        let canvas_layer = div()
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_pointer_down(
                        event.position,
                        event.modifiers.shift,
                        MouseButton::Left,
                        window,
                        cx,
                    );
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_pointer_down(
                        event.position,
                        event.modifiers.shift,
                        MouseButton::Middle,
                        window,
                        cx,
                    );
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.on_pointer_move(event.position, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.on_pointer_up(cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.on_pointer_up(cx)),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                this.on_scroll(event, cx);
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                this.on_pinch(event, cx);
            }))
            .child(flow_canvas(snapshot, window, cx));

        let hud_layer = self.render_hud(cx);
        #[cfg(target_family = "wasm")]
        let sidebar = self.render_sidebar(cx);
        #[cfg(not(target_family = "wasm"))]
        let sidebar = div()
            .flex_none()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .border_l(px(1.))
            .border_color(rgb(BORDER))
            .child(self.render_inspector());
        if self
            .header
            .as_ref()
            .is_some_and(|(stress, _)| *stress != self.stress_mode)
        {
            self.header = None;
        }
        let (_, header) = self.header.get_or_insert_with(|| {
            let studio = cx.weak_entity();
            (self.stress_mode, cx.new(|_| Header(studio)))
        });
        let header = header.clone().cached(
            gpui::StyleRefinement::default()
                .flex_none()
                .w_full()
                .h(px(HEADER_HEIGHT)),
        );

        div()
            .id("flow-studio")
            .size_full()
            .flex()
            .flex_col()
            .font(text_font(FontWeight::NORMAL))
            .bg(rgb(WHITE))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                this.on_key_down(event, cx);
            }))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w(px(0.0))
                            .h_full()
                            .child(canvas_layer)
                            .child(hud_layer),
                    )
                    .child(sidebar),
            )
    }
}

fn chrome_button(label: &'static str, primary: bool) -> Div {
    let base = div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(34.0))
        .px(px(13.0))
        .rounded(px(9.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM);
    if primary {
        base.bg(rgb(ACCENT)).text_color(rgb(WHITE)).child(label)
    } else {
        base.bg(rgb(WHITE))
            .border_1()
            .border_color(rgb(BORDER))
            .text_color(rgb(INK))
            .child(label)
    }
}

fn zoom_button(label: &'static str) -> Div {
    div()
        .w(px(30.0))
        .h(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.0))
        .text_size(px(16.0))
        .text_color(rgb(INK))
        .child(label)
}

fn section_title(label: &'static str) -> Div {
    div()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0x8a91a3))
        .child(label)
}

fn performance_tile(label: &'static str, value: String, unit: &'static str) -> Div {
    div()
        .flex()
        .flex_1()
        .flex_col()
        .gap(px(2.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(rgb(SOFT))
        .border_1()
        .border_color(rgb(BORDER))
        .child(div().text_size(px(9.5)).text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(21.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(INK))
                        .child(value),
                )
                .child(div().text_size(px(9.5)).text_color(rgb(FAINT)).child(unit)),
        )
}

fn info_row(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .child(label),
        )
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(INK))
                .child(value),
        )
}

fn property_tile(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(10.0))
        .rounded(px(9.0))
        .bg(rgb(SOFT))
        .border_1()
        .border_color(rgb(0xeef0f5))
        .child(
            div()
                .text_size(px(8.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(FAINT))
                .child(label),
        )
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(INK))
                .child(value),
        )
}

fn stat_tile(label: &'static str, value: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .p(px(11.0))
        .rounded(px(10.0))
        .bg(rgb(SOFT))
        .border_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(FAINT))
                .child(label),
        )
        .child(
            div()
                .text_size(px(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(INK))
                .child(value),
        )
}

fn tip_row(keys: &'static str, label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(8.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0x6d7590))
                .child(keys),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(MUTED))
                .child(label),
        )
}
