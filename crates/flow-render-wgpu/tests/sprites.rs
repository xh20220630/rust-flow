#![cfg(not(target_family = "wasm"))]
use flow_render_wgpu::{
    sprites::{STRIDE, SpriteFrame, SpriteLayer},
    wgpu::*,
};

#[test]
#[ignore = "requires a graphics adapter"]
fn sprite_camera_clipping_and_painter_order() {
    let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let format = TextureFormat::Rgba8Unorm;
    let mut layer = SpriteLayer::dynamic(&device, format);
    assert_eq!(layer.atlas.height(), 1);
    layer.reserve(&device, &queue, 100, 1);
    assert_eq!(layer.atlas.height(), 128);
    let target = device.create_texture(&TextureDescriptor {
        label: None,
        size: Extent3d {
            width: 64,
            height: 16,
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
    for (z, rgba) in [(0, [0u8, 0, 255, 255]), (1, [255, 0, 0, 255])] {
        if z == 1 {
            layer.reserve(&device, &queue, 2048, 2);
        }
        assert_eq!(layer.atlas.depth_or_array_layers(), z + 1);
        let mut dest = layer.atlas.as_image_copy();
        dest.origin.z = z;
        queue.write_texture(
            dest,
            &rgba,
            TexelCopyBufferLayout::default(),
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }
    let mut data: [f32; STRIDE * 2] = [
        0., 0., 32., 0., 0., 16., 0., 0., 1., 1., 1., 1., 0., 0., 0., 0., 1., -1., 8., 0., 32., 0.,
        0., 16., 0., 0., 1., 1., 0., 0.5, 0., 0., 24., 16., 1., 0.,
    ];
    let mut draw = |pan, data: &[f32]| {
        layer.render(
            &device,
            &queue,
            SpriteFrame {
                target: &view,
                size: [64., 16.],
                pan: [pan, 0.],
                zoom: 1.,
                scale: 1.,
                data,
            },
        )
    };
    let first = draw(0., &data);
    assert_eq!(
        (first.draw_calls, first.geometry_bytes),
        (1, size_of_val(&data))
    );
    let pixels = device.create_buffer(&BufferDescriptor {
        label: None,
        size: 4096,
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
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        target.size(),
    );
    queue.submit([enc.finish()]);
    pixels.slice(..).map_async(MapMode::Read, |r| r.unwrap());
    device.poll(PollType::wait_indefinitely()).unwrap();
    let bytes = pixels.slice(..).get_mapped_range().unwrap();
    let rgba = |x: usize| &bytes[2048 + x * 4..2052 + x * 4];
    assert_eq!(rgba(4), [255, 0, 0, 255]);
    assert!((127..=128).contains(&rgba(12)[0]) && (127..=128).contains(&rgba(12)[2]));
    assert_eq!(rgba(28), [255, 0, 0, 255]);
    assert_eq!(rgba(45), [0, 0, 0, 0]);
    let pan = draw(1., &data);
    assert_eq!((pan.camera_bytes, pan.geometry_bytes), (32, 0));
    data[0] = 1.;
    assert_eq!(draw(1., &data).geometry_bytes, 4);
    assert_eq!(draw(1., &[]).draw_calls, 0);
    assert_eq!(draw(1., &data).geometry_bytes, size_of_val(&data));
}
