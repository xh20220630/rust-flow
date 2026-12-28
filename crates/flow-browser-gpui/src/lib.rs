//! 流程渲染器的 GPUI 宿主。
//!
//! * `canvas`：将保留式、与平台无关的 `SceneCache` 转换为 GPUI 的 GPU 绘制
//!   原语（四边形、描边三次曲线和带缓存的文字排版）。
//! * `studio`：交互式展示页面，包含视口手势、选择、压力测试和检查器界面。
//! * `demo_documents`：内置示例图。
//!
//! 可见性、边曲线、拖动语义和选择规则由 `flow-ui-render` 决定；本 crate 只负责
//! 宿主适配和表现层。

mod board;
mod canvas;
pub mod demo_documents;
mod editing;
mod node_layout;
mod node_types;
mod palette;
mod perf_time;
mod sdk_host;
mod stress_render;
mod studio;
mod text_cache;
#[cfg(target_family = "wasm")]
pub mod web_bridge;
mod wheel_zoom;

pub use board::PreviewDocument;
pub use node_layout::layout_render_tree;
pub use node_types::{
    AddNodeRequest, NodeTypeDefinition, NodeTypeRegistry, ResolvedNode, SdkNodeMeta,
    UpdateNodeRequest,
};
pub use stress_render::{StressSummary, StressTemplates};
pub use studio::FlowStudio;
pub use text_cache::TextCache;
