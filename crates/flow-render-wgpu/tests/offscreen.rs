#![cfg(not(target_family = "wasm"))]

use flow_core::{Document, NodeKind, Point, Size};
use flow_render_wgpu::{FlowRenderer, Frame, wgpu::*};
use flow_ui_render::{SceneCache, Theme, Viewport};

#[test]
#[ignore = "requires a graphics adapter, run with cargo test -p flow-render-wgpu --test offscreen -- --ignored"]
fn actual_render_and_partial_writes() {
    let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    eprintln!("{:?}", adapter.get_info().backend);
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let format = TextureFormat::Rgba8Unorm;
    let mut renderer = FlowRenderer::new(&device, &queue, format);
    let target = device.create_texture(&TextureDescriptor {
        label: None,
        size: Extent3d {
            width: 512,
            height: 256,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = target.create_view(&Default::default());
    let mut doc = Document::new();
    let a = doc.add_node(
        NodeKind::Action,
        "A",
        "",
        Point::new(24., 40.),
        Size::new(150., 100.),
    );
    let b = doc.add_node(
        NodeKind::Output,
        "B",
        "",
        Point::new(310., 40.),
        Size::new(150., 100.),
    );
    doc.add_edge(a, b, None).unwrap();
    let mut scene = SceneCache::new();
    scene.sync(&doc, &Theme::default());
    let frame = |viewport| Frame {
        target: &view,
        viewport,
        logical_size: Size::new(512., 256.),
        scale: 1.,
        selected: Some(a),
    };
    let initial = renderer
        .render(&doc, &scene, frame(Viewport::default()))
        .unwrap();
    assert_eq!(
        (
            initial.cards_written,
            initial.curves_written,
            initial.draw_calls
        ),
        (2, 1, 3)
    );
    let pixels = device.create_buffer(&BufferDescriptor {
        label: None,
        size: 512 * 256 * 4,
        usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &pixels,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2048),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([enc.finish()]);
    pixels.slice(..).map_async(MapMode::Read, |r| r.unwrap());
    device.poll(PollType::wait_indefinitely()).unwrap();
    let data = pixels.slice(..).get_mapped_range().unwrap();
    let pixel = |x: usize, y: usize| &data[4 * (512 * y + x)..4 * (512 * y + x) + 3];
    assert_eq!(pixel(100, 100), &[255, 255, 255]);
    assert_ne!(pixel(54, 70), pixel(100, 100));
    assert!(pixel(210, 90)[0] < 200, "missing edge");
    let v = Viewport::new(21., 5., 0.8);
    let pan = renderer.render(&doc, &scene, frame(v)).unwrap();
    assert_eq!((pan.geometry_bytes, pan.camera_bytes), (0, 32));
    let idle = renderer.render(&doc, &scene, frame(v)).unwrap();
    assert_eq!((idle.geometry_bytes, idle.camera_bytes), (0, 0));
    doc.move_node(a, Point::new(40., 60.));
    assert!(renderer.render(&doc, &scene, frame(v)).is_err());
    scene.sync(&doc, &Theme::default());
    let moved = renderer.render(&doc, &scene, frame(v)).unwrap();
    assert_eq!(
        (
            moved.cards_written,
            moved.curves_written,
            moved.pieces_written
        ),
        (1, 1, 0)
    );
    assert_eq!(moved.geometry_bytes, 96);
    assert_eq!(moved.camera_bytes, 0);
    doc.remove_node(a);
    scene.sync(&doc, &Theme::default());
    let deletion = renderer.render(&doc, &scene, frame(v)).unwrap();
    assert!(deletion.full_sync);
    assert_eq!((deletion.cards_written, deletion.curves_written), (1, 0));

    let mut source = Images::default();
    let spec = image_card();
    doc.touch_node(b);
    let renders = [(b, std::sync::Arc::new(spec))].into_iter().collect();
    scene.sync_with_renders(&doc, &Theme::default(), &renders);
    let render = |renderer: &mut FlowRenderer, source: &mut Images, view| {
        renderer
            .render_with_content(&doc, &scene, frame(view), source)
            .unwrap()
    };
    let overview = render(&mut renderer, &mut source, Viewport::new(0., 0., 0.1));
    assert_eq!((overview.atlas_bytes, source.loads), (0, 0));
    let image = render(&mut renderer, &mut source, Viewport::default());
    assert!(image.atlas_bytes > 0);
    assert_eq!(source.loads, 1);
    drop(data);
    pixels.unmap();
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &pixels,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(2048),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([enc.finish()]);
    pixels.slice(..).map_async(MapMode::Read, |r| r.unwrap());
    device.poll(PollType::wait_indefinitely()).unwrap();
    let data = pixels.slice(..).get_mapped_range().unwrap();
    let rgb = |x: usize, y: usize| &data[4 * (512 * y + x)..4 * (512 * y + x) + 3];
    assert_eq!(rgb(343, 72), &[255, 0, 0]);
    assert_eq!(
        rgb(343, 53),
        &[0, 0, 255],
        "contain must leave a blue letterbox"
    );
    assert_eq!(
        rgb(402, 53),
        &[255, 0, 0],
        "cover must fill the top of the image"
    );
    assert_eq!(
        rgb(382, 51),
        &[0, 0, 255],
        "rounded image corners must reveal the background"
    );
    let pan = render(&mut renderer, &mut source, Viewport::new(5., 10., 1.25));
    assert_eq!(
        (pan.atlas_bytes, pan.geometry_bytes, source.loads),
        (0, 0, 1)
    );
    renderer.invalidate_content();
    render(&mut renderer, &mut source, Viewport::default());
    assert_eq!(source.loads, 2);
}

#[derive(Default)]
struct Images {
    loads: usize,
}

impl flow_render_wgpu::ContentSource for Images {
    fn layout(
        &mut self,
        _: flow_core::NodeId,
        spec: &std::sync::Arc<flow_ui_render::NodeRenderSpec>,
    ) -> Result<flow_ui_render::node_layout::LaidOutTree, String> {
        flow_ui_render::node_layout::layout_render_tree(spec, |_, _, _, _, _| unreachable!())
    }
    fn text(
        &mut self,
        _: flow_render_wgpu::Label<'_>,
        _: &mut flow_render_wgpu::Painter,
    ) -> Result<(), String> {
        unreachable!()
    }
    fn image(&mut self, id: &str) -> Result<flow_render_wgpu::Bitmap, String> {
        assert_eq!(id, "red");
        self.loads += 1;
        Ok(flow_render_wgpu::Bitmap {
            width: 4,
            height: 2,
            rgba: [255, 0, 0, 255].repeat(8),
        })
    }
}

fn image_card() -> flow_ui_render::NodeRenderSpec {
    use flow_ui_render::{
        ImageFit, NodeRenderSpec, RenderColor, RenderDimension, RenderDisplay, RenderStyle,
        RenderVNode,
    };
    let tile = |fit| RenderVNode::Image {
        asset_id: "red".into(),
        style: RenderStyle {
            width: Some(RenderDimension::Pixels(50.)),
            height: Some(RenderDimension::Pixels(50.)),
            border_radius: Some([12.; 4]),
            object_fit: Some(fit),
            ..Default::default()
        },
    };
    NodeRenderSpec {
        version: 2,
        width: 150.,
        height: 100.,
        ops: vec![],
        tree: Some(RenderVNode::Box {
            style: RenderStyle {
                display: Some(RenderDisplay::Flex),
                gap: Some(10.),
                padding: Some([10.; 4]),
                background_color: Some(RenderColor {
                    r: 0.,
                    g: 0.,
                    b: 1.,
                    a: 1.,
                }),
                ..Default::default()
            },
            children: vec![tile(ImageFit::Contain), tile(ImageFit::Cover)],
        }),
    }
}
