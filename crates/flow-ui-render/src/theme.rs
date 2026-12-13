//! Visual tokens for everything the framework itself draws.
//!
//! The theme deliberately covers only framework-owned chrome: the canvas
//! background, the grid, edge strokes, node frames and port dots. Node
//! *content* belongs to the application, so its typography and colours are not
//! defined here.
//!
//! Zoom is applied by the caller, so the values below are in screen pixels at
//! zoom `1.0`. A theme is plain data: an application can replace the whole
//! struct or change a single colour.

use crate::color::Color;

/// Colours and metrics used by the built-in layers.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    // ---- surfaces
    /// Canvas background.
    pub background: Color,
    /// Grid lines drawn over the background.
    pub grid_line: Color,

    // ---- edges
    pub edge: Color,
    pub edge_selected: Color,

    // ---- node frames
    pub node_fill: Color,
    pub node_border: Color,
    pub node_border_selected: Color,

    // ---- ports
    pub port_fill: Color,
    pub port_border: Color,

    // ---- overlays
    /// Rubber-band selection rectangle (used as the stroke colour).
    pub selection_box: Color,
    /// The provisional edge drawn while the user drags from a port.
    pub connection_line: Color,
    /// Same, when the connection would be rejected.
    pub connection_invalid: Color,

    // ---- metrics, in screen pixels at zoom 1.0
    /// Spacing of the background grid in flow units.
    pub grid_size: f32,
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
            background: Color::from_hex(0xf6f7f9),
            grid_line: Color::from_hex(0xe3e6ec),

            edge: Color::from_hex(0x9aa3b2),
            edge_selected: Color::from_hex(0x5b6cff),

            node_fill: Color::WHITE,
            node_border: Color::from_hex(0xd7dbe3),
            node_border_selected: Color::from_hex(0x5b6cff),

            port_fill: Color::WHITE,
            port_border: Color::from_hex(0x9aa3b2),

            selection_box: Color::from_hex(0x5b6cff),
            connection_line: Color::from_hex(0x5b6cff),
            connection_invalid: Color::from_hex(0xef4444),

            grid_size: 100.0,
            edge_width: 1.5,
            edge_selected_width: 2.5,
            node_corner_radius: 10.0,
            node_border_width: 1.0,
            port_radius: 4.0,
            arrow_size: 9.0,
        }
    }
}

impl Theme {
    /// A dark variant, same metrics as [`Theme::default`].
    pub fn dark() -> Self {
        Self {
            background: Color::from_hex(0x15171c),
            grid_line: Color::from_hex(0x23272f),

            edge: Color::from_hex(0x5d6673),
            edge_selected: Color::from_hex(0x8b9bff),

            node_fill: Color::from_hex(0x1e2228),
            node_border: Color::from_hex(0x333a44),
            node_border_selected: Color::from_hex(0x8b9bff),

            port_fill: Color::from_hex(0x1e2228),
            port_border: Color::from_hex(0x5d6673),

            selection_box: Color::from_hex(0x8b9bff),
            connection_line: Color::from_hex(0x8b9bff),
            connection_invalid: Color::from_hex(0xf87171),

            ..Self::default()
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
    }
}
