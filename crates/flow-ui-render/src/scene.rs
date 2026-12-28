//! 从 `flow_core::Document` 派生、与 GPU 无关的保留式场景。
//!
//! 这一层让重复帧保持低开销：视觉描述按条目修订号重建，边路由只在端点变化
//! 时刷新，而选择、平移和缩放永远不会触碰已缓存的几何数据。

use std::collections::HashMap;
use std::sync::Arc;

use flow_core::model::{DocumentChange, DocumentCursor, Edge, Node};
use flow_core::{
    CubicRoute, Direction, Document, EdgeId, NodeId, NodeKind, Point, Port, Rect, Size,
};

use crate::spatial::SpatialIndex;
use crate::template::NodeRenderSpec;
use crate::{color::Color, theme::Theme};

/// 端口开始显示并允许发起连线的最低缩放比例。
pub const PORT_VISIBLE_MIN_ZOOM: f32 = 0.28;

/// 返回节点是否允许在左侧接收连线。触发器和备注节点只读。
pub const fn allows_input(kind: NodeKind) -> bool {
    kind.allows(Direction::Input)
}

/// 返回节点是否允许从右侧发起连线。输出节点和备注节点没有输出端口。
pub const fn allows_output(kind: NodeKind) -> bool {
    kind.allows(Direction::Output)
}

/// 首个输入端口的位置。旧调用方在没有端口时仍拿到左侧中点。
pub fn input_port(node: &NodeVisual) -> Point {
    node.ports
        .iter()
        .find(|p| p.direction == Direction::Input)
        .map(|p| p.position(node.bounds))
        .unwrap_or_else(|| Point::new(node.bounds.min().x, node.bounds.center().y))
}

/// 首个输出端口的位置。旧调用方在没有端口时仍拿到右侧中点。
pub fn output_port(node: &NodeVisual) -> Point {
    node.ports
        .iter()
        .find(|p| p.direction == Direction::Output)
        .map(|p| p.position(node.bounds))
        .unwrap_or_else(|| Point::new(node.bounds.max().x, node.bounds.center().y))
}

/// 流程空间中单个节点的视觉描述。
#[derive(Debug, Clone, PartialEq)]
pub struct NodeVisual {
    pub id: NodeId,
    pub kind: NodeKind,
    pub ports: Arc<[Port]>,
    pub bounds: Rect,
    pub corner_radius: f32,
    pub title: String,
    pub detail: String,
    /// 徽标中实际显示的短标记，优先使用节点自身的样式覆盖。
    pub badge: String,
    /// 页脚中实际显示的类别名称，优先使用节点自身的样式覆盖。
    pub category: String,
    pub fill: Color,
    pub border: Color,
    pub accent: Color,
    pub tint: Color,
    /// 自定义模板的外观。内置卡片继续使用上面这些固定字段。
    pub content: NodeContentVisual,
}

impl NodeVisual {
    pub fn overview_fill(&self) -> Color {
        use crate::RenderVNode;
        if let NodeContentVisual::Template(spec) = &self.content
            && let Some(root) = &spec.tree
        {
            let style = match root {
                RenderVNode::Box { style, .. }
                | RenderVNode::Text { style, .. }
                | RenderVNode::Image { style, .. } => style,
            };
            if let Some(color) = style.background_color {
                return color.to_color();
            }
        }
        self.fill
    }
}

/// 节点视觉内容的来源。模板的绘制描述完全由 `flow-ui-render` 之外的浏览器
/// 转换层生成；场景只持有已经校验过的不可变快照。
#[derive(Debug, Clone, PartialEq)]
pub enum NodeContentVisual {
    BuiltinCard,
    Template(Arc<NodeRenderSpec>),
}

/// 单条边的视觉描述，包含其缓存的路径和包围盒。
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeVisual {
    pub id: EdgeId,
    pub source: NodeId,
    pub target: NodeId,
    pub route: CubicRoute,
    pub bounds: Rect,
    pub label: Option<String>,
    pub width: f32,
    pub color: Color,
}

/// 一次场景同步产生的统计计数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncStats {
    pub nodes_rebuilt: usize,
    pub edges_rebuilt: usize,
    pub nodes_removed: usize,
    pub edges_removed: usize,
    pub nodes_reused: usize,
    pub edges_reused: usize,
    pub nodes_total: usize,
    pub edges_total: usize,
}

impl SyncStats {
    pub fn changed(&self) -> bool {
        self.nodes_rebuilt + self.edges_rebuilt + self.nodes_removed + self.edges_removed > 0
    }
}

/// 流程空间中的命中测试结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Node(NodeId),
    Edge(EdgeId),
}

#[derive(Clone)]
struct CachedNode {
    visual: NodeVisual,
    revision: u64,
}

#[derive(Clone)]
struct CachedEdge {
    visual: EdgeVisual,
    edge_revision: u64,
}

/// 增量维护的渲染场景。
///
/// `Document` 始终是唯一真源。文档变化后应调用 [`SceneCache::sync`]；
/// 相机和选择变化不需要同步。
#[derive(Clone, Default)]
pub struct SceneCache {
    nodes: Vec<CachedNode>,
    edges: Vec<CachedEdge>,
    node_slots: HashMap<NodeId, usize>,
    edge_slots: HashMap<EdgeId, usize>,
    node_index: SpatialIndex,
    edge_index: SpatialIndex,
    cursor: Option<DocumentCursor>,
    theme: Option<Theme>,
    generation: u64,
    last_sync: SyncStats,
}

impl SceneCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 场景单调递增的修订号。只有视觉数据发生变化时才会递增。
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn last_sync(&self) -> SyncStats {
        self.last_sync
    }

    /// 后端用文档槽位更新常驻缓冲区前，必须确认场景对应同一文档的最新修订。
    pub fn synced_theme(&self, document: &Document) -> Option<&Theme> {
        let mut changes = document.changes_since(self.cursor.as_ref()?)?;
        if changes.next().is_some() {
            return None;
        }
        self.theme.as_ref()
    }

    /// 重置场景时保留递增的 generation，避免复用旧一帧的派生资源。
    pub fn clear(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }

    pub fn sync(&mut self, document: &Document, theme: &Theme) {
        self.sync_with_renders(document, theme, &HashMap::new());
    }

    /// 模板内容变化时由调用方通过文档的模板更新或 touch_node 推进修订号。
    pub fn sync_with_renders(
        &mut self,
        document: &Document,
        theme: &Theme,
        renders: &HashMap<NodeId, Arc<NodeRenderSpec>>,
    ) {
        let mut stats = SyncStats {
            nodes_total: document.nodes().len(),
            edges_total: document.edges().len(),
            ..SyncStats::default()
        };
        let same_source = self
            .cursor
            .as_ref()
            .is_some_and(|cursor| document.owns_cursor(cursor))
            && self.theme.as_ref() == Some(theme);
        let changes = self
            .cursor
            .as_ref()
            .and_then(|cursor| document.changes_since(cursor));
        if same_source && let Some(changes) = changes {
            for change in changes {
                match change {
                    DocumentChange::Node(id) => {
                        let node = document.node(id).unwrap();
                        let moved = self.node(id).is_some_and(|old| {
                            old.bounds != node.bounds() || old.ports != node.ports
                        });
                        if !self.sync_node(node, theme, renders) {
                            continue;
                        }
                        stats.nodes_rebuilt += 1;
                        if !moved {
                            continue;
                        }
                        for &edge_id in document.incident_edges(id) {
                            // 新边按自己的变更顺序追加，以免破坏叠放顺序。
                            if self.edge_slots.contains_key(&edge_id) {
                                let edge = document.edge(edge_id).unwrap();
                                stats.edges_rebuilt +=
                                    self.sync_edge(document, edge, theme) as usize;
                            }
                        }
                    }
                    DocumentChange::Edge(id) => {
                        let edge = document.edge(id).unwrap();
                        stats.edges_rebuilt += self.sync_edge(document, edge, theme) as usize;
                    }
                }
            }
        } else {
            self.reconcile(document, same_source, &mut stats);
            for node in document.nodes() {
                stats.nodes_rebuilt += self.sync_node(node, theme, renders) as usize;
            }
            for edge in document.edges() {
                stats.edges_rebuilt += self.sync_edge(document, edge, theme) as usize;
            }
            self.theme = Some(theme.clone());
        }
        self.cursor = Some(document.cursor());
        stats.nodes_reused = stats.nodes_total - stats.nodes_rebuilt;
        stats.edges_reused = stats.edges_total - stats.edges_rebuilt;
        if stats.changed() {
            self.generation = self.generation.wrapping_add(1);
        }
        self.last_sync = stats;
    }

    // 删除会压缩数组。存活项保持原顺序，后续新增项只会追加在末尾。
    fn reconcile(&mut self, document: &Document, same_source: bool, stats: &mut SyncStats) {
        let old_nodes = self.nodes.len();
        let old_edges = self.edges.len();
        self.nodes
            .retain(|n| same_source && document.node(n.visual.id).is_some());
        self.edges
            .retain(|e| same_source && document.edge(e.visual.id).is_some());
        stats.nodes_removed = old_nodes - self.nodes.len();
        stats.edges_removed = old_edges - self.edges.len();

        if stats.nodes_removed > 0 {
            self.node_index = SpatialIndex::default();
            self.node_slots.clear();
            for (slot, node) in self.nodes.iter().enumerate() {
                self.node_slots.insert(node.visual.id, slot);
                self.node_index.insert(slot, node.visual.bounds);
            }
        }
        if stats.edges_removed > 0 {
            self.edge_index = SpatialIndex::default();
            self.edge_slots.clear();
            for (slot, edge) in self.edges.iter().enumerate() {
                self.edge_slots.insert(edge.visual.id, slot);
                self.edge_index.insert(slot, edge.visual.bounds);
            }
        }
        let new_nodes = stats.nodes_total - self.nodes.len();
        let new_edges = stats.edges_total - self.edges.len();
        self.nodes.reserve(new_nodes);
        self.edges.reserve(new_edges);
        self.node_slots.reserve(new_nodes);
        self.edge_slots.reserve(new_edges);
    }

    fn sync_node(
        &mut self,
        node: &Node,
        theme: &Theme,
        renders: &HashMap<NodeId, Arc<NodeRenderSpec>>,
    ) -> bool {
        let slot = self.node_slots.get(&node.id).copied();
        if slot.is_some_and(|i| self.nodes[i].revision == node.revision) {
            return false;
        }
        let visual = NodeVisual {
            id: node.id,
            kind: node.kind,
            ports: node.ports.clone(),
            bounds: node.bounds(),
            corner_radius: theme.node_corner_radius,
            title: node.title.clone(),
            detail: node.detail.clone(),
            badge: node
                .style
                .badge
                .clone()
                .unwrap_or_else(|| node.kind.mark().to_owned()),
            category: node
                .style
                .category
                .clone()
                .unwrap_or_else(|| node.kind.label().to_owned()),
            fill: theme.node_fill,
            border: theme.node_border,
            accent: node
                .style
                .accent
                .map(Color::from_hex)
                .unwrap_or_else(|| theme.node_accent(node.kind)),
            tint: node
                .style
                .tint
                .map(Color::from_hex)
                .unwrap_or_else(|| theme.node_tint(node.kind)),
            content: renders
                .get(&node.id)
                .cloned()
                .map(NodeContentVisual::Template)
                .unwrap_or(NodeContentVisual::BuiltinCard),
        };
        let cached = CachedNode {
            visual,
            revision: node.revision,
        };
        if let Some(i) = slot {
            self.node_index
                .update(i, self.nodes[i].visual.bounds, cached.visual.bounds);
            self.nodes[i] = cached;
        } else {
            let i = self.nodes.len();
            self.node_slots.insert(node.id, i);
            self.node_index.insert(i, cached.visual.bounds);
            self.nodes.push(cached);
        }
        true
    }

    fn sync_edge(&mut self, document: &Document, edge: &Edge, theme: &Theme) -> bool {
        let route = document.route(edge).expect("文档中的边必须有两个端点");
        let slot = self.edge_slots.get(&edge.id).copied();
        if let Some(i) = slot {
            let cached = &self.edges[i];
            if cached.edge_revision == edge.revision && cached.visual.route == route {
                return false;
            }
        }
        let visual = EdgeVisual {
            id: edge.id,
            source: edge.source,
            target: edge.target,
            bounds: route.bounds(),
            route,
            label: edge.label.clone(),
            width: theme.edge_width,
            color: theme.edge,
        };
        let cached = CachedEdge {
            visual,
            edge_revision: edge.revision,
        };
        if let Some(i) = slot {
            self.edge_index
                .update(i, self.edges[i].visual.bounds, cached.visual.bounds);
            self.edges[i] = cached;
        } else {
            let i = self.edges.len();
            self.edge_slots.insert(edge.id, i);
            self.edge_index.insert(i, cached.visual.bounds);
            self.edges.push(cached);
        }
        true
    }

    pub fn node(&self, id: NodeId) -> Option<&NodeVisual> {
        self.node_slots.get(&id).map(|&i| &self.nodes[i].visual)
    }

    pub fn edge(&self, id: EdgeId) -> Option<&EdgeVisual> {
        self.edge_slots.get(&id).map(|&i| &self.edges[i].visual)
    }

    pub fn nodes(&self) -> impl Iterator<Item = &NodeVisual> + '_ {
        self.nodes.iter().map(|n| &n.visual)
    }

    pub fn edges(&self) -> impl Iterator<Item = &EdgeVisual> + '_ {
        self.edges.iter().map(|e| &e.visual)
    }

    pub fn visible_nodes(&self, rect: Rect) -> impl DoubleEndedIterator<Item = &NodeVisual> {
        self.node_index
            .query(&self.nodes, rect)
            .map(|n| &n.visual)
            .filter(move |node| node.bounds.intersects(rect))
    }

    pub fn visible_edges(&self, rect: Rect) -> impl DoubleEndedIterator<Item = &EdgeVisual> {
        self.edge_index
            .query(&self.edges, rect)
            .map(|e| &e.visual)
            .filter(move |edge| edge.bounds.intersects(rect))
    }

    /// 返回流程空间某点下方最上层的节点或边。
    ///
    /// 节点绘制在边之上，因此先检测节点。边会按折线近似，并使用宽松的
    /// 屏幕空间容差（`5px / zoom`）。
    pub fn hit_test(&self, world_point: Point, zoom: f32) -> Option<HitTarget> {
        let point = Rect::new(world_point, Size::ZERO);
        if let Some(node) = self.visible_nodes(point).next_back() {
            return Some(HitTarget::Node(node.id));
        }

        let tolerance = 5.0 / zoom.max(0.01);
        let width = self.theme.as_ref()?.edge_width;
        self.visible_edges(point.expand(tolerance + width))
            .rev()
            .find(|edge| edge.route.distance_to_point(world_point) <= tolerance + edge.width * 0.5)
            .map(|edge| HitTarget::Edge(edge.id))
    }

    pub fn output_port_at(&self, p: Point, tolerance: f32) -> Option<NodeId> {
        self.port_at(p, tolerance, Direction::Output, None)
            .map(|v| v.0)
    }

    pub fn connection_target(&self, p: Point, tolerance: f32, source: NodeId) -> Option<NodeId> {
        self.port_at(p, tolerance, Direction::Input, Some(source))
            .map(|v| v.0)
    }

    pub fn port_at(
        &self,
        p: Point,
        tolerance: f32,
        direction: Direction,
        exclude: Option<NodeId>,
    ) -> Option<(NodeId, usize)> {
        let rect = Rect::new(p, Size::ZERO).expand(tolerance.max(0.0));
        let mut body = None;
        for node in self.visible_nodes(rect).rev() {
            if Some(node.id) == exclude {
                continue;
            }
            let nearest = node
                .ports
                .iter()
                .enumerate()
                .filter(|(_, port)| port.direction == direction)
                .map(|(i, port)| (i, port.position(node.bounds).distance_to(p)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((i, d)) = nearest
                && d <= tolerance
            {
                return Some((node.id, i));
            }
            if direction == Direction::Input && body.is_none() && node.bounds.contains(p) {
                body = Some(nearest.map(|(i, _)| (node.id, i)));
            }
        }
        body.flatten()
    }

    /// 按文档顺序返回与流程空间框选矩形相交的节点。
    pub fn nodes_in_rect(&self, world_rect: Rect) -> Vec<NodeId> {
        self.visible_nodes(world_rect).map(|node| node.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_core::{NodeKind, Point, Size};

    fn demo() -> (Document, NodeId, NodeId) {
        let mut document = Document::new();
        let source = document.add_node(
            NodeKind::Trigger,
            "Lead created",
            "From website",
            Point::new(0.0, 0.0),
            Size::new(220.0, 96.0),
        );
        let target = document.add_node(
            NodeKind::Action,
            "Enrich lead",
            "Company + role",
            Point::new(380.0, 0.0),
            Size::new(220.0, 96.0),
        );
        document.add_edge(source, target, Some("live".to_string()));
        (document, source, target)
    }

    #[test]
    fn interleaved_edits_rebuild_shared_edges_once_in_document_order() {
        let (mut doc, a, b) = demo();
        let mut scene = SceneCache::new();
        let theme = Theme::default();
        scene.sync(&doc, &theme);
        doc.move_node(a, Point::new(-32.0, 0.0));
        let c = doc.add_node(
            NodeKind::Action,
            "C",
            "",
            Point::new(820.0, 0.0),
            Size::new(150.0, 70.0),
        );
        doc.add_edge(c, b, None);
        doc.add_edge(a, c, None);
        doc.move_node(b, Point::new(480.0, 10.0));
        doc.move_node(a, Point::new(-90.0, 50.0));
        scene.sync(&doc, &theme);
        assert_eq!(scene.last_sync().nodes_rebuilt, 3);
        assert_eq!(scene.last_sync().edges_rebuilt, 3);
        assert!(
            scene
                .edges()
                .map(|e| e.id)
                .eq(doc.edges().iter().map(|e| e.id))
        );
        for edge in doc.edges() {
            assert_eq!(scene.edge(edge.id).unwrap().route, doc.route(edge).unwrap());
        }
    }

    #[test]
    fn fallback_handles_history_overflow_document_replacement_and_theme_changes() {
        let (mut doc, a, _) = demo();
        let mut scene = SceneCache::new();
        let mut theme = Theme::default();
        scene.sync(&doc, &theme);
        for i in 1..=1100 {
            doc.move_node(a, Point::new(i as f32, -25.0));
        }
        scene.sync(&doc, &theme);
        assert_eq!(scene.node(a).unwrap().bounds.origin.x, 1100.0);
        assert_eq!(scene.last_sync().nodes_reused, 1);
        let mut other = doc.clone();
        doc.move_node(a, Point::new(-50.0, -50.0));
        other.move_node(a, Point::new(560.0, 300.0));
        scene.sync(&doc, &theme);
        assert_eq!(doc.revision(), other.revision());
        scene.sync(&other, &theme);
        assert_eq!(
            scene.node(a).unwrap().bounds,
            other.node(a).unwrap().bounds()
        );
        theme.edge_width = 20.0;
        scene.sync(&other, &theme);
        assert_eq!(scene.edge(EdgeId(1)).unwrap().width, 20.0);
    }

    #[test]
    fn indexed_queries_match_linear_scans_after_moving_and_compacting() {
        let mut doc = Document::new();
        let mut ids = Vec::new();
        for i in 0..320 {
            let pos = Point::new((i % 20 - 10) as f32 * 384.0, (i / 20 - 8) as f32 * 200.0);
            let id = doc.add_node(NodeKind::Action, "Card", "", pos, Size::new(384.0, 90.0));
            ids.push(id);
            if i > 0 {
                doc.add_edge(ids[i as usize - 1], id, None);
            }
        }
        let mut scene = SceneCache::new();
        let theme = Theme::default();
        scene.sync(&doc, &theme);
        for pass in 0..3 {
            if pass == 1 {
                doc.move_node(ids[3], Point::new(-500_000.0, -100.0));
                doc.move_node(ids[280], Point::ZERO);
                doc.set_node_size(ids[280], Size::new(830.0, 500.0));
            } else if pass == 2 {
                doc.remove_items([ids[2], ids[55], ids[250]], [EdgeId(310)]);
                doc.move_node(ids[3], Point::new(30.0, 0.0));
            }
            scene.sync(&doc, &theme);
            let mut reference = SceneCache::new();
            reference.sync(&doc, &theme);
            assert!(scene.nodes().eq(reference.nodes()));
            assert!(scene.edges().eq(reference.edges()));
            for i in -12..=12 {
                let origin = Point::new(i as f32 * 384.0, (i % 5) as f32 * 200.0);
                for size in [Size::ZERO, Size::new(420.0, 405.0), Size::new(1e12, 1e12)] {
                    let rect = Rect::new(origin, size);
                    assert!(
                        scene
                            .visible_nodes(rect)
                            .eq(reference.nodes().filter(|n| n.bounds.intersects(rect)))
                    );
                    assert!(
                        scene
                            .visible_edges(rect)
                            .eq(reference.edges().filter(|e| e.bounds.intersects(rect)))
                    );
                }
            }
        }
        assert_eq!(
            scene.hit_test(Point::new(45.0, 20.0), 1.0),
            Some(HitTarget::Node(ids[280]))
        );
        assert_eq!(
            scene.output_port_at(Point::new(832.0, 250.0), 4.0),
            Some(ids[280])
        );
        assert_eq!(
            scene.connection_target(Point::new(-2.0, 250.0), 4.0, ids[3]),
            Some(ids[280])
        );
    }

    #[test]
    fn second_sync_reuses_everything() {
        let (document, _, _) = demo();
        let theme = Theme::default();
        let mut scene = SceneCache::new();
        scene.sync(&document, &theme);
        assert_eq!(scene.last_sync().nodes_rebuilt, 2);
        assert_eq!(scene.last_sync().edges_rebuilt, 1);
        let generation = scene.generation();

        scene.sync(&document, &theme);
        assert_eq!(scene.last_sync().nodes_rebuilt, 0);
        assert_eq!(scene.last_sync().edges_rebuilt, 0);
        assert_eq!(scene.last_sync().nodes_reused, 2);
        assert_eq!(scene.last_sync().edges_reused, 1);
        assert_eq!(scene.generation(), generation);
    }

    #[test]
    fn moving_a_node_rebuilds_it_and_its_edges_only() {
        let (mut document, source, _) = demo();
        let theme = Theme::default();
        let mut scene = SceneCache::new();
        scene.sync(&document, &theme);
        document.move_node(source, Point::new(0.0, 140.0));
        scene.sync(&document, &theme);
        let stats = scene.last_sync();
        assert_eq!(stats.nodes_rebuilt, 1);
        assert_eq!(stats.nodes_reused, 1);
        assert_eq!(stats.edges_rebuilt, 1);
        assert_eq!(scene.node(source).unwrap().bounds.origin.y, 140.0);
        assert_eq!(scene.edge(EdgeId(1)).unwrap().route.start.y, 188.0);
        assert!(scene.generation() > 1);
    }

    #[test]
    fn removing_a_node_drops_its_edge_from_scene() {
        let (mut document, source, _) = demo();
        let theme = Theme::default();
        let mut scene = SceneCache::new();
        scene.sync(&document, &theme);
        document.remove_node(source);
        scene.sync(&document, &theme);
        assert_eq!(scene.last_sync().nodes_removed, 1);
        assert_eq!(scene.last_sync().edges_removed, 1);
        assert_eq!(scene.nodes().count(), 1);
        assert_eq!(scene.edges().count(), 0);
    }

    #[test]
    fn hit_test_prefers_nodes_and_respects_zoom_for_edges() {
        let (document, source, _) = demo();
        let theme = Theme::default();
        let mut scene = SceneCache::new();
        scene.sync(&document, &theme);
        assert_eq!(
            scene.hit_test(Point::new(50.0, 50.0), 1.0),
            Some(HitTarget::Node(source))
        );
        let edge_mid = scene.edge(EdgeId(1)).unwrap().route.midpoint();
        assert_eq!(
            scene.hit_test(Point::new(edge_mid.x, edge_mid.y + 2.0), 1.0),
            Some(HitTarget::Edge(EdgeId(1)))
        );
        assert_eq!(scene.hit_test(Point::new(2000.0, 2000.0), 1.0), None);
    }

    #[test]
    fn visibility_uses_world_bounds() {
        let (document, _, _) = demo();
        let mut scene = SceneCache::new();
        scene.sync(&document, &Theme::default());
        let near = Rect::new(Point::new(0.0, 0.0), flow_core::Size::new(300.0, 200.0));
        let far = Rect::new(
            Point::new(5000.0, 5000.0),
            flow_core::Size::new(300.0, 200.0),
        );
        assert_eq!(scene.visible_nodes(near).count(), 1);
        assert_eq!(scene.visible_edges(near).count(), 1);
        assert_eq!(scene.visible_nodes(far).count(), 0);
        assert_eq!(scene.visible_edges(far).count(), 0);
    }

    #[test]
    fn large_graph_moves_only_the_touched_node_and_incident_edges() {
        let mut document = Document::new();
        let columns = 32usize;
        let rows = 24usize;
        let mut ids = Vec::with_capacity(columns * rows);
        for row in 0..rows {
            for column in 0..columns {
                ids.push(document.add_node(
                    NodeKind::Action,
                    format!("Step {}", row * columns + column),
                    "Generated",
                    Point::new(column as f32 * 280.0, row as f32 * 140.0),
                    Size::new(236.0, 98.0),
                ));
            }
        }
        for row in 0..rows {
            for column in 0..columns {
                let index = row * columns + column;
                if column + 1 < columns {
                    document.add_edge(ids[index], ids[index + 1], None);
                }
                if row + 1 < rows {
                    document.add_edge(ids[index], ids[index + columns], None);
                }
            }
        }
        let mut scene = SceneCache::new();
        let theme = Theme::default();
        scene.sync(&document, &theme);
        assert_eq!(scene.nodes().count(), columns * rows);
        assert_eq!(
            scene.edges().count(),
            rows * (columns - 1) + columns * (rows - 1)
        );

        let touched = ids[columns * 10 + 12];
        let degree = document.edges_for_node(touched).len();
        document.move_node(touched, Point::new(9000.0, 5000.0));
        scene.sync(&document, &theme);
        let stats = scene.last_sync();
        assert_eq!(stats.nodes_rebuilt, 1);
        assert_eq!(stats.nodes_reused, columns * rows - 1);
        assert_eq!(stats.edges_rebuilt, degree);
        assert_eq!(stats.edges_reused, scene.edges().count() - degree);
    }

    #[test]
    fn node_style_overrides_feed_the_visual_cache() {
        let (mut document, source, _) = demo();
        let mut scene = SceneCache::new();
        let theme = Theme::default();
        scene.sync(&document, &theme);
        assert_eq!(scene.node(source).unwrap().badge, "触");
        assert_eq!(
            scene.node(source).unwrap().accent,
            theme.node_accent(NodeKind::Trigger)
        );

        document.set_node_style(
            source,
            flow_core::NodeStyleOverride {
                badge: Some("WH".to_owned()),
                category: Some("WEBHOOK".to_owned()),
                accent: Some(0x0012a4d8),
                tint: Some(0x00e7f5ff),
            },
        );
        scene.sync(&document, &theme);
        let visual = scene.node(source).unwrap();
        assert_eq!(visual.badge, "WH");
        assert_eq!(visual.category, "WEBHOOK");
        assert_eq!(visual.accent.to_hex(), 0x12a4d8);
        assert_eq!(visual.tint.to_hex(), 0xe7f5ff);
        assert_eq!(scene.last_sync().nodes_rebuilt, 1);
        assert_eq!(scene.last_sync().edges_rebuilt, 0);
    }

    #[test]
    fn port_permissions_follow_node_kind() {
        assert!(allows_input(NodeKind::Action));
        assert!(allows_input(NodeKind::Ai));
        assert!(allows_input(NodeKind::Logic));
        assert!(allows_input(NodeKind::Output));
        assert!(!allows_input(NodeKind::Trigger));
        assert!(!allows_input(NodeKind::Note));

        assert!(allows_output(NodeKind::Trigger));
        assert!(allows_output(NodeKind::Action));
        assert!(allows_output(NodeKind::Ai));
        assert!(allows_output(NodeKind::Logic));
        assert!(!allows_output(NodeKind::Output));
        assert!(!allows_output(NodeKind::Note));
    }

    #[test]
    fn connection_targets_prefer_ports_and_reject_invalid_nodes() {
        let (document, source, target) = demo();
        let mut scene = SceneCache::new();
        scene.sync(&document, &Theme::default());

        let source_node = scene.node(source).unwrap();
        let target_node = scene.node(target).unwrap();
        assert_eq!(output_port(source_node), Point::new(220.0, 48.0));
        assert_eq!(input_port(target_node), Point::new(380.0, 48.0));
        assert_eq!(
            scene.output_port_at(Point::new(223.0, 49.0), 8.0),
            Some(source)
        );
        assert_eq!(
            scene.connection_target(Point::new(383.0, 49.0), 8.0, source),
            Some(target)
        );
        assert_eq!(
            scene.connection_target(Point::new(500.0, 50.0), 8.0, source),
            Some(target)
        );
        assert_eq!(
            scene.connection_target(Point::new(50.0, 50.0), 8.0, source),
            None
        );
        // 触发器不允许接收连线，即使指针正好位于其输入端口位置。
        assert_eq!(
            scene.connection_target(Point::new(0.0, 48.0), 8.0, target),
            None
        );
        assert_eq!(scene.output_port_at(Point::new(1000.0, 1000.0), 8.0), None);
    }

    #[test]
    fn template_content_is_attached_to_the_node_visual_and_rebuilt_by_revision() {
        use crate::template::{RenderBounds, RenderColor, RenderNode};

        let (mut document, source, target) = demo();
        let theme = Theme::default();
        let make_spec = |opacity| {
            Arc::new(NodeRenderSpec {
                version: 1,
                width: 220.0,
                height: 96.0,
                ops: vec![RenderNode::Rect {
                    bounds: RenderBounds {
                        x: 0.0,
                        y: 0.0,
                        width: 220.0,
                        height: 96.0,
                    },
                    radii: [12.0; 4],
                    fill: Some(RenderColor {
                        r: 1.0,
                        g: opacity,
                        b: 1.0,
                        a: 1.0,
                    }),
                    stroke: None,
                }],
                tree: None,
            })
        };
        let first = make_spec(1.0);
        let mut renders = HashMap::new();
        renders.insert(source, first.clone());

        let mut scene = SceneCache::new();
        scene.sync_with_renders(&document, &theme, &renders);
        assert_eq!(
            scene.node(source).unwrap().content,
            NodeContentVisual::Template(first)
        );
        assert_eq!(
            scene.node(target).unwrap().content,
            NodeContentVisual::BuiltinCard
        );

        let generation = scene.generation();
        scene.sync_with_renders(&document, &theme, &renders);
        assert_eq!(scene.generation(), generation);
        assert_eq!(scene.last_sync().nodes_rebuilt, 0);

        // The template converter can produce a new drawing description for the
        // same props after an asset finishes loading. The document revision is
        // still the invalidation signal.
        let replacement = make_spec(0.5);
        renders.insert(source, replacement.clone());
        assert!(document.touch_node(source));
        scene.sync_with_renders(&document, &theme, &renders);
        assert_eq!(
            scene.node(source).unwrap().content,
            NodeContentVisual::Template(replacement)
        );
        assert_eq!(scene.last_sync().nodes_rebuilt, 1);
        assert!(scene.generation() > generation);
    }
}
