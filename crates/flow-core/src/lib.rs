//! 流程图库中与平台无关的核心。
//!
//! 本 crate 只包含**数据和算法**：
//!
//! * 图模型（节点、端口、边）；
//! * 持有图数据的文档；
//! * 几何运算；
//! * 边路由与连接规则；
//! * 空间查询。
//!
//! 本 crate 不得依赖渲染框架或任何宿主环境。具体而言，这里禁止引入
//! `gpui`、`web-sys`、`js-sys` 和 `wasm-bindgen`，以保证它可以在任意目标上
//! 作为纯 Rust 代码构建和测试。渲染、输入处理和手势属于抽象层
//! （`flow-ui-render`）以及具体平台实现。
//!
//! # 坐标系
//!
//! * **流程空间**：图自身的坐标系，与缩放无关。
//! * **屏幕空间**：视口中的像素坐标，由宿主产生。
//!
//! 本 crate 中的任何代码都不假设显示设备存在。

pub mod geometry;
pub mod model;
pub mod ports;
pub use ports::{Port, Direction, Side, route_ports, validate_ports};
pub mod routing;

pub use geometry::{Point, Rect, Size};
pub use model::{
    Document, Edge, EdgeId, Node, NodeId, NodeKind, NodeStyleOverride, NodeTemplateBinding,
};
pub use routing::{CubicRoute, route_horizontal};
