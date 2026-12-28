//! 宿主提供给 Web SDK 的文档操作接口。
//!
//! 这些方法只修改编辑器状态，不直接接触 JavaScript。WASM 桥接层负责解析
//! JS 参数，调用这里的方法，再请求 GPUI 重绘。

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use flow_core::{EdgeId, NodeId, NodeTemplateBinding, Point, Size};
use flow_ui_render::NodeRenderSpec;
use gpui::{Image, ImageFormat};
use serde_json::{Value, json};

use crate::node_types::{
    AddNodeRequest, NodeTypeDefinition, ResolvedNode, SdkNodeMeta, UpdateNodeRequest,
    node_kind_key, validate_node_id, validate_side,
};
use crate::{board::Board, editing::Edit, studio::FlowStudio};

pub(crate) const MAX_IMAGE_ASSET_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMAGE_ASSET_ID_BYTES: usize = 128;

impl FlowStudio {
    /// 登记一个由浏览器转换层读取的图片资源。
    ///
    /// 这里的 `key` 是内容稳定的资源 ID，不是 URL。浏览器负责处理地址解析、
    /// 相对路径、blob/data URL 以及 CORS；Rust 只接收字节并做格式嗅探。
    pub fn sdk_register_image_asset(
        &mut self,
        key: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        validate_image_asset_id(key)?;
        if bytes.is_empty() {
            return Err("图片资源字节不能为空".to_owned());
        }
        if bytes.len() > MAX_IMAGE_ASSET_BYTES {
            return Err(format!(
                "图片资源不能超过 {} MiB",
                MAX_IMAGE_ASSET_BYTES / (1024 * 1024)
            ));
        }
        let format = detect_image_format(mime, bytes)?;
        let image = Arc::new(Image::from_bytes(format, bytes.to_vec()));
        Arc::make_mut(&mut self.image_sources).insert(key.to_owned(), image);
        Ok(())
    }

    /// 注册或覆盖一个可供 Web SDK 使用的节点类型。
    pub fn sdk_define_node_type(
        &mut self,
        key: &str,
        definition: NodeTypeDefinition,
    ) -> Result<(), String> {
        if self.node_types.get(key) == Some(&definition) {
            return Ok(());
        }
        let before = self.node_types.clone();
        self.node_types.define(key, definition)?;
        self.commit(
            "defineNodeType",
            Edit::Types(before),
            self.selection.clone(),
        );
        Ok(())
    }

    /// 解析节点类型并添加一个节点，返回其在脚本中的稳定别名。
    ///
    /// 模板节点必须同时带上浏览器转换层测量出的 `renderSpec`；普通节点
    /// 则不能带 `props` 或 `renderSpec`，避免把两套外观语义混在一起。
    pub fn sdk_add_node(&mut self, mut request: AddNodeRequest) -> Result<String, String> {
        let render_spec = request.render_spec.take();
        let props = request.props.take();
        let resolved = self.node_types.resolve(request.clone())?;
        let ports = request.ports.take().or_else(|| {
            self.node_types
                .get(&resolved.type_key)
                .and_then(|definition| definition.ports.clone())
        });
        if let Some(p) = &ports {
            flow_core::validate_ports(resolved.kind, p)?;
        }
        let template_key = resolved.template.clone();

        match (&template_key, &render_spec) {
            (Some(template), Some(spec)) => {
                if let Some(props) = &props {
                    validate_template_props(props)?;
                }
                spec.validate()?;
                validate_render_dimensions(spec, resolved.size)?;
                validate_render_assets(spec, &self.image_sources)?;
                if template.is_empty() {
                    return Err("模板节点的模板名称不能为空".to_owned());
                }
            }
            (Some(template), None) => {
                return Err(format!(
                    "节点类型使用了模板 `{template}`，请通过 sdk.addTemplateNode(...) 创建并传入 renderSpec"
                ));
            }
            (None, Some(_)) => {
                return Err("非模板节点不能提供 renderSpec".to_owned());
            }
            (None, None) if props.is_some() => {
                return Err("非模板节点不能提供 props；请使用 title/detail".to_owned());
            }
            (None, None) => {}
        }

        let alias = match request.id.clone() {
            Some(id) => {
                validate_node_id(&id)?;
                if id
                    .strip_prefix('n')
                    .is_some_and(|s| s.parse::<u64>().is_ok())
                    && id != self.document.next_node_id().to_string()
                {
                    return Err("n 加数字保留给内部节点 ID".into());
                }
                if self.resolve_node_ref(&id).is_some() {
                    return Err(format!("节点 id `{id}` 已存在"));
                }
                id
            }
            None => self.next_auto_node_id(),
        };
        let position = self.resolve_add_position(&request, &resolved)?;
        let node_id = self.document.add_node(
            resolved.kind,
            resolved.title,
            resolved.detail,
            position,
            resolved.size,
        );
        if let Some(ports) = ports {
            self.document.set_ports(node_id, ports)?;
        }
        if template_key.is_none() && resolved.style != Default::default() {
            self.document.set_node_style(node_id, resolved.style);
        }
        if let Some(template) = template_key {
            self.document.set_node_template(
                node_id,
                Some(NodeTemplateBinding {
                    template,
                    props: props.unwrap_or_default(),
                }),
            );
            let spec = render_spec.expect("renderSpec was validated for a template node");
            Arc::make_mut(&mut self.node_renders).insert(node_id, Arc::new(spec));
        }
        self.sdk_node_ids.insert(alias.clone(), node_id);
        self.sdk_nodes.insert(
            node_id,
            SdkNodeMeta {
                alias: alias.clone(),
                type_key: resolved.type_key,
            },
        );
        self.new_node(node_id);
        Ok(alias)
    }

    /// 使用节点别名添加一条有向边，返回边标识 `e<数字>`。
    pub fn sdk_add_edge(
        &mut self,
        source: &str,
        target: &str,
        source_port: Option<&str>,
        target_port: Option<&str>,
        label: Option<String>,
    ) -> Result<String, String> {
        let source_id = self
            .resolve_node_ref(source)
            .ok_or_else(|| format!("找不到源节点 `{source}`"))?;
        let target_id = self
            .resolve_node_ref(target)
            .ok_or_else(|| format!("找不到目标节点 `{target}`"))?;
        let label = label.and_then(|value| {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_owned())
            }
        });
        let id =
            self.connect_ports(source_id, target_id, source_port, target_port, label, false)?;
        self.gesture = None;
        Ok(id.to_string())
    }

    /// 按别名局部更新节点的文字、位置或尺寸。
    pub fn sdk_update_node(
        &mut self,
        node_ref: &str,
        patch: UpdateNodeRequest,
    ) -> Result<bool, String> {
        let Some(node_id) = self.resolve_node_ref(node_ref) else {
            return Ok(false);
        };
        let template_binding = self
            .document
            .node(node_id)
            .and_then(|node| node.template.as_ref());

        if template_binding.is_none() && (patch.props.is_some() || patch.render_spec.is_some()) {
            return Err("非模板节点不能更新 props 或 renderSpec".to_owned());
        }
        if template_binding.is_some() {
            if patch.render_spec.is_none() && (patch.title.is_some() || patch.detail.is_some()) {
                return Err(
                    "模板节点的 title/detail 属于模板数据，更新时需重新测量 renderSpec，请使用 sdk.updateTemplateNode(...)"
                        .to_owned(),
                );
            }
            match (&patch.props, &patch.render_spec) {
                (Some(props), Some(spec)) => {
                    validate_template_props(props)?;
                    spec.validate()?;
                }
                (Some(_), None) => {
                    return Err(
                        "更新模板节点 props 时必须同时提供 renderSpec，请使用 sdk.updateTemplateNode(...)"
                            .to_owned(),
                    );
                }
                (None, Some(spec)) => spec.validate()?,
                (None, None) => {}
            }

            if let Some(spec) = &patch.render_spec {
                let current = self
                    .document
                    .node(node_id)
                    .map(|node| node.size)
                    .unwrap_or(Size::new(236.0, 98.0));
                let target = Size::new(
                    patch.width.unwrap_or(current.width),
                    patch.height.unwrap_or(current.height),
                );
                validate_render_dimensions(spec, target)?;
                validate_render_assets(spec, &self.image_sources)?;
            } else if patch.width.is_some() || patch.height.is_some() {
                return Err(
                    "模板节点修改尺寸时必须同时提供重新测量的 renderSpec，请使用 sdk.updateTemplateNode(...)"
                        .to_owned(),
                );
            }
        }

        // 先完成全部校验，避免校验失败时已经留下部分修改。
        if let Some(title) = &patch.title
            && title.trim().is_empty()
        {
            return Err("节点标题 `title` 不能为空".to_owned());
        }
        match (patch.x, patch.y) {
            (Some(x), Some(y)) if !x.is_finite() || !y.is_finite() => {
                return Err("节点坐标 `x`、`y` 必须是有限数值".to_owned());
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err("节点坐标 `x` 和 `y` 必须同时提供".to_owned());
            }
            _ => {}
        }
        if let Some(width) = patch.width {
            validate_side(width, "width")?;
        }
        if let Some(height) = patch.height {
            validate_side(height, "height")?;
        }

        let old = Box::new(self.document.node(node_id).unwrap().clone());
        let render = self.node_renders.get(&node_id).cloned();
        let revision = self.document.revision();
        if let Some(ports) = &patch.ports {
            self.document.validate_port_update(node_id, ports)?;
        }
        if let Some(binding) = template_binding
            && let Some(spec) = patch.render_spec
        {
            let props = patch.props.unwrap_or_else(|| binding.props.clone());
            self.document.set_node_template(
                node_id,
                Some(NodeTemplateBinding {
                    template: binding.template.clone(),
                    props,
                }),
            );
            Arc::make_mut(&mut self.node_renders).insert(node_id, Arc::new(spec));
            // A re-measure can produce a different renderSpec even when props did
            // not change (for example after a font finished loading).
            self.document.touch_node(node_id);
        }

        if patch.title.is_some() || patch.detail.is_some() {
            self.document.set_node_content(
                node_id,
                patch.title.as_deref(),
                patch.detail.as_deref(),
            );
        }
        if let (Some(x), Some(y)) = (patch.x, patch.y) {
            self.document.move_node(node_id, Point::new(x, y));
        }
        if patch.width.is_some() || patch.height.is_some() {
            let current = self
                .document
                .node(node_id)
                .map(|node| node.size)
                .unwrap_or_else(|| Size::new(236.0, 98.0));
            self.document.set_node_size(
                node_id,
                Size::new(
                    patch.width.unwrap_or(current.width),
                    patch.height.unwrap_or(current.height),
                ),
            );
        }
        if let Some(ports) = patch.ports {
            self.document.set_ports(node_id, ports)?;
        }
        if revision != self.document.revision() {
            self.event("node:update", json!({"id":self.node_alias(node_id)}));
            self.commit(
                "updateNode",
                Edit::Update(old, render),
                self.selection.clone(),
            );
        }
        Ok(true)
    }

    /// 按别名删除节点及其相连的边。
    pub fn sdk_remove_node(&mut self, node_ref: &str) -> Result<bool, String> {
        let Some(node_id) = self.resolve_node_ref(node_ref) else {
            return Ok(false);
        };
        self.remove_items(vec![node_id], vec![]);
        Ok(true)
    }

    /// 删除一条边。边的标识可以是 `e<数字>`。
    pub fn sdk_remove_edge(&mut self, edge_ref: &str) -> Result<bool, String> {
        let Some(edge_id) = self.resolve_edge_ref(edge_ref) else {
            return Ok(false);
        };
        self.remove_items(vec![], vec![edge_id]);
        Ok(true)
    }

    /// 清空当前图。节点类型定义和相机保持不变。
    pub fn sdk_clear_graph(&mut self) {
        self.replace_document(
            Board {
                viewport: self.viewport,
                types: self.node_types.clone(),
                images: self.image_sources.clone(),
                ..Board::empty()
            },
            "clear",
        );
    }

    /// 选中指定节点。
    pub fn sdk_select_node(&mut self, node_ref: &str) -> Result<bool, String> {
        let Some(node_id) = self.resolve_node_ref(node_ref) else {
            return Ok(false);
        };
        self.selection.select_node(node_id);
        self.gesture = None;
        Ok(true)
    }

    /// 选中指定边。
    pub fn sdk_select_edge(&mut self, edge_ref: &str) -> Result<bool, String> {
        let Some(edge_id) = self.resolve_edge_ref(edge_ref) else {
            return Ok(false);
        };
        self.selection.select_edge(edge_id);
        self.gesture = None;
        Ok(true)
    }

    /// 清除当前选择。
    pub fn sdk_clear_selection(&mut self) {
        self.selection.clear();
        self.gesture = None;
    }

    /// 将当前图完整适配到现有画布视图。
    pub fn sdk_fit_view(&mut self) {
        self.fit_to_content();
    }

    fn node_json(&self, node: &flow_core::Node) -> Value {
        let alias = self.node_alias(node.id);
        let type_key = self
            .sdk_nodes
            .get(&node.id)
            .map(|meta| meta.type_key.clone())
            .unwrap_or_else(|| node_kind_key(node.kind).to_owned());
        let (badge, category, accent, tint) = self
            .scene
            .node(node.id)
            .map(|visual| {
                (
                    visual.badge.clone(),
                    visual.category.clone(),
                    color_hex(visual.accent.to_hex()),
                    color_hex(visual.tint.to_hex()),
                )
            })
            .unwrap_or_else(|| {
                (
                    node.kind.mark().to_owned(),
                    node.kind.label().to_owned(),
                    color_hex(0),
                    color_hex(0),
                )
            });
        let template = node
            .template
            .as_ref()
            .map(|binding| binding.template.clone());
        let props = node
            .template
            .as_ref()
            .map(|binding| binding.props.clone())
            .unwrap_or_default();
        json!({
            "id": alias,
            "nodeId": node.id.to_string(),
            "type": type_key,
            "kind": node_kind_key(node.kind),
            "ports":node.ports,
            "title": node.title,
            "detail": node.detail,
            "x": node.position.x,
            "y": node.position.y,
            "width": node.size.width,
            "height": node.size.height,
            "badge": badge,
            "category": category,
            "accent": accent,
            "tint": tint,
            "template": template,
            "props": props,
        })
    }

    fn type_json(key: &str, definition: &NodeTypeDefinition) -> Value {
        json!({
            "key": key,
            "baseKind": node_kind_key(definition.base_kind),
            "ports":definition.ports,
            "template": definition.template,
            "badge": definition.badge,
            "category": definition.category,
            "accent": definition.accent.map(color_hex),
            "tint": definition.tint.map(color_hex),
            "width": definition.width,
            "height": definition.height,
            "defaultTitle": definition.default_title,
            "defaultDetail": definition.default_detail,
        })
    }

    pub fn sdk_get_node_json(&self, reference: &str) -> String {
        self.resolve_node_ref(reference)
            .and_then(|id| self.document.node(id))
            .map_or(Value::Null, |node| self.node_json(node))
            .to_string()
    }

    pub fn sdk_get_node_type_json(&self, key: &str) -> String {
        self.node_types
            .get(key)
            .map_or(Value::Null, |definition| Self::type_json(key, definition))
            .to_string()
    }

    /// 导出脚本可见的完整图状态，供 `getGraph()` 转换为 JavaScript 对象。
    pub fn sdk_get_graph_json(&self) -> String {
        let nodes: Vec<Value> = self
            .document
            .nodes()
            .iter()
            .map(|node| self.node_json(node))
            .collect();
        let edges: Vec<Value> = self
            .document
            .edges()
            .iter()
            .map(|edge| {
                json!({
                    "id": edge.id.to_string(),
                    "source": self.node_alias(edge.source),
                    "target": self.node_alias(edge.target),
                    "sourcePort":edge.source_port,"targetPort":edge.target_port,
                    "label": edge.label,
                })
            })
            .collect();
        let node_types: Vec<Value> = self
            .node_types
            .iter()
            .map(|(key, definition)| Self::type_json(key, definition))
            .collect();
        let selected_nodes: Vec<String> = self
            .selection
            .nodes()
            .map(|node_id| self.node_alias(node_id))
            .collect();
        let selected_edges: Vec<String> = self
            .selection
            .edges()
            .map(|edge_id| edge_id.to_string())
            .collect();
        json!({
            "nodes": nodes,
            "edges": edges,
            "nodeTypes": node_types,
            "selection": {
                "nodes": selected_nodes,
                "edges": selected_edges,
            },
            "viewport": {
                "x": self.viewport.x,
                "y": self.viewport.y,
                "zoom": self.viewport.zoom,
            },
        })
        .to_string()
    }

    pub fn start_performance_recording(&self) -> Result<f64, String> {
        self.resources.recorder.start()
    }

    pub fn drain_performance_recording(&self, stop: bool) -> Result<String, String> {
        self.resources.recorder.drain(stop)
    }

    /// 返回最近一帧的绘制/交互性能快照。数据来自 Rust 的布局与绘制阶段，
    /// 不是浏览器 Performance API 的采样；调用它本身不会触发额外重绘。
    pub fn sdk_get_performance_json(&self) -> String {
        let paint = *self.resources.last_stats.borrow();
        let ((intervals, drag_fps, drag_p95), last_move) = self.resources.drag_summary();
        let (samples, last_sample) = self.resources.frame_window();
        #[cfg(target_arch = "wasm32")]
        let wasm_bytes = Some(core::arch::wasm32::memory_size(0) as u64 * 65536);
        #[cfg(not(target_arch = "wasm32"))]
        let wasm_bytes: Option<u64> = None;
        let (sync_ms, sync_ms_ema) = self.resources.sync_time_ms();
        let scene = self.scene.last_sync();
        let fps = if paint.frame_interval_ms > 0.0 {
            1000.0 / paint.frame_interval_ms
        } else {
            0.0
        };
        json!({
            "fps": fps,
            "frameIntervalMs": paint.frame_interval_ms,
            "frameWindow": {
                "intervalsMs": samples,
                "lastSampleMs": last_sample,
            },
            "wasmMemoryBytes": wasm_bytes,
            "zoom": self.viewport.zoom,
            "detailLevel": self.detail_level(),
            "cache": {
                "layouts": self.resources.layout_count(),
                "textEntries": self.resources.text.borrow().entry_count(),
                "images": self.image_sources.len(),
            },
            "nodeDrag": {
                "intervalCount": intervals,
                "fps": drag_fps,
                "p95IntervalMs": drag_p95,
                "nodeBatches": last_move.node_batches,
                "reusedNodes": last_move.reused_nodes,
                "reusedEdges": last_move.reused_edges,
            },
            "paintMs": paint.paint_ms,
            "paintMsEma": paint.paint_ms_ema,
            "paintBreakdown": {
                "totalMs": paint.breakdown_ms,
                "gridMs": paint.grid_ms,
                "edgesMs": paint.edges_ms,
                "edgeBuildMs": paint.edge_build_ms,
                "edgeSubmitMs": paint.edge_submit_ms,
                "nodesMs": paint.nodes_ms,
            },
            "drawn": {
                "nodes": paint.visible_nodes,
                "nodeBatches": paint.node_batches,
                "reusedNodes": paint.reused_nodes,
                "edges": paint.visible_edges,
                "reusedEdges": paint.reused_edges,
                "paths": paint.paths_built,
                "textLines": paint.text_lines,
            },
            "syncMs": sync_ms,
            "syncMsEma": sync_ms_ema,
            "sceneSync": {
                "nodesRebuilt": scene.nodes_rebuilt,
                "edgesRebuilt": scene.edges_rebuilt,
                "nodesReused": scene.nodes_reused,
                "edgesReused": scene.edges_reused,
                "nodesRemoved": scene.nodes_removed,
                "edgesRemoved": scene.edges_removed,
                "nodesTotal": scene.nodes_total,
                "edgesTotal": scene.edges_total,
            },
        })
        .to_string()
    }
    pub(crate) fn resolve_node_ref(&self, reference: &str) -> Option<NodeId> {
        let reference = reference.trim();
        if let Some(node_id) = self.sdk_node_ids.get(reference) {
            return Some(*node_id);
        }
        let number = reference.strip_prefix('n')?.parse::<u64>().ok()?;
        let node_id = NodeId(number);
        self.document.node(node_id).map(|_| node_id)
    }

    pub(crate) fn resolve_edge_ref(&self, reference: &str) -> Option<EdgeId> {
        let reference = reference.trim();
        let number = reference.strip_prefix('e')?.parse::<u64>().ok()?;
        let edge_id = EdgeId(number);
        self.document.edge(edge_id).map(|_| edge_id)
    }

    /// 清理已经被原生编辑器删除的节点别名和选择项。
    pub(crate) fn forget_removed_sdk_nodes(&mut self) {
        self.sdk_node_ids
            .retain(|_, node_id| self.document.node(*node_id).is_some());
        self.sdk_nodes
            .retain(|node_id, _| self.document.node(*node_id).is_some());
        Arc::make_mut(&mut self.node_renders)
            .retain(|node_id, _| self.document.node(*node_id).is_some());
        self.resources.retain_layouts(&self.node_renders);
        self.retain_existing_selection();
    }

    pub(crate) fn node_alias(&self, node_id: NodeId) -> String {
        self.sdk_nodes
            .get(&node_id)
            .map(|meta| meta.alias.clone())
            .unwrap_or_else(|| node_id.to_string())
    }

    pub(crate) fn next_auto_node_id(&mut self) -> String {
        loop {
            let candidate = format!("node-{}", self.next_sdk_node);
            self.next_sdk_node += 1;
            if self.resolve_node_ref(&candidate).is_none() {
                return candidate;
            }
        }
    }

    fn resolve_add_position(
        &self,
        request: &AddNodeRequest,
        resolved: &ResolvedNode,
    ) -> Result<Point, String> {
        match (request.x, request.y) {
            (Some(x), Some(y)) => {
                if x.is_finite() && y.is_finite() {
                    Ok(Point::new(x, y))
                } else {
                    Err("节点坐标 `x`、`y` 必须是有限数值".to_owned())
                }
            }
            (None, None) => {
                let canvas = self.canvas_size();
                let center = self
                    .viewport
                    .screen_to_world(Point::new(canvas.width * 0.5, canvas.height * 0.5));
                let jitter = (self.sdk_nodes.len() % 5) as f32 * 22.0;
                Ok(Point::new(
                    center.x - resolved.size.width * 0.5 + jitter,
                    center.y - resolved.size.height * 0.5 + jitter,
                ))
            }
            _ => Err("节点坐标 `x` 和 `y` 必须同时提供".to_owned()),
        }
    }

    fn retain_existing_selection(&mut self) {
        self.selection.retain_existing(
            |id| self.document.node(id).is_some(),
            |id| self.document.edge(id).is_some(),
        );
    }
}

pub(crate) fn validate_render_dimensions(spec: &NodeRenderSpec, size: Size) -> Result<(), String> {
    const TOLERANCE: f32 = 0.01;
    if (spec.width - size.width).abs() > TOLERANCE || (spec.height - size.height).abs() > TOLERANCE
    {
        return Err(format!(
            "renderSpec 尺寸 {}×{} 与节点尺寸 {}×{} 不一致",
            spec.width, spec.height, size.width, size.height
        ));
    }
    Ok(())
}

pub(crate) fn validate_template_props(props: &BTreeMap<String, String>) -> Result<(), String> {
    if props.len() > 64 {
        return Err("模板节点最多提供 64 个 props".to_owned());
    }
    for (key, value) in props {
        if key.is_empty()
            || key.chars().count() > 64
            || key.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return Err(format!(
                "模板 prop 名称 `{key}` 无效：不能为空、包含空白或超过 64 个字符"
            ));
        }
        if value.chars().count() > 4096 {
            return Err(format!("模板 prop `{key}` 的文本不能超过 4096 个字符"));
        }
    }
    Ok(())
}

pub(crate) fn validate_image_asset_id(key: &str) -> Result<(), String> {
    if key.is_empty()
        || key.len() > MAX_IMAGE_ASSET_ID_BYTES
        || key.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!(
            "图片资源 ID 必须是 1 到 {MAX_IMAGE_ASSET_ID_BYTES} 字节、不含空白或控制字符的字符串"
        ));
    }
    Ok(())
}

pub(crate) fn validate_render_assets(
    spec: &NodeRenderSpec,
    images: &HashMap<String, Arc<Image>>,
) -> Result<(), String> {
    let mut missing = None;
    spec.visit_images(|asset_id| {
        if missing.is_none() && !images.contains_key(asset_id) {
            missing = Some(asset_id.to_owned());
        }
    });
    match missing {
        Some(asset_id) => Err(format!(
            "图片资源 `{asset_id}` 尚未登记；请由浏览器转换层先调用 registerImageAsset"
        )),
        None => Ok(()),
    }
}

pub(crate) fn detect_image_format(mime: &str, bytes: &[u8]) -> Result<ImageFormat, String> {
    if let Some(format) = detect_image_format_from_bytes(bytes) {
        return Ok(format);
    }
    if let Some(format) = detect_image_format_from_mime(mime) {
        return Ok(format);
    }
    Err(format!(
        "无法识别图片格式（mime=`{mime}`）；需要浏览器可解码且受 GPUI 支持的图片"
    ))
}

fn detect_image_format_from_bytes(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    if bytes.starts_with(&[b'I', b'I', 42, 0]) || bytes.starts_with(&[b'M', b'M', 0, 42]) {
        return Some(ImageFormat::Tiff);
    }
    if bytes.starts_with(&[0, 0, 1, 0]) {
        return Some(ImageFormat::Ico);
    }
    if bytes.len() >= 2 && bytes[0] == b'P' && (b'1'..=b'6').contains(&bytes[1]) {
        return Some(ImageFormat::Pnm);
    }

    let prefix = &bytes[..bytes.len().min(1024)];
    let text = String::from_utf8_lossy(prefix);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && text.contains("<svg")) {
        return Some(ImageFormat::Svg);
    }
    None
}

fn detect_image_format_from_mime(mime: &str) -> Option<ImageFormat> {
    let mime = mime.split(';').next()?.trim().to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
        "image/webp" => Some(ImageFormat::Webp),
        "image/gif" => Some(ImageFormat::Gif),
        "image/svg+xml" => Some(ImageFormat::Svg),
        "image/bmp" | "image/x-ms-bmp" => Some(ImageFormat::Bmp),
        "image/tiff" | "image/x-tiff" => Some(ImageFormat::Tiff),
        "image/x-icon" | "image/vnd.microsoft.icon" | "image/ico" => Some(ImageFormat::Ico),
        "image/x-portable-bitmap"
        | "image/x-portable-graymap"
        | "image/x-portable-pixmap"
        | "image/x-portable-anymap" => Some(ImageFormat::Pnm),
        _ => None,
    }
}

fn color_hex(value: u32) -> String {
    format!("#{:06x}", value & 0x00ff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_props_are_bounded() {
        let mut props = BTreeMap::new();
        props.insert("title".to_owned(), "Draft reply".to_owned());
        assert!(validate_template_props(&props).is_ok());

        assert!(
            validate_template_props(&BTreeMap::from([("bad key".to_owned(), "x".to_owned())]))
                .is_err()
        );
        assert!(
            validate_template_props(&BTreeMap::from([("long".to_owned(), "x".repeat(4097),)]))
                .is_err()
        );
    }

    #[test]
    fn render_spec_must_match_node_dimensions() {
        let spec = NodeRenderSpec {
            version: 1,
            width: 280.0,
            height: 104.0,
            ops: Vec::new(),
            tree: None,
        };
        assert!(validate_render_dimensions(&spec, Size::new(280.0, 104.0)).is_ok());
        assert!(validate_render_dimensions(&spec, Size::new(236.0, 98.0)).is_err());
    }

    #[test]
    fn image_assets_are_validated_and_their_format_is_sniffed() {
        use flow_ui_render::{ImageFit, RenderBounds, RenderNode};

        assert!(validate_image_asset_id("img-0123456789abcdef").is_ok());
        assert!(validate_image_asset_id("").is_err());
        assert!(validate_image_asset_id("bad key").is_err());

        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];
        assert_eq!(
            detect_image_format("application/octet-stream", &png).unwrap(),
            ImageFormat::Png
        );
        assert_eq!(
            detect_image_format("image/svg+xml", b"<?xml version=\"1.0\"?><svg></svg>").unwrap(),
            ImageFormat::Svg
        );
        assert!(detect_image_format("image/avif", &[0, 1, 2, 3]).is_err());

        let spec = NodeRenderSpec {
            version: 1,
            width: 64.0,
            height: 64.0,
            ops: vec![RenderNode::Image {
                bounds: RenderBounds {
                    x: 0.0,
                    y: 0.0,
                    width: 64.0,
                    height: 64.0,
                },
                radii: [0.0; 4],
                asset_id: "img-missing".to_owned(),
                fit: ImageFit::Cover,
            }],
            tree: None,
        };
        assert!(validate_render_assets(&spec, &HashMap::new()).is_err());
        let mut images = HashMap::new();
        images.insert(
            "img-missing".to_owned(),
            Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())),
        );
        assert!(validate_render_assets(&spec, &images).is_ok());
    }
}
