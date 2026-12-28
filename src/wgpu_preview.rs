//! 隔离的 WebGPU 预览和默认编辑器互斥启动，不加载或写入用户草稿。
use crate::wgpu_content::Fonts;
use flow_browser_gpui::PreviewDocument;
use flow_core::{NodeId, Point, Size};
use flow_render_wgpu::{FlowRenderer, Frame, wgpu};
use flow_ui_render::{HitTarget, SceneCache, Theme, Viewport};
use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, UrlSearchParams};

pub fn requested() -> bool {
    web_sys::window()
        .and_then(|w| w.location().search().ok())
        .and_then(|s| UrlSearchParams::new_with_str(&s).ok())
        .and_then(|p| p.get("renderer"))
        .as_deref()
        == Some("wgpu")
}

#[wasm_bindgen]
pub struct WgpuCanvas {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: FlowRenderer,
    scene: SceneCache,
    board: PreviewDocument,
    fonts: Fonts,
    viewport: Viewport,
    size: Size,
    scale: f32,
    selected: Option<NodeId>,
    drag: Option<(NodeId, Point)>,
    last: Point,
    reconfigure: bool,
}

#[wasm_bindgen]
pub struct WgpuFrame {
    pub camera_bytes: u32,
    pub geometry_bytes: u32,
    pub atlas_bytes: u32,
    pub style_bytes: u32,
    pub nodes: u32,
    pub edges: u32,
    pub pieces: u32,
    pub draws: u32,
    pub zoom: f32,
}

#[wasm_bindgen]
impl WgpuCanvas {
    pub async fn create(canvas: HtmlCanvasElement) -> Result<WgpuCanvas, JsValue> {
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
        let config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("没有兼容的 WebGPU 表面格式")?;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let renderer = FlowRenderer::new(&device, &queue, config.format);
        if let Some(error) = scope.pop().await {
            return Err(error.to_string().into());
        }
        Ok(Self {
            surface,
            config,
            device,
            queue,
            renderer,
            board: PreviewDocument::default(),
            fonts: Fonts::new(),
            scene: SceneCache::new(),
            viewport: Viewport::default(),
            size: Size::ZERO,
            scale: 1.,
            selected: None,
            drag: None,
            last: Point::ZERO,
            reconfigure: true,
        })
    }

    pub fn resize(&mut self, width: f32, height: f32, dpr: f32) {
        if width <= 0. || height <= 0. {
            return;
        }
        let size = Size::new(width, height);
        if self.size != Size::ZERO {
            self.viewport.pan_by(Point::new(
                (width - self.size.width) * 0.5,
                (height - self.size.height) * 0.5,
            ));
        }
        self.size = size;
        let max = self.device.limits().max_texture_dimension_2d as f32;
        self.scale = dpr.clamp(0.5, 4.).min(max / width.max(height));
        self.config.width = (width * self.scale).round().max(1.) as u32;
        self.config.height = (height * self.scale).round().max(1.) as u32;
        self.reconfigure = true;
    }

    pub fn load(&mut self, stress: bool) {
        self.replace(PreviewDocument::demo(stress));
    }

    pub fn load_document(&mut self, json: &str) -> Result<(), JsValue> {
        self.replace(PreviewDocument::parse(json)?);
        Ok(())
    }

    fn replace(&mut self, board: PreviewDocument) {
        self.drag = None;
        self.selected = None;
        self.board = board;
        self.sync();
        self.fit();
    }

    fn sync(&mut self) {
        self.scene
            .sync_with_renders(&self.board.document, &Theme::default(), &self.board.renders);
    }

    #[wasm_bindgen(getter)]
    pub fn node_count(&self) -> usize {
        self.board.document.nodes().len()
    }

    #[wasm_bindgen(getter)]
    pub fn edge_count(&self) -> usize {
        self.board.document.edges().len()
    }

    pub fn fit(&mut self) {
        if let Some(bounds) = self.board.document.bounds() {
            let padding = (self.size.width * 0.055).clamp(18., 84.);
            self.viewport = Viewport::fit(bounds, self.size, padding);
        }
    }

    pub fn zoom(&mut self, x: f32, y: f32, factor: f32) {
        if self.drag.is_none() {
            self.viewport.zoom_at(Point::new(x, y), factor);
        }
    }

    pub fn pan(&mut self, x: f32, y: f32) {
        if self.drag.is_none() {
            self.viewport.pan_by(Point::new(x, y));
        }
    }

    pub fn begin(&mut self, x: f32, y: f32, pan_only: bool) -> bool {
        self.last = Point::new(x, y);
        let point = self.viewport.screen_to_world(self.last);
        self.drag = None;
        if !pan_only
            && let Some(HitTarget::Node(id)) = self.scene.hit_test(point, self.viewport.zoom)
        {
            self.selected = Some(id);
            self.drag = Some((id, self.board.document.node(id).unwrap().position - point));
        }
        self.drag.is_some()
    }

    pub fn drag_to(&mut self, x: f32, y: f32) {
        let next = Point::new(x, y);
        if let Some((id, offset)) = self.drag {
            self.board
                .document
                .move_node(id, self.viewport.screen_to_world(next) + offset);
        } else {
            self.viewport.pan_by(next - self.last);
        }
        self.last = next;
    }

    pub fn end(&mut self) {
        self.drag = None;
    }

    pub fn draw(&mut self) -> Result<Option<WgpuFrame>, JsValue> {
        if self.reconfigure {
            self.surface.configure(&self.device, &self.config);
            self.reconfigure = false;
        }
        use wgpu::CurrentSurfaceTexture as Surface;
        let frame = match self.surface.get_current_texture() {
            Surface::Success(frame) => frame,
            Surface::Suboptimal(frame) => {
                self.reconfigure = true;
                frame
            }
            Surface::Outdated => {
                self.reconfigure = true;
                return Ok(None);
            }
            Surface::Timeout | Surface::Occluded => return Ok(None),
            Surface::Lost | Surface::Validation => {
                return Err("WebGPU 画布已失效，请刷新预览".into());
            }
        };
        if self.scene.synced_theme(&self.board.document).is_none() {
            self.sync();
        }
        let target = frame.texture.create_view(&Default::default());
        let mut resources = self.fonts.source(&self.board, self.scale);
        let s = self.renderer.render_with_content(
            &self.board.document,
            &self.scene,
            Frame {
                target: &target,
                viewport: self.viewport,
                logical_size: self.size,
                scale: self.scale,
                selected: self.selected,
            },
            &mut resources,
        )?;
        self.queue.present(frame);
        Ok(Some(WgpuFrame {
            camera_bytes: s.camera_bytes as u32,
            geometry_bytes: s.geometry_bytes as u32,
            atlas_bytes: s.atlas_bytes as u32,
            style_bytes: s.style_bytes as u32,
            nodes: s.cards_written as u32,
            edges: s.curves_written as u32,
            pieces: s.pieces_written as u32,
            draws: s.draw_calls,
            zoom: self.viewport.zoom,
        }))
    }
}
