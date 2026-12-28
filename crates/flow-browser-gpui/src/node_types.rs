//! Web SDK 使用的节点类型注册表与请求模型。
//!
//! 注册表保存“节点类型定义”，节点实例只保存最终解析后的尺寸、文字和样式
//! 覆盖。这样修改类型定义不会意外改动已经创建的节点。

use std::collections::BTreeMap;

use flow_core::{NodeKind, NodeStyleOverride, Size};
use flow_ui_render::NodeRenderSpec;

const MIN_NODE_SIDE: f32 = 40.0;
const MAX_NODE_SIDE: f32 = 2000.0;
const MAX_NODE_ID_CHARS: usize = 64;
const MAX_BADGE_CHARS: usize = 4;
const MAX_CATEGORY_CHARS: usize = 40;

/// 新节点类型的默认定义，未提供的字段由对应基础类别补全。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeTypeDefinition {
    pub base_kind: NodeKind,
    pub ports: Option<Vec<flow_core::Port>>,
    /// 可选的自定义外观模板。模板的 DOM/CSS 和 props schema 由浏览器侧
    /// Web SDK 注册；这里只保存名称，实际绘制描述随节点实例传入。
    pub template: Option<String>,
    pub badge: Option<String>,
    pub category: Option<String>,
    pub accent: Option<u32>,
    pub tint: Option<u32>,
    pub width: f32,
    pub height: f32,
    pub default_title: Option<String>,
    pub default_detail: Option<String>,
}

impl NodeTypeDefinition {
    /// 返回某个基础类别的默认节点类型定义。
    pub fn builtin(kind: NodeKind) -> Self {
        let (default_title, default_detail) = match kind {
            NodeKind::Trigger => ("新建触发器", "设置流程何时开始"),
            NodeKind::Action => ("新建动作", "待配置"),
            NodeKind::Ai => ("新建 AI 步骤", "描述模型要完成的任务"),
            NodeKind::Logic => ("新建分支", "设置路由条件"),
            NodeKind::Output => ("新建输出", "把结果发送到某处"),
            NodeKind::Note => ("新建备注", "为团队添加上下文"),
        };
        Self {
            base_kind: kind,
            ports: None,
            template: None,
            badge: None,
            category: None,
            accent: None,
            tint: None,
            width: 236.0,
            height: 98.0,
            default_title: Some(default_title.to_owned()),
            default_detail: Some(default_detail.to_owned()),
        }
    }
}

/// 通过 Web SDK 添加节点时传入的参数。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AddNodeRequest {
    pub id: Option<String>,
    pub type_key: Option<String>,
    pub title: Option<String>,
    pub detail: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// 模板节点实例的字符串 props。
    pub props: Option<BTreeMap<String, String>>,
    pub ports: Option<Vec<flow_core::Port>>,
    /// 浏览器转换层生成的模板绘制描述。普通内置节点必须不提供它。
    pub render_spec: Option<NodeRenderSpec>,
}

/// 通过 Web SDK 更新节点时传入的局部修改。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpdateNodeRequest {
    pub title: Option<String>,
    pub detail: Option<String>,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub props: Option<BTreeMap<String, String>>,
    pub ports: Option<Vec<flow_core::Port>>,
    pub render_spec: Option<NodeRenderSpec>,
}

/// 节点类型与请求合并后的最终节点数据。
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedNode {
    pub type_key: String,
    pub template: Option<String>,
    pub kind: NodeKind,
    pub title: String,
    pub detail: String,
    pub size: Size,
    pub style: NodeStyleOverride,
}

/// SDK 为节点实例维护的别名和类型信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkNodeMeta {
    pub alias: String,
    pub type_key: String,
}

/// 节点类型名称注册表。键按字典序保存，保证导出的类型列表顺序稳定。
#[derive(Debug, Clone)]
pub struct NodeTypeRegistry {
    types: BTreeMap<String, NodeTypeDefinition>,
}

impl Default for NodeTypeRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl NodeTypeRegistry {
    /// 创建包含所有内置节点类别的注册表。
    pub fn with_builtins() -> Self {
        let mut types = BTreeMap::new();
        for kind in NodeKind::ALL {
            types.insert(
                node_kind_key(kind).to_owned(),
                NodeTypeDefinition::builtin(kind),
            );
        }
        Self { types }
    }

    /// 注册或覆盖一个节点类型。类型名不能为空，也不能包含首尾空白。
    pub fn define(&mut self, key: &str, definition: NodeTypeDefinition) -> Result<(), String> {
        validate_type_key(key)?;
        validate_definition(&definition)?;
        self.types.insert(key.to_owned(), definition);
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&NodeTypeDefinition> {
        self.types.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &NodeTypeDefinition)> {
        self.types
            .iter()
            .map(|(key, definition)| (key.as_str(), definition))
    }

    /// 把添加请求和节点类型定义合并为最终的节点数据。
    pub fn resolve(&self, request: AddNodeRequest) -> Result<ResolvedNode, String> {
        let type_key = request
            .type_key
            .unwrap_or_else(|| node_kind_key(NodeKind::Action).to_owned());
        let definition = self.get(&type_key).ok_or_else(|| {
            format!("未定义节点类型 `{type_key}`，请先调用 defineNodeType 注册该类型")
        })?;

        let width = request.width.unwrap_or(definition.width);
        let height = request.height.unwrap_or(definition.height);
        validate_side(width, "width")?;
        validate_side(height, "height")?;

        let title = request
            .title
            .unwrap_or_else(|| definition.default_title.clone().unwrap_or_default());
        if title.trim().is_empty() {
            return Err("节点标题 `title` 不能为空".to_owned());
        }
        let detail = request
            .detail
            .unwrap_or_else(|| definition.default_detail.clone().unwrap_or_default());
        let style = NodeStyleOverride {
            badge: definition.badge.clone(),
            category: definition.category.clone(),
            accent: definition.accent,
            tint: definition.tint,
        };
        Ok(ResolvedNode {
            type_key,
            template: definition.template.clone(),
            kind: definition.base_kind,
            title,
            detail,
            size: Size::new(width, height),
            style,
        })
    }
}

/// 返回节点类别对应的稳定字符串键，用于 Web SDK 的 `type`/`kind` 字段。
pub const fn node_kind_key(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Trigger => "trigger",
        NodeKind::Action => "action",
        NodeKind::Ai => "ai",
        NodeKind::Logic => "logic",
        NodeKind::Output => "output",
        NodeKind::Note => "note",
    }
}

/// 校验节点别名：非空、无空白字符、不超过 64 个字符。
pub fn validate_node_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("节点 id 不能为空".to_owned());
    }
    if id.chars().count() > MAX_NODE_ID_CHARS {
        return Err(format!("节点 id 不能超过 {MAX_NODE_ID_CHARS} 个字符"));
    }
    if id.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return Err("节点 id 不能包含空白或控制字符".to_owned());
    }
    Ok(())
}

/// 校验节点宽度或高度是否为有限正数且处于合理范围。
pub fn validate_side(value: f32, field: &str) -> Result<(), String> {
    if !value.is_finite() || value < MIN_NODE_SIDE || value > MAX_NODE_SIDE {
        return Err(format!(
            "节点尺寸 `{field}` 必须在 {MIN_NODE_SIDE} 到 {MAX_NODE_SIDE} 之间"
        ));
    }
    Ok(())
}

pub(crate) fn validate_type_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.trim() != key {
        return Err("节点类型名不能为空，也不能包含首尾空白".to_owned());
    }
    if key.chars().count() > MAX_NODE_ID_CHARS {
        return Err(format!("节点类型名不能超过 {MAX_NODE_ID_CHARS} 个字符"));
    }
    if key
        .chars()
        .any(|ch| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')))
    {
        return Err("节点类型名只能包含 ASCII 字母、数字、下划线、连字符和点".to_owned());
    }
    Ok(())
}

pub(crate) fn validate_definition(definition: &NodeTypeDefinition) -> Result<(), String> {
    if let Some(ports) = &definition.ports {
        flow_core::validate_ports(definition.base_kind, ports)?;
    }
    validate_side(definition.width, "width")?;
    validate_side(definition.height, "height")?;
    if definition.accent.is_some_and(|color| color > 0x00ff_ffff)
        || definition.tint.is_some_and(|color| color > 0x00ff_ffff)
    {
        return Err("颜色必须位于 0x000000 到 0xFFFFFF 之间".to_owned());
    }
    if let Some(badge) = &definition.badge
        && (badge.is_empty() || badge.chars().count() > MAX_BADGE_CHARS)
    {
        return Err(format!(
            "徽标 `badge` 必须包含 1 到 {MAX_BADGE_CHARS} 个字符"
        ));
    }
    if let Some(category) = &definition.category
        && (category.trim().is_empty() || category.chars().count() > MAX_CATEGORY_CHARS)
    {
        return Err(format!(
            "类别名称 `category` 必须包含 1 到 {MAX_CATEGORY_CHARS} 个字符"
        ));
    }
    if let Some(template) = &definition.template {
        validate_type_key(template)
            .map_err(|_| format!("模板名称 `{template}` 无效：不能为空、首尾空白或超过 64 个字符，且只能包含 ASCII 字母、数字、下划线、连字符和点"))?;
    }
    if definition
        .default_title
        .as_deref()
        .is_some_and(|title| title.trim().is_empty())
    {
        return Err("默认标题 `defaultTitle` 不能为空".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_cover_every_kind() {
        let registry = NodeTypeRegistry::with_builtins();
        assert_eq!(registry.iter().count(), NodeKind::ALL.len());
        let trigger = registry.get("trigger").unwrap();
        assert_eq!(trigger.base_kind, NodeKind::Trigger);
        assert_eq!(trigger.width, 236.0);
        assert_eq!(trigger.height, 98.0);
    }

    #[test]
    fn default_resolution_uses_action_defaults() {
        let registry = NodeTypeRegistry::default();
        let resolved = registry.resolve(AddNodeRequest::default()).unwrap();
        assert_eq!(resolved.type_key, "action");
        assert_eq!(resolved.kind, NodeKind::Action);
        assert_eq!(resolved.title, "新建动作");
        assert_eq!(resolved.size, Size::new(236.0, 98.0));
        assert_eq!(resolved.style, NodeStyleOverride::default());
    }

    #[test]
    fn custom_type_supplies_text_size_and_colors() {
        let mut registry = NodeTypeRegistry::default();
        registry
            .define(
                "llm",
                NodeTypeDefinition {
                    badge: Some("LLM".to_owned()),
                    category: Some("AI GENERATION".to_owned()),
                    accent: Some(0x00c026d3),
                    tint: Some(0x00fae8ff),
                    width: 260.0,
                    height: 104.0,
                    default_title: Some("New prompt".to_owned()),
                    default_detail: Some("Model and temperature".to_owned()),
                    ..NodeTypeDefinition::builtin(NodeKind::Ai)
                },
            )
            .unwrap();
        let resolved = registry
            .resolve(AddNodeRequest {
                type_key: Some("llm".to_owned()),
                title: Some("Draft reply".to_owned()),
                ..AddNodeRequest::default()
            })
            .unwrap();
        assert_eq!(resolved.kind, NodeKind::Ai);
        assert_eq!(resolved.title, "Draft reply");
        assert_eq!(resolved.detail, "Model and temperature");
        assert_eq!(resolved.size, Size::new(260.0, 104.0));
        assert_eq!(resolved.style.badge.as_deref(), Some("LLM"));
        assert_eq!(resolved.style.accent, Some(0x00c026d3));
    }

    #[test]
    fn template_type_resolves_its_template_key() {
        let mut registry = NodeTypeRegistry::default();
        registry
            .define(
                "llm",
                NodeTypeDefinition {
                    template: Some("llm-card".to_owned()),
                    width: 280.0,
                    height: 104.0,
                    ..NodeTypeDefinition::builtin(NodeKind::Ai)
                },
            )
            .unwrap();
        let resolved = registry
            .resolve(AddNodeRequest {
                type_key: Some("llm".to_owned()),
                ..AddNodeRequest::default()
            })
            .unwrap();
        assert_eq!(resolved.template.as_deref(), Some("llm-card"));
        assert_eq!(resolved.kind, NodeKind::Ai);

        let base = NodeTypeDefinition::builtin(NodeKind::Action);
        assert!(
            registry
                .define(
                    "bad-template",
                    NodeTypeDefinition {
                        template: Some("bad template".to_owned()),
                        ..base
                    },
                )
                .is_err()
        );
    }

    #[test]
    fn invalid_definitions_and_unknown_types_are_rejected() {
        let mut registry = NodeTypeRegistry::default();
        let base = NodeTypeDefinition::builtin(NodeKind::Ai);
        assert!(registry.define("", base.clone()).is_err());
        assert!(registry.define("bad key", base.clone()).is_err());
        assert!(
            registry
                .define(
                    "huge",
                    NodeTypeDefinition {
                        width: 0.0,
                        ..base.clone()
                    },
                )
                .is_err()
        );
        assert!(
            registry
                .define(
                    "colour",
                    NodeTypeDefinition {
                        accent: Some(0x0100_0000),
                        ..base.clone()
                    },
                )
                .is_err()
        );
        assert!(
            registry
                .resolve(AddNodeRequest {
                    type_key: Some("missing".to_owned()),
                    ..AddNodeRequest::default()
                })
                .is_err()
        );
    }

    #[test]
    fn node_ids_are_validated() {
        assert!(validate_node_id("web_llm").is_ok());
        assert!(validate_node_id("").is_err());
        assert!(validate_node_id("has space").is_err());
        assert!(validate_node_id(&"x".repeat(65)).is_err());
    }
}
