//! React Flow 风格渲染树的 Rust 布局。
//!
//! 两个画布共享逻辑坐标和 Flexbox 规则，文字由宿主按实际字体测量。

use crate::{
    ImageFit, NodeRenderSpec, RenderAlignItems, RenderBounds, RenderDimension, RenderDisplay,
    RenderFlexDirection, RenderJustifyContent, RenderStyle, RenderTextAlign, RenderVNode,
    RenderWhiteSpace, ResolvedDimension,
};
use taffy::{
    AlignItems, AvailableSpace, BoxSizing, Dimension, Display as TaffyDisplay, FlexDirection,
    JustifyContent, LengthPercentage, LengthPercentageAuto, Rect as TaffyRect, Size as TaffySize,
    Style as TaffyStyle, TaffyTree,
};

#[derive(Debug, Clone)]
pub enum LaidOutKind {
    Box,
    Text(String),
    Image(String),
}

#[derive(Debug, Clone)]
pub struct LaidOutItem {
    pub bounds: RenderBounds,
    pub kind: LaidOutKind,
    pub style: RenderStyle,
}

#[derive(Debug, Clone, Default)]
pub struct LaidOutTree {
    pub items: Vec<LaidOutItem>,
}

struct FlatNode<'a> {
    source: &'a RenderVNode,
    style: &'a RenderStyle,
    children: Vec<usize>,
}

fn flatten_node<'a>(node: &'a RenderVNode, out: &mut Vec<FlatNode<'a>>) -> Option<usize> {
    let style = match node {
        RenderVNode::Box { style, .. }
        | RenderVNode::Text { style, .. }
        | RenderVNode::Image { style, .. } => style,
    };
    if matches!(style.display, Some(RenderDisplay::None)) {
        return None;
    }
    let index = out.len();
    out.push(FlatNode {
        source: node,
        style,
        children: Vec::new(),
    });
    if let RenderVNode::Box { children, .. } = node {
        let child_indices = children
            .iter()
            .filter_map(|child| flatten_node(child, out))
            .collect();
        out[index].children = child_indices;
    }
    Some(index)
}

fn positive_length(dimension: Option<&RenderDimension>) -> Result<Dimension, String> {
    let Some(dimension) = dimension else {
        return Ok(Dimension::auto());
    };
    Ok(match dimension.resolve()? {
        ResolvedDimension::Auto => Dimension::auto(),
        ResolvedDimension::Pixels(value) => Dimension::length(value),
        ResolvedDimension::Percent(value) => Dimension::percent(value / 100.0),
    })
}

fn map_align_items(value: RenderAlignItems) -> AlignItems {
    match value {
        RenderAlignItems::FlexStart => AlignItems::FLEX_START,
        RenderAlignItems::Center => AlignItems::CENTER,
        RenderAlignItems::FlexEnd => AlignItems::FLEX_END,
        RenderAlignItems::Stretch => AlignItems::STRETCH,
    }
}

fn map_justify_content(value: RenderJustifyContent) -> JustifyContent {
    match value {
        RenderJustifyContent::FlexStart => JustifyContent::FLEX_START,
        RenderJustifyContent::Center => JustifyContent::CENTER,
        RenderJustifyContent::FlexEnd => JustifyContent::FLEX_END,
        RenderJustifyContent::SpaceBetween => JustifyContent::SPACE_BETWEEN,
        RenderJustifyContent::SpaceAround => JustifyContent::SPACE_AROUND,
    }
}

fn taffy_style(style: &RenderStyle, root: Option<(f32, f32)>) -> Result<TaffyStyle, String> {
    let display = style.display.unwrap_or(RenderDisplay::Block);
    let is_block = matches!(display, RenderDisplay::Block);
    let mut output = TaffyStyle {
        display: match display {
            RenderDisplay::None => TaffyDisplay::None,
            RenderDisplay::Block | RenderDisplay::Flex => TaffyDisplay::Flex,
        },
        box_sizing: BoxSizing::BorderBox,
        flex_direction: match style.flex_direction {
            Some(RenderFlexDirection::Row) => FlexDirection::Row,
            Some(RenderFlexDirection::Column) => FlexDirection::Column,
            None if is_block => FlexDirection::Column,
            None => FlexDirection::Row,
        },
        align_items: style
            .align_items
            .map(map_align_items)
            .unwrap_or(AlignItems::STRETCH),
        justify_content: style
            .justify_content
            .map(map_justify_content)
            .unwrap_or(JustifyContent::FLEX_START),
        gap: TaffySize {
            width: LengthPercentage::length(style.gap.unwrap_or(0.0)),
            height: LengthPercentage::length(style.gap.unwrap_or(0.0)),
        },
        flex_grow: style.flex_grow.unwrap_or(0.0),
        flex_shrink: style.flex_shrink.unwrap_or(1.0),
        flex_basis: positive_length(style.flex_basis.as_ref())?,
        size: TaffySize {
            width: positive_length(style.width.as_ref())?,
            height: positive_length(style.height.as_ref())?,
        },
        ..TaffyStyle::DEFAULT
    };
    if let Some(edges) = style.padding {
        output.padding = TaffyRect {
            left: LengthPercentage::length(edges[3]),
            right: LengthPercentage::length(edges[1]),
            top: LengthPercentage::length(edges[0]),
            bottom: LengthPercentage::length(edges[2]),
        };
    }
    if let Some(edges) = style.margin {
        output.margin = TaffyRect {
            left: LengthPercentageAuto::length(edges[3]),
            right: LengthPercentageAuto::length(edges[1]),
            top: LengthPercentageAuto::length(edges[0]),
            bottom: LengthPercentageAuto::length(edges[2]),
        };
    }
    if let Some(width) = style.border_width {
        output.border = TaffyRect {
            left: LengthPercentage::length(width),
            right: LengthPercentage::length(width),
            top: LengthPercentage::length(width),
            bottom: LengthPercentage::length(width),
        };
    }
    if let Some((width, height)) = root {
        output.size = TaffySize {
            width: Dimension::length(width),
            height: Dimension::length(height),
        };
    }
    Ok(output)
}

pub fn layout_render_tree(
    spec: &NodeRenderSpec,
    mut measure: impl FnMut(&str, f32, f32, Option<f32>, crate::Color) -> (f32, f32),
) -> Result<LaidOutTree, String> {
    let Some(root) = &spec.tree else {
        return Ok(LaidOutTree::default());
    };
    let mut flat = Vec::new();
    let Some(root_index) = flatten_node(root, &mut flat) else {
        return Ok(LaidOutTree::default());
    };
    if root_index != 0 {
        return Ok(LaidOutTree::default());
    }

    let mut taffy: TaffyTree<usize> = TaffyTree::with_capacity(flat.len());
    let mut ids = Vec::with_capacity(flat.len());
    for (index, node) in flat.iter().enumerate() {
        let mut style = taffy_style(
            node.style,
            (index == 0).then_some((spec.width, spec.height)),
        )?;
        // 文本节点是块级行盒子：自动宽度撑满父容器，这样 Taffy 会把父宽度
        // 作为 wrap 宽度重新测量高度，而不是先按最大内容宽度量成一行。
        if matches!(node.source, RenderVNode::Text { .. }) && node.style.width.is_none() {
            style.size.width = Dimension::percent(1.0);
        }
        let id = taffy
            .new_leaf_with_context(style, index)
            .map_err(|error| format!("无法创建布局节点：{error}"))?;
        ids.push(id);
    }
    for (index, node) in flat.iter().enumerate() {
        if !node.children.is_empty() {
            let children: Vec<_> = node.children.iter().map(|child| ids[*child]).collect();
            taffy
                .set_children(ids[index], &children)
                .map_err(|error| format!("无法连接布局节点：{error}"))?;
        }
    }
    for _pass in 0..3 {
        taffy
            .compute_layout_with_measure(
                ids[0],
                TaffySize {
                    width: AvailableSpace::Definite(spec.width),
                    height: AvailableSpace::Definite(spec.height),
                },
                |inputs, _node_id, context, style| {
                    let Some(index) = context.map(|value| *value) else {
                        return taffy::LayoutOutput::DEFAULT;
                    };
                    let node = &flat[index];
                    match node.source {
                        RenderVNode::Text { text, .. } => {
                            let (font_size, line_height, _) = text_paint_properties(node.style);
                            let nowrap = is_nowrap(node.style);
                            let color = node
                                .style
                                .color
                                .unwrap_or_else(|| crate::RenderColor {
                                    r: 0.0,
                                    g: 0.0,
                                    b: 0.0,
                                    a: 1.0,
                                })
                                .to_color();
                            taffy::compute_leaf_layout(
                                inputs,
                                style,
                                |_, _| 0.0,
                                |known_dimensions, available_space| {
                                    let max_width = if nowrap {
                                        None
                                    } else {
                                        known_dimensions.width.or(match available_space.width {
                                            AvailableSpace::Definite(width) => Some(width),
                                            AvailableSpace::MinContent => Some(0.0),
                                            AvailableSpace::MaxContent => None,
                                        })
                                    };
                                    let (width, height) =
                                        measure(text, font_size, line_height, max_width, color);
                                    TaffySize {
                                        width: known_dimensions.width.unwrap_or(width),
                                        height: known_dimensions.height.unwrap_or(height),
                                    }
                                },
                            )
                        }
                        RenderVNode::Box { .. } | RenderVNode::Image { .. } => {
                            taffy::compute_leaf_layout(
                                inputs,
                                style,
                                |_, _| 0.0,
                                |known_dimensions, _| TaffySize {
                                    width: known_dimensions.width.unwrap_or(0.0),
                                    height: known_dimensions.height.unwrap_or(0.0),
                                },
                            )
                        }
                    }
                },
            )
            .map_err(|error| format!("无法计算节点布局：{error}"))?;
        // Flex 确定宽度后，只有自动换行的文本需要按实际宽度重新测量高度。
        let mut changed = false;
        for (index, node) in flat.iter().enumerate() {
            if !matches!(node.source, RenderVNode::Text { .. })
                || node.style.width.is_some()
                || is_nowrap(node.style)
            {
                continue;
            }
            let Some(width) = taffy
                .layout(ids[index])
                .ok()
                .map(|layout| layout.size.width)
            else {
                continue;
            };
            if width <= 0.0 {
                continue;
            }
            let Some(mut style) = taffy.style(ids[index]).ok().cloned() else {
                continue;
            };
            let target = Dimension::length(width);
            if style.size.width != target {
                style.size.width = target;
                taffy
                    .set_style(ids[index], style)
                    .map_err(|error| format!("无法更新文本宽度：{error}"))?;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    fn collect(
        index: usize,
        parent_x: f32,
        parent_y: f32,
        flat: &[FlatNode<'_>],
        ids: &[taffy::NodeId],
        taffy: &TaffyTree<usize>,
        items: &mut Vec<LaidOutItem>,
    ) -> Result<(), String> {
        let layout = taffy
            .layout(ids[index])
            .map_err(|error| format!("无法读取布局结果：{error}"))?;
        let x = parent_x + layout.location.x;
        let y = parent_y + layout.location.y;
        let width = layout.size.width.max(0.0);
        let height = layout.size.height.max(0.0);
        let kind = match flat[index].source {
            RenderVNode::Box { .. } => LaidOutKind::Box,
            RenderVNode::Text { text, .. } => LaidOutKind::Text(text.clone()),
            RenderVNode::Image { asset_id, .. } => LaidOutKind::Image(asset_id.clone()),
        };
        items.push(LaidOutItem {
            bounds: RenderBounds {
                x,
                y,
                width,
                height,
            },
            kind,
            style: flat[index].style.clone(),
        });
        for &child in &flat[index].children {
            collect(child, x, y, flat, ids, taffy, items)?;
        }
        Ok(())
    }

    let mut items = Vec::with_capacity(flat.len());
    collect(0, 0.0, 0.0, &flat, &ids, &taffy, &mut items)?;
    Ok(LaidOutTree { items })
}

pub fn text_paint_properties(style: &RenderStyle) -> (f32, f32, RenderTextAlign) {
    let font_size = style.font_size.unwrap_or(14.0);
    let line_height = style.line_height.unwrap_or(font_size * 1.3);
    let align = style.text_align.unwrap_or(RenderTextAlign::Left);
    (font_size, line_height, align)
}

pub fn is_nowrap(style: &RenderStyle) -> bool {
    matches!(style.white_space, Some(RenderWhiteSpace::Nowrap))
}

pub fn default_image_fit() -> ImageFit {
    ImageFit::Fill
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RENDER_TREE_VERSION;

    #[test]
    fn flex_layout_measures_at_inner_width_and_ignores_hidden_children() {
        let spec = NodeRenderSpec {
            version: RENDER_TREE_VERSION,
            width: 200.,
            height: 120.,
            ops: Vec::new(),
            tree: Some(RenderVNode::Box {
                style: RenderStyle {
                    padding: Some([10.; 4]),
                    gap: Some(6.),
                    ..Default::default()
                },
                children: vec![
                    RenderVNode::Text {
                        text: "不可见".into(),
                        style: RenderStyle {
                            display: Some(RenderDisplay::None),
                            ..Default::default()
                        },
                    },
                    RenderVNode::Text {
                        text: "中文 and Latin".into(),
                        style: RenderStyle {
                            line_height: Some(16.),
                            ..Default::default()
                        },
                    },
                    RenderVNode::Image {
                        asset_id: "a".into(),
                        style: RenderStyle {
                            width: Some(RenderDimension::Text("50%".into())),
                            height: Some(RenderDimension::Pixels(20.)),
                            ..Default::default()
                        },
                    },
                ],
            }),
        };
        let mut widths = Vec::new();
        let layout = layout_render_tree(&spec, |text, _, line_height, width, _| {
            assert_eq!(text, "中文 and Latin");
            widths.push(width);
            (
                width.unwrap_or(240.),
                if width.is_some_and(|w| w < 240.) {
                    2. * line_height
                } else {
                    line_height
                },
            )
        })
        .unwrap();
        assert!(widths.contains(&Some(180.)));
        assert_eq!(layout.items.len(), 3);
        assert_eq!(
            layout.items[1].bounds,
            RenderBounds {
                x: 10.,
                y: 10.,
                width: 180.,
                height: 32.
            }
        );
        assert_eq!(
            layout.items[2].bounds,
            RenderBounds {
                x: 10.,
                y: 48.,
                width: 90.,
                height: 20.
            }
        );
    }
}
