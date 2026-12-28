//! 节点局部坐标与纹理坐标分开保存，视口在预取区内移动时可复用整批图元。
use crate::{
    Coverage,
    scene::{Piece, rgba},
};
use bytemuck::Zeroable;
use flow_core::{Document, NodeId};
use flow_ui_render::{
    Color, ImageFit, NodeContentVisual, NodeRenderSpec, NodeVisual, RenderBounds as Rect,
    RenderNode, RenderTextAlign, SceneCache, Theme,
    node_layout::{LaidOutKind, LaidOutTree, is_nowrap, text_paint_properties},
};
use std::{collections::HashMap, sync::Arc};

pub struct Label<'a> {
    pub text: &'a str,
    pub bounds: Rect,
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
    pub color: Color,
    pub align: RenderTextAlign,
    pub wrap: bool,
}

pub struct Summary {
    pub accent: Color,
    pub title: Color,
    pub detail: Color,
    pub progress: f32,
}

/// 每轮准备使用新的 Painter。宿主只在这一轮内复用 Tile，字体和布局缓存可长期保留。
pub trait ContentSource {
    fn summary(&self, _id: NodeId, _spec: &Arc<NodeRenderSpec>) -> Option<Summary> {
        None
    }
    fn layout(&mut self, id: NodeId, spec: &Arc<NodeRenderSpec>) -> Result<LaidOutTree, String>;
    fn text(&mut self, label: Label<'_>, painter: &mut Painter) -> Result<(), String>;
    fn image(&mut self, id: &str) -> Result<Bitmap, String>;
}

pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy)]
pub struct Tile([f32; 4]);

pub struct Painter {
    pub(crate) pieces: Vec<Piece>,
    pub(crate) atlas: Bitmap,
    base: Piece,
    row: [u32; 3],
    images: HashMap<String, Tile>,
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn intersect(a: [f32; 4], b: Rect) -> [f32; 4] {
    [
        a[0].max(b.x),
        a[1].max(b.y),
        a[2].min(b.x + b.width),
        a[3].min(b.y + b.height),
    ]
}

fn local(slot: usize) -> Piece {
    Piece {
        slot: slot as u32,
        clip: [-f32::MAX, -f32::MAX, f32::MAX, f32::MAX],
        ..Piece::zeroed()
    }
}

impl Painter {
    fn new() -> Self {
        Self {
            pieces: Vec::new(),
            atlas: Bitmap {
                width: 2048,
                height: 0,
                rgba: Vec::new(),
            },
            base: local(0),
            row: [0; 3],
            images: HashMap::new(),
        }
    }

    /// 每块留一圈透明像素，线性采样时不会串入相邻字形。
    pub fn insert(&mut self, bitmap: &Bitmap) -> Result<Tile, String> {
        let (w, h) = (bitmap.width, bitmap.height);
        let pitch = self.atlas.width;
        if w == 0
            || h == 0
            || w > pitch - 2
            || h > 8190
            || bitmap.rgba.len() != (w * h * 4) as usize
        {
            return Err("无效的 RGBA 图块尺寸或数据长度".into());
        }
        let [mut x, mut y, mut row_height] = self.row;
        if x + w + 2 > pitch {
            x = 0;
            y += row_height;
            row_height = 0;
        }
        let bottom = y + h + 2;
        if bottom > 8192 {
            return Err("场景图片和文字超出图集容量".into());
        }
        self.row = [x + w + 2, y, row_height.max(h + 2)];
        if bottom > self.atlas.height {
            self.atlas.height = bottom;
            self.atlas.rgba.resize((pitch * bottom * 4) as usize, 0);
        }
        for (line, src) in bitmap.rgba.chunks_exact(w as usize * 4).enumerate() {
            let start = ((y + 1 + line as u32) * pitch + x + 1) as usize * 4;
            self.atlas.rgba[start..start + src.len()].copy_from_slice(src);
        }
        Ok(Tile([(x + 1) as f32, (y + 1) as f32, w as f32, h as f32]))
    }

    fn push(&mut self, kind: u32, bounds: Rect, mut part: Piece) {
        if bounds.width <= 0. || bounds.height <= 0. {
            return;
        }
        part.kind = kind;
        part.xy = [bounds.x, bounds.y];
        part.extent = [bounds.width, bounds.height];
        self.pieces.push(part);
    }

    pub fn glyph(
        &mut self,
        tile: Tile,
        bounds: Rect,
        color: Color,
        native: Option<(Tile, [f32; 2], f32)>,
    ) {
        let mut part = Piece {
            uv: tile.0,
            color: rgba(color),
            ..self.base
        };
        if let Some((tile, origin, scale)) = native {
            // 字形不使用圆角和描边，将这几个槽位留给 100% 缩放的原生字形。
            part.native_origin = origin;
            part.radii = tile.0;
            part.size = scale;
        }
        self.push(7, bounds, part);
    }

    fn panel(&mut self, b: Rect, radii: [f32; 4], fill: Color, width: f32, stroke: Color) {
        if fill.a == 0. && (width == 0. || stroke.a == 0.) {
            return;
        }
        self.push(
            6,
            b,
            Piece {
                radii,
                size: width,
                glyph: rgba(stroke),
                color: rgba(fill),
                ..self.base
            },
        );
    }

    fn picture(
        &mut self,
        source: &mut dyn ContentSource,
        b: Rect,
        radii: [f32; 4],
        id: &str,
        fit: ImageFit,
    ) -> Result<(), String> {
        if b.width <= 0. || b.height <= 0. {
            return Ok(());
        }
        let tile = match self.images.get(id) {
            Some(tile) => *tile,
            None => {
                let tile = self.insert(&source.image(id)?)?;
                self.images.insert(id.to_owned(), tile);
                tile
            }
        };
        let kind = match fit {
            ImageFit::Fill => 8,
            ImageFit::Contain => 9,
            ImageFit::Cover => 10,
            ImageFit::None => 11,
            ImageFit::ScaleDown => 12,
        };
        self.push(
            kind,
            b,
            Piece {
                radii,
                uv: tile.0,
                ..self.base
            },
        );
        Ok(())
    }

    fn tree(&mut self, source: &mut dyn ContentSource, layout: LaidOutTree) -> Result<(), String> {
        for item in layout.items {
            let s = &item.style;
            let b = item.bounds;
            let radii = s.border_radius.unwrap_or_default();
            match item.kind {
                LaidOutKind::Box => self.panel(
                    b,
                    radii,
                    s.background_color
                        .map_or(Color::TRANSPARENT, |v| v.to_color()),
                    s.border_width.unwrap_or_default(),
                    s.border_color.map_or(Color::TRANSPARENT, |v| v.to_color()),
                ),
                LaidOutKind::Image(id) => self.picture(
                    source,
                    b,
                    radii,
                    &id,
                    s.object_fit.unwrap_or(ImageFit::Fill),
                )?,
                LaidOutKind::Text(text) => {
                    let (size, line_height, align) = text_paint_properties(s);
                    source.text(
                        Label {
                            text: &text,
                            bounds: b,
                            size,
                            line_height,
                            align,
                            weight: 400,
                            color: s.color.map_or(Color::BLACK, |c| c.to_color()),
                            wrap: !is_nowrap(s),
                        },
                        self,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn ops(&mut self, source: &mut dyn ContentSource, ops: &[RenderNode]) -> Result<(), String> {
        for op in ops {
            match op {
                RenderNode::Group {
                    bounds,
                    clip,
                    children,
                } => {
                    let saved = self.base.clip;
                    if *clip {
                        self.base.clip = intersect(saved, *bounds);
                    }
                    self.ops(source, children)?;
                    self.base.clip = saved;
                }
                RenderNode::Rect {
                    bounds,
                    radii,
                    fill,
                    stroke,
                } => self.panel(
                    *bounds,
                    *radii,
                    fill.map_or(Color::TRANSPARENT, |v| v.to_color()),
                    stroke.as_ref().map_or(0., |v| v.width),
                    stroke
                        .as_ref()
                        .map_or(Color::TRANSPARENT, |v| v.color.to_color()),
                ),
                RenderNode::Image {
                    bounds,
                    radii,
                    asset_id,
                    fit,
                } => self.picture(source, *bounds, *radii, asset_id, *fit)?,
                RenderNode::Text {
                    bounds,
                    text,
                    font_size,
                    font_weight,
                    color,
                } => source.text(
                    Label {
                        bounds: *bounds,
                        text,
                        size: *font_size,
                        line_height: bounds.height.max(1.),
                        weight: *font_weight,
                        color: color.to_color(),
                        align: RenderTextAlign::Left,
                        wrap: false,
                    },
                    self,
                )?,
            }
        }
        Ok(())
    }

    fn summary(
        &mut self,
        source: &mut dyn ContentSource,
        node: &NodeVisual,
        theme: &Theme,
        custom: Option<Summary>,
        detail: bool,
    ) -> Result<(), String> {
        let (w, h) = (node.bounds.size.width, node.bounds.size.height);
        let width = (w - 24.).max(0.);
        self.pieces.push(Piece {
            kind: 14,
            ..self.base
        });
        let mut body = h;
        let (title, muted) = if let Some(style) = custom {
            self.panel(
                rect(0., 0., w, h),
                [node.corner_radius; 4],
                node.overview_fill(),
                2.,
                style.accent.fade(0.32),
            );
            body -= 16.;
            self.panel(
                rect(12., body, width, 4.),
                [0.; 4],
                style.accent.fade(0.15),
                0.,
                Color::TRANSPARENT,
            );
            self.panel(
                rect(12., body, width * style.progress, 4.),
                [0.; 4],
                style.accent,
                0.,
                Color::TRANSPARENT,
            );
            (style.title, style.detail)
        } else {
            self.panel(
                rect(0., 0., w, h),
                [node.corner_radius; 4],
                node.fill,
                2.,
                node.border,
            );
            (theme.node_text, theme.node_muted_text)
        };
        self.base.clip = [0., 0., w, h];
        let split = if detail && !node.detail.is_empty() {
            body * 0.55
        } else {
            body
        };
        source.text(
            Label {
                text: &node.title,
                bounds: rect(12., 0., width, split),
                size: 19.,
                line_height: split,
                weight: 600,
                color: title,
                align: RenderTextAlign::Left,
                wrap: false,
            },
            self,
        )?;
        if split < body {
            source.text(
                Label {
                    text: &node.detail,
                    bounds: rect(12., split, width, body - split),
                    size: 14.,
                    line_height: body - split,
                    weight: 400,
                    color: muted,
                    align: RenderTextAlign::Left,
                    wrap: false,
                },
                self,
            )?;
        }
        Ok(())
    }

    fn builtin(
        &mut self,
        source: &mut dyn ContentSource,
        node: &NodeVisual,
        theme: &Theme,
    ) -> Result<(), String> {
        let w = node.bounds.size.width;
        self.pieces.push(self.base);
        self.base.clip = [0., 0., w, node.bounds.size.height];
        for (text, x, y, width, size, line_height, color, weight, min_zoom, align) in [
            (
                &node.badge,
                16.,
                24.375,
                28.,
                9.,
                11.25,
                node.accent,
                600,
                0.5,
                RenderTextAlign::Center,
            ),
            (
                &node.title,
                54.,
                14.,
                w - 64.,
                14.5,
                18.56,
                theme.node_text,
                600,
                0.18,
                RenderTextAlign::Left,
            ),
            (
                &node.detail,
                54.,
                36.,
                w - 64.,
                11.5,
                14.95,
                theme.node_muted_text,
                400,
                0.32,
                RenderTextAlign::Left,
            ),
            (
                &node.category,
                16.,
                73.,
                w - 32.,
                9.3,
                12.09,
                node.accent,
                600,
                0.5,
                RenderTextAlign::Left,
            ),
        ] {
            self.base.min_zoom = min_zoom;
            source.text(
                Label {
                    text,
                    bounds: rect(x, y, width, line_height),
                    size,
                    line_height,
                    weight,
                    color,
                    align,
                    wrap: false,
                },
                self,
            )?;
        }
        Ok(())
    }

    pub(super) fn build(
        doc: &Document,
        scene: &SceneCache,
        theme: &Theme,
        source: &mut dyn ContentSource,
        coverage: &mut Coverage,
    ) -> Result<Self, String> {
        let mut painter = Self::new();
        for (slot, edge) in scene.edges().enumerate() {
            let Some(text) = edge.label.as_deref().filter(|s| !s.is_empty()) else {
                continue;
            };
            painter.base = Piece {
                min_zoom: 0.52,
                ..local(slot)
            };
            let start = painter.pieces.len();
            source.text(
                Label {
                    text,
                    bounds: rect(0., -7.15, 0., 14.3),
                    size: 11.,
                    line_height: 14.3,
                    weight: 500,
                    color: theme.edge_label_text,
                    align: RenderTextAlign::Left,
                    wrap: false,
                },
                &mut painter,
            )?;
            let glyphs = &mut painter.pieces[start..];
            let width = glyphs
                .iter()
                .map(|p| p.xy[0] + p.extent[0])
                .fold(0., f32::max);
            for glyph in glyphs {
                glyph.kind = 13;
                glyph.xy[0] -= width * 0.5;
            }
            painter.pieces.insert(
                start,
                Piece {
                    kind: 4,
                    xy: [width + 18., 19.3],
                    color: rgba(theme.edge_label_fill),
                    ..painter.base
                },
            );
        }
        let nodes: Box<dyn Iterator<Item = &NodeVisual>> = match coverage.area {
            Some(area) => Box::new(scene.visible_nodes(area)),
            None => Box::new(scene.nodes()),
        };
        for node in nodes {
            let slot = doc.node_slot(node.id).unwrap();
            coverage.slots[slot] = true;
            painter.base = local(slot);
            match &node.content {
                NodeContentVisual::BuiltinCard => {
                    coverage.uses_summary = true;
                    if coverage.summary {
                        painter.summary(source, node, theme, None, coverage.detail)?;
                    } else {
                        painter.builtin(source, node, theme)?;
                    }
                }
                NodeContentVisual::Template(spec) => {
                    let summary = source.summary(node.id, spec);
                    coverage.uses_summary |= summary.is_some();
                    if coverage.summary && summary.is_some() {
                        painter.summary(source, node, theme, summary, coverage.detail)?;
                    } else {
                        painter.pieces.push(Piece {
                            kind: 14,
                            ..painter.base
                        });
                        if spec.tree.is_some() {
                            let layout = source.layout(node.id, spec)?;
                            painter.tree(source, layout)?;
                        } else {
                            painter.ops(source, &spec.ops)?;
                        }
                    }
                }
            }
            Piece::ports(&mut painter.pieces, slot as u32, node, theme);
        }
        Ok(painter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_ui_render::RenderColor;

    struct Source(usize);
    impl ContentSource for Source {
        fn layout(&mut self, _: NodeId, _: &Arc<NodeRenderSpec>) -> Result<LaidOutTree, String> {
            unreachable!()
        }
        fn text(&mut self, _: Label<'_>, _: &mut Painter) -> Result<(), String> {
            unreachable!()
        }
        fn image(&mut self, _: &str) -> Result<Bitmap, String> {
            self.0 += 1;
            Ok(Bitmap {
                width: 2,
                height: 1,
                rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
            })
        }
    }

    #[test]
    fn same_asset_is_packed_once_with_transparent_gutters() {
        let mut p = Painter::new();
        let mut source = Source(0);
        for fit in [
            ImageFit::Fill,
            ImageFit::Contain,
            ImageFit::Cover,
            ImageFit::None,
            ImageFit::ScaleDown,
        ] {
            p.picture(&mut source, rect(0., 0., 32., 32.), [4.; 4], "a", fit)
                .unwrap();
        }
        assert_eq!(source.0, 1);
        assert_eq!(p.pieces.len(), 5);
        assert!(p.pieces.iter().all(|v| v.uv == [1., 1., 2., 1.]));
        let row = (p.atlas.width * 4) as usize;
        assert_eq!(
            &p.atlas.rgba[row..row + 16],
            &[0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0]
        );
        assert!(
            p.insert(&Bitmap {
                width: 2,
                height: 1,
                rgba: vec![0; 4]
            })
            .is_err()
        );
    }

    #[test]
    fn nested_clips_intersect_and_do_not_leak_to_siblings() {
        let mut p = Painter::new();
        let block = RenderNode::Rect {
            bounds: rect(0., 0., 50., 50.),
            radii: [0.; 4],
            fill: Some(RenderColor {
                r: 1.,
                g: 0.,
                b: 0.,
                a: 1.,
            }),
            stroke: None,
        };
        let inner = RenderNode::Group {
            bounds: rect(12., 10., 30., 40.),
            clip: true,
            children: vec![block.clone()],
        };
        let outer = RenderNode::Group {
            bounds: rect(2., 5., 20., 20.),
            clip: true,
            children: vec![inner, block.clone()],
        };
        p.ops(&mut Source(0), &[outer, block]).unwrap();
        assert_eq!(p.pieces[0].clip, [12., 10., 22., 25.]);
        assert_eq!(p.pieces[1].clip, [2., 5., 22., 25.]);
        assert_eq!(p.pieces[2].clip, local(0).clip);
    }
}
