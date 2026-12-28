use crate::{Graph, fallback, gpu::Gpu};
use flow_design::{Document, HitTarget, NodeId, Point, SceneCache, Size, Theme, Viewport};
use wasm_bindgen::prelude::*;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

#[wasm_bindgen]
pub struct CanvasEngine {
    pub(crate) graph: Document,
    pub(crate) scene: SceneCache,
    pub(crate) view: Viewport,
    pub(crate) size: Size,
    pub(crate) scale: f32,
    pub(crate) selected: Option<NodeId>,
    gpu: Option<Gpu>,
    context: CanvasRenderingContext2d,
}

#[wasm_bindgen]
impl CanvasEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(context: CanvasRenderingContext2d) -> Self {
        Self {
            graph: Document::new(),
            scene: SceneCache::default(),
            view: Viewport::default(),
            size: Size::ZERO,
            scale: 1.,
            selected: None,
            gpu: None,
            context,
        }
    }

    pub async fn attach(&mut self, canvas: HtmlCanvasElement) -> Result<(), JsValue> {
        self.gpu = Some(Gpu::create(canvas).await?);
        Ok(())
    }

    pub fn load(&mut self, json: &str) -> Result<(), JsValue> {
        let graph = Graph::parse(json)?;
        self.graph = graph;
        self.selected = None;
        self.scene.sync(&self.graph, &Theme::default());
        Ok(())
    }

    pub fn resize(&mut self, width: f32, height: f32, scale: f32) {
        if self.size != Size::ZERO {
            self.view
                .pan_by(Point::new(width - self.size.width, height - self.size.height) * 0.5);
        }
        self.size = Size::new(width, height);
        self.scale = scale;
        if let Some(gpu) = &mut self.gpu {
            gpu.resize(width, height, scale);
        }
    }

    pub fn fit(&mut self, padding: f32) {
        self.view = self
            .graph
            .bounds()
            .map_or_else(Viewport::default, |bounds| {
                Viewport::fit(bounds, self.size, padding)
            });
    }

    pub fn viewport(&self) -> Vec<f32> {
        vec![self.view.x, self.view.y, self.view.zoom]
    }

    pub fn set_viewport(&mut self, x: f32, y: f32, zoom: f32) {
        self.view = Viewport::new(x, y, zoom.clamp(Viewport::MIN_ZOOM, Viewport::MAX_ZOOM));
    }

    pub fn zoom(&mut self, x: f32, y: f32, factor: f32) {
        self.view.zoom_at(Point::new(x, y), factor);
    }

    pub fn pan(&mut self, x: f32, y: f32) {
        self.view.pan_by(Point::new(x, y));
    }

    pub fn select(&mut self, x: f32, y: f32) -> u32 {
        if self.scene.synced_theme(&self.graph).is_none() {
            self.scene.sync(&self.graph, &Theme::default());
        }
        let point = self.view.screen_to_world(Point::new(x, y));
        self.selected = match self.scene.hit_test(point, self.view.zoom) {
            Some(HitTarget::Node(id)) => Some(id),
            _ => None,
        };
        self.selected.map_or(0, |id| id.0 as u32)
    }

    pub fn move_node(&mut self, id: u32, x: f32, y: f32) {
        self.graph.move_node(NodeId(id as u64), Point::new(x, y));
    }

    pub fn draw(&mut self) -> Result<bool, JsValue> {
        if self.scene.synced_theme(&self.graph).is_none() {
            self.scene.sync(&self.graph, &Theme::default());
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.draw(
                &self.graph,
                &self.scene,
                self.view,
                self.size,
                self.scale,
                self.selected,
                &self.context,
            )
        } else {
            fallback::draw(self, &self.context)?;
            Ok(true)
        }
    }
}
