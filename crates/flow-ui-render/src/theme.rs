//! 框架自身绘制内容使用的视觉令牌。
//!
//! 主题覆盖框架负责的界面元素：画布背景、网格、边、节点边框、端口，以及语义化
//! 节点类别使用的强调色。度量单位为流程单位，在缩放比例 `1.0` 时等同于屏幕
//! 像素。

use flow_core::NodeKind;

use crate::color::Color;

/// 内置图层使用的颜色和度量。
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    // 表面颜色
    pub background: Color,
    pub grid_line: Color,
    pub grid_major: Color,

    // 边
    pub edge: Color,
    pub edge_selected: Color,
    pub edge_label_fill: Color,
    pub edge_label_text: Color,

    // 节点边框
    pub node_fill: Color,
    pub node_border: Color,
    pub node_border_selected: Color,
    pub node_text: Color,
    pub node_muted_text: Color,
    pub node_shadow: Color,
    pub node_selected_halo: Color,

    // 端口
    pub port_fill: Color,
    pub port_border: Color,

    // 覆盖层
    pub selection_box: Color,
    pub connection_line: Color,
    pub connection_invalid: Color,

    // 度量：流程单位（缩放比例为 1.0 时等同屏幕像素）
    pub grid_size: f32,
    pub grid_major_every: u32,
    pub edge_width: f32,
    pub edge_selected_width: f32,
    pub node_corner_radius: f32,
    pub node_border_width: f32,
    pub port_radius: f32,
    pub arrow_size: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::from_hex(0xf3f4f8),
            grid_line: Color::from_hex(0xdfe3ec),
            grid_major: Color::from_hex(0xcbd2e0),

            edge: Color::from_hex(0x9aa4b7),
            edge_selected: Color::from_hex(0x5b5cf0),
            edge_label_fill: Color::WHITE,
            edge_label_text: Color::from_hex(0x596175),

            node_fill: Color::WHITE,
            node_border: Color::from_hex(0xe0e4ed),
            node_border_selected: Color::from_hex(0x5b5cf0),
            node_text: Color::from_hex(0x1a1d29),
            node_muted_text: Color::from_hex(0x7b8397),
            node_shadow: Color::new(0.1, 0.14, 0.25, 0.10),
            node_selected_halo: Color::new(0.36, 0.36, 0.94, 0.16),

            port_fill: Color::WHITE,
            port_border: Color::from_hex(0xaab1c0),

            selection_box: Color::from_hex(0x5b5cf0),
            connection_line: Color::from_hex(0x5b5cf0),
            connection_invalid: Color::from_hex(0xef4444),

            grid_size: 24.0,
            grid_major_every: 4,
            edge_width: 1.6,
            edge_selected_width: 2.6,
            node_corner_radius: 16.0,
            node_border_width: 1.0,
            port_radius: 4.5,
            arrow_size: 8.5,
        }
    }
}

impl Theme {
    /// 与 [`Theme::default`] 布局度量一致的深色主题。
    pub fn dark() -> Self {
        Self {
            background: Color::from_hex(0x15171c),
            grid_line: Color::from_hex(0x23272f),
            grid_major: Color::from_hex(0x303746),

            edge: Color::from_hex(0x5d6673),
            edge_selected: Color::from_hex(0x8b9bff),
            edge_label_fill: Color::from_hex(0x222731),
            edge_label_text: Color::from_hex(0xc4ccdb),

            node_fill: Color::from_hex(0x1e2228),
            node_border: Color::from_hex(0x333a44),
            node_border_selected: Color::from_hex(0x8b9bff),
            node_text: Color::from_hex(0xf3f5fa),
            node_muted_text: Color::from_hex(0x8b95a8),
            node_shadow: Color::new(0.0, 0.0, 0.0, 0.30),
            node_selected_halo: Color::new(0.55, 0.61, 1.0, 0.20),

            port_fill: Color::from_hex(0x1e2228),
            port_border: Color::from_hex(0x5d6673),

            selection_box: Color::from_hex(0x8b9bff),
            connection_line: Color::from_hex(0x8b9bff),
            connection_invalid: Color::from_hex(0xf87171),
            ..Self::default()
        }
    }

    /// 返回语义化节点类别的强调色。
    pub fn node_accent(&self, kind: NodeKind) -> Color {
        match kind {
            NodeKind::Trigger => Color::from_hex(0x0fa77f),
            NodeKind::Action => Color::from_hex(0x4f6bed),
            NodeKind::Ai => Color::from_hex(0x9e4bd8),
            NodeKind::Logic => Color::from_hex(0xe08a16),
            NodeKind::Output => Color::from_hex(0x0e9fb3),
            NodeKind::Note => Color::from_hex(0x7a8497),
        }
    }

    /// 返回节点双字母徽标背后的柔和底色。
    pub fn node_tint(&self, kind: NodeKind) -> Color {
        match kind {
            NodeKind::Trigger => Color::from_hex(0xe5f7f0),
            NodeKind::Action => Color::from_hex(0xebefff),
            NodeKind::Ai => Color::from_hex(0xf5eafe),
            NodeKind::Logic => Color::from_hex(0xfff3df),
            NodeKind::Output => Color::from_hex(0xe6f7fa),
            NodeKind::Note => Color::from_hex(0xeef0f5),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_keeps_metrics_from_default() {
        let light = Theme::default();
        let dark = Theme::dark();
        assert_eq!(dark.grid_size, light.grid_size);
        assert_eq!(dark.edge_width, light.edge_width);
        assert_eq!(dark.port_radius, light.port_radius);
        assert_ne!(dark.background, light.background);
    }

    #[test]
    fn metrics_are_positive() {
        let theme = Theme::default();
        for value in [
            theme.grid_size,
            theme.edge_width,
            theme.edge_selected_width,
            theme.node_corner_radius,
            theme.node_border_width,
            theme.port_radius,
            theme.arrow_size,
        ] {
            assert!(value > 0.0, "metric must be positive, got {value}");
        }
        assert!(theme.grid_major_every > 0);
    }

    #[test]
    fn every_kind_has_its_own_visual_identity() {
        let theme = Theme::default();
        let accents: Vec<_> = NodeKind::ALL
            .into_iter()
            .map(|kind| {
                (
                    theme.node_accent(kind).to_hex(),
                    theme.node_tint(kind).to_hex(),
                )
            })
            .collect();
        for (index, colour) in accents.iter().enumerate() {
            assert!(!accents[..index].contains(colour));
        }
    }
}
