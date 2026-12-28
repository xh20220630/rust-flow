//! 流程图文档：节点、边，以及编辑器使用的最小变更接口。
//!
//! 文档是唯一真源。渲染过程从不修改文档，只根据文档派生场景。每次视觉数据
//! 变更都会同时推进对应条目的修订号和文档的修订号，渲染层据此跳过未变化的
//! 工作。

use crate::Port;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::{
    geometry::{Point, Rect, Size},
    routing::CubicRoute,
};

/// 节点的稳定标识符。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u64);

impl NodeId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "n{}", self.0)
    }
}

/// 边的稳定标识符。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct EdgeId(pub u64);

impl EdgeId {
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for EdgeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "e{}", self.0)
    }
}

/// 节点的语义类别。具体视觉令牌由主题解析。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Trigger,
    Action,
    Ai,
    Logic,
    Output,
    Note,
}

impl NodeKind {
    pub const ALL: [NodeKind; 6] = [
        NodeKind::Trigger,
        NodeKind::Action,
        NodeKind::Ai,
        NodeKind::Logic,
        NodeKind::Output,
        NodeKind::Note,
    ];

    /// 显示在节点页脚中的可读类别名称。
    pub const fn label(self) -> &'static str {
        match self {
            NodeKind::Trigger => "触发器",
            NodeKind::Action => "动作",
            NodeKind::Ai => "AI 步骤",
            NodeKind::Logic => "分支",
            NodeKind::Output => "输出",
            NodeKind::Note => "备注",
        }
    }

    /// 显示在节点小徽标中的双字母缩写。
    pub const fn mark(self) -> &'static str {
        match self {
            NodeKind::Trigger => "触",
            NodeKind::Action => "行",
            NodeKind::Ai => "AI",
            NodeKind::Logic => "判",
            NodeKind::Output => "出",
            NodeKind::Note => "注",
        }
    }
}

/// 节点视觉样式的可选覆盖值。未提供的字段由主题按节点类别解析。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeStyleOverride {
    /// 徽标中显示的短标记，例如 `LLM`。
    pub badge: Option<String>,
    /// 页脚中显示的类别名称，例如 `AI GENERATION`。
    pub category: Option<String>,
    /// 强调色的 `0xRRGGBB` 值。
    pub accent: Option<u32>,
    /// 徽标底色的 `0xRRGGBB` 值。
    pub tint: Option<u32>,
}

/// A node instance backed by a Web DOM template.
///
/// The template itself (DOM, CSS and prop schema) is registered by the Web SDK
/// and never enters the document. The document stores only the template key
/// and the current string prop values so the graph remains serializable and
/// independent of any renderer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeTemplateBinding {
    pub template: String,
    pub props: BTreeMap<String, String>,
}

/// 流程空间中的一个节点。`position` 为节点左上角坐标。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub detail: String,
    pub position: Point,
    pub size: Size,
    /// Web SDK 或自定义节点类型提供的视觉覆盖。
    #[serde(default)]
    pub style: NodeStyleOverride,
    pub ports: Arc<[Port]>,
    /// Set when this node's appearance comes from a registered DOM template.
    pub template: Option<NodeTemplateBinding>,
    /// 该节点视觉数据单调递增的修订号。
    #[serde(skip)]
    pub revision: u64,
}

impl Node {
    pub fn bounds(&self) -> Rect {
        Rect::new(self.position, self.size)
    }
}

/// 两个节点之间的有向连接。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Edge {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    pub source_port: String,
    pub target_port: String,
    pub label: Option<String>,
    /// 边自身数据单调递增的修订号。
    #[serde(skip)]
    pub revision: u64,
}

/// 增量读取的起点。相同的修订号可能来自不同文档或独立编辑的副本。
#[derive(Debug, Clone)]
pub struct DocumentCursor {
    source: Arc<()>,
    revision: u64,
}

#[derive(Debug, Clone, Copy)]
pub enum DocumentChange {
    Node(NodeId),
    Edge(EdgeId),
}

#[derive(Debug, Default)]
struct ChangeLog {
    source: Arc<()>,
    recent: VecDeque<DocumentChange>,
}

impl Clone for ChangeLog {
    fn clone(&self) -> Self {
        // 副本可以独立修改，不能继续使用原文档的游标。
        Self::default()
    }
}

/// 有序的流程图文档。节点和边都保持插入顺序，使场景顺序（也就是绘制顺序）
/// 保持确定。
#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    node_index: HashMap<NodeId, usize>,
    edge_index: HashMap<EdgeId, usize>,
    incident: HashMap<NodeId, Vec<EdgeId>>,
    changes: ChangeLog,
    next_node_id: u64,
    next_edge_id: u64,
    revision: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            next_node_id: 1,
            next_edge_id: 1,
            nodes: Vec::new(),
            edges: Vec::new(),
            node_index: HashMap::new(),
            edge_index: HashMap::new(),
            incident: HashMap::new(),
            changes: ChangeLog::default(),
            revision: 0,
        }
    }

    /// 整个文档的修订号。每次变更都会递增。
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn cursor(&self) -> DocumentCursor {
        DocumentCursor {
            source: self.changes.source.clone(),
            revision: self.revision,
        }
    }

    pub fn owns_cursor(&self, cursor: &DocumentCursor) -> bool {
        Arc::ptr_eq(&self.changes.source, &cursor.source)
    }

    /// 不消耗其他读者的变更。删除、记录过期或文档切换后返回 None，需按当前文档同步。
    pub fn changes_since(
        &self,
        cursor: &DocumentCursor,
    ) -> Option<impl Iterator<Item = DocumentChange> + '_> {
        if !self.owns_cursor(cursor) {
            return None;
        }
        let count = usize::try_from(self.revision.checked_sub(cursor.revision)?).ok()?;
        let start = self.changes.recent.len().checked_sub(count)?;
        Some(self.changes.recent.range(start..).copied())
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.node_index.get(&id).map(|index| &self.nodes[*index])
    }

    pub fn edge(&self, id: EdgeId) -> Option<&Edge> {
        self.edge_index.get(&id).map(|index| &self.edges[*index])
    }

    fn rebuild_indices(&mut self) {
        self.node_index.clear();
        self.node_index.extend(
            self.nodes
                .iter()
                .enumerate()
                .map(|(index, node)| (node.id, index)),
        );
        self.rebuild_edge_indices();
    }

    fn rebuild_edge_indices(&mut self) {
        self.edge_index.clear();
        self.incident.clear();
        for (index, edge) in self.edges.iter().enumerate() {
            self.edge_index.insert(edge.id, index);
            self.incident.entry(edge.source).or_default().push(edge.id);
            self.incident.entry(edge.target).or_default().push(edge.id);
        }
        self.changes.recent.clear();
        self.revision += 1;
    }

    fn record(&mut self, change: DocumentChange) -> u64 {
        const HISTORY_LIMIT: usize = 1024;
        if self.changes.recent.len() == HISTORY_LIMIT {
            self.changes.recent.pop_front();
        }
        self.changes.recent.push_back(change);
        self.revision += 1;
        self.revision
    }

    fn mark_node_changed(&mut self, index: usize) {
        let revision = self.record(DocumentChange::Node(self.nodes[index].id));
        self.nodes[index].revision = revision;
    }

    pub fn next_node_id(&self) -> NodeId {
        NodeId(self.next_node_id)
    }

    /// 添加节点并返回其稳定标识符。
    pub fn add_node(
        &mut self,
        kind: NodeKind,
        title: impl Into<String>,
        detail: impl Into<String>,
        position: Point,
        size: Size,
    ) -> NodeId {
        let id = NodeId(self.next_node_id);
        self.next_node_id += 1;
        let revision = self.record(DocumentChange::Node(id));
        self.node_index.insert(id, self.nodes.len());
        self.nodes.push(Node {
            id,
            kind,
            title: title.into(),
            detail: detail.into(),
            position,
            size,
            style: NodeStyleOverride::default(),
            ports: kind.default_ports(),
            template: None,
            revision,
        });
        id
    }

    pub fn add_edge(
        &mut self,
        source: NodeId,
        target: NodeId,
        label: impl Into<Option<String>>,
    ) -> Option<EdgeId> {
        self.connect(source, target, None, None, label.into()).ok()
    }

    pub fn connect(
        &mut self,
        source: NodeId,
        target: NodeId,
        from: Option<&str>,
        to: Option<&str>,
        label: Option<String>,
    ) -> Result<EdgeId, String> {
        let (a, b, existing) = self.check_connection(source, target, from, to)?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let id = EdgeId(self.next_edge_id);
        let edge = Edge {
            id,
            source,
            target,
            source_port: a.id.clone(),
            target_port: b.id.clone(),
            label,
            revision: 0,
        };
        self.insert_edge(edge);
        Ok(id)
    }

    fn insert_edge(&mut self, mut edge: Edge) {
        let id = edge.id;
        self.next_edge_id = self.next_edge_id.max(id.0 + 1);
        edge.revision = self.record(DocumentChange::Edge(id));
        self.edge_index.insert(id, self.edges.len());
        self.incident.entry(edge.source).or_default().push(id);
        self.incident.entry(edge.target).or_default().push(id);
        self.edges.push(edge);
    }

    pub fn set_ports(&mut self, id: NodeId, ports: Vec<Port>) -> Result<(), String> {
        self.validate_port_update(id, &ports)?;
        let i = self.node_index[&id];
        if self.nodes[i].ports.as_ref() != ports.as_slice() {
            self.nodes[i].ports = ports.into();
            self.mark_node_changed(i);
        }
        Ok(())
    }

    pub fn from_parts(nodes: Vec<Node>, edges: Vec<Edge>) -> Result<Self, String> {
        let mut doc = Self::new();
        for mut node in nodes {
            let id = node.id;
            if !(1..9_007_199_254_740_991).contains(&id.0)
                || doc.node_index.insert(id, doc.nodes.len()).is_some()
            {
                return Err(format!("节点 ID 无效或重复：{id}"));
            }
            crate::validate_ports(node.kind, &node.ports)?;
            doc.next_node_id = doc.next_node_id.max(id.0 + 1);
            node.revision = doc.record(DocumentChange::Node(id));
            doc.nodes.push(node);
        }
        for edge in edges {
            if !(1..9_007_199_254_740_991).contains(&edge.id.0) || doc.edge(edge.id).is_some() {
                return Err(format!("连线 ID 无效或重复：{}", edge.id));
            }
            let (_, _, existing) = doc.check_connection(
                edge.source,
                edge.target,
                Some(&edge.source_port),
                Some(&edge.target_port),
            )?;
            if existing.is_some() {
                return Err(format!("重复连线 {}", edge.id));
            }
            doc.insert_edge(edge);
        }
        Ok(doc)
    }

    pub fn node_slot(&self, id: NodeId) -> Option<usize> {
        self.node_index.get(&id).copied()
    }
    pub fn edge_slot(&self, id: EdgeId) -> Option<usize> {
        self.edge_index.get(&id).copied()
    }

    /// 保存原顺序，撤销删除后重叠节点的绘制和命中顺序保持一致。
    pub fn restore_removed(
        &mut self,
        nodes: Vec<(usize, Node)>,
        edges: Vec<(usize, Edge)>,
    ) -> Result<(), String> {
        let mut all_nodes = self.nodes.clone();
        let mut all_edges = self.edges.clone();
        for (i, n) in nodes {
            if i > all_nodes.len() {
                return Err("节点顺序无效".into());
            }
            all_nodes.insert(i, n);
        }
        for (i, e) in edges {
            if i > all_edges.len() {
                return Err("边顺序无效".into());
            }
            all_edges.insert(i, e);
        }
        let mut restored = Self::from_parts(all_nodes, all_edges)?;
        restored.next_node_id = self.next_node_id.max(restored.next_node_id);
        restored.next_edge_id = self.next_edge_id.max(restored.next_edge_id);
        restored.revision += self.revision;
        restored.changes.recent.clear();
        *self = restored;
        Ok(())
    }

    /// 将节点移动到流程空间中的绝对位置。
    pub fn move_node(&mut self, id: NodeId, position: Point) -> bool {
        let Some(index) = self.node_index.get(&id).copied() else {
            return false;
        };
        let node = &mut self.nodes[index];
        if node.position == position {
            return true;
        }
        node.position = position;
        self.mark_node_changed(index);
        true
    }

    /// 修改节点的标题或详情。仅实际变化时递增修订号。
    pub fn set_node_content(
        &mut self,
        id: NodeId,
        title: Option<&str>,
        detail: Option<&str>,
    ) -> bool {
        let Some(index) = self.node_index.get(&id).copied() else {
            return false;
        };
        let mut changed = false;
        let node = &mut self.nodes[index];
        if let Some(title) = title
            && node.title != title
        {
            node.title = title.to_owned();
            changed = true;
        }
        if let Some(detail) = detail
            && node.detail != detail
        {
            node.detail = detail.to_owned();
            changed = true;
        }
        if changed {
            self.mark_node_changed(index);
        }
        true
    }

    /// 修改节点的尺寸。仅实际变化时递增修订号。
    pub fn set_node_size(&mut self, id: NodeId, size: Size) -> bool {
        let Some(index) = self.node_index.get(&id).copied() else {
            return false;
        };
        if self.nodes[index].size == size {
            return true;
        }
        self.nodes[index].size = size;
        self.mark_node_changed(index);
        true
    }

    /// 替换节点的视觉覆盖。仅实际变化时递增修订号。
    pub fn set_node_style(&mut self, id: NodeId, style: NodeStyleOverride) -> bool {
        let Some(index) = self.node_index.get(&id).copied() else {
            return false;
        };
        if self.nodes[index].style == style {
            return true;
        }
        self.nodes[index].style = style;
        self.mark_node_changed(index);
        true
    }

    /// Store or replace the template binding and prop values of a node.
    ///
    /// Returns `true` when the node exists. The node and document revisions
    /// advance only when the binding actually changes.
    pub fn set_node_template(&mut self, id: NodeId, template: Option<NodeTemplateBinding>) -> bool {
        let Some(index) = self.node_index.get(&id).copied() else {
            return false;
        };
        if self.nodes[index].template == template {
            return true;
        }
        self.nodes[index].template = template;
        self.mark_node_changed(index);
        true
    }

    /// Invalidate the derived visual data of a node without changing its
    /// business properties. Used when a renderer re-measures externally
    /// derived template content for unchanged props.
    pub fn touch_node(&mut self, id: NodeId) -> bool {
        let Some(index) = self.node_index.get(&id).copied() else {
            return false;
        };
        self.mark_node_changed(index);
        true
    }

    /// 删除节点以及所有与它相连的边。
    pub fn remove_node(&mut self, id: NodeId) -> bool {
        let before = self.nodes.len();
        self.nodes.retain(|node| node.id != id);
        if self.nodes.len() == before {
            return false;
        }
        self.edges
            .retain(|edge| edge.source != id && edge.target != id);
        self.rebuild_indices();
        true
    }

    /// 删除边，不影响其端点节点。
    pub fn remove_edge(&mut self, id: EdgeId) -> bool {
        let before = self.edges.len();
        self.edges.retain(|edge| edge.id != id);
        if self.edges.len() == before {
            return false;
        }
        self.rebuild_edge_indices();
        true
    }

    /// 批量删除时只压缩一次文档顺序并重建一次索引。
    pub fn remove_items(
        &mut self,
        nodes: impl IntoIterator<Item = NodeId>,
        edges: impl IntoIterator<Item = EdgeId>,
    ) {
        let nodes: HashSet<_> = nodes.into_iter().collect();
        let edges: HashSet<_> = edges.into_iter().collect();
        let before = (self.nodes.len(), self.edges.len());
        self.nodes.retain(|node| !nodes.contains(&node.id));
        self.edges.retain(|edge| {
            !edges.contains(&edge.id)
                && !nodes.contains(&edge.source)
                && !nodes.contains(&edge.target)
        });
        if before != (self.nodes.len(), self.edges.len()) {
            self.rebuild_indices();
        }
    }

    /// 所有节点在流程空间中的包围盒。
    pub fn bounds(&self) -> Option<Rect> {
        let mut nodes = self.nodes.iter();
        let first = nodes.next()?;
        Some(nodes.fold(first.bounds(), |bounds, node| bounds.union(node.bounds())))
    }

    /// 供上层布局和检查器使用的轻量邻接查询。
    pub fn edges_for_node(&self, id: NodeId) -> Vec<EdgeId> {
        self.incident_edges(id).to_vec()
    }

    /// 按文档顺序借用所有入边和出边。
    pub fn incident_edges(&self, id: NodeId) -> &[EdgeId] {
        self.incident.get(&id).map_or(&[], Vec::as_slice)
    }

    /// 删除所有悬空边。主要用于导入外部数据之后。
    pub fn prune_dangling_edges(&mut self) -> usize {
        let node_ids: HashSet<NodeId> = self.nodes.iter().map(|node| node.id).collect();
        let before = self.edges.len();
        self.edges
            .retain(|edge| node_ids.contains(&edge.source) && node_ids.contains(&edge.target));
        let removed = before - self.edges.len();
        if removed > 0 {
            self.rebuild_edge_indices();
        }
        removed
    }

    /// 构建文档中两个节点之间的默认平滑路由。
    pub fn route(&self, edge: &Edge) -> Option<CubicRoute> {
        let source = self.node(edge.source)?;
        let target = self.node(edge.target)?;
        let a = source.ports.iter().find(|p| p.id == edge.source_port)?;
        let b = target.ports.iter().find(|p| p.id == edge.target_port)?;
        Some(crate::route_ports(
            a.position(source.bounds()),
            a.side,
            b.position(target.bounds()),
            b.side,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Document, NodeId, NodeId) {
        let mut doc = Document::new();
        let a = doc.add_node(
            NodeKind::Trigger,
            "Start",
            "Incoming request",
            Point::new(0.0, 0.0),
            Size::new(200.0, 90.0),
        );
        let b = doc.add_node(
            NodeKind::Output,
            "Finish",
            "Write result",
            Point::new(320.0, 0.0),
            Size::new(200.0, 90.0),
        );
        (doc, a, b)
    }

    #[test]
    fn cursors_are_independent_and_fall_back_after_deletions_or_overflow() {
        let (mut doc, a, b) = sample();
        let initial = doc.cursor();
        doc.move_node(a, Point::new(12.0, 5.0));
        let second = doc.cursor();
        let edge = doc.add_edge(a, b, None).unwrap();
        assert_eq!(doc.changes_since(&initial).unwrap().count(), 2);
        assert_eq!(doc.changes_since(&second).unwrap().count(), 1);
        assert!(doc.clone().changes_since(&initial).is_none());
        doc.remove_edge(edge);
        assert!(doc.changes_since(&second).is_none());
        let after_delete = doc.cursor();
        for _ in 0..1100 {
            doc.touch_node(b);
        }
        assert!(doc.changes_since(&after_delete).is_none());
        assert_eq!(doc.changes_since(&doc.cursor()).unwrap().count(), 0);
    }

    #[test]
    fn adjacency_tracks_parallel_edges_and_batch_removal_in_order() {
        let mut doc = Document::new();
        let a = doc.add_node(NodeKind::Action, "A", "", Point::ZERO, Size::ZERO);
        let b = doc.add_node(NodeKind::Action, "B", "", Point::ZERO, Size::ZERO);
        let mut ports = NodeKind::Action.default_ports().to_vec();
        let mut extra = ports[1].clone();
        extra.id = "extra".into();
        ports.push(extra);
        doc.set_ports(b, ports).unwrap();
        let c = doc.add_node(NodeKind::Action, "C", "", Point::ZERO, Size::ZERO);
        let ab = doc.add_edge(a, b, None).unwrap();
        let ba = doc.connect(b, a, Some("out"), None, None).unwrap();
        let bc = doc.connect(b, c, Some("out"), None, None).unwrap();
        let bc2 = doc.connect(b, c, Some("extra"), None, None).unwrap();
        assert_eq!(doc.incident_edges(b), &[ab, ba, bc, bc2]);
        assert!(doc.remove_edge(ba));
        assert_eq!(doc.incident_edges(a), &[ab]);
        doc.remove_items([a], [bc]);
        assert!(doc.incident_edges(a).is_empty());
        assert_eq!(doc.incident_edges(b), &[bc2]);
        assert_eq!(doc.incident_edges(c), &[bc2]);
        assert_eq!(doc.edge(bc2).unwrap().target, c);
        assert!(doc.edge(ab).is_none());
    }

    #[test]
    fn mutations_advance_document_and_item_revisions() {
        let (mut doc, a, b) = sample();
        let start = doc.revision();
        let node_a_before = doc.node(a).unwrap().revision;
        let node_b_before = doc.node(b).unwrap().revision;
        assert!(doc.move_node(a, Point::new(12.0, 4.0)));
        assert!(doc.revision() > start);
        assert!(doc.node(a).unwrap().revision > node_a_before);
        assert_eq!(doc.node(b).unwrap().revision, node_b_before);

        let moved = doc.revision();
        assert!(doc.move_node(a, Point::new(12.0, 4.0)));
        assert_eq!(doc.revision(), moved, "a no-op move must not invalidate");
    }

    #[test]
    fn removing_a_node_removes_its_edges() {
        let (mut doc, a, b) = sample();
        assert!(doc.add_edge(a, b, Some("done".to_string())).is_some());
        assert_eq!(doc.edges().len(), 1);
        assert!(doc.remove_node(a));
        assert!(doc.node(a).is_none());
        assert!(doc.edges().is_empty());
        assert!(doc.remove_node(a) == false);
    }

    #[test]
    fn invalid_edges_are_rejected() {
        let (mut doc, a, _b) = sample();
        assert!(doc.add_edge(a, a, None).is_none());
        assert!(doc.add_edge(a, NodeId(999), None).is_none());
        assert!(doc.edges().is_empty());
    }

    #[test]
    fn bounds_cover_all_nodes() {
        let (mut doc, _a, _b) = sample();
        let c = doc.add_node(
            NodeKind::Note,
            "Far",
            "",
            Point::new(-100.0, 300.0),
            Size::new(50.0, 40.0),
        );
        let bounds = doc.bounds().unwrap();
        assert_eq!(bounds.min(), Point::new(-100.0, 0.0));
        assert_eq!(bounds.max(), Point::new(520.0, 340.0));
        assert!(doc.remove_node(c));
    }

    #[test]
    fn routes_exist_only_for_connected_nodes() {
        let (mut doc, a, b) = sample();
        let edge_id = doc.add_edge(a, b, None).unwrap();
        let route = doc.route(doc.edge(edge_id).unwrap()).unwrap();
        assert_eq!(route.start, Point::new(200.0, 45.0));
        assert_eq!(route.end, Point::new(320.0, 45.0));
    }

    #[test]
    fn lookups_stay_correct_after_removals() {
        let (mut doc, a, b) = sample();
        let edge = doc.add_edge(a, b, None).unwrap();
        assert!(doc.remove_node(a));
        assert!(doc.node(a).is_none());
        assert!(doc.edge(edge).is_none());
        assert_eq!(doc.node(b).unwrap().title, "Finish");

        let c = doc.add_node(
            NodeKind::Action,
            "Added after removal",
            "",
            Point::new(0.0, 200.0),
            Size::new(200.0, 90.0),
        );
        assert_eq!(doc.node(c).unwrap().title, "Added after removal");
        assert!(doc.edge(edge).is_none());
    }

    #[test]
    fn node_content_size_and_style_can_be_updated_without_touching_other_nodes() {
        let (mut doc, a, b) = sample();
        let b_revision = doc.node(b).unwrap().revision;
        let before = doc.revision();
        assert!(doc.set_node_content(a, Some("Renamed"), Some("Updated detail")));
        assert!(doc.revision() > before);
        assert_eq!(doc.node(a).unwrap().title, "Renamed");
        assert_eq!(doc.node(a).unwrap().detail, "Updated detail");
        assert_eq!(doc.node(b).unwrap().revision, b_revision);

        let after_content = doc.revision();
        assert!(doc.set_node_content(a, Some("Renamed"), Some("Updated detail")));
        assert_eq!(doc.revision(), after_content);

        let size = Size::new(260.0, 104.0);
        assert!(doc.set_node_size(a, size));
        assert_eq!(doc.node(a).unwrap().size, size);

        let style = NodeStyleOverride {
            badge: Some("LLM".to_string()),
            category: Some("AI GENERATION".to_string()),
            accent: Some(0xc026d3),
            tint: Some(0xfae8ff),
        };
        assert!(doc.set_node_style(a, style.clone()));
        assert_eq!(doc.node(a).unwrap().style, style);
        assert!(!doc.set_node_style(NodeId(999), style));
    }

    #[test]
    fn template_binding_and_derived_touch_follow_revision_rules() {
        let (mut doc, node, other) = sample();
        let mut props = BTreeMap::new();
        props.insert("title".to_owned(), "Draft reply".to_owned());
        let binding = NodeTemplateBinding {
            template: "llm-card".to_owned(),
            props: props.clone(),
        };

        let before = doc.revision();
        assert!(doc.set_node_template(node, Some(binding.clone())));
        assert!(doc.revision() > before);
        assert_eq!(doc.node(node).unwrap().template.as_ref(), Some(&binding));
        assert_eq!(
            doc.node(node).unwrap().template.as_ref().unwrap().props,
            props
        );

        let revision = doc.revision();
        assert!(doc.set_node_template(node, Some(binding)));
        assert_eq!(doc.revision(), revision, "same binding must be a no-op");

        let other_revision = doc.node(other).unwrap().revision;
        assert!(doc.touch_node(node));
        assert_eq!(doc.node(other).unwrap().revision, other_revision);
        assert!(doc.touch_node(NodeId(999)) == false);
    }
}
