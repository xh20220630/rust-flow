use crate::canvas::CanvasEngine;
use flow_design::{Color, Theme};
use wasm_bindgen::JsValue;
use web_sys::CanvasRenderingContext2d as Context;

fn css(color: Color) -> String {
    format!("#{:06x}", color.to_hex())
}

pub fn draw(engine: &CanvasEngine, c: &Context) -> Result<(), JsValue> {
    let size = engine.size;
    let view = engine.view;
    let d = engine.scale as f64;
    let z = d * view.zoom as f64;
    let theme = Theme::default();
    c.set_transform(d, 0., 0., d, 0., 0.)?;
    c.set_fill_style_str(&css(theme.background));
    c.fill_rect(0., 0., size.width as f64, size.height as f64);
    let mut step = theme.grid_size * view.zoom;
    while step < 12. {
        step *= 4.;
    }
    c.set_fill_style_str(&css(theme.grid_line));
    let mut x = view.x.rem_euclid(step);
    while x < size.width {
        c.fill_rect(x as f64, 0., 1., size.height as f64);
        x += step;
    }
    let mut y = view.y.rem_euclid(step);
    while y < size.height {
        c.fill_rect(0., y as f64, size.width as f64, 1.);
        y += step;
    }
    c.set_transform(z, 0., 0., z, d * view.x as f64, d * view.y as f64)?;
    c.set_text_baseline("middle");
    let area = view.world_rect(size);
    for edge in engine.scene.visible_edges(area) {
        let route = edge.route;
        let [a, b, e, f] = [route.start, route.control_a, route.control_b, route.end];
        c.set_stroke_style_str(&css(edge.color));
        c.set_line_width(edge.width as f64);
        c.begin_path();
        c.move_to(a.x as f64, a.y as f64);
        c.bezier_curve_to(
            b.x as f64, b.y as f64, e.x as f64, e.y as f64, f.x as f64, f.y as f64,
        );
        c.stroke();
        let dir = route.end_direction();
        c.begin_path();
        c.move_to(f.x as f64, f.y as f64);
        for side in [-4., 4.] {
            c.line_to(
                (f.x - dir.x * 9. + dir.y * side) as f64,
                (f.y - dir.y * 9. - dir.x * side) as f64,
            );
        }
        c.set_fill_style_str(&css(edge.color));
        c.fill();
        if let Some(label) = &edge.label
            && view.zoom > 0.52
        {
            let p = route.midpoint();
            c.set_font("500 11px system-ui, sans-serif");
            let width = c.measure_text(label)?.width();
            c.set_fill_style_str(&css(theme.edge_label_fill));
            c.fill_rect(
                p.x as f64 - width * 0.5 - 5.,
                p.y as f64 - 10.,
                width + 10.,
                20.,
            );
            c.set_fill_style_str(&css(theme.edge_label_text));
            c.fill_text(label, p.x as f64 - width * 0.5, p.y as f64)?;
        }
    }
    for node in engine.scene.visible_nodes(area) {
        let b = node.bounds;
        let (x, y, w, h) = (
            b.origin.x as f64,
            b.origin.y as f64,
            b.size.width as f64,
            b.size.height as f64,
        );
        let selected = Some(node.id) == engine.selected;
        c.begin_path();
        c.round_rect_with_f64(x, y, w, h, node.corner_radius as f64)?;
        c.set_fill_style_str(&css(node.fill));
        c.fill();
        c.set_stroke_style_str(&css(if selected {
            theme.node_border_selected
        } else {
            node.border
        }));
        c.set_line_width(if selected { 2. } else { 1. });
        c.stroke();
        if view.zoom < 0.18 {
            continue;
        }
        c.save();
        c.clip();
        let inset = if view.zoom >= 0.5 { 54. } else { 12. };
        c.set_fill_style_str(&css(theme.node_text));
        c.set_font("600 14.5px system-ui, sans-serif");
        c.fill_text(&node.title, x + inset, y + 24.)?;
        if view.zoom >= 0.32 {
            c.set_fill_style_str(&css(theme.node_muted_text));
            c.set_font("400 11.5px system-ui, sans-serif");
            c.fill_text(&node.detail, x + inset, y + 44.)?;
        }
        if view.zoom >= 0.5 {
            c.begin_path();
            c.round_rect_with_f64(x + 16., y + 16., 28., 28., 7.)?;
            c.set_fill_style_str(&css(node.tint));
            c.fill();
            c.set_fill_style_str(&css(node.accent));
            c.set_font("600 10px system-ui, sans-serif");
            c.set_text_align("center");
            c.fill_text(&node.badge, x + 30., y + 30.)?;
            c.set_text_align("left");
            c.fill_text(&node.category, x + 16., y + 79.)?;
        }
        c.restore();
    }
    Ok(())
}
