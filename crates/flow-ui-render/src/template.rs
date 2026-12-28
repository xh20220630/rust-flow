//! DOM 模板节点交给 Rust 绘制的有限绘制描述。
//!
//! 这份结构刻意不包含 HTML、CSS、DOM 或任何平台对象。浏览器侧的转换层已经
//! 完成样式求值、布局和文字断行；Rust 只校验这份纯数据，并由宿主把它映射成
//! 绘制原语。版本号让后续可以拒绝旧转换层送来的不兼容结构。

use serde::{Deserialize, Serialize};

use crate::render_tree::{RENDER_TREE_VERSION, RenderVNode};
use crate::Color;

pub const NODE_RENDER_SPEC_VERSION: u32 = 1;
const MAX_RENDER_NODES: usize = 4096;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_ASSET_ID_BYTES: usize = 128;
const MAX_COORDINATE: f32 = 100_000.0;

/// 0..=1 的 sRGB 分量和直通 alpha。与 CSS 的 `rgb()`/`rgba()` 计算值一致。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RenderColor {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl RenderColor {
    pub fn to_color(self) -> Color {
        Color::new(self.r, self.g, self.b, self.a)
    }
}

/// 相对于节点根盒子左上角的流程坐标矩形。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct RenderBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderStroke {
    pub width: f32,
    pub color: RenderColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageFit {
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

/// 一条已经由浏览器布局好的文字行。
///
/// 字体族在 v1 固定为宿主登记的 IBM Plex Sans，因此这里只保留字号、字重和颜色。
/// `bounds.y` 和 `bounds.height` 决定这一行的位置和行高；换行位置已经由浏览器
/// 决定，绘制方不得自行重新断行。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RenderNode {
    Group {
        bounds: RenderBounds,
        #[serde(default)]
        clip: bool,
        #[serde(default)]
        children: Vec<RenderNode>,
    },
    Rect {
        bounds: RenderBounds,
        #[serde(default)]
        radii: [f32; 4],
        #[serde(default)]
        fill: Option<RenderColor>,
        #[serde(default)]
        stroke: Option<RenderStroke>,
    },
    Image {
        bounds: RenderBounds,
        #[serde(default)]
        radii: [f32; 4],
        /// 宿主图片资源表中的稳定标识。浏览器转换层负责把 `src` 地址
        /// （相对、绝对 HTTP(S)、blob、data 等）解析并登记为这个资源。
        #[serde(rename = "assetId")]
        asset_id: String,
        fit: ImageFit,
    },
    Text {
        bounds: RenderBounds,
        text: String,
        #[serde(rename = "fontSize")]
        font_size: f32,
        #[serde(rename = "fontWeight", default = "default_font_weight")]
        font_weight: u16,
        color: RenderColor,
    },
}

fn default_font_weight() -> u16 {
    400
}

/// 一个模板节点实例的完整绘制输入。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeRenderSpec {
    pub version: u32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub ops: Vec<RenderNode>,
    /// version 2：React Flow 风格的声明式渲染树。布局与换行由 Rust 完成，
    /// 该字段与 version 1 的浏览器测量图元 `ops` 互斥。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<RenderVNode>,
}

impl NodeRenderSpec {
    /// 校验来自 JavaScript 的未受信任数据。返回第一条可读的错误即可；转换
    /// 错误会带出模板元素路径，但这里只负责结构不变量。
    pub fn validate(&self) -> Result<(), String> {
        if self.version != NODE_RENDER_SPEC_VERSION && self.version != RENDER_TREE_VERSION {
            return Err(format!(
                "不支持的 NodeRenderSpec 版本 `{}`，当前支持 {NODE_RENDER_SPEC_VERSION} 和 {RENDER_TREE_VERSION}",
                self.version,
            ));
        }
        validate_side(self.width, "renderSpec.width")?;
        validate_side(self.height, "renderSpec.height")?;
        if self.version == RENDER_TREE_VERSION {
            if !self.ops.is_empty() {
                return Err("version 2 的渲染描述使用 tree，不能同时携带浏览器测量的 ops".to_owned());
            }
            let Some(tree) = &self.tree else {
                return Err("version 2 的渲染描述必须提供 tree".to_owned());
            };
            return tree.validate();
        }
        if self.tree.is_some() {
            return Err("version 1 是浏览器测量图元，不能携带 tree".to_owned());
        }
        let mut count = 0;
        for node in &self.ops {
            validate_render_node(node, 0, &mut count)?;
        }
        Ok(())
    }

    /// 访问绘制描述引用的图片资源标识，供宿主确认资源已经登记。
    pub fn visit_images<'a>(&'a self, mut visit: impl FnMut(&'a str)) {
        if let Some(tree) = &self.tree {
            tree.visit_images(&mut visit);
            return;
        }
        for node in &self.ops {
            visit_render_node_images(node, &mut visit);
        }
    }
}

fn visit_render_node_images<'a>(node: &'a RenderNode, visit: &mut impl FnMut(&'a str)) {
    match node {
        RenderNode::Group { children, .. } => {
            for child in children {
                visit_render_node_images(child, visit);
            }
        }
        RenderNode::Image { asset_id, .. } => visit(asset_id),
        RenderNode::Rect { .. } | RenderNode::Text { .. } => {}
    }
}

impl RenderBounds {
    fn validate(&self, path: &str) -> Result<(), String> {
        for (name, value) in [
            ("x", self.x),
            ("y", self.y),
            ("width", self.width),
            ("height", self.height),
        ] {
            if !value.is_finite() || value.abs() > MAX_COORDINATE {
                return Err(format!("{path}.{name} 必须是有限且合理的数值"));
            }
        }
        if self.width < 0.0 || self.height < 0.0 {
            return Err(format!("{path} 的宽高不能为负数"));
        }
        Ok(())
    }
}

impl RenderColor {
    pub(crate) fn validate(self, path: &str) -> Result<(), String> {
        for (name, value) in [
            ("r", self.r),
            ("g", self.g),
            ("b", self.b),
            ("a", self.a),
        ] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(format!("{path}.{name} 必须在 0 到 1 之间"));
            }
        }
        Ok(())
    }
}

fn validate_side(value: f32, field: &str) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("{field} 必须是有限正数"));
    }
    Ok(())
}

fn validate_radii(radii: [f32; 4], bounds: &RenderBounds, path: &str) -> Result<(), String> {
    let limit = bounds.width.min(bounds.height) * 0.5;
    for (index, radius) in radii.into_iter().enumerate() {
        if !radius.is_finite() || radius < 0.0 || radius > limit.max(0.0) + 0.5 {
            return Err(format!(
                "{path}.radii[{index}] 必须是 0 到较短边一半之间的有限数值"
            ));
        }
    }
    Ok(())
}

fn validate_render_node(node: &RenderNode, depth: usize, count: &mut usize) -> Result<(), String> {
    if depth > 24 {
        return Err("NodeRenderSpec 的分组嵌套过深".to_owned());
    }
    *count += 1;
    if *count > MAX_RENDER_NODES {
        return Err(format!("NodeRenderSpec 最多包含 {MAX_RENDER_NODES} 个图元"));
    }

    match node {
        RenderNode::Group {
            bounds, children, ..
        } => {
            bounds.validate("group.bounds")?;
            for child in children {
                validate_render_node(child, depth + 1, count)?;
            }
        }
        RenderNode::Rect {
            bounds,
            radii,
            fill,
            stroke,
        } => {
            bounds.validate("rect.bounds")?;
            validate_radii(*radii, bounds, "rect")?;
            if let Some(fill) = fill {
                fill.validate("rect.fill")?;
            }
            if let Some(stroke) = stroke {
                if !stroke.width.is_finite() || stroke.width <= 0.0 || stroke.width > 500.0 {
                    return Err("rect.stroke.width 必须是 0 到 500 之间的正数".to_owned());
                }
                stroke.color.validate("rect.stroke.color")?;
            }
        }
        RenderNode::Image {
            bounds,
            radii,
            asset_id,
            ..
        } => {
            bounds.validate("image.bounds")?;
            validate_radii(*radii, bounds, "image")?;
            if asset_id.is_empty()
                || asset_id.len() > MAX_ASSET_ID_BYTES
                || asset_id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
            {
                return Err(format!(
                    "image.assetId 必须是 1 到 {MAX_ASSET_ID_BYTES} 字节、不含空白或控制字符的资源标识"
                ));
            }
        }
        RenderNode::Text {
            bounds,
            text,
            font_size,
            font_weight,
            color,
        } => {
            bounds.validate("text.bounds")?;
            if text.is_empty() || text.len() > MAX_TEXT_BYTES {
                return Err(format!("text.text 不能为空且不能超过 {MAX_TEXT_BYTES} 字节"));
            }
            if !font_size.is_finite() || *font_size <= 0.0 || *font_size > 512.0 {
                return Err("text.fontSize 必须是 0 到 512 之间的有限数值".to_owned());
            }
            if *font_weight != 400 {
                return Err("v1 只支持 font-weight: 400；其他字重需要先接入字体".to_owned());
            }
            color.validate("text.color")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_text_spec() -> NodeRenderSpec {
        NodeRenderSpec {
            version: 1,
            width: 280.0,
            height: 104.0,
            ops: vec![RenderNode::Text {
                bounds: RenderBounds {
                    x: 16.0,
                    y: 14.0,
                    width: 200.0,
                    height: 20.0,
                },
                text: "Draft reply".to_owned(),
                font_size: 14.0,
                font_weight: 400,
                color: RenderColor {
                    r: 0.1,
                    g: 0.1,
                    b: 0.1,
                    a: 1.0,
                },
            }],
            tree: None,
        }
    }

    #[test]
    fn render_spec_round_trips_through_json() {
        let spec = minimal_text_spec();
        let encoded = serde_json::to_string(&spec).unwrap();
        let decoded: NodeRenderSpec = serde_json::from_str(&encoded).unwrap();
        assert_eq!(spec, decoded);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn validation_rejects_bad_versions_colors_and_text() {
        let mut spec = minimal_text_spec();
        spec.version = 2;
        assert!(spec.validate().is_err());

        let mut spec = minimal_text_spec();
        if let RenderNode::Text { color, .. } = &mut spec.ops[0] {
            color.r = 2.0;
        }
        assert!(spec.validate().is_err());

        let mut spec = minimal_text_spec();
        if let RenderNode::Text { font_weight, .. } = &mut spec.ops[0] {
            *font_weight = 700;
        }
        assert!(spec.validate().is_err());
    }

    #[test]
    fn image_assets_are_visited_through_groups() {
        let spec = NodeRenderSpec {
            version: 1,
            width: 100.0,
            height: 100.0,
            ops: vec![RenderNode::Group {
                bounds: RenderBounds {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
                clip: false,
                children: vec![RenderNode::Image {
                    bounds: RenderBounds {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: 40.0,
                    },
                    radii: [0.0; 4],
                    asset_id: "img-0123456789abcdef".to_owned(),
                    fit: ImageFit::Cover,
                }],
            }],
            tree: None,
        };
        let mut images = Vec::new();
        spec.visit_images(|asset_id| images.push(asset_id.to_owned()));
        assert_eq!(images, ["img-0123456789abcdef"]);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn render_tree_spec_validates_nodes_and_visits_nested_assets() {
        use crate::render_tree::{
            RenderDimension, RenderDisplay, RenderFlexDirection, RenderStyle,
        };

        let style = RenderStyle {
            display: Some(RenderDisplay::Flex),
            flex_direction: Some(RenderFlexDirection::Column),
            padding: Some([12.0; 4]),
            ..RenderStyle::default()
        };
        let text_style = RenderStyle {
            font_size: Some(14.0),
            line_height: Some(20.0),
            color: Some(RenderColor {
                r: 0.1,
                g: 0.1,
                b: 0.1,
                a: 1.0,
            }),
            ..RenderStyle::default()
        };
        let image_style = RenderStyle {
            width: Some(RenderDimension::Text("100%".to_owned())),
            height: Some(RenderDimension::Pixels(40.0)),
            object_fit: Some(ImageFit::Cover),
            ..RenderStyle::default()
        };
        let spec = NodeRenderSpec {
            version: RENDER_TREE_VERSION,
            width: 200.0,
            height: 100.0,
            ops: Vec::new(),
            tree: Some(RenderVNode::Box {
                style,
                children: vec![
                    RenderVNode::Image {
                        asset_id: "img-demo".to_owned(),
                        style: image_style,
                    },
                    RenderVNode::Box {
                        style: RenderStyle::default(),
                        children: vec![RenderVNode::Text {
                            text: "Carried as a child node".to_owned(),
                            style: text_style,
                        }],
                    },
                ],
            }),
        };
        assert!(spec.validate().is_ok());
        let mut images = Vec::new();
        spec.visit_images(|asset_id| images.push(asset_id.to_owned()));
        assert_eq!(images, ["img-demo"]);
        let encoded = serde_json::to_string(&spec).unwrap();
        let decoded: NodeRenderSpec = serde_json::from_str(&encoded).unwrap();
        assert_eq!(spec, decoded);

        let mut invalid = spec.clone();
        invalid.ops.push(RenderNode::Text {
            bounds: RenderBounds::default(),
            text: "not allowed in version 2".to_owned(),
            font_size: 14.0,
            font_weight: 400,
            color: RenderColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            },
        });
        assert!(invalid.validate().is_err());
    }
}
