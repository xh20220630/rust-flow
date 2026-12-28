//! 流程后端的平台无关颜色类型与 GPUI 颜色类型之间的转换。

use flow_ui_render::Color;
use gpui::{Hsla, Rgba};

/// 将直通 alpha 的流程颜色转换为 GPUI 的 HSLA 表示。
///
/// GPUI 的 `Hsla` 在内部使用预乘 alpha，因此半透明边标签、光晕和阴影可以在
/// GPU 渲染器中正确混合。
pub fn hsla(color: Color) -> Hsla {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
    .into()
}
