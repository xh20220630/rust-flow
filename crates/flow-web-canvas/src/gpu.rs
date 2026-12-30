use crate::text_runs::text_runs;
use flow_design::{
    Document, FlowRenderer, Frame, NodeId, NodeRenderSpec, SceneCache, Size, Viewport,
    gpu::{Bitmap, ContentSource, Label, Painter, Tile},
    scene::{RenderTextAlign, node_layout::LaidOutTree},
    wgpu::*,
};
use std::{collections::HashMap, sync::Arc};
use wasm_bindgen::prelude::*;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

pub struct Gpu {
    surface: Surface<'static>,
    config: SurfaceConfiguration,
    device: Device,
    queue: Queue,
    renderer: FlowRenderer,
    rasters: RasterCache,
    configure: bool,
}

/// 两个 SDK 入口共用设备申请。编辑器按指定的 wgpu 后端创建表面，内置卡片仍要求 WebGPU。
pub(crate) async fn open_surface(
    canvas: HtmlCanvasElement,
    backends: Backends,
) -> Result<(Surface<'static>, SurfaceConfiguration, Device, Queue), JsValue> {
    let instance = Instance::new(InstanceDescriptor {
        backends,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let surface = instance
        .create_surface(SurfaceTarget::Canvas(canvas))
        .map_err(|e| e.to_string())?;
    let adapter = instance
        .request_adapter(&RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    // WebGL2 没有顶点存储缓冲，场景改用整数纹理批量读取实例。保留适配器的高分屏尺寸上限。
    let required_limits = if backends == Backends::GL {
        Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits())
    } else {
        Limits::default()
    };
    let (device, queue) = adapter
        .request_device(&DeviceDescriptor {
            required_limits,
            ..Default::default()
        })
        .await
        .map_err(|e| e.to_string())?;
    let mut config = surface
        .get_default_config(&adapter, 1, 1)
        .ok_or("No supported canvas format")?;
    // 图集和画笔已使用浏览器的颜色值。GL 默认的 sRGB 表面会二次编码，并在每帧提交时额外做一次全屏转换。
    if backends == Backends::GL
        && surface
            .get_capabilities(&adapter)
            .formats
            .contains(&TextureFormat::Rgba8Unorm)
    {
        config.format = TextureFormat::Rgba8Unorm;
    }
    Ok((surface, config, device, queue))
}

impl Gpu {
    pub async fn create(canvas: HtmlCanvasElement) -> Result<Self, JsValue> {
        let (surface, config, device, queue) =
            open_surface(canvas, Backends::BROWSER_WEBGPU).await?;
        let scope = device.push_error_scope(ErrorFilter::Validation);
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
            rasters: RasterCache::default(),
            configure: true,
        })
    }

    pub fn resize(&mut self, width: f32, height: f32, scale: f32) {
        self.config.width = (width * scale).round().max(1.) as u32;
        self.config.height = (height * scale).round().max(1.) as u32;
        self.configure = true;
    }

    pub fn draw(
        &mut self,
        doc: &Document,
        scene: &SceneCache,
        viewport: Viewport,
        logical_size: Size,
        scale: f32,
        selected: Option<NodeId>,
        ctx: &CanvasRenderingContext2d,
    ) -> Result<bool, JsValue> {
        if self.configure {
            self.surface.configure(&self.device, &self.config);
            self.configure = false;
        }
        use CurrentSurfaceTexture as Status;
        let frame = match self.surface.get_current_texture() {
            Status::Success(frame) => frame,
            Status::Suboptimal(frame) => {
                self.configure = true;
                frame
            }
            Status::Outdated => {
                self.configure = true;
                return Ok(false);
            }
            Status::Timeout | Status::Occluded => return Ok(false),
            Status::Lost | Status::Validation => return Err("WebGPU surface lost".into()),
        };
        let target = frame.texture.create_view(&Default::default());
        let mut labels = Labels {
            ctx,
            rasters: &mut self.rasters,
            tiles: HashMap::new(),
        };
        self.renderer.render_with_content(
            doc,
            scene,
            Frame {
                target: &target,
                viewport,
                logical_size,
                scale,
                selected,
            },
            &mut labels,
        )?;
        self.queue.present(frame);
        Ok(true)
    }
}

type Key = (String, u32, u16, u32);

struct Raster {
    bitmap: Bitmap,
    advance: f32,
}

impl Raster {
    fn new(
        ctx: &CanvasRenderingContext2d,
        text: &str,
        size: f32,
        weight: u16,
        phase: f32,
    ) -> Result<Self, String> {
        let px = size * 2.;
        ctx.set_font(&format!("{weight} {px}px system-ui, sans-serif"));
        let advance = ctx
            .measure_text(text)
            .map_err(|_| "Cannot measure text")?
            .width();
        let width = ((advance + phase as f64).ceil() + 4.).clamp(1., 2046.) as u32;
        let height = (px * 1.4).ceil() as u32;
        ctx.clear_rect(0., 0., width as f64, height as f64);
        ctx.set_fill_style_str("white");
        ctx.set_text_baseline("middle");
        ctx.fill_text(text, 2. + phase as f64, height as f64 * 0.5)
            .map_err(|_| "Cannot rasterize text")?;
        let rgba = ctx
            .get_image_data(0., 0., width as f64, height as f64)
            .map_err(|_| "Cannot read text bitmap")?
            .data()
            .0;
        Ok(Self {
            bitmap: Bitmap {
                width,
                height,
                rgba,
            },
            advance: advance as f32,
        })
    }

    fn insert(&self, painter: &mut Painter) -> Result<Glyph, String> {
        Ok(Glyph {
            tile: painter.insert(&self.bitmap)?,
            width: self.bitmap.width as f32 * 0.5,
            height: self.bitmap.height as f32 * 0.5,
            advance: self.advance,
        })
    }
}

#[derive(Default)]
struct RasterCache {
    entries: HashMap<Key, Raster>,
    bytes: usize,
}

#[derive(Clone, Copy)]
struct Glyph {
    tile: Tile,
    width: f32,
    height: f32,
    advance: f32,
}

// 位图可以跨帧复用。Tile 的坐标仅属于当前 Painter，换图集后必须重新分配。
struct Labels<'a> {
    ctx: &'a CanvasRenderingContext2d,
    rasters: &'a mut RasterCache,
    tiles: HashMap<Key, Glyph>,
}

impl Labels<'_> {
    fn glyph(
        &mut self,
        text: &str,
        label: &Label<'_>,
        phase: f32,
        painter: &mut Painter,
    ) -> Result<Glyph, String> {
        if text.len() > 4096 {
            return Raster::new(self.ctx, text, label.size, label.weight, phase)?.insert(painter);
        }
        let key = (
            text.to_owned(),
            label.size.to_bits(),
            label.weight,
            phase.to_bits(),
        );
        if let Some(glyph) = self.tiles.get(&key) {
            return Ok(*glyph);
        }
        let cache = &mut self.rasters;
        let raster = if let Some(cached) = cache.entries.get(&key) {
            cached
        } else {
            let fresh = Raster::new(self.ctx, text, label.size, label.weight, phase)?;
            let bytes = fresh.bitmap.rgba.len() + text.len();
            if cache.bytes + bytes > 4 * 1024 * 1024 || cache.entries.len() >= 2048 {
                cache.entries.clear();
                cache.bytes = 0;
            }
            cache.bytes += bytes;
            cache.entries.entry(key.clone()).or_insert(fresh)
        };
        let glyph = raster.insert(painter)?;
        self.tiles.insert(key, glyph);
        Ok(glyph)
    }
}

impl ContentSource for Labels<'_> {
    fn layout(&mut self, _: NodeId, _: &Arc<NodeRenderSpec>) -> Result<LaidOutTree, String> {
        Err("Custom templates are not supported".into())
    }

    fn image(&mut self, _: &str) -> Result<Bitmap, String> {
        Err("Image assets are not supported".into())
    }

    fn text(&mut self, label: Label<'_>, painter: &mut Painter) -> Result<(), String> {
        if label.text.is_empty() {
            return Ok(());
        }
        let split = label.bounds.width > 0. && label.align == RenderTextAlign::Left;
        let mut offset = 0.0_f32;
        for run in text_runs(label.text, split) {
            if offset >= 2046. {
                break;
            }
            // 在双倍分辨率的位图中保留字形的亚像素起点，避免逐字舍入造成长行漂移。
            let glyph = self.glyph(run, &label, offset.fract(), painter)?;
            let mut b = label.bounds;
            b.x += offset.floor() * 0.5;
            offset += glyph.advance;
            if split && run.trim().is_empty() {
                continue;
            }
            if label.align == RenderTextAlign::Center {
                b.x += (b.width - glyph.width) * 0.5;
            }
            b.y += (label.line_height - glyph.height) * 0.5;
            b.width = glyph.width;
            b.height = glyph.height;
            painter.glyph(glyph.tile, b, label.color, None);
        }
        Ok(())
    }
}
