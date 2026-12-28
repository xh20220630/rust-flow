#![cfg(target_family = "wasm")]

use flow_render_wgpu::{
    sprites::{PAGE_SIZE, PAGES, STRIDE, SpriteFrame, SpriteLayer},
    wgpu,
};
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen]
pub struct Whiteboard {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    sprites: SpriteLayer,
    configured: bool,
}

#[wasm_bindgen]
impl Whiteboard {
    pub async fn create(canvas: HtmlCanvasElement) -> Result<Whiteboard, JsValue> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| e.to_string())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Flow Studio · wgpu"),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let mut config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("没有兼容的 WebGPU 表面格式")?;
        config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let sprites = SpriteLayer::dynamic(&device, config.format);
        if let Some(error) = scope.pop().await {
            return Err(error.to_string().into());
        }
        Ok(Self {
            surface,
            config,
            device,
            queue,
            sprites,
            configured: false,
        })
    }

    pub fn page_size() -> u32 {
        PAGE_SIZE
    }
    pub fn pages() -> u32 {
        PAGES
    }

    pub fn reserve(&mut self, height: u32, pages: u32) -> Result<u32, JsValue> {
        if height > PAGE_SIZE || pages > PAGES {
            return Err("图集容量超限".into());
        }
        self.sprites
            .reserve(&self.device, &self.queue, height, pages);
        let size = self.sprites.atlas.size();
        Ok(size.width * size.height * size.depth_or_array_layers * 4)
    }

    pub fn upload(
        &self,
        source: HtmlCanvasElement,
        x: u32,
        y: u32,
        page: u32,
    ) -> Result<(), JsValue> {
        let width = source.width();
        let height = source.height();
        if page >= self.sprites.atlas.depth_or_array_layers()
            || width == 0
            || height == 0
            || x.saturating_add(width) > PAGE_SIZE
            || y.saturating_add(height) > self.sprites.atlas.height()
        {
            return Err("图形超出图集范围".into());
        }
        self.queue.copy_external_image_to_texture(
            &wgpu::CopyExternalImageSourceInfo {
                source: wgpu::ExternalImageSource::HTMLCanvasElement(source),
                origin: wgpu::Origin2d::ZERO,
                flip_y: false,
            },
            wgpu::CopyExternalImageDestInfo {
                texture: &self.sprites.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d { x, y, z: page },
                aspect: wgpu::TextureAspect::All,
                color_space: wgpu::PredefinedColorSpace::Srgb,
                premultiplied_alpha: true,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    pub fn draw(
        &mut self,
        width: u32,
        height: u32,
        view: &[f32],
        data: &[f32],
    ) -> Result<u32, JsValue> {
        let &[x, y, zoom, scale] = view else {
            return Err("无效的相机参数".into());
        };
        if !data.len().is_multiple_of(STRIDE)
            || width == 0
            || height == 0
            || zoom <= 0.
            || scale <= 0.
        {
            return Err("无效的白板实例或视口".into());
        }
        if !self.configured || width != self.config.width || height != self.config.height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
            self.configured = true;
        }
        use wgpu::CurrentSurfaceTexture as Surface;
        let frame = match self.surface.get_current_texture() {
            Surface::Success(frame) => frame,
            Surface::Suboptimal(frame) => {
                self.configured = false;
                frame
            }
            _ => {
                self.configured = false;
                return Err("无法取得 WebGPU 画面".into());
            }
        };
        let stats = self.sprites.render(
            &self.device,
            &self.queue,
            SpriteFrame {
                target: &frame.texture.create_view(&Default::default()),
                size: [width as f32 / scale, height as f32 / scale],
                pan: [x * zoom, y * zoom],
                zoom,
                scale,
                data,
            },
        );
        self.queue.present(frame);
        Ok(stats.geometry_bytes as u32)
    }
}
