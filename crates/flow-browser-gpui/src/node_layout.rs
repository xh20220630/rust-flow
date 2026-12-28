use crate::text_cache::TextCache;
use flow_ui_render::{NodeRenderSpec, node_layout::LaidOutTree};
use gpui::{WindowTextSystem, px};

pub fn layout_render_tree(
    spec: &NodeRenderSpec,
    system: &WindowTextSystem,
    cache: &mut TextCache,
) -> Result<LaidOutTree, String> {
    flow_ui_render::node_layout::layout_render_tree(
        spec,
        |text, font_size, line_height, max_width, color| {
            let wrap_width = max_width.map(|value| value.max(1.0));
            let lines = cache.wrapped_lines(system, text, font_size, wrap_width, color);
            let mut width = 0.0_f32;
            let mut height = 0.0;
            for line in lines.iter() {
                // 一条逻辑行可能包含多条自动换行的视觉行。
                let size = line.size(px(line_height));
                width = width.max(size.width.as_f32());
                height += size.height.as_f32();
            }
            (width, height.max(line_height))
        },
    )
}
