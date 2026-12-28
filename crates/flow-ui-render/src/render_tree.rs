//! React Flow 风格的声明式节点渲染树。
//!
//! 浏览器只负责执行 `render(data)` 并把返回的树转换成这里的结构。布局、
//! 文本换行和绘制全部在 Rust 里完成；这里不包含由浏览器测量的绝对坐标。

use serde::{Deserialize, Serialize};

use crate::template::{ImageFit, RenderColor};

pub const RENDER_TREE_VERSION: u32 = 2;
const MAX_RENDER_TREE_NODES: usize = 1024;
const MAX_RENDER_TREE_DEPTH: usize = 24;
const MAX_TEXT_BYTES: usize = 16 * 1024;
const MAX_ASSET_ID_BYTES: usize = 128;
const MAX_STYLE_LENGTH: f32 = 100_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderDisplay {
    Block,
    Flex,
    None,
}

impl Default for RenderDisplay {
    fn default() -> Self {
        Self::Block
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderFlexDirection {
    Row,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderAlignItems {
    FlexStart,
    Center,
    FlexEnd,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderJustifyContent {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RenderTextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderWhiteSpace {
    Normal,
    Nowrap,
}

/// 归一化后的长度值。数字一律是逻辑像素，字符串只允许 `auto`、`Npx`、`N%`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RenderDimension {
    Pixels(f32),
    Text(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResolvedDimension {
    Auto,
    Pixels(f32),
    Percent(f32),
}

impl RenderDimension {
    pub fn resolve(&self) -> Result<ResolvedDimension, String> {
        match self {
            Self::Pixels(value) => {
                if !value.is_finite() || *value < 0.0 || *value > MAX_STYLE_LENGTH {
                    return Err("长度必须是 0 到 100000 之间的有限数值".to_owned());
                }
                Ok(ResolvedDimension::Pixels(*value))
            }
            Self::Text(text) => {
                let text = text.trim();
                if text == "auto" {
                    return Ok(ResolvedDimension::Auto);
                }
                if let Some(number) = text.strip_suffix('%') {
                    let value = number
                        .parse::<f32>()
                        .map_err(|_| format!("无法解析百分比长度 `{text}`"))?;
                    if value.is_finite() && (0.0..=MAX_STYLE_LENGTH).contains(&value) {
                        return Ok(ResolvedDimension::Percent(value));
                    }
                    return Err(format!("百分比长度 `{text}` 超出范围"));
                }
                if let Some(number) = text.strip_suffix("px") {
                    let value = number
                        .trim()
                        .parse::<f32>()
                        .map_err(|_| format!("无法解析像素长度 `{text}`"))?;
                    if value.is_finite() && (0.0..=MAX_STYLE_LENGTH).contains(&value) {
                        return Ok(ResolvedDimension::Pixels(value));
                    }
                    return Err(format!("像素长度 `{text}` 超出范围"));
                }
                Err(format!(
                    "长度 `{text}` 只能是数字 px、`100%` 或 `auto`（不接受 em/rem/vw/vh）"
                ))
            }
        }
    }
}

/// React CSSProperties 的受控子集，字段已由浏览器转换层归一化。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RenderStyle {
    pub display: Option<RenderDisplay>,
    pub flex_direction: Option<RenderFlexDirection>,
    pub align_items: Option<RenderAlignItems>,
    pub justify_content: Option<RenderJustifyContent>,
    pub gap: Option<f32>,
    pub width: Option<RenderDimension>,
    pub height: Option<RenderDimension>,
    pub flex_grow: Option<f32>,
    pub flex_shrink: Option<f32>,
    pub flex_basis: Option<RenderDimension>,
    pub padding: Option<[f32; 4]>,
    pub margin: Option<[f32; 4]>,
    pub border_width: Option<f32>,
    pub border_color: Option<RenderColor>,
    pub border_radius: Option<[f32; 4]>,
    pub background_color: Option<RenderColor>,
    pub color: Option<RenderColor>,
    pub font_size: Option<f32>,
    pub line_height: Option<f32>,
    pub text_align: Option<RenderTextAlign>,
    pub white_space: Option<RenderWhiteSpace>,
    pub object_fit: Option<ImageFit>,
}

impl RenderStyle {
    fn validate(&self, path: &str) -> Result<(), String> {
        for (name, dimension) in [
            ("width", &self.width),
            ("height", &self.height),
            ("flexBasis", &self.flex_basis),
        ] {
            if let Some(dimension) = dimension {
                dimension
                    .resolve()
                    .map_err(|error| format!("{path}.{name}: {error}"))?;
            }
        }
        if let Some(gap) = self.gap {
            validate_nonnegative(gap, 10_000.0, &format!("{path}.gap"))?;
        }
        for (name, grow) in [("flexGrow", self.flex_grow), ("flexShrink", self.flex_shrink)] {
            if let Some(value) = grow {
                validate_nonnegative(value, 10_000.0, &format!("{path}.{name}"))?;
            }
        }
        for (name, edges) in [("padding", self.padding), ("margin", self.margin)] {
            if let Some(edges) = edges {
                for (index, value) in edges.into_iter().enumerate() {
                    validate_nonnegative(value, 10_000.0, &format!("{path}.{name}[{index}]"))?;
                }
            }
        }
        if let Some(width) = self.border_width {
            validate_nonnegative(width, 500.0, &format!("{path}.borderWidth"))?;
        }
        if let Some(radii) = self.border_radius {
            for (index, radius) in radii.into_iter().enumerate() {
                validate_nonnegative(radius, 10_000.0, &format!("{path}.borderRadius[{index}]"))?;
            }
        }
        for (name, color) in [
            ("backgroundColor", self.background_color),
            ("borderColor", self.border_color),
            ("color", self.color),
        ] {
            if let Some(color) = color {
                color.validate(&format!("{path}.{name}"))?;
            }
        }
        if let Some(font_size) = self.font_size {
            if !font_size.is_finite() || !(1.0..=512.0).contains(&font_size) {
                return Err(format!("{path}.fontSize 必须在 1 到 512 之间"));
            }
        }
        if let Some(line_height) = self.line_height {
            if !line_height.is_finite() || !(1.0..=1024.0).contains(&line_height) {
                return Err(format!("{path}.lineHeight 必须在 1 到 1024 之间"));
            }
        }
        Ok(())
    }
}

fn validate_nonnegative(value: f32, max: f32, path: &str) -> Result<(), String> {
    if !value.is_finite() || value < 0.0 || value > max {
        return Err(format!("{path} 必须是 0 到 {max} 之间的有限数值"));
    }
    Ok(())
}

/// 一个 DOM 风格节点。`Box` 对应 div/span 等容器，`Text` 对应文本节点，
/// `Image` 对应 img；每个节点拥有自己的 `style` 渲染属性。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum RenderVNode {
    Box {
        #[serde(default)]
        style: RenderStyle,
        #[serde(default)]
        children: Vec<RenderVNode>,
    },
    Text {
        text: String,
        #[serde(default)]
        style: RenderStyle,
    },
    Image {
        #[serde(rename = "assetId")]
        asset_id: String,
        #[serde(default)]
        style: RenderStyle,
    },
}

impl RenderVNode {
    pub fn validate(&self) -> Result<(), String> {
        let mut count = 0;
        self.validate_node("renderTree.root", 0, &mut count)
    }

    fn validate_node(&self, path: &str, depth: usize, count: &mut usize) -> Result<(), String> {
        if depth > MAX_RENDER_TREE_DEPTH {
            return Err(format!("渲染树嵌套超过 {MAX_RENDER_TREE_DEPTH} 层"));
        }
        *count += 1;
        if *count > MAX_RENDER_TREE_NODES {
            return Err(format!("渲染树最多包含 {MAX_RENDER_TREE_NODES} 个节点"));
        }
        match self {
            Self::Box { style, children } => {
                style.validate(path)?;
                for (index, child) in children.iter().enumerate() {
                    child.validate_node(&format!("{path}.children[{index}]"), depth + 1, count)?;
                }
            }
            Self::Text { text, style } => {
                style.validate(path)?;
                if text.is_empty() || text.len() > MAX_TEXT_BYTES {
                    return Err(format!(
                        "{path}.text 不能为空且不能超过 {MAX_TEXT_BYTES} 字节"
                    ));
                }
            }
            Self::Image { asset_id, style } => {
                style.validate(path)?;
                if asset_id.is_empty()
                    || asset_id.len() > MAX_ASSET_ID_BYTES
                    || asset_id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
                {
                    return Err(format!(
                        "{path}.assetId 必须是 1 到 {MAX_ASSET_ID_BYTES} 字节、不含空白或控制字符的资源标识"
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn visit_images<'a>(&'a self, visit: &mut impl FnMut(&'a str)) {
        match self {
            Self::Box { children, .. } => {
                for child in children {
                    child.visit_images(visit);
                }
            }
            Self::Image { asset_id, .. } => visit(asset_id),
            Self::Text { .. } => {}
        }
    }
}
