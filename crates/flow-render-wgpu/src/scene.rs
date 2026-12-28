use bytemuck::{Pod, Zeroable};
use flow_core::{
    Direction, Document, Point,
    model::{DocumentChange, DocumentCursor},
};
use flow_ui_render::{Color, EdgeVisual, NodeVisual, SceneCache, Theme};
use std::{collections::HashMap, ops::Range};

pub(crate) fn rgba(c: Color) -> u32 {
    u32::from_le_bytes([c.r, c.g, c.b, c.a].map(|v| (v.clamp(0., 1.) * 255.).round() as u8))
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Card {
    bounds: [f32; 4],
    colors: [u32; 4],
    radius: f32,
    overview: u32,
    pad: [u32; 2],
}

impl Card {
    pub fn rect(&self) -> flow_core::Rect {
        let [x, y, w, h] = self.bounds;
        flow_core::Rect::new(Point::new(x, y), flow_core::Size::new(w, h))
    }
}

impl From<&NodeVisual> for Card {
    fn from(n: &NodeVisual) -> Self {
        let b = n.bounds;
        Self {
            bounds: [b.origin.x, b.origin.y, b.size.width, b.size.height],
            colors: [n.fill, n.border, n.accent, n.tint].map(rgba),
            radius: n.corner_radius,
            overview: rgba(n.overview_fill()),
            pad: [0; 2],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Curve {
    points: [[f32; 2]; 4],
    color: u32,
    width: f32,
    pad: [u32; 2],
}

impl From<&EdgeVisual> for Curve {
    fn from(e: &EdgeVisual) -> Self {
        let b = e.route;
        Self {
            points: [b.start, b.control_a, b.control_b, b.end].map(|p| [p.x, p.y]),
            color: rgba(e.color),
            width: e.width,
            pad: [0; 2],
        }
    }
}

// 子图元只保存所属节点或连线的槽位和局部坐标，移动端点无需重传文字或端口。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Piece {
    pub slot: u32,
    pub kind: u32,
    pub xy: [f32; 2],
    pub size: f32,
    pub glyph: u32,
    pub color: u32,
    pub min_zoom: f32,
    pub extent: [f32; 2],
    pub native_origin: [f32; 2],
    pub radii: [f32; 4],
    pub uv: [f32; 4],
    pub clip: [f32; 4],
}

#[derive(Default)]
pub(crate) struct AtlasMap(pub HashMap<char, u32>);

impl AtlasMap {
    fn edge_label(&self, out: &mut Vec<Piece>, slot: u32, label: &str, theme: &Theme) {
        let text = label.trim().chars().take(32);
        let advance = |c: char| if c.is_ascii() { 7. } else { 12. };
        let width = text.clone().map(advance).sum::<f32>();
        if width == 0. || !text.clone().any(|c| self.0.contains_key(&c)) {
            return;
        }
        let background = Piece {
            slot,
            kind: 4,
            xy: [width + 16., 21.],
            color: rgba(theme.edge_label_fill),
            min_zoom: 0.52,
            ..Piece::zeroed()
        };
        out.push(background);
        let mut x = -width * 0.5;
        for ch in text {
            let step = advance(ch);
            if let Some(&glyph) = self.0.get(&ch) {
                out.push(Piece {
                    kind: 5,
                    xy: [x + step * 0.5, 0.],
                    glyph,
                    size: 18.,
                    color: rgba(theme.edge_label_text),
                    ..background
                });
            }
            x += step;
        }
    }

    fn card(&self, out: &mut Vec<Piece>, slot: u32, n: &NodeVisual, theme: &Theme) {
        let size = n.bounds.size;
        let base = Piece {
            slot,
            kind: 0,
            ..Piece::zeroed()
        };
        out.push(base);
        if size.width >= 112. && size.height >= 72. {
            let mut line =
                |text: &str, x: f32, y: f32, em: f32, color: Color, min_zoom: f32, end: f32| {
                    let mut cursor = x;
                    for ch in text.chars() {
                        let advance = if ch.is_ascii() { em * 0.61 } else { em };
                        if cursor + advance > end {
                            break;
                        }
                        if !ch.is_whitespace()
                            && let Some(&glyph) = self.0.get(&ch)
                        {
                            out.push(Piece {
                                kind: 1,
                                xy: [cursor + advance * 0.5, y],
                                size: em * 1.5,
                                glyph,
                                color: rgba(color),
                                min_zoom,
                                ..base
                            });
                        }
                        cursor += advance;
                    }
                };
            let badge_width: f32 = n
                .badge
                .chars()
                .map(|c| if c.is_ascii() { 6.71 } else { 11. })
                .sum();
            line(
                &n.badge,
                30. - badge_width * 0.5,
                30.,
                11.,
                n.accent,
                0.4,
                46.,
            );
            line(
                &n.title,
                56.,
                22.,
                15.,
                theme.node_text,
                0.18,
                size.width - 10.,
            );
            line(
                &n.detail,
                56.,
                42.,
                12.,
                theme.node_muted_text,
                0.32,
                size.width - 10.,
            );
            line(
                &n.category,
                16.,
                size.height - 15.,
                11.,
                n.accent,
                0.4,
                size.width - 10.,
            );
        }
        Piece::ports(out, slot, n, theme);
    }
}

impl Piece {
    pub fn ports(out: &mut Vec<Self>, slot: u32, n: &NodeVisual, theme: &Theme) {
        let size = n.bounds.size;
        let base = Self {
            slot,
            ..Self::zeroed()
        };
        for p in n.ports.iter() {
            let center = p.position(flow_core::Rect::new(Point::ZERO, size));
            out.push(Piece {
                kind: if p.direction == Direction::Input {
                    2
                } else {
                    3
                },
                xy: [center.x, center.y],
                size: theme.port_radius,
                min_zoom: flow_ui_render::PORT_VISIBLE_MIN_ZOOM,
                ..base
            });
        }
    }
}

#[derive(Default)]
pub(crate) struct World {
    cursor: Option<DocumentCursor>,
    theme: Option<Theme>,
    pub cards: Vec<Card>,
    pub curves: Vec<Curve>,
    pub pieces: Vec<Piece>,
    layouts: Vec<NodeVisual>,
    pub atlas: AtlasMap,
    pub rich: bool,
}

#[derive(Default, Debug)]
pub(crate) struct Writes {
    pub cards: Vec<Range<usize>>,
    pub curves: Vec<Range<usize>>,
    pub pieces: bool,
    pub full: bool,
}

fn runs(mut slots: Vec<usize>) -> Vec<Range<usize>> {
    slots.sort_unstable();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for i in slots {
        if let Some(last) = ranges.last_mut()
            && i <= last.end
        {
            last.end = last.end.max(i + 1);
        } else {
            ranges.push(i..i + 1);
        }
    }
    ranges
}

fn same_layout(a: &NodeVisual, b: &NodeVisual) -> bool {
    a.bounds.size == b.bounds.size
        && a.ports == b.ports
        && a.title == b.title
        && a.detail == b.detail
        && a.category == b.category
        && a.badge == b.badge
        && a.accent == b.accent
        && a.content == b.content
}

impl World {
    pub fn invalidate(&mut self) {
        self.cursor = None;
    }

    fn update_pieces(&mut self, scene: &SceneCache, theme: &Theme) {
        self.pieces.clear();
        self.layouts.clear();
        if self.rich {
            self.layouts.extend(scene.nodes().cloned());
            return;
        }
        for (i, e) in scene.edges().enumerate() {
            if let Some(label) = &e.label {
                self.atlas
                    .edge_label(&mut self.pieces, i as u32, label, theme);
            }
        }
        for (i, n) in scene.nodes().enumerate() {
            self.atlas.card(&mut self.pieces, i as u32, n, theme);
            self.layouts.push(n.clone());
        }
    }

    pub fn sync(&mut self, doc: &Document, scene: &SceneCache) -> Result<Writes, &'static str> {
        let theme = scene
            .synced_theme(doc)
            .ok_or("请先用当前文档同步 SceneCache")?;
        let changes = self.cursor.as_ref().and_then(|c| doc.changes_since(c));
        let mut writes = Writes::default();
        if let Some(changes) = changes
            && self.cards.len() == doc.nodes().len()
            && self.curves.len() == doc.edges().len()
            && self.theme.as_ref() == Some(theme)
        {
            let mut nodes = Vec::new();
            let mut edges = Vec::new();
            for change in changes {
                match change {
                    DocumentChange::Node(id) => {
                        let slot = doc.node_slot(id).unwrap();
                        let visual = scene.node(id).unwrap();
                        let card = Card::from(visual);
                        if self.cards[slot] != card {
                            self.cards[slot] = card;
                            nodes.push(slot);
                        }
                        if !same_layout(&self.layouts[slot], visual) {
                            writes.pieces = true;
                        }
                        edges.extend_from_slice(doc.incident_edges(id));
                    }
                    DocumentChange::Edge(id) => edges.push(id),
                }
            }
            let mut dirty_edges = Vec::new();
            for id in edges {
                let slot = doc.edge_slot(id).unwrap();
                let edge = Curve::from(scene.edge(id).unwrap());
                if self.curves[slot] != edge {
                    self.curves[slot] = edge;
                    dirty_edges.push(slot);
                }
            }
            writes.cards = runs(nodes);
            writes.curves = runs(dirty_edges);
        } else {
            // 删除会压缩槽位，变更日志过期或切换文档后也必须重新建立对应关系。
            self.cards.clear();
            self.cards.extend(scene.nodes().map(Card::from));
            self.curves.clear();
            self.curves.extend(scene.edges().map(Curve::from));
            if !self.cards.is_empty() {
                writes.cards.push(0..self.cards.len());
            }
            if !self.curves.is_empty() {
                writes.curves.push(0..self.curves.len());
            }
            self.theme = Some(theme.clone());
            writes.full = true;
            writes.pieces = true;
        }
        if writes.pieces {
            self.update_pieces(scene, theme);
        }
        self.cursor = Some(doc.cursor());
        Ok(writes)
    }
}
