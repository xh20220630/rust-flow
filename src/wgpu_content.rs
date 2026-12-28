//! 复用编辑器的排版和平台字体，不创建 GPUI 窗口或第二个渲染表面。
use flow_browser_gpui::{PreviewDocument, TextCache, layout_render_tree};
use flow_core::NodeId;
use flow_render_wgpu::{Bitmap, ContentSource, Label, Painter, Tile};
use flow_ui_render::{
    Color, NodeRenderSpec, RenderBounds, RenderTextAlign, node_layout::LaidOutTree,
};
use gpui::{
    FontWeight, LineLayout, PlatformTextSystem, RenderGlyphParams, TextSystem, WindowTextSystem,
    WrapBoundary, point, px,
};
use image::ImageDecoder;
use std::{collections::HashMap, io::Cursor, sync::Arc};

pub struct Fonts {
    platform: Arc<dyn PlatformTextSystem>,
    system: Arc<TextSystem>,
    raster_cache: HashMap<RenderGlyphParams, Option<Raster>>,
    bytes: usize,
}

impl Fonts {
    pub fn new() -> Self {
        let platform = gpui_platform::current_platform(true).text_system();
        let system = Arc::new(TextSystem::new(platform.clone()));
        crate::load_fonts(&system);
        Self {
            platform,
            system,
            raster_cache: HashMap::new(),
            bytes: 0,
        }
    }

    pub fn source<'a>(&'a mut self, board: &'a PreviewDocument, scale: f32) -> Resources<'a> {
        Resources {
            board,
            system: WindowTextSystem::new(self.system.clone()),
            fonts: self,
            text: TextCache::new(),
            glyphs: HashMap::new(),
            scale,
        }
    }
}

struct Raster {
    bitmap: Bitmap,
    bounds: RenderBounds,
    color: bool,
}

#[derive(Clone, Copy)]
struct Glyph {
    tile: Tile,
    bounds: RenderBounds,
    color: bool,
}

pub struct Resources<'a> {
    board: &'a PreviewDocument,
    fonts: &'a mut Fonts,
    system: WindowTextSystem,
    text: TextCache,
    glyphs: HashMap<RenderGlyphParams, Option<Glyph>>,
    scale: f32,
}

impl Resources<'_> {
    fn rasterize(&self, params: &RenderGlyphParams) -> Result<Option<Raster>, String> {
        let b = self
            .fonts
            .platform
            .glyph_raster_bounds(params)
            .map_err(|e| e.to_string())?;
        if b.size.width.0 <= 0 || b.size.height.0 <= 0 {
            return Ok(None);
        }
        let (size, mut data) = self
            .fonts
            .platform
            .rasterize_glyph(params, b)
            .map_err(|e| e.to_string())?;
        let width = u32::from(size.width);
        let height = u32::from(size.height);
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let color = data.len() == (width * height * 4) as usize;
        let rgba = if color {
            // GPUI 的彩色字形以 BGRA 返回，图片和 wgpu 图集使用 RGBA。
            for pixel in data.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            data
        } else {
            data.into_iter().flat_map(|a| [255, 255, 255, a]).collect()
        };
        let bitmap = Bitmap {
            width,
            height,
            rgba,
        };
        let scale = params.scale_factor;
        Ok(Some(Raster {
            bitmap,
            color,
            bounds: RenderBounds {
                x: b.origin.x.0 as f32 / scale,
                y: b.origin.y.0 as f32 / scale,
                width: width as f32 / scale,
                height: height as f32 / scale,
            },
        }))
    }

    fn cached(
        &mut self,
        params: RenderGlyphParams,
        painter: &mut Painter,
    ) -> Result<Option<Glyph>, String> {
        if let Some(cached) = self.glyphs.get(&params) {
            return Ok(*cached);
        }
        if !self.fonts.raster_cache.contains_key(&params) {
            let raster = self.rasterize(&params)?;
            let size = raster.as_ref().map_or(0, |r| r.bitmap.rgba.len());
            if self.fonts.bytes + size > 8 * 1024 * 1024 || self.fonts.raster_cache.len() >= 4096 {
                self.fonts.raster_cache.clear();
                self.fonts.bytes = 0;
            }
            self.fonts.bytes += size;
            self.fonts.raster_cache.insert(params.clone(), raster);
        }
        let value = match &self.fonts.raster_cache[&params] {
            Some(r) => Some(Glyph {
                tile: painter.insert(&r.bitmap)?,
                bounds: r.bounds,
                color: r.color,
            }),
            None => None,
        };
        self.glyphs.insert(params, value);
        Ok(value)
    }

    fn line(
        &mut self,
        line: &LineLayout,
        wraps: &[WrapBoundary],
        label: &Label<'_>,
        top: f32,
        painter: &mut Painter,
    ) -> Result<(), String> {
        let mut wraps = wraps.iter().peekable();
        let align = |start: f32, next: Option<&&WrapBoundary>| {
            let end = next.map_or(line.width, |b| {
                line.runs[b.run_ix].glyphs[b.glyph_ix].position.x
            });
            let spare = label.bounds.width - (end.as_f32() - start);
            label.bounds.x - start
                + match label.align {
                    RenderTextAlign::Left => 0.,
                    RenderTextAlign::Center => spare * 0.5,
                    RenderTextAlign::Right => spare,
                }
        };
        let mut x = align(0., wraps.peek());
        let mut baseline =
            top + (label.line_height + line.ascent.as_f32() - line.descent.as_f32()) * 0.5;
        for (run_ix, run) in line.runs.iter().enumerate() {
            for (glyph_ix, g) in run.glyphs.iter().enumerate() {
                if wraps
                    .peek()
                    .is_some_and(|b| b.run_ix == run_ix && b.glyph_ix == glyph_ix)
                {
                    wraps.next();
                    x = align(g.position.x.as_f32(), wraps.peek());
                    baseline += label.line_height;
                }
                let params = RenderGlyphParams {
                    font_id: run.font_id,
                    glyph_id: g.id,
                    font_size: line.font_size,
                    subpixel_variant: point(0, 0),
                    scale_factor: (self.scale * 2.).clamp(2., 4.),
                    is_emoji: g.is_emoji,
                    subpixel_rendering: false,
                    dilation: 0,
                };
                if let Some(glyph) = self.cached(params.clone(), painter)? {
                    let left = x + g.position.x.as_f32();
                    let top = baseline + g.position.y.as_f32();
                    let mut b = glyph.bounds;
                    b.x += left;
                    b.y += top;
                    let units = gpui::SUBPIXEL_VARIANTS_X as f32;
                    let snapped = (left * self.scale * units).round() / units;
                    let exact = RenderGlyphParams {
                        scale_factor: self.scale,
                        subpixel_variant: point(
                            if g.is_emoji {
                                0
                            } else {
                                (snapped.rem_euclid(1.) * units) as u8
                            },
                            0,
                        ),
                        ..params
                    };
                    let native = self.cached(exact, painter)?.map(|v| {
                        let origin = [
                            snapped.floor() / self.scale + v.bounds.x,
                            (top * self.scale).round() / self.scale + v.bounds.y,
                        ];
                        (v.tile, origin, self.scale)
                    });
                    painter.glyph(
                        glyph.tile,
                        b,
                        if glyph.color {
                            Color::WHITE
                        } else {
                            label.color
                        },
                        native,
                    );
                }
            }
        }
        Ok(())
    }
}

impl ContentSource for Resources<'_> {
    fn summary(&self, id: NodeId, spec: &Arc<NodeRenderSpec>) -> Option<flow_render_wgpu::Summary> {
        let s = self.board.templates.summary(id, spec)?;
        Some(flow_render_wgpu::Summary {
            accent: s.accent,
            title: s.title,
            detail: s.detail,
            progress: s.progress,
        })
    }

    fn layout(&mut self, id: NodeId, spec: &Arc<NodeRenderSpec>) -> Result<LaidOutTree, String> {
        let expanded = self.board.templates.expand(id, spec);
        layout_render_tree(
            expanded.as_ref().unwrap_or(spec),
            &self.system,
            &mut self.text,
        )
    }

    fn text(&mut self, label: Label<'_>, painter: &mut Painter) -> Result<(), String> {
        if label.text.is_empty() {
            return Ok(());
        }
        if !label.wrap && !label.text.contains('\n') {
            let line = self.text.line(
                &self.system,
                label.text,
                label.size,
                FontWeight(label.weight as f32),
                label.color,
            );
            return self.line(&line, &[], &label, label.bounds.y, painter);
        }
        let wrap = label.wrap.then_some(label.bounds.width.max(1.));
        let lines =
            self.text
                .wrapped_lines(&self.system, label.text, label.size, wrap, label.color);
        let mut top = label.bounds.y;
        for line in lines.iter() {
            self.line(
                &line.unwrapped_layout,
                &line.wrap_boundaries,
                &label,
                top,
                painter,
            )?;
            top += line.size(px(label.line_height)).height.as_f32();
        }
        Ok(())
    }

    fn image(&mut self, id: &str) -> Result<Bitmap, String> {
        let asset = self
            .board
            .images
            .get(id)
            .ok_or_else(|| format!("找不到图片 {id}"))?;
        let decoded = if matches!(asset.format(), gpui::ImageFormat::Svg) {
            let rendered = asset
                .to_image_data(gpui::SvgRenderer::new(Arc::new(())))
                .map_err(|e| e.to_string())?;
            let size = rendered.size(0);
            let mut rgba = rendered.as_bytes(0).ok_or("SVG 未生成图像")?.to_vec();
            for p in rgba.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_raw(size.width.into(), size.height.into(), rgba)
                    .ok_or("SVG 数据尺寸不符")?,
            )
        } else {
            let mut reader = image::ImageReader::new(Cursor::new(asset.bytes()))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(128 * 1024 * 1024);
            reader.limits(limits);
            let mut decoder = reader
                .into_decoder()
                .map_err(|e| format!("无法解码图片 {id}：{e}"))?;
            let orientation = decoder.orientation().map_err(|e| e.to_string())?;
            let mut decoded =
                image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
            decoded.apply_orientation(orientation);
            decoded
        };
        let image = if decoded.width() > 2046 || decoded.height() > 4094 {
            decoded.resize(2046, 4094, image::imageops::FilterType::Triangle)
        } else {
            decoded
        }
        .into_rgba8();
        Ok(Bitmap {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        })
    }
}
