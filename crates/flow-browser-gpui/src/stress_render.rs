//! 压力图的 VNode 自定义节点样例。
//!
//! 这些节点不经过 JS，而是直接构造与 Web SDK `render({ data })` 相同的
//! `NodeRenderSpec(version: 2, tree)`。这样 Rust 的压力测试同时覆盖内置卡片和
//! 自定义样式节点的布局/绘制热路径，并且不依赖浏览器或网络资源。

use std::{collections::HashMap, sync::Arc};

use flow_core::{Document, NodeId};
use flow_ui_render::{
    Color, NodeRenderSpec, RENDER_TREE_VERSION, RenderAlignItems, RenderColor, RenderDimension,
    RenderDisplay, RenderFlexDirection, RenderJustifyContent, RenderStyle, RenderVNode,
    RenderWhiteSpace,
};

const CUSTOM_MODULUS: usize = 5;

struct Palette {
    background: u32,
    border: u32,
    accent: u32,
    chip_background: u32,
    title: u32,
    detail: u32,
    track: u32,
    icon: &'static str,
    heading: &'static str,
    status: &'static str,
    tag: &'static str,
    detail_text: &'static str,
}

const PALETTES: [Palette; 6] = [
    Palette {
        background: 0xf5f0ff,
        border: 0xd8c9ff,
        accent: 0x7c3aed,
        chip_background: 0xede5ff,
        title: 0x2e1a5e,
        detail: 0x6d6091,
        track: 0xe4dbfb,
        icon: "AI",
        heading: "分析节点",
        status: "NEW",
        tag: "AI",
        detail_text: "VNode · 视觉分析",
    },
    Palette {
        background: 0xecfbf4,
        border: 0xabe8d3,
        accent: 0x0f9f7a,
        chip_background: 0xd7f5e9,
        title: 0x104b3d,
        detail: 0x567c70,
        track: 0xcdeee4,
        icon: "FN",
        heading: "执行动作",
        status: "RUN",
        tag: "RETRY",
        detail_text: "VNode · 结构化输出",
    },
    Palette {
        background: 0xfff8e7,
        border: 0xf3d99b,
        accent: 0xc47a12,
        chip_background: 0xffefc7,
        title: 0x5d410f,
        detail: 0x8a7450,
        track: 0xf6e7c3,
        icon: "IF",
        heading: "条件分支",
        status: "OK",
        tag: "ROUTE",
        detail_text: "VNode · 路由判定",
    },
    Palette {
        background: 0xedf5ff,
        border: 0xb2d4ff,
        accent: 0x2563eb,
        chip_background: 0xdbeafe,
        title: 0x183b72,
        detail: 0x5d7397,
        track: 0xd4e5fb,
        icon: "TR",
        heading: "采集输入",
        status: "LIVE",
        tag: "HTTP",
        detail_text: "VNode · 事件接入",
    },
    Palette {
        background: 0xfdf0f8,
        border: 0xf3c3dc,
        accent: 0xd0367b,
        chip_background: 0xfbe1ef,
        title: 0x6d1b45,
        detail: 0x8e5f79,
        track: 0xf5d4e5,
        icon: "OUT",
        heading: "写出结果",
        status: "SYNC",
        tag: "SINK",
        detail_text: "VNode · 输出同步",
    },
    Palette {
        background: 0xeefafd,
        border: 0xa9e1ee,
        accent: 0x0284a8,
        chip_background: 0xd7f2f9,
        title: 0x124b5d,
        detail: 0x5c7e89,
        track: 0xcdebf4,
        icon: "NT",
        heading: "上下文备注",
        status: "NOTE",
        tag: "TEXT",
        detail_text: "VNode · 上下文备注",
    },
];

pub fn is_custom_stress_node(index: usize) -> bool {
    index % CUSTOM_MODULUS != CUSTOM_MODULUS - 1
}

pub fn custom_stress_node_count(node_count: usize) -> usize {
    node_count - node_count / CUSTOM_MODULUS
}

fn progress(index: usize) -> u32 {
    55 + (index as u32 * 17) % 40
}

/// 与 VNode 卡片使用同一套变体标题，保证 Inspector 与画布一致。
pub fn stress_node_labels(index: usize) -> (String, String) {
    let palette = &PALETTES[index % PALETTES.len()];
    (
        format!("{} {:04}", palette.heading, index + 1),
        palette.detail_text.to_owned(),
    )
}

// 将压力图的编号拆成可复用的两段，最多只需排版 100 个两位数和 10 个个位数。
pub(crate) fn summary_title_parts(text: &str) -> Option<[&str; 3]> {
    let (heading, digits) = text.rsplit_once(' ')?;
    if !(3..=4).contains(&digits.len())
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || (heading != "步骤" && !PALETTES.iter().any(|p| p.heading == heading))
    {
        return None;
    }
    let (high, low) = digits.split_at(digits.len() - 2);
    Some([&text[..text.len() - digits.len()], high, low])
}

fn color(hex: u32) -> RenderColor {
    RenderColor {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

fn pixels(value: f32) -> RenderDimension {
    RenderDimension::Pixels(value)
}

fn percent(value: f32) -> RenderDimension {
    RenderDimension::Text(format!("{value}%"))
}

fn label_style(size: f32, line_height: f32, color: RenderColor) -> RenderStyle {
    RenderStyle {
        font_size: Some(size),
        line_height: Some(line_height),
        color: Some(color),
        white_space: Some(RenderWhiteSpace::Nowrap),
        ..RenderStyle::default()
    }
}

fn pill_style(background: u32, accent: u32) -> RenderStyle {
    RenderStyle {
        display: Some(RenderDisplay::Flex),
        flex_direction: Some(RenderFlexDirection::Row),
        align_items: Some(RenderAlignItems::Center),
        padding: Some([2.0, 6.0, 2.0, 6.0]),
        border_radius: Some([5.0; 4]),
        background_color: Some(color(background)),
        color: Some(color(accent)),
        ..RenderStyle::default()
    }
}

fn text(value: String, style: RenderStyle) -> RenderVNode {
    RenderVNode::Text { text: value, style }
}

fn stress_children(index: usize) -> Vec<RenderVNode> {
    let (title, detail) = stress_node_labels(index);
    let palette = &PALETTES[index % PALETTES.len()];
    let progress = progress(index);
    let accent = color(palette.accent);

    let header = RenderVNode::Box {
        style: RenderStyle {
            display: Some(RenderDisplay::Flex),
            flex_direction: Some(RenderFlexDirection::Row),
            align_items: Some(RenderAlignItems::Center),
            gap: Some(6.0),
            height: Some(pixels(20.0)),
            ..RenderStyle::default()
        },
        children: vec![
            RenderVNode::Box {
                style: RenderStyle {
                    display: Some(RenderDisplay::Flex),
                    flex_direction: Some(RenderFlexDirection::Row),
                    align_items: Some(RenderAlignItems::Center),
                    justify_content: Some(RenderJustifyContent::Center),
                    width: Some(pixels(20.0)),
                    height: Some(pixels(20.0)),
                    border_radius: Some([6.0; 4]),
                    background_color: Some(accent),
                    ..RenderStyle::default()
                },
                children: vec![text(
                    palette.icon.to_owned(),
                    label_style(8.0, 12.0, color(0xffffff)),
                )],
            },
            RenderVNode::Box {
                style: RenderStyle {
                    display: Some(RenderDisplay::Flex),
                    flex_direction: Some(RenderFlexDirection::Column),
                    flex_grow: Some(1.0),
                    flex_shrink: Some(1.0),
                    flex_basis: Some(percent(0.0)),
                    ..RenderStyle::default()
                },
                children: vec![text(title, label_style(12.0, 16.0, color(palette.title)))],
            },
            RenderVNode::Box {
                style: pill_style(palette.chip_background, palette.accent),
                children: vec![text(
                    palette.status.to_owned(),
                    label_style(8.0, 10.0, accent),
                )],
            },
        ],
    };

    let tag = |label: &str| RenderVNode::Box {
        style: pill_style(palette.chip_background, palette.accent),
        children: vec![text(label.to_owned(), label_style(8.0, 10.0, accent))],
    };
    let tag_row = RenderVNode::Box {
        style: RenderStyle {
            display: Some(RenderDisplay::Flex),
            flex_direction: Some(RenderFlexDirection::Row),
            align_items: Some(RenderAlignItems::Center),
            gap: Some(5.0),
            height: Some(pixels(14.0)),
            ..RenderStyle::default()
        },
        children: vec![tag("VNode"), tag(palette.tag)],
    };

    let footer = RenderVNode::Box {
        style: RenderStyle {
            display: Some(RenderDisplay::Flex),
            flex_direction: Some(RenderFlexDirection::Row),
            align_items: Some(RenderAlignItems::Center),
            gap: Some(6.0),
            height: Some(pixels(12.0)),
            ..RenderStyle::default()
        },
        children: vec![
            RenderVNode::Box {
                style: RenderStyle {
                    display: Some(RenderDisplay::Flex),
                    flex_direction: Some(RenderFlexDirection::Row),
                    flex_grow: Some(1.0),
                    flex_shrink: Some(1.0),
                    flex_basis: Some(percent(0.0)),
                    height: Some(pixels(4.0)),
                    border_radius: Some([2.0; 4]),
                    background_color: Some(color(palette.track)),
                    ..RenderStyle::default()
                },
                children: vec![RenderVNode::Box {
                    style: RenderStyle {
                        width: Some(percent(progress as f32)),
                        height: Some(pixels(4.0)),
                        border_radius: Some([2.0; 4]),
                        background_color: Some(accent),
                        ..RenderStyle::default()
                    },
                    children: Vec::new(),
                }],
            },
            RenderVNode::Box {
                style: RenderStyle {
                    display: Some(RenderDisplay::Flex),
                    flex_direction: Some(RenderFlexDirection::Row),
                    align_items: Some(RenderAlignItems::Center),
                    ..RenderStyle::default()
                },
                children: vec![text(format!("{progress}%"), label_style(8.0, 12.0, accent))],
            },
        ],
    };

    vec![
        header,
        text(detail, label_style(9.0, 12.0, color(palette.detail))),
        tag_row,
        footer,
    ]
}

fn stress_root(palette: &Palette) -> RenderVNode {
    RenderVNode::Box {
        style: RenderStyle {
            display: Some(RenderDisplay::Flex),
            flex_direction: Some(RenderFlexDirection::Column),
            width: Some(percent(100.0)),
            height: Some(percent(100.0)),
            padding: Some([9.0, 10.0, 9.0, 10.0]),
            gap: Some(4.0),
            background_color: Some(color(palette.background)),
            border_width: Some(1.0),
            border_color: Some(color(palette.border)),
            border_radius: Some([13.0; 4]),
            ..RenderStyle::default()
        },
        children: Vec::new(),
    }
}

/// 全景只读根样式。保留初始序号，避免删除前面的节点后标题和进度发生变化。
#[derive(Default)]
pub struct StressTemplates {
    cards: HashMap<NodeId, (usize, Arc<NodeRenderSpec>)>,
}

pub struct StressSummary {
    pub accent: Color,
    pub title: Color,
    pub detail: Color,
    pub progress: f32,
}

impl StressTemplates {
    pub fn new(document: &Document) -> Self {
        let mut roots: [Option<Arc<NodeRenderSpec>>; PALETTES.len()] = Default::default();
        let mut cards = HashMap::with_capacity(custom_stress_node_count(document.nodes().len()));
        for (index, node) in document.nodes().iter().enumerate() {
            if !is_custom_stress_node(index) {
                continue;
            }
            let variant = index % PALETTES.len();
            let root = roots[variant].get_or_insert_with(|| {
                Arc::new(NodeRenderSpec {
                    version: RENDER_TREE_VERSION,
                    width: node.size.width,
                    height: node.size.height,
                    ops: Vec::new(),
                    tree: Some(stress_root(&PALETTES[variant])),
                })
            });
            cards.insert(node.id, (index, root.clone()));
        }
        Self { cards }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn roots(&self) -> HashMap<NodeId, Arc<NodeRenderSpec>> {
        self.cards
            .iter()
            .map(|(&id, (_, root))| (id, root.clone()))
            .collect()
    }

    pub fn retain(&mut self, renders: &HashMap<NodeId, Arc<NodeRenderSpec>>) {
        self.cards
            .retain(|id, (_, root)| renders.get(id).is_some_and(|spec| Arc::ptr_eq(spec, root)));
    }

    pub(crate) fn bind(&mut self, id: NodeId, index: usize, spec: Arc<NodeRenderSpec>) {
        self.cards.insert(id, (index, spec));
    }

    pub(crate) fn restore(
        &mut self,
        id: NodeId,
        index: usize,
        size: flow_core::Size,
    ) -> Arc<NodeRenderSpec> {
        let root = Arc::new(NodeRenderSpec {
            version: RENDER_TREE_VERSION,
            width: size.width,
            height: size.height,
            ops: vec![],
            tree: Some(stress_root(&PALETTES[index % PALETTES.len()])),
        });
        self.bind(id, index, root.clone());
        root
    }

    pub(crate) fn index(&self, id: NodeId, spec: &Arc<NodeRenderSpec>) -> Option<usize> {
        let (index, root) = self.cards.get(&id)?;
        // SDK 覆盖过的模板即使节点 ID 相同，也必须使用 SDK 提供的内容。
        Arc::ptr_eq(root, spec).then_some(*index)
    }

    pub fn summary(&self, id: NodeId, spec: &Arc<NodeRenderSpec>) -> Option<StressSummary> {
        let index = self.index(id, spec)?;
        let palette = &PALETTES[index % PALETTES.len()];
        Some(StressSummary {
            accent: color(palette.accent).to_color(),
            title: color(palette.title).to_color(),
            detail: color(palette.detail).to_color(),
            progress: progress(index) as f32 / 100.0,
        })
    }

    pub fn expand(&self, id: NodeId, spec: &Arc<NodeRenderSpec>) -> Option<NodeRenderSpec> {
        let index = self.index(id, spec)?;
        let mut full = (**spec).clone();
        let RenderVNode::Box { children, .. } = full.tree.as_mut()? else {
            return None;
        };
        *children = stress_children(index);
        Some(full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_documents::stress_document;

    #[test]
    fn summary_parts_preserve_titles_and_leading_zeros() {
        for node in stress_document().nodes() {
            assert_eq!(
                summary_title_parts(&node.title).unwrap().concat(),
                node.title
            );
        }
        assert_eq!(summary_title_parts("步骤 005"), Some(["步骤 ", "0", "05"]));
        assert_eq!(summary_title_parts("自定义 1234"), None);
        assert_eq!(summary_title_parts("分析节点 新版"), None);
    }

    #[test]
    fn stress_custom_render_specs_are_numerous_and_valid() {
        let document = stress_document();
        let templates = StressTemplates::new(&document);
        let specs = templates.roots();
        assert_eq!(
            specs.len(),
            custom_stress_node_count(document.nodes().len())
        );
        assert_eq!(specs.len(), 2048);
        let mut roots = std::collections::HashSet::new();
        for (&id, spec) in &specs {
            roots.insert(Arc::as_ptr(spec));
            assert!(
                matches!(&spec.tree, Some(RenderVNode::Box { children, .. }) if children.is_empty())
            );
            let full = templates.expand(id, spec).unwrap();
            assert!(full.validate().is_ok());
            assert!(
                matches!(full.tree, Some(RenderVNode::Box { children, .. }) if children.len() == 4)
            );
        }
        assert_eq!(roots.len(), PALETTES.len());
    }

    #[test]
    fn shared_roots_preserve_card_content_and_ignore_replacements() {
        let document = stress_document();
        let mut templates = StressTemplates::new(&document);
        let mut roots = templates.roots();
        let first = document.nodes()[0].id;
        let next = document.nodes()[PALETTES.len()].id;
        assert!(Arc::ptr_eq(&roots[&first], &roots[&next]));
        let a = templates.expand(first, &roots[&first]).unwrap();
        let b = templates.expand(next, &roots[&next]).unwrap();
        assert_ne!(a.tree, b.tree);
        let summary = templates.summary(next, &roots[&next]).unwrap();
        assert_eq!(summary.progress, progress(PALETTES.len()) as f32 / 100.0);
        assert!(templates.summary(first, &Arc::new(b.clone())).is_none());
        assert!(templates.expand(first, &Arc::new(b.clone())).is_none());
        let removed = roots.remove(&first).unwrap();
        templates.retain(&roots);
        assert!(templates.expand(first, &removed).is_none());
        assert_eq!(templates.expand(next, &roots[&next]), Some(b));
    }
}
