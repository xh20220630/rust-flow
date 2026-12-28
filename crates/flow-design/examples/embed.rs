use flow_design::{Document, HitTarget, NodeKind, Point, SceneCache, Size, Theme, Viewport};

fn main() {
    let mut graph = Document::new();
    let size = Size::new(160., 64.);
    let start = graph.add_node(NodeKind::Trigger, "Start", "", Point::ZERO, size);
    let run = graph.add_node(NodeKind::Action, "Run", "", Point::new(240., 0.), size);
    graph.add_edge(start, run, None).expect("valid connection");

    let mut scene = SceneCache::new();
    let theme = Theme::default();
    scene.sync(&graph, &theme);
    let screen = Size::new(800., 480.);
    let view = Viewport::fit(graph.bounds().unwrap(), screen, 24.);
    let cursor = view.world_to_screen(Point::new(280., 30.));
    assert_eq!(
        scene.hit_test(view.screen_to_world(cursor), view.zoom),
        Some(HitTarget::Node(run))
    );

    graph.move_node(run, Point::new(300., 40.));
    scene.sync(&graph, &theme);
    assert_eq!(scene.last_sync().nodes_rebuilt, 1);
    println!(
        "{} nodes, {} edge",
        graph.nodes().len(),
        graph.edges().len()
    );
}
