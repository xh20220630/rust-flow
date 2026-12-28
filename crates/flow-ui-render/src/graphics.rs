//! 宿主平台实现的绘制接口。
//!
//! 这是抽象层与具体后端（例如 `flow-browser-gpui`）之间的契约。这里的所有
//! 坐标都位于**屏幕空间**：调用方已经应用视口变换、决定可见性并完成边路由，
//! 实现只需要把这些调用映射到平台提供的能力。
//!
//! 实现必须把这些调用视为当前帧的绘制操作，无需保留任何状态。
//!
//! # 新增方法
//!
//! 在这里新增的每个方法都必须能在所有目标平台（Canvas、原生即时模式、SVG
//! 导出）上实现。优先组合简单图形，而不是依赖平台特性。例如，虚线应该通过
//! 输出多段线来实现，而不是添加一个虚线参数。

use flow_core::{Point, Rect};

use crate::color::Color;

/// 最小化的即时模式绘制接口。
pub trait Graphics {
    /// 填充一个可选圆角的矩形。
    ///
    /// 实现应将 `radius` 限制为较短边的一半。
    fn fill_rect(&mut self, rect: Rect, radius: f32, color: Color);

    /// 描边一个可选圆角的矩形。
    fn stroke_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color);

    /// 填充一个圆。
    fn fill_circle(&mut self, center: Point, radius: f32, color: Color);

    /// 描边一个圆。
    fn stroke_circle(&mut self, center: Point, radius: f32, width: f32, color: Color);

    /// 填充一个闭合多边形。点数少于三个时不绘制。
    fn fill_polygon(&mut self, points: &[Point], color: Color);

    /// 描边一条直线段。
    fn stroke_line(&mut self, from: Point, to: Point, width: f32, color: Color);

    /// 描边一条开放折线。点数少于两个时不绘制。
    fn stroke_polyline(&mut self, points: &[Point], width: f32, color: Color);

    /// 使用两个控制点，从 `from` 到 `to` 描边一条三次贝塞尔曲线。
    ///
    /// 曲线在流程图中非常常见（每条边都是曲线），因此为它提供专门的方法，
    /// 避免强制实现方自行展平曲线。
    fn stroke_cubic(
        &mut self,
        from: Point,
        control_a: Point,
        control_b: Point,
        to: Point,
        width: f32,
        color: Color,
    );
}
