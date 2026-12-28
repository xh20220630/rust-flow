//! Rust 流程图引擎。宿主管理窗口、输入与事件循环。
//!
//! `default-features = false` 只编译图模型和路由，默认的 `scene` 增加布局、
//! 视口和命中查询。`wgpu` 还提供独立渲染器及其实际使用的 wgpu 类型。
//!
//! ```
//! use flow_design::{Document, NodeKind, Point, Size};
//!
//! let mut graph = Document::new();
//! let size = Size::new(160., 64.);
//! let a = graph.add_node(NodeKind::Trigger, "Start", "", Point::ZERO, size);
//! let b = graph.add_node(NodeKind::Action, "Run", "", Point::new(240., 0.), size);
//! assert!(graph.add_edge(a, b, None).is_some());
//! ```

pub use flow_core as core;
pub use flow_core::{
    CubicRoute, Direction, Document, Edge, EdgeId, Node, NodeId, NodeKind, NodeStyleOverride,
    NodeTemplateBinding, Point, Port, Rect, Side, Size, route_horizontal, route_ports,
    validate_ports,
};

#[cfg(feature = "scene")]
pub use flow_ui_render as scene;
#[cfg(feature = "scene")]
pub use flow_ui_render::{
    Color, Graphics, HitTarget, NodeRenderSpec, RenderVNode, SceneCache, Selection, SyncStats,
    Theme, Viewport,
};

#[cfg(feature = "wgpu")]
pub use flow_render_wgpu as gpu;
#[cfg(feature = "wgpu")]
pub use flow_render_wgpu::{
    ContentSource, FlowRenderer, Frame, FrameStats, Painter, sprites, wgpu,
};
