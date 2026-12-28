use crate::{
    Camera,
    scene::{Card, Curve, Piece, World},
};
use flow_core::{Document, NodeId, NodeKind, Point, Size};
use flow_ui_render::{SceneCache, Theme};

fn setup() -> (Document, SceneCache, World) {
    let mut doc = Document::new();
    for i in 0..4 {
        doc.add_node(
            NodeKind::Action,
            format!("步骤 {i}"),
            "说明",
            Point::new(i as f32 * 300., 0.),
            Size::new(236., 98.),
        );
    }
    for i in 1..4 {
        doc.add_edge(NodeId(i), NodeId(i + 1), None).unwrap();
    }
    let mut scene = SceneCache::new();
    scene.sync(&doc, &Theme::default());
    let mut world = World::default();
    assert!(world.sync(&doc, &scene).unwrap().full);
    (doc, scene, world)
}

#[test]
fn gpu_strides_match_wgsl() {
    assert_eq!(size_of::<Camera>(), 32);
    assert_eq!(size_of::<Card>(), 48);
    assert_eq!(size_of::<Curve>(), 48);
    assert_eq!(size_of::<Piece>(), 96);
}

#[test]
fn edge_labels_move_with_the_curve_without_new_glyphs() {
    let (mut doc, mut scene, mut world) = setup();
    doc.add_edge(NodeId(1), NodeId(4), Some("是".to_string()))
        .unwrap();
    scene.sync(&doc, &Theme::default());
    world.atlas.0.insert('是', 0);
    world.sync(&doc, &scene).unwrap();
    let pieces = world.pieces.clone();
    assert_eq!(pieces.len(), 14);
    doc.move_node(NodeId(4), Point::new(300., 250.));
    scene.sync(&doc, &Theme::default());
    let w = world.sync(&doc, &scene).unwrap();
    assert_eq!(w.curves, [2..4]);
    assert!(!w.pieces);
    assert_eq!(pieces, world.pieces);
}

#[test]
fn unchanged_scene_writes_nothing() {
    let (doc, scene, mut world) = setup();
    let w = world.sync(&doc, &scene).unwrap();
    assert!(!w.full && !w.pieces && w.curves.is_empty() && w.cards.is_empty());
}

#[test]
fn neighbor_updates_are_merged_and_content_stays_resident() {
    let (mut doc, mut scene, mut world) = setup();
    doc.move_node(NodeId(2), Point::new(400., 90.));
    doc.move_node(NodeId(2), Point::new(400., 110.));
    assert!(world.sync(&doc, &scene).is_err());
    scene.sync(&doc, &Theme::default());
    let w = world.sync(&doc, &scene).unwrap();
    assert_eq!(w.cards, [1..2]);
    assert_eq!(w.curves, [0..2]);
    assert!(!w.pieces && !w.full);
    doc.move_node(NodeId(2), Point::new(400., 120.));
    doc.move_node(NodeId(3), Point::new(700., 100.));
    scene.sync(&doc, &Theme::default());
    let w = world.sync(&doc, &scene).unwrap();
    assert_eq!(w.curves, [0..3]);
    assert_eq!(w.cards, [1..3]);
}

#[test]
fn content_and_ports_invalidate_only_their_dependent_layers() {
    let (mut doc, mut scene, mut world) = setup();
    doc.set_node_content(NodeId(1), Some("更新"), None);
    scene.sync(&doc, &Theme::default());
    let w = world.sync(&doc, &scene).unwrap();
    assert!(w.pieces && !w.full && w.cards.is_empty() && w.curves.is_empty());
    let mut ports = doc.node(NodeId(1)).unwrap().ports.to_vec();
    ports[1].offset = 0.25;
    doc.set_ports(NodeId(1), ports).unwrap();
    scene.sync(&doc, &Theme::default());
    let w = world.sync(&doc, &scene).unwrap();
    assert!(w.pieces && !w.full);
    assert_eq!(w.curves, [0..1]);
}

#[test]
fn compacted_slots_theme_and_new_source_force_resync() {
    let (mut doc, mut scene, mut world) = setup();
    let copy = doc.clone();
    assert!(world.sync(&copy, &scene).is_err());
    scene.sync(&copy, &Theme::default());
    assert!(world.sync(&copy, &scene).unwrap().full);
    scene.sync(&copy, &Theme::dark());
    assert!(world.sync(&copy, &scene).unwrap().full);
    scene.sync(&doc, &Theme::default());
    world.sync(&doc, &scene).unwrap();
    doc.remove_node(NodeId(2));
    scene.sync(&doc, &Theme::default());
    assert!(world.sync(&doc, &scene).unwrap().full);
    assert_eq!(world.cards[1], Card::from(scene.node(NodeId(3)).unwrap()));
    assert_eq!(world.curves.len(), 1);
    let empty = Document::new();
    scene.sync(&empty, &Theme::default());
    assert!(world.sync(&empty, &scene).unwrap().full);
    assert!(world.cards.is_empty() && world.pieces.is_empty() && world.curves.is_empty());
}

#[test]
fn lagging_renderer_recovers_when_change_log_expires() {
    let (mut doc, mut scene, mut world) = setup();
    for i in 1..=1050 {
        doc.move_node(NodeId(2), Point::new(100., i as f32));
    }
    scene.sync(&doc, &Theme::default());
    assert!(world.sync(&doc, &scene).unwrap().full);
    assert_eq!(world.cards[1], Card::from(scene.node(NodeId(2)).unwrap()));
}

#[test]
fn template_revision_is_not_treated_as_a_move() {
    use flow_ui_render::{NodeRenderSpec, RenderStyle, RenderVNode};
    use std::{collections::HashMap, sync::Arc};
    let (mut doc, mut scene, mut world) = setup();
    let id = NodeId(2);
    let mut renders = HashMap::new();
    for text in ["first", "second"] {
        renders.insert(
            id,
            Arc::new(NodeRenderSpec {
                version: 2,
                width: 236.,
                height: 98.,
                ops: vec![],
                tree: Some(RenderVNode::Text {
                    text: text.into(),
                    style: RenderStyle::default(),
                }),
            }),
        );
        doc.touch_node(id);
        scene.sync_with_renders(&doc, &Theme::default(), &renders);
        assert!(world.sync(&doc, &scene).unwrap().pieces);
    }
    doc.move_node(id, Point::new(400., 50.));
    scene.sync_with_renders(&doc, &Theme::default(), &renders);
    assert!(!world.sync(&doc, &scene).unwrap().pieces);
}
