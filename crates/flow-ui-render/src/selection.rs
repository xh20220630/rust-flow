//! 选择是编辑器状态，而不是文档状态。将选择独立出来，选择变化时只需重绘
//! 覆盖层，无需重建场景几何。

use std::collections::BTreeSet;

use flow_core::{EdgeId, NodeId};

/// 当前选中的节点和边。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    nodes: BTreeSet<NodeId>,
    edges: BTreeSet<EdgeId>,
}

impl Selection {
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    pub fn len(&self) -> usize {
        self.nodes.len() + self.edges.len()
    }

    pub fn select_node(&mut self, id: NodeId) {
        self.nodes.clear();
        self.edges.clear();
        self.nodes.insert(id);
    }

    pub fn select_edge(&mut self, id: EdgeId) {
        self.nodes.clear();
        self.edges.clear();
        self.edges.insert(id);
    }

    pub fn toggle_node(&mut self, id: NodeId) {
        if !self.nodes.remove(&id) {
            self.edges.clear();
            self.nodes.insert(id);
        }
    }

    pub fn toggle_edge(&mut self, id: EdgeId) {
        if !self.edges.remove(&id) {
            self.nodes.clear();
            self.edges.insert(id);
        }
    }

    pub fn add_node(&mut self, id: NodeId) {
        self.nodes.insert(id);
    }

    /// 用给定的节点标识集合替换当前节点选择。
    pub fn replace_nodes(&mut self, ids: impl IntoIterator<Item = NodeId>) {
        self.clear();
        self.nodes.extend(ids);
    }

    pub fn contains_node(&self, id: NodeId) -> bool {
        self.nodes.contains(&id)
    }

    pub fn contains_edge(&self, id: EdgeId) -> bool {
        self.edges.contains(&id)
    }

    pub fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.iter().copied()
    }

    pub fn edges(&self) -> impl Iterator<Item = EdgeId> + '_ {
        self.edges.iter().copied()
    }

    /// 删除文档中已不存在的标识。
    pub fn retain_existing(
        &mut self,
        mut node_exists: impl FnMut(NodeId) -> bool,
        mut edge_exists: impl FnMut(EdgeId) -> bool,
    ) {
        self.nodes.retain(|id| node_exists(*id));
        self.edges.retain(|id| edge_exists(*id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_an_item_replaces_the_previous_selection() {
        let mut selection = Selection::default();
        selection.select_node(NodeId(1));
        selection.select_edge(EdgeId(2));
        assert!(selection.contains_edge(EdgeId(2)));
        assert!(!selection.contains_node(NodeId(1)));
        assert_eq!(selection.len(), 1);
    }

    #[test]
    fn shift_toggle_supports_multi_select() {
        let mut selection = Selection::default();
        selection.select_node(NodeId(1));
        selection.toggle_node(NodeId(2));
        selection.toggle_node(NodeId(1));
        let selected: Vec<_> = selection.nodes().collect();
        assert_eq!(selected, vec![NodeId(2)]);
    }

    #[test]
    fn stale_ids_can_be_pruned() {
        let mut selection = Selection::default();
        selection.add_node(NodeId(1));
        selection.toggle_node(NodeId(2));
        selection.retain_existing(|id| id == NodeId(2), |_| false);
        assert_eq!(selection.nodes().collect::<Vec<_>>(), vec![NodeId(2)]);
    }
}
