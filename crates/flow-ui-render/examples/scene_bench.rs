//! 面向 CPU 场景层、不依赖第三方库的微基准。
//!
//! 运行方式：`cargo run --release -p flow-ui-render --example scene_bench`
//!
//! 它衡量 `SceneCache` 负责的部分：初始投影、无变更时的同步、移动单个
//! 节点后的局部重建、视口裁剪和命中测试。GPU 帧时间属于宿主层，因此特意单独
//! 测量。

use std::{hint::black_box, time::Instant};

use flow_core::{Document, NodeKind, Point, Size};
use flow_ui_render::{SceneCache, Theme, Viewport};

fn main() {
    for (columns, rows) in [(40, 25), (64, 40), (128, 80)] {
        run(columns, rows);
    }
}

fn run(columns: usize, rows: usize) {
    let mut document = Document::new();
    let mut ids = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            ids.push(document.add_node(
                NodeKind::Action,
                format!("Step {:04}", row * columns + column + 1),
                "Generated pipeline",
                Point::new(column as f32 * 272.0, row as f32 * 136.0),
                Size::new(236.0, 92.0),
            ));
        }
    }
    for row in 0..rows {
        for column in 0..columns {
            let index = row * columns + column;
            if column + 1 < columns {
                document.add_edge(ids[index], ids[index + 1], None);
            }
            if column % 2 == 0 && row + 1 < rows {
                document.add_edge(ids[index], ids[index + columns], None);
            }
        }
    }

    let theme = Theme::default();
    let mut scene = SceneCache::new();
    let start = Instant::now();
    scene.sync(&document, &theme);
    let initial_sync = start.elapsed();
    println!(
        "graph: {} nodes, {} edges",
        document.nodes().len(),
        document.edges().len()
    );
    println!(
        "initial projection: {:.2} ms",
        initial_sync.as_secs_f64() * 1000.0
    );

    let start = Instant::now();
    for _ in 0..100 {
        scene.sync(&document, &theme);
    }
    let reused_sync = start.elapsed() / 100;
    println!(
        "unchanged sync: {} ns ({} nodes / {} edges reused)",
        reused_sync.as_nanos(),
        scene.last_sync().nodes_reused,
        scene.last_sync().edges_reused
    );

    let touched = ids[columns * 12 + 20];
    let degree = document.edges_for_node(touched).len();
    let start = Instant::now();
    for iteration in 0..100 {
        let y = if iteration % 2 == 0 { 900.0 } else { 901.0 };
        document.move_node(touched, Point::new(1500.0, y));
        scene.sync(&document, &theme);
    }
    let dirty_sync = start.elapsed() / 100;
    let stats = scene.last_sync();
    println!(
        "one moved node (+{degree} incident edges) incl. document update: {:.3} us per iteration; last sync rebuilt {} node / {} edge",
        dirty_sync.as_secs_f64() * 1e6,
        stats.nodes_rebuilt,
        stats.edges_rebuilt
    );

    let screen = Size::new(1136.0, 836.0);
    let bounds = document.bounds().unwrap();
    let viewport = Viewport::fit(bounds, screen, 70.0);
    let world_rect = viewport.world_rect(screen);
    let start = Instant::now();
    let mut visible = 0usize;
    for _ in 0..500 {
        visible = black_box(
            scene.visible_nodes(world_rect).count() + scene.visible_edges(world_rect).count(),
        );
    }
    let culling = start.elapsed() / 500;
    println!(
        "fit-view culling: {:.3} us ({} of {} items visible)",
        culling.as_secs_f64() * 1e6,
        visible,
        document.nodes().len() + document.edges().len()
    );

    let start = Instant::now();
    let mut total = 0;
    for i in 0..500 {
        let camera = Viewport::new(-((i % 100) as f32 * 10.0), -400.0, 1.0);
        let rect = camera.world_rect(screen);
        total += scene.visible_nodes(rect).count() + scene.visible_edges(rect).count();
    }
    println!(
        "panning at 100%: {:.3} us (avg {} items)",
        start.elapsed().as_secs_f64() * 1e6 / 500.0,
        total / 500
    );

    let hit = scene.hit_test(Point::new(600.0, 300.0), viewport.zoom);
    let start = Instant::now();
    for _ in 0..1000 {
        black_box(scene.hit_test(black_box(Point::new(600.0, 300.0)), viewport.zoom));
    }
    let hit_time = start.elapsed() / 1000;
    println!(
        "hit test: {:.3} us ({:?})",
        hit_time.as_secs_f64() * 1e6,
        hit
    );
    let start = Instant::now();
    for i in 0..1000 {
        black_box(scene.output_port_at(Point::new(i as f32, 120.0), 8.0));
    }
    println!(
        "port hover: {:.3} us",
        start.elapsed().as_secs_f64() * 1e6 / 1000.0
    );
}
