use crate::{FlowStudio, NodeTypeRegistry, SdkNodeMeta, board::Board, studio::Gesture};
use flow_core::{Edge, EdgeId, Node, NodeId, Point};
use flow_ui_render::{NodeRenderSpec, Selection};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Arc,
};

#[derive(Default)]
pub(crate) struct History {
    past: VecDeque<Entry>,
    future: Vec<Entry>,
    batch: Option<Vec<Entry>>,
}

pub(crate) struct Entry {
    inverse: Edit,
    selection: Selection,
}

#[derive(Clone)]
pub(crate) struct Removed {
    nodes: Vec<(usize, Node)>,
    edges: Vec<(usize, Edge)>,
    aliases: Vec<(NodeId, SdkNodeMeta)>,
    specs: Vec<(NodeId, Arc<NodeRenderSpec>, Option<usize>)>,
}

pub(crate) enum Edit {
    Move(Vec<(NodeId, Point)>),
    Update(Box<Node>, Option<Arc<NodeRenderSpec>>),
    Delete(Vec<NodeId>, Vec<EdgeId>),
    Restore(Removed),
    Replace(Box<Board>),
    Types(NodeTypeRegistry),
    Group(Vec<Entry>),
}

impl FlowStudio {
    pub fn history_state(&self) -> String {
        json!({"canUndo":!self.history.past.is_empty(),"canRedo":!self.history.future.is_empty(),
            "revision":self.edit_version,"temporary":self.stress_mode})
        .to_string()
    }

    pub(crate) fn event(&self, name: &str, detail: Value) {
        #[cfg(target_family = "wasm")]
        if self.history.batch.is_none() {
            crate::web_bridge::emit(name, detail);
        }
        #[cfg(not(target_family = "wasm"))]
        let _ = (name, detail);
    }

    pub(crate) fn publish_view(&mut self) {
        if self.history.batch.is_some() {
            return;
        }
        if self.last_selection != self.selection {
            self.last_selection = self.selection.clone();
            self.event("selection:change",json!({"nodes":self.selection.nodes().map(|id|self.node_alias(id)).collect::<Vec<_>>(),"edges":self.selection.edges().map(|id|id.to_string()).collect::<Vec<_>>()}));
        }
        if self.last_viewport != self.viewport {
            self.last_viewport = self.viewport;
            self.event("viewport:change", json!(self.viewport));
        }
    }

    pub(crate) fn changed(&mut self, action: &str) {
        self.edit_version += 1;
        self.event(
            "document:change",
            json!({"action":action,"revision":self.edit_version,"temporary":self.stress_mode,
            "canUndo":!self.history.past.is_empty(),"canRedo":!self.history.future.is_empty()}),
        );
    }

    pub(crate) fn commit(&mut self, action: &str, inverse: Edit, before: Selection) {
        let entry = Entry {
            inverse,
            selection: before,
        };
        if let Some(entries) = &mut self.history.batch {
            entries.push(entry);
            return;
        }
        self.history.future.clear();
        if self.history.past.len() >= 100 {
            self.history.past.pop_front();
        }
        self.history.past.push_back(entry);
        self.ensure_scene_synced();
        self.changed(action);
    }

    pub fn begin_batch(&mut self) -> Result<(), String> {
        if self.history.batch.is_some() {
            return Err("已有进行中的批量操作".into());
        }
        self.history.batch = Some(Vec::new());
        Ok(())
    }

    pub fn finish_batch(&mut self, accept: bool) -> Result<(), String> {
        let entries = self.history.batch.take().ok_or("没有进行中的批量操作")?;
        let Some(first) = entries.first() else {
            return Ok(());
        };
        if accept {
            let before = first.selection.clone();
            self.commit("batch", Edit::Group(entries), before);
        } else {
            for entry in entries.into_iter().rev() {
                self.replay(entry);
            }
            self.ensure_scene_synced();
        }
        Ok(())
    }

    fn capture(&self, ids: &[NodeId], edges: Vec<EdgeId>) -> Removed {
        let all_edges: BTreeSet<_> = edges
            .into_iter()
            .chain(
                ids.iter()
                    .flat_map(|id| self.document.incident_edges(*id).iter().copied()),
            )
            .collect();
        let mut nodes: Vec<_> = ids
            .iter()
            .map(|id| {
                (
                    self.document.node_slot(*id).unwrap(),
                    self.document.node(*id).unwrap().clone(),
                )
            })
            .collect();
        let mut edges: Vec<_> = all_edges
            .iter()
            .map(|id| {
                (
                    self.document.edge_slot(*id).unwrap(),
                    self.document.edge(*id).unwrap().clone(),
                )
            })
            .collect();
        nodes.sort_by_key(|n| n.0);
        edges.sort_by_key(|e| e.0);
        let aliases = ids
            .iter()
            .filter_map(|id| self.sdk_nodes.get(id).map(|meta| (*id, meta.clone())))
            .collect();
        let specs = ids
            .iter()
            .filter_map(|id| {
                self.node_renders.get(id).map(|spec| {
                    (
                        *id,
                        spec.clone(),
                        self.resources.stress_templates.borrow().index(*id, spec),
                    )
                })
            })
            .collect();
        Removed {
            nodes,
            edges,
            aliases,
            specs,
        }
    }

    fn take_items(&mut self, ids: Vec<NodeId>, edges: Vec<EdgeId>) -> Removed {
        let removed = self.capture(&ids, edges.clone());
        self.document.remove_items(ids, edges);
        self.forget_removed_sdk_nodes();
        removed
    }

    pub fn copy_selection(&mut self, cut: bool) -> bool {
        let ids: Vec<_> = self.selection.nodes().collect();
        if ids.is_empty() {
            return false;
        }
        let mut clip = self.capture(&ids, vec![]);
        clip.edges.retain(|(_, e)| {
            self.selection.contains_node(e.source) && self.selection.contains_node(e.target)
        });
        self.clipboard = Some((clip, 0));
        if cut {
            self.remove_items(ids, vec![]);
        }
        true
    }

    pub fn paste_selection(&mut self) -> Result<bool, String> {
        let Some((clip, count)) = self.clipboard.as_mut() else {
            return Ok(false);
        };
        *count += 1;
        let delta = 24.0 * (*count as f32) / self.viewport.zoom;
        let clip = clip.clone();
        // 所有副本共用原图的只读图片和渲染树，连线端点使用新 ID。
        let mut map = std::collections::HashMap::new();
        let before = self.selection.clone();
        let mut ids = Vec::new();
        for (_, node) in clip.nodes {
            let id = self.document.add_node(
                node.kind,
                node.title,
                node.detail,
                node.position + Point::new(delta, delta),
                node.size,
            );
            self.document.set_node_style(id, node.style);
            self.document.set_node_template(id, node.template);
            self.document.set_ports(id, node.ports.to_vec())?;
            map.insert(node.id, id);
            ids.push(id);
        }
        for (id, mut meta) in clip.aliases {
            meta.alias = self.next_auto_node_id();
            self.sdk_node_ids.insert(meta.alias.clone(), map[&id]);
            self.sdk_nodes.insert(map[&id], meta);
        }
        for (id, spec, index) in clip.specs {
            if let Some(index) = index {
                self.resources
                    .stress_templates
                    .borrow_mut()
                    .bind(map[&id], index, spec.clone());
            }
            Arc::make_mut(&mut self.node_renders).insert(map[&id], spec);
        }
        for (_, edge) in clip.edges {
            self.document.connect(
                map[&edge.source],
                map[&edge.target],
                Some(&edge.source_port),
                Some(&edge.target_port),
                edge.label,
            )?;
        }
        self.selection.replace_nodes(ids.iter().copied());
        self.commit("paste", Edit::Delete(ids, vec![]), before);
        Ok(true)
    }

    pub(crate) fn remove_items(&mut self, nodes: Vec<NodeId>, edges: Vec<EdgeId>) {
        if nodes.is_empty() && edges.is_empty() {
            return;
        }
        let before = self.selection.clone();
        let detail =
            json!({"nodes":nodes.iter().map(|id|self.node_alias(*id)).collect::<Vec<_>>()});
        let removed = self.take_items(nodes, edges);
        if !removed.nodes.is_empty() {
            self.event("node:remove", detail)
        }
        if !removed.edges.is_empty() {
            self.event("edge:remove",json!({"edges":removed.edges.iter().map(|(_,e)|e.id.to_string()).collect::<Vec<_>>()}))
        }
        self.gesture = None;
        self.hovered_output_port = None;
        self.commit("delete", Edit::Restore(removed), before);
    }

    pub(crate) fn new_node(&mut self, id: NodeId) {
        let before = self.selection.clone();
        self.selection.select_node(id);
        self.gesture = None;
        self.hovered_output_port = None;
        self.event("node:add", json!({"id":self.node_alias(id)}));
        self.commit("addNode", Edit::Delete(vec![id], vec![]), before);
    }

    pub(crate) fn connect_ports(
        &mut self,
        source: NodeId,
        target: NodeId,
        from: Option<&str>,
        to: Option<&str>,
        label: Option<String>,
        select: bool,
    ) -> Result<EdgeId, String> {
        let revision = self.document.revision();
        let id = self.document.connect(source, target, from, to, label)?;
        let before = self.selection.clone();
        if select {
            self.selection.select_edge(id)
        }
        if revision != self.document.revision() {
            let edge = self.document.edge(id).unwrap();
            self.event("edge:connect",json!({"id":id.to_string(),"source":self.node_alias(source),"target":self.node_alias(target),"sourcePort":edge.source_port,"targetPort":edge.target_port}));
            self.commit("addEdge", Edit::Delete(vec![], vec![id]), before);
        }
        Ok(id)
    }

    pub(crate) fn finish_drag(&mut self) {
        if !matches!(self.gesture, Some(Gesture::DragNodes { .. })) {
            return;
        }
        self.flush_node_drag();
        if let Some(Gesture::DragNodes { anchors, .. }) = self.gesture.take() {
            let moved: Vec<_> = anchors
                .into_iter()
                .filter(|(id, pos)| self.document.node(*id).is_some_and(|n| n.position != *pos))
                .collect();
            if !moved.is_empty() {
                self.event("node:drag",json!({"nodes":moved.iter().map(|(id,_)|self.node_alias(*id)).collect::<Vec<_>>()}));
                self.commit("moveNodes", Edit::Move(moved), self.selection.clone());
            }
        }
    }

    pub fn restore_draft(&mut self, text: &str) -> Result<bool, String> {
        if self.edit_version != 0 || self.stress_mode || self.history.batch.is_some() {
            return Ok(false);
        }
        let board = Board::parse(text)?;
        self.exchange_board(board);
        self.changed("restoreDraft");
        Ok(true)
    }

    pub fn import_document(&mut self, text: &str) -> Result<(), String> {
        let board = Board::parse(text)?;
        self.replace_document(board, "import");
        Ok(())
    }

    pub(crate) fn replace_document(&mut self, board: Board, action: &str) {
        let before = self.selection.clone();
        let old = self.exchange_board(board);
        self.commit(action, Edit::Replace(Box::new(old)), before);
    }

    fn replay(&mut self, entry: Entry) -> Entry {
        let selection = self.selection.clone();
        let inverse = match entry.inverse {
            Edit::Move(mut positions) => {
                for (id, pos) in &mut positions {
                    let current = self.document.node(*id).unwrap().position;
                    self.document.move_node(*id, *pos);
                    *pos = current;
                }
                Edit::Move(positions)
            }
            Edit::Update(n, spec) => {
                let id = n.id;
                let current = Box::new(self.document.node(id).unwrap().clone());
                let render = self.node_renders.get(&id).cloned();
                self.document
                    .set_node_content(id, Some(&n.title), Some(&n.detail));
                self.document.move_node(id, n.position);
                self.document.set_node_size(id, n.size);
                self.document
                    .set_ports(id, n.ports.to_vec())
                    .expect("history preserves valid connections");
                self.document.set_node_template(id, n.template);
                if let Some(spec) = spec {
                    Arc::make_mut(&mut self.node_renders).insert(id, spec);
                    self.document.touch_node(id);
                }
                Edit::Update(current, render)
            }
            Edit::Delete(nodes, edges) => Edit::Restore(self.take_items(nodes, edges)),
            Edit::Restore(r) => {
                let ids = r.nodes.iter().map(|(_, n)| n.id).collect();
                let edge_ids = r.edges.iter().map(|(_, e)| e.id).collect();
                self.document
                    .restore_removed(r.nodes, r.edges)
                    .expect("history replays in document order");
                for (id, meta) in r.aliases {
                    self.sdk_node_ids.insert(meta.alias.clone(), id);
                    self.sdk_nodes.insert(id, meta);
                }
                for (id, spec, index) in r.specs {
                    if let Some(index) = index {
                        self.resources
                            .stress_templates
                            .borrow_mut()
                            .bind(id, index, spec.clone());
                    }
                    Arc::make_mut(&mut self.node_renders).insert(id, spec);
                }
                Edit::Delete(ids, edge_ids)
            }
            Edit::Types(types) => Edit::Types(std::mem::replace(&mut self.node_types, types)),
            Edit::Replace(board) => Edit::Replace(Box::new(self.exchange_board(*board))),
            Edit::Group(entries) => Edit::Group(
                entries
                    .into_iter()
                    .rev()
                    .map(|entry| self.replay(entry))
                    .collect(),
            ),
        };
        self.selection = entry.selection;
        Entry { inverse, selection }
    }

    pub fn history_step(&mut self, redo: bool) -> bool {
        if self.history.batch.is_some() {
            return false;
        }
        self.finish_drag();
        self.gesture = None;
        self.hovered_output_port = None;
        let Some(entry) = (if redo {
            self.history.future.pop()
        } else {
            self.history.past.pop_back()
        }) else {
            return false;
        };
        let inverse = self.replay(entry);
        if redo {
            self.history.past.push_back(inverse)
        } else {
            self.history.future.push(inverse)
        }
        self.ensure_scene_synced();
        self.changed(if redo { "redo" } else { "undo" });
        true
    }
}
