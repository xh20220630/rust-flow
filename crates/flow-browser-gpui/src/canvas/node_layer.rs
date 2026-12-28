use super::{CanvasSnapshot, PaintStats, paint_compact_nodes};
use flow_core::{Point, Rect};
use flow_ui_render::{Color, NodeVisual, Viewport};
use gpui::{App, Bounds, Corners, Pixels, RenderImage, Window, point, px, size};
use image::{Frame, RgbaImage};
use std::sync::Arc;

pub(super) const MIN_BATCH: usize = 512;
const MAX_BATCHES: usize = 2;
const MAX_PIXELS: usize = 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
struct Card {
    bounds: Rect,
    color: Color,
}

impl Card {
    fn from_node(node: &NodeVisual) -> Self {
        Self {
            bounds: node.bounds,
            color: node.overview_fill(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Projection {
    viewport: Viewport,
    origin: Point,
    scale: f32,
    clip: Bounds<Pixels>,
}

#[derive(Clone, Copy)]
struct PixelRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Projection {
    fn pixels(self, x: f32, y: f32, w: f32, h: f32) -> PixelRect {
        // 与 GPUI 的 snap_bounds 一致，半像素向零取整，左右边界分别对齐。
        let snap = |p: f32| ((p.abs() * self.scale - 0.5).ceil().copysign(p)) as i32;
        PixelRect {
            left: snap(x),
            top: snap(y),
            right: snap(x + w),
            bottom: snap(y + h),
        }
    }

    fn rasterize(self, cards: &[Card]) -> Option<(Bounds<Pixels>, RgbaImage)> {
        let clip = self.pixels(
            self.clip.origin.x.as_f32(),
            self.clip.origin.y.as_f32(),
            self.clip.size.width.as_f32(),
            self.clip.size.height.as_f32(),
        );
        let mut area = PixelRect {
            left: clip.right,
            top: clip.bottom,
            right: clip.left,
            bottom: clip.top,
        };
        let mut rects = Vec::with_capacity(cards.len());
        for card in cards {
            if card.color.a != 1.0 {
                return None;
            }
            let pos = self.viewport.world_to_screen(card.bounds.origin) + self.origin;
            let dim = card.bounds.size * self.viewport.zoom;
            let mut r = self.pixels(pos.x, pos.y, dim.width, dim.height);
            r.left = r.left.max(clip.left);
            r.top = r.top.max(clip.top);
            r.right = r.right.min(clip.right);
            r.bottom = r.bottom.min(clip.bottom);
            if r.left >= r.right || r.top >= r.bottom {
                continue;
            }
            area.left = area.left.min(r.left);
            area.top = area.top.min(r.top);
            area.right = area.right.max(r.right);
            area.bottom = area.bottom.max(r.bottom);
            rects.push((r, card.color));
        }
        if rects.is_empty() {
            return None;
        }
        let w = (area.right - area.left) as usize;
        let h = (area.bottom - area.top) as usize;
        if w > 2048 || h > 2048 || w * h > MAX_PIXELS {
            return None;
        }
        let mut image = RgbaImage::new(w as u32, h as u32);
        let pixels = image.as_mut().as_chunks_mut::<4>().0;
        for (r, color) in rects {
            // RenderImage 接收 BGRA。按原文档顺序覆盖，透明空隙保留下层连线。
            let [_, red, green, blue] = color.to_hex().to_be_bytes();
            let left = (r.left - area.left) as usize;
            let right = (r.right - area.left) as usize;
            for y in r.top..r.bottom {
                let row = (y - area.top) as usize * w;
                pixels[row + left..row + right].fill([blue, green, red, 255]);
            }
        }
        let logical = |v: i32| px(v as f32 / self.scale);
        let bounds = Bounds::new(
            point(logical(area.left), logical(area.top)),
            size(logical(w as i32), logical(h as i32)),
        );
        Some((bounds, image))
    }
}

struct Batch {
    projection: Projection,
    cards: Vec<Card>,
    texture: Option<(Bounds<Pixels>, Arc<RenderImage>)>,
}

impl Batch {
    fn matches(&self, projection: Projection, nodes: &[&NodeVisual]) -> bool {
        self.projection == projection
            && self.cards.len() == nodes.len()
            && self
                .cards
                .iter()
                .copied()
                .eq(nodes.iter().map(|node| Card::from_node(node)))
    }

    fn release(self, window: &mut Window) {
        if let Some((_, image)) = self.texture {
            let _ = window.drop_image(image);
        }
    }
}

#[derive(Default)]
pub(super) struct NodeLayers(Vec<Batch>);

impl NodeLayers {
    pub fn clear(&mut self, window: &mut Window) {
        self.trim(0, window);
    }

    fn trim(&mut self, keep: usize, window: &mut Window) {
        for batch in self.0.drain(keep..) {
            batch.release(window);
        }
    }

    fn paint_batch(
        &mut self,
        index: usize,
        nodes: &[&NodeVisual],
        projection: Projection,
        window: &mut Window,
        stats: &mut PaintStats,
    ) -> bool {
        let hit = self
            .0
            .get(index)
            .is_some_and(|batch| batch.matches(projection, nodes));
        if !hit {
            self.trim(index, window);
            let cards: Vec<_> = nodes.iter().map(|node| Card::from_node(node)).collect();
            let texture = projection.rasterize(&cards).map(|(bounds, image)| {
                (bounds, Arc::new(RenderImage::new(vec![Frame::new(image)])))
            });
            self.0.push(Batch {
                projection,
                cards,
                texture,
            });
        }
        let Some((bounds, image)) = &self.0[index].texture else {
            return false;
        };
        if window
            .paint_image(
                *bounds,
                *bounds,
                Corners::default(),
                image.clone(),
                0,
                false,
            )
            .is_err()
        {
            return false;
        }
        stats.visible_nodes += nodes.len();
        stats.node_batches += 1;
        if hit {
            stats.reused_nodes += nodes.len();
        }
        true
    }

    pub fn paint(
        &mut self,
        snapshot: &CanvasSnapshot,
        nodes: &[&NodeVisual],
        origin: Point,
        window: &mut Window,
        cx: &mut App,
        stats: &mut PaintStats,
    ) {
        let projection = Projection {
            viewport: snapshot.viewport,
            origin,
            scale: window.scale_factor(),
            clip: window.content_mask().bounds,
        };
        let mut used = 0;
        let mut remaining = nodes;
        // 选中节点及其光环保留原有层次，多选时不跨越任何移动节点合并。
        while let Some(first) = remaining.first() {
            let selected = snapshot.selection.contains_node(first.id);
            let end = remaining
                .iter()
                .skip(1)
                .position(|node| snapshot.selection.contains_node(node.id) != selected)
                .map_or(remaining.len(), |i| i + 1);
            let group = &remaining[..end];
            remaining = &remaining[end..];
            if !selected && group.len() >= MIN_BATCH && used < MAX_BATCHES {
                let painted = self.paint_batch(used, group, projection, window, stats);
                used += 1;
                if painted {
                    continue;
                }
            }
            paint_compact_nodes(snapshot, group.iter().copied(), origin, window, cx, stats);
        }
        self.trim(used, window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_core::Size;

    fn projection(scale: f32) -> Projection {
        Projection {
            viewport: Viewport::default(),
            origin: Point::ZERO,
            scale,
            clip: Bounds::new(point(px(0.), px(0.)), size(px(1200.), px(1000.))),
        }
    }

    fn card(x: f32, y: f32, width: f32, height: f32, color: Color) -> Card {
        Card {
            bounds: Rect::new(Point::new(x, y), Size::new(width, height)),
            color,
        }
    }

    #[test]
    fn texture_clips_snaps_and_overlays_in_document_order() {
        let first = card(-1., 0.25, 3., 1., Color::rgb(255, 0, 0));
        let last = card(1., 0.75, 2., 1., Color::rgb(0, 0, 255));
        let (bounds, image) = projection(2.).rasterize(&[first, last]).unwrap();
        assert_eq!(bounds.size, size(px(3.), px(1.5)));
        assert_eq!(image.dimensions(), (6, 3));
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(2, 1).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(5, 0).0, [0; 4]);
    }

    #[test]
    fn oversized_transparent_and_offscreen_batches_keep_the_quad_fallback() {
        let p = projection(1.);
        assert!(
            p.rasterize(&[card(0., 0., 1200., 1000., Color::WHITE)])
                .is_none()
        );
        assert!(
            p.rasterize(&[card(0., 0., 10., 10., Color::WHITE.fade(0.5))])
                .is_none()
        );
        assert!(
            p.rasterize(&[card(0., -10., 10., 10., Color::WHITE)])
                .is_none()
        );
    }
}
