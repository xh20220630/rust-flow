#![cfg(any(target_family = "wasm", test))]

#[cfg(target_family = "wasm")]
mod canvas;
#[cfg(target_family = "wasm")]
mod fallback;
#[cfg(target_family = "wasm")]
mod gpu;
#[cfg_attr(test, allow(dead_code))]
mod ink;
#[cfg(target_family = "wasm")]
mod scene;
mod text_runs;
#[cfg_attr(test, allow(dead_code))]
mod topology;

use flow_design::{Document, Edge, Node, NodeId, NodeKind, NodeStyleOverride, Point, Port, Size};
use serde::Deserialize;

#[derive(Deserialize)]
struct Graph {
    nodes: Vec<Card>,
    edges: Vec<Edge>,
}

#[derive(Deserialize)]
struct Card {
    id: NodeId,
    kind: NodeKind,
    title: String,
    #[serde(default)]
    detail: String,
    position: Point,
    size: Size,
    ports: Option<Vec<Port>>,
    #[serde(default)]
    style: NodeStyleOverride,
}

impl Graph {
    fn parse(json: &str) -> Result<Document, String> {
        let graph: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        let mut nodes = Vec::with_capacity(graph.nodes.len());
        for input in graph.nodes {
            if ![input.position.x, input.position.y]
                .iter()
                .all(|v| v.is_finite())
                || ![input.size.width, input.size.height]
                    .iter()
                    .all(|v| (1.0..=16384.0).contains(v))
            {
                return Err(format!("节点 {} 的位置或尺寸无效", input.id));
            }
            nodes.push(Node {
                id: input.id,
                kind: input.kind,
                title: input.title,
                detail: input.detail,
                position: input.position,
                size: input.size,
                style: input.style,
                ports: input
                    .ports
                    .map(Into::into)
                    .unwrap_or_else(|| input.kind.default_ports()),
                template: None,
                revision: 0,
            });
        }
        Document::from_parts(nodes, graph.edges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_default_ports_and_rejects_bad_edges() {
        let json = r#"{"nodes":[
            {"id":1,"kind":"trigger","title":"开始","position":{"x":0,"y":0},"size":{"width":220,"height":92}},
            {"id":2,"kind":"output","title":"完成","position":{"x":300,"y":0},"size":{"width":220,"height":92}}
        ],"edges":[{"id":1,"source":1,"target":2,"sourcePort":"out","targetPort":"in"}]}"#;
        assert_eq!(Graph::parse(json).unwrap().edges().len(), 1);
        assert!(Graph::parse(&json.replace("trigger", "output")).is_err());
        assert!(Graph::parse(&json.replace("220", "0")).is_err());
    }
}
