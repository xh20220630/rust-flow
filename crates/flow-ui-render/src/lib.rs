//! 流程图的界面与渲染抽象层。
//!
//! 本 crate 位于纯图核心与具体宿主实现之间，负责与窗口和 GPU 无关的部分：
//!
//! * **保留式场景**：[`SceneCache`] 从文档派生有类型的节点和边视觉数据，只
//!   增量重建发生变化的条目，缓存边路由，并提供可见性查询和命中测试。
//! * **视口与选择**：React Flow 风格的 `{x, y, zoom}` 相机运算、选择状态和
//!   命中目标。
//! * **视觉令牌**：[`Theme`] 保存颜色、度量，以及语义化节点类别使用的强调色。
//! * **简单绘制契约**：[`Graphics`] 仍作为 SVG、导出和测试使用的小型即时模式
//!   绘制接口保留，但刻意不作为高性能热路径。高性能路径直接消费
//!   [`SceneCache`]，让宿主后端可以保留 GPU 资源，并避免逐图元动态分发。
//!
//! 本 crate 不了解 GPUI、DOM、GPU 或窗口。`flow-browser-gpui` 这样的具体宿主
//! crate 负责把场景转换为平台绘制调用。
//!
//! # 分层结构
//!
//! ```text
//! flow-browser-gpui   宿主适配层 + GPUI GPU 绘制后端
//!         |
//! flow-ui-render      增量场景、视口、选择、主题（本 crate）
//!         |
//! flow-core           文档、几何、路由、空间查询
//! ```

pub mod color;
pub mod graphics;
pub mod node_layout;
pub mod render_tree;
pub mod scene;
pub mod selection;
mod spatial;
pub mod template;
pub mod theme;
pub mod viewport;

pub use color::Color;
pub use graphics::Graphics;
pub use scene::{
    EdgeVisual, HitTarget, NodeContentVisual, NodeVisual, PORT_VISIBLE_MIN_ZOOM, SceneCache,
    SyncStats, allows_input, allows_output, input_port, output_port,
};
pub use selection::Selection;
pub use render_tree::{
    RENDER_TREE_VERSION, RenderAlignItems, RenderDimension, RenderDisplay, RenderFlexDirection,
    RenderJustifyContent, RenderStyle, RenderTextAlign, RenderVNode, RenderWhiteSpace,
    ResolvedDimension,
};
pub use template::{ImageFit, NodeRenderSpec, RenderBounds, RenderColor, RenderNode, RenderStroke};
pub use theme::Theme;
pub use viewport::Viewport;
