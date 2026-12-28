use crate::{CubicRoute, Document, EdgeId, NodeId, NodeKind, Point, Rect};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Input,
    Output,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Port {
    pub id: String,
    pub direction: Direction,
    pub side: Side,
    pub offset: f32,
    #[serde(default)]
    pub data_type: Option<String>,
    #[serde(default)]
    pub max_connections: Option<u32>,
}

impl NodeKind {
    pub const fn allows(self, direction: Direction) -> bool {
        !matches!(
            (self, direction),
            (Self::Note, _) | (Self::Trigger, Direction::Input) | (Self::Output, Direction::Output)
        )
    }
    pub fn default_ports(self) -> Arc<[Port]> {
        use std::sync::LazyLock;
        static DEFAULTS: LazyLock<[Arc<[Port]>; 6]> = LazyLock::new(|| {
            NodeKind::ALL.map(|kind| {
                [
                    ("in", Direction::Input, Side::Left),
                    ("out", Direction::Output, Side::Right),
                ]
                .into_iter()
                .filter(|(_, dir, _)| kind.allows(*dir))
                .map(|(id, direction, side)| Port {
                    id: id.into(),
                    direction,
                    side,
                    offset: 0.5,
                    data_type: None,
                    max_connections: None,
                })
                .collect()
            })
        });
        DEFAULTS[self as usize].clone()
    }
}

impl Port {
    pub fn position(&self, bounds: Rect) -> Point {
        let (x, y) = match self.side {
            Side::Left => (0.0, self.offset),
            Side::Right => (1.0, self.offset),
            Side::Top => (self.offset, 0.0),
            Side::Bottom => (self.offset, 1.0),
        };
        bounds.origin + Point::new(x * bounds.size.width, y * bounds.size.height)
    }
    fn compatible(&self, other: &Port) -> bool {
        match (&self.data_type, &other.data_type) {
            (Some(a), Some(b)) => a == b || a == "any" || b == "any",
            _ => true,
        }
    }
}

pub fn validate_ports(kind: NodeKind, ports: &[Port]) -> Result<(), String> {
    let mut ids = HashSet::new();
    for p in ports {
        if p.id.is_empty()
            || p.id.len() > 128
            || p.id.chars().any(|c| c.is_whitespace() || c.is_control())
            || !ids.insert(&p.id)
        {
            return Err(format!("端口 ID 无效或重复：{}", p.id));
        }
        if !kind.allows(p.direction) {
            return Err(format!("{}不支持此端口方向", kind.label()));
        }
        if !(0.0..=1.0).contains(&p.offset)
            || p.max_connections == Some(0)
            || p.data_type
                .as_ref()
                .is_some_and(|t| t.trim().is_empty() || t.trim() != t || t.len() > 128)
        {
            return Err(format!("端口 {} 的位置、类型或连接上限无效", p.id));
        }
    }
    Ok(())
}

fn resolve<'a>(ports: &'a [Port], dir: Direction, id: Option<&str>) -> Result<&'a Port, String> {
    let mut matches = ports
        .iter()
        .filter(|p| p.direction == dir && id.is_none_or(|key| p.id == key));
    let port = matches.next().ok_or_else(|| {
        format!(
            "找不到匹配的{}端口 {}",
            if dir == Direction::Input {
                "输入"
            } else {
                "输出"
            },
            id.unwrap_or("")
        )
    })?;
    if matches.next().is_some() {
        return Err("有多个同向端口，请指定 sourcePort 或 targetPort".into());
    }
    Ok(port)
}

impl Document {
    pub fn check_connection(
        &self,
        source: NodeId,
        target: NodeId,
        from: Option<&str>,
        to: Option<&str>,
    ) -> Result<(&Port, &Port, Option<EdgeId>), String> {
        if source == target {
            return Err("不能连接节点自身".into());
        }
        let a = resolve(
            &self.node(source).ok_or("源节点不存在")?.ports,
            Direction::Output,
            from,
        )?;
        let b = resolve(
            &self.node(target).ok_or("目标节点不存在")?.ports,
            Direction::Input,
            to,
        )?;
        if !a.compatible(b) {
            return Err(format!("端口 {} 与 {} 的数据类型不兼容", a.id, b.id));
        }
        let existing = self
            .incident_edges(source)
            .iter()
            .filter_map(|id| self.edge(*id))
            .find(|e| {
                e.source == source
                    && e.target == target
                    && e.source_port == a.id
                    && e.target_port == b.id
            });
        if existing.is_none() {
            for (id, p) in [(source, a), (target, b)] {
                if let Some(limit) = p.max_connections
                    && self.connections_at(id, &p.id) >= limit as usize
                {
                    return Err(format!("端口 {} 已达到连接上限", p.id));
                }
            }
        }
        Ok((a, b, existing.map(|e| e.id)))
    }

    fn connections_at(&self, id: NodeId, key: &str) -> usize {
        self.incident_edges(id)
            .iter()
            .filter_map(|eid| self.edge(*eid))
            .filter(|e| {
                (e.source == id && e.source_port == key) || (e.target == id && e.target_port == key)
            })
            .count()
    }

    pub fn validate_port_update(&self, id: NodeId, ports: &[Port]) -> Result<(), String> {
        let node = self.node(id).ok_or("节点不存在")?;
        validate_ports(node.kind, ports)?;
        for p in ports {
            if let Some(n) = p.max_connections
                && self.connections_at(id, &p.id) > n as usize
            {
                return Err(format!("端口 {} 的已有连线超过新上限", p.id));
            }
        }
        for e in self
            .incident_edges(id)
            .iter()
            .filter_map(|eid| self.edge(*eid))
        {
            let (dir, key, peer, other) = if e.source == id {
                (Direction::Output, &e.source_port, e.target, &e.target_port)
            } else {
                (Direction::Input, &e.target_port, e.source, &e.source_port)
            };
            let port =
                resolve(ports, dir, Some(key)).map_err(|_| format!("请先移除端口 {key} 的连线"))?;
            if !self
                .node(peer)
                .unwrap()
                .ports
                .iter()
                .any(|p| p.id == *other && p.compatible(port))
            {
                return Err(format!("端口 {key} 与已有连线不兼容"));
            }
        }
        Ok(())
    }
}

pub fn route_ports(start: Point, from: Side, end: Point, to: Side) -> CubicRoute {
    let dx = ((end.x - start.x).abs() * 0.5).max(48.0);
    let dy = ((end.y - start.y).abs() * 0.5).max(48.0);
    let tangent = |side| match side {
        Side::Top => Point::new(0., -dy),
        Side::Bottom => Point::new(0., dy),
        Side::Left => Point::new(-dx, 0.),
        Side::Right => Point::new(dx, 0.),
    };
    CubicRoute::new(start, start + tangent(from), end + tangent(to), end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Size;

    fn add(doc: &mut Document, kind: NodeKind) -> NodeId {
        doc.add_node(kind, "节点", "", Point::new(10., 20.), Size::new(200., 80.))
    }

    #[test]
    fn limits_apply_per_port_and_reconnecting_is_idempotent() {
        let mut doc = Document::default();
        let a = add(&mut doc, NodeKind::Trigger);
        let b = add(&mut doc, NodeKind::Action);
        let c = add(&mut doc, NodeKind::Output);
        let mut output = doc.node(a).unwrap().ports[0].clone();
        output.max_connections = Some(1);
        output.data_type = Some("text".into());
        doc.set_ports(a, vec![output]).unwrap();
        let id = doc.connect(a, b, None, None, None).unwrap();
        let revision = doc.revision();
        assert_eq!(doc.connect(a, b, None, None, None), Ok(id));
        assert!(doc.connect(a, c, None, None, None).is_err());
        assert!(doc.connect(b, a, None, None, None).is_err());
        assert!(doc.connect(b, b, None, None, None).is_err());
        assert!(doc.set_ports(a, vec![]).is_err());
        let mut inputs = doc.node(b).unwrap().ports.to_vec();
        inputs[0].data_type = Some("image".into());
        assert!(doc.set_ports(b, inputs).is_err());
        assert_eq!(doc.revision(), revision);
        assert!(doc.remove_edge(id));
        assert!(doc.connect(a, c, None, None, None).is_ok());
    }

    #[test]
    fn named_ports_route_from_the_correct_side() {
        let mut doc = Document::new();
        let a = add(&mut doc, NodeKind::Trigger);
        let b = add(&mut doc, NodeKind::Output);
        let mut ports = doc.node(a).unwrap().ports.to_vec();
        let mut bottom = ports[0].clone();
        bottom.id = "second".into();
        bottom.side = Side::Bottom;
        bottom.offset = 0.25;
        ports.push(bottom);
        doc.set_ports(a, ports.clone()).unwrap();
        assert!(doc.connect(a, b, None, None, None).is_err());
        let id = doc.connect(a, b, Some("second"), None, None).unwrap();
        let route = doc.route(doc.edge(id).unwrap()).unwrap();
        assert_eq!(route.start, Point::new(60., 100.));
        assert!(route.control_a.y > route.start.y);
        ports[1].offset = 0.75;
        doc.set_ports(a, ports).unwrap();
        assert_eq!(doc.route(doc.edge(id).unwrap()).unwrap().start.x, 160.);
    }
}
