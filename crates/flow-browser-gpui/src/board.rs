//! 画布文件只含数据。模板保存已校验的绘制树，导入时不加载脚本或远程资源。
use base64::{Engine as _, engine::general_purpose::STANDARD};
use flow_core::{Document, Edge, EdgeId, Node, NodeId};
use flow_ui_render::{NodeRenderSpec, Selection, Viewport};
use gpui::Image;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use crate::{
    FlowStudio, NodeTypeDefinition, NodeTypeRegistry, SdkNodeMeta,
    node_types::{validate_definition, validate_node_id, validate_side, validate_type_key},
    sdk_host::{
        MAX_IMAGE_ASSET_BYTES, detect_image_format, validate_image_asset_id,
        validate_render_assets, validate_render_dimensions, validate_template_props,
    },
    stress_render::StressTemplates,
};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileNode {
    #[serde(flatten)]
    node: Node,
    #[serde(skip_serializing_if = "Option::is_none")]
    alias: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    type_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    render_spec: Option<Arc<NodeRenderSpec>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stress_card: Option<usize>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selected {
    nodes: Vec<NodeId>,
    edges: Vec<EdgeId>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CanvasFile {
    format: String,
    version: u32,
    viewport: Viewport,
    nodes: Vec<FileNode>,
    edges: Vec<Edge>,
    #[serde(default)]
    node_types: BTreeMap<String, NodeTypeDefinition>,
    #[serde(default)]
    assets: BTreeMap<String, String>,
    #[serde(default)]
    selection: Selected,
}

/// 预览只读取已校验的图、模板和内嵌资源，不接管编辑器状态。
#[derive(Default)]
pub struct PreviewDocument {
    pub document: Document,
    pub renders: Arc<HashMap<NodeId, Arc<NodeRenderSpec>>>,
    pub images: Arc<HashMap<String, Arc<Image>>>,
    pub templates: StressTemplates,
}

impl PreviewDocument {
    pub fn parse(text: &str) -> Result<Self, String> {
        let board = Board::parse(text)?;
        Ok(Self {
            document: board.document,
            renders: board.renders,
            images: board.images,
            templates: board.templates,
        })
    }

    pub fn demo(stress: bool) -> Self {
        use crate::demo_documents::{starter_document, stress_document};
        if !stress {
            return Self {
                document: starter_document(),
                ..Default::default()
            };
        }
        let document = stress_document();
        let templates = StressTemplates::new(&document);
        Self {
            document,
            renders: Arc::new(templates.roots()),
            templates,
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub(crate) struct Board {
    pub document: Document,
    pub selection: Selection,
    pub viewport: Viewport,
    pub types: NodeTypeRegistry,
    pub nodes: HashMap<NodeId, SdkNodeMeta>,
    pub ids: HashMap<String, NodeId>,
    pub renders: Arc<HashMap<NodeId, Arc<NodeRenderSpec>>>,
    pub images: Arc<HashMap<String, Arc<Image>>>,
    pub templates: StressTemplates,
    pub added: u32,
    pub next_sdk_node: u64,
}

impl Board {
    pub fn empty() -> Self {
        Self {
            document: Document::new(),
            next_sdk_node: 1,
            ..Self::default()
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let file: CanvasFile =
            serde_json::from_str(text).map_err(|e| format!("画布文件格式错误：{e}"))?;
        if file.format != "flow-studio" || file.version != 1 {
            return Err("无法识别画布格式或版本，需要 flow-studio v1".into());
        }
        let v = file.viewport;
        if !(Viewport::MIN_ZOOM..=Viewport::MAX_ZOOM).contains(&v.zoom)
            || !v.x.is_finite()
            || !v.y.is_finite()
        {
            return Err("画布视口无效".into());
        }
        let mut board = Self::empty();
        board.viewport = v;
        for (key, definition) in file.node_types {
            board.types.define(&key, definition)?;
        }
        for (id, encoded) in file.assets {
            validate_image_asset_id(&id)?;
            if encoded.len() > MAX_IMAGE_ASSET_BYTES.div_ceil(3) * 4 {
                return Err("图片超过 32 MiB".into());
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| format!("图片 {id} 编码损坏"))?;
            if bytes.len() > MAX_IMAGE_ASSET_BYTES {
                return Err("图片超过 32 MiB".into());
            }
            let format = detect_image_format("", &bytes)?;
            Arc::make_mut(&mut board.images).insert(id, Arc::new(Image::from_bytes(format, bytes)));
        }
        let mut nodes = Vec::with_capacity(file.nodes.len());
        for entry in file.nodes {
            let n = entry.node;
            if n.title.trim().is_empty() || !n.position.x.is_finite() || !n.position.y.is_finite() {
                return Err(format!("节点 {} 的标题或坐标无效", n.id));
            }
            validate_side(n.size.width, "width")?;
            validate_side(n.size.height, "height")?;
            validate_definition(&NodeTypeDefinition {
                badge: n.style.badge.clone(),
                category: n.style.category.clone(),
                accent: n.style.accent,
                tint: n.style.tint,
                ..NodeTypeDefinition::builtin(n.kind)
            })?;
            match (entry.alias, entry.type_key) {
                (Some(alias), Some(type_key)) => {
                    validate_node_id(&alias)?;
                    if alias
                        .strip_prefix('n')
                        .is_some_and(|s| s.parse::<u64>().is_ok())
                        && alias != n.id.to_string()
                    {
                        return Err(format!("别名 {alias} 占用了内部节点 ID"));
                    }
                    if board.ids.insert(alias.clone(), n.id).is_some() {
                        return Err(format!("重复节点别名 {alias}"));
                    }
                    if board.types.get(&type_key).is_none() {
                        return Err(format!("未定义节点类型 {type_key}"));
                    }
                    board.nodes.insert(n.id, SdkNodeMeta { alias, type_key });
                }
                (None, None) => {}
                _ => return Err("alias 和 type 必须一起提供".into()),
            }
            match (&n.template, entry.render_spec, entry.stress_card) {
                (Some(t), Some(spec), None) => {
                    validate_type_key(&t.template)?;
                    validate_template_props(&t.props)?;
                    spec.validate()?;
                    validate_render_dimensions(&spec, n.size)?;
                    validate_render_assets(&spec, &board.images)?;
                    Arc::make_mut(&mut board.renders).insert(n.id, spec);
                }
                (None, None, Some(index)) if index < 2560 => {
                    let spec = board.templates.restore(n.id, index, n.size);
                    Arc::make_mut(&mut board.renders).insert(n.id, spec);
                }
                (None, None, None) => {}
                _ => return Err(format!("节点 {} 的模板和绘制内容不匹配", n.id)),
            }
            nodes.push(n);
        }
        board.document = Document::from_parts(nodes, file.edges)?;
        for id in file.selection.edges {
            if board.document.edge(id).is_none() || board.selection.contains_edge(id) {
                return Err(format!("选中连线 {id} 不存在或重复"));
            }
            board.selection.toggle_edge(id);
        }
        for id in file.selection.nodes {
            if board.document.node(id).is_none() || board.selection.contains_node(id) {
                return Err(format!("选中节点 {id} 不存在或重复"));
            }
            board.selection.add_node(id);
        }
        Ok(board)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const EXAMPLE: &str = include_str!("../../../docs/examples/branch.flow.json");

    #[test]
    fn branch_example_restores_ports_selection_and_ids() {
        let board = Board::parse(EXAMPLE).unwrap();
        assert_eq!(board.document.nodes().len(), 4);
        assert_eq!(board.document.next_node_id(), NodeId(5));
        assert_eq!(board.document.edges()[1].source_port, "yes");
        assert_eq!(board.document.edges()[2].source_port, "no");
        assert!(board.selection.contains_node(NodeId(2)));
        assert_eq!(board.viewport.zoom, 0.9);
    }

    #[test]
    fn reject_broken_references_and_unsupported_files() {
        let mut unknown: Value = serde_json::from_str(EXAMPLE).unwrap();
        unknown["nodes"][0]["unrecognized"] = json!(1);
        assert!(Board::parse(&unknown.to_string()).is_err());
        for (path, invalid) in [
            ("/version", json!(2)),
            ("/viewport/zoom", json!(0.0)),
            ("/nodes/0/id", json!(2)),
            ("/nodes/0/ports/0/direction", json!("input")),
            ("/edges/1/sourcePort", json!("out")),
            ("/edges/1/target", json!(8)),
            ("/selection/nodes/0", json!(7)),
            ("/assets", json!({"img":"bad data"})),
        ] {
            let mut value: Value = serde_json::from_str(EXAMPLE).unwrap();
            *value.pointer_mut(path).unwrap() = invalid;
            assert!(Board::parse(&value.to_string()).is_err(), "{path}");
        }
    }
}

impl FlowStudio {
    /// 交换整张画布仅用于打开文件、清空和进入临时演练场。日常编辑只记录受影响的条目。
    pub(crate) fn exchange_board(&mut self, mut other: Board) -> Board {
        use std::mem::swap;
        swap(&mut other.document, &mut self.document);
        swap(&mut other.selection, &mut self.selection);
        swap(&mut other.viewport, &mut self.viewport);
        swap(&mut other.types, &mut self.node_types);
        swap(&mut other.nodes, &mut self.sdk_nodes);
        swap(&mut other.ids, &mut self.sdk_node_ids);
        swap(&mut other.renders, &mut self.node_renders);
        swap(&mut other.images, &mut self.image_sources);
        swap(&mut other.added, &mut self.added_counter);
        swap(&mut other.next_sdk_node, &mut self.next_sdk_node);
        self.clipboard = None;
        self.gesture = None;
        self.hovered_output_port = None;
        let templates = self.resources.stress_templates.take();
        self.reset_scene(std::mem::replace(&mut other.templates, templates));
        other
    }

    pub fn export_document(&self) -> Result<String, String> {
        self.encode_board(false)
    }

    // 进入压力测试前尚未写入的草稿仍然属于原画布。
    pub fn encode_board(&self, draft: bool) -> Result<String, String> {
        let current = self.resources.stress_templates.borrow();
        let (document, selection, viewport, types, nodes_meta, renders, images, templates) =
            if draft && let Some((b, _)) = &self.saved_board {
                (
                    &b.document,
                    &b.selection,
                    b.viewport,
                    &b.types,
                    &b.nodes,
                    &b.renders,
                    &b.images,
                    &b.templates,
                )
            } else {
                (
                    &self.document,
                    &self.selection,
                    self.viewport,
                    &self.node_types,
                    &self.sdk_nodes,
                    &self.node_renders,
                    &self.image_sources,
                    &*current,
                )
            };
        let mut assets = BTreeMap::new();
        let mut nodes = Vec::with_capacity(document.nodes().len());
        for n in document.nodes() {
            let meta = nodes_meta.get(&n.id);
            let spec = renders.get(&n.id);
            let stress_card = spec.and_then(|s| templates.index(n.id, s));
            let render_spec = spec.filter(|_| stress_card.is_none()).cloned();
            if let Some(spec) = &render_spec {
                validate_render_assets(spec, images)?;
                spec.visit_images(|key| {
                    assets
                        .entry(key.to_owned())
                        .or_insert_with(|| STANDARD.encode(images[key].bytes()));
                });
            }
            nodes.push(FileNode {
                node: n.clone(),
                alias: meta.map(|m| m.alias.clone()),
                type_key: meta.map(|m| m.type_key.clone()),
                render_spec,
                stress_card,
            });
        }
        let file = CanvasFile {
            format: "flow-studio".into(),
            version: 1,
            viewport,
            nodes,
            edges: document.edges().to_vec(),
            node_types: types
                .iter()
                .map(|(k, v)| (k.to_owned(), v.clone()))
                .collect(),
            assets,
            selection: Selected {
                nodes: selection.nodes().collect(),
                edges: selection.edges().collect(),
            },
        };
        serde_json::to_string(&file).map_err(|err| err.to_string())
    }
}
