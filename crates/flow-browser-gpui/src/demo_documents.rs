//! 首个可交互渲染器演示使用的内置文档。

use flow_core::{Document, NodeId, NodeKind, Point, Size};

use crate::stress_render::{is_custom_stress_node, stress_node_labels};

const NODE_SIZE: Size = Size {
    width: 236.0,
    height: 98.0,
};

/// 一个紧凑的手写客户线索接入流程。布局在 1440x900 窗口中能以可读的缩放比例
/// 完整展示，并覆盖所有节点类别以及常规、选中、带标签等边状态。
pub fn starter_document() -> Document {
    let mut document = Document::new();
    let form = document.add_node(
        NodeKind::Trigger,
        "表单已提交",
        "官网 · 刚刚",
        Point::new(40.0, 125.0),
        NODE_SIZE,
    );
    let enrich = document.add_node(
        NodeKind::Ai,
        "补全与评分",
        "企业画像 + 意向",
        Point::new(370.0, 20.0),
        NODE_SIZE,
    );
    let dedupe = document.add_node(
        NodeKind::Action,
        "联系人去重",
        "检查已有记录",
        Point::new(370.0, 220.0),
        NODE_SIZE,
    );
    let qualified = document.add_node(
        NodeKind::Logic,
        "是否符合条件？",
        "意向评分 ≥ 75",
        Point::new(700.0, 122.0),
        NODE_SIZE,
    );
    let assign = document.add_node(
        NodeKind::Action,
        "分配给销售",
        "轮询分配 · 企业客户",
        Point::new(1030.0, 20.0),
        NODE_SIZE,
    );
    let nurture = document.add_node(
        NodeKind::Output,
        "开始培育",
        "5 封邮件培育序列",
        Point::new(1030.0, 220.0),
        NODE_SIZE,
    );

    document.add_edge(form, enrich, None);
    document.add_edge(form, dedupe, None);
    document.add_edge(enrich, qualified, None);
    document.add_edge(dedupe, qualified, None);
    let mut ports = NodeKind::Logic.default_ports().to_vec();
    ports[1].id = "yes".into();
    ports[1].offset = 0.28;
    let mut no = ports[1].clone();
    no.id = "no".into();
    no.offset = 0.72;
    ports.push(no);
    document.set_ports(qualified, ports).expect("分支端口有效");
    document
        .connect(qualified, assign, Some("yes"), None, Some("是".into()))
        .expect("是分支可连接");
    document
        .connect(qualified, nurture, Some("no"), None, Some("否".into()))
        .expect("否分支可连接");
    document
}

/// 供“压力测试”开关使用的确定性大型图。节点按网格排布，使命中测试、裁剪和
/// 缩放能独立于手工放置坐标的演示图接受检验。
pub fn stress_document() -> Document {
    const COLUMNS: usize = 64;
    const ROWS: usize = 40;
    const PITCH_X: f32 = 272.0;
    const PITCH_Y: f32 = 136.0;
    const CARD: Size = Size {
        width: 236.0,
        height: 92.0,
    };

    let mut document = Document::new();
    let kinds = [NodeKind::Ai, NodeKind::Action, NodeKind::Logic];
    let mut ids: Vec<NodeId> = Vec::with_capacity(COLUMNS * ROWS);
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let index = row * COLUMNS + column;
            let kind = if column == 0 && row == 0 {
                NodeKind::Trigger
            } else if column + 1 == COLUMNS {
                NodeKind::Output
            } else {
                kinds[(column + row * 2) % kinds.len()]
            };
            let (title, detail) = if is_custom_stress_node(index) {
                stress_node_labels(index)
            } else {
                (format!("步骤 {:03}", index + 1), "生成的流程".to_owned())
            };
            ids.push(document.add_node(
                kind,
                title,
                detail,
                Point::new(column as f32 * PITCH_X, row as f32 * PITCH_Y),
                CARD,
            ));
        }
    }

    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let index = row * COLUMNS + column;
            if column + 1 < COLUMNS {
                document.add_edge(ids[index], ids[index + 1], None);
            }
            if column % 2 == 0 && row + 1 < ROWS {
                document.add_edge(ids[index], ids[index + COLUMNS], None);
            }
        }
    }
    document
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn starter_document_has_the_expected_shape() {
        let document = starter_document();
        assert_eq!(document.nodes().len(), 6);
        assert_eq!(document.edges().len(), 6);
        assert_eq!(
            document
                .edges()
                .iter()
                .filter(|edge| edge.label.is_some())
                .count(),
            2
        );
        let node_ids: HashSet<_> = document.nodes().iter().map(|node| node.id).collect();
        assert!(
            document
                .edges()
                .iter()
                .all(|edge| node_ids.contains(&edge.source) && node_ids.contains(&edge.target))
        );
    }

    #[test]
    fn stress_document_has_the_expected_shape() {
        let document = stress_document();
        assert_eq!(document.nodes().len(), 2560);
        assert_eq!(document.edges().len(), 3768);
        let node_ids: HashSet<_> = document.nodes().iter().map(|node| node.id).collect();
        let edge_ids: HashSet<_> = document.edges().iter().map(|edge| edge.id).collect();
        assert_eq!(node_ids.len(), 2560);
        assert_eq!(edge_ids.len(), 3768);
        assert!(
            document
                .edges()
                .iter()
                .all(|edge| node_ids.contains(&edge.source) && node_ids.contains(&edge.target))
        );
    }
}
