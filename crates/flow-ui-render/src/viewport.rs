//! 相机与视口的数学运算。字段名沿用 React Flow 的视口定义：
//! `x` 和 `y` 是以屏幕像素为单位的平移量，`zoom` 是统一缩放比例。

use flow_core::{Point, Rect, Size};

/// 将流程空间映射到画布时使用的相机。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Viewport {
    pub const MIN_ZOOM: f32 = 0.05;
    pub const MAX_ZOOM: f32 = 3.0;

    pub const fn new(x: f32, y: f32, zoom: f32) -> Self {
        Self { x, y, zoom }
    }

    /// 将流程空间中的点转换为画布局部屏幕像素。
    pub fn world_to_screen(&self, point: Point) -> Point {
        Point::new(point.x * self.zoom + self.x, point.y * self.zoom + self.y)
    }

    /// 将画布局部屏幕像素转换为流程空间中的点。
    pub fn screen_to_world(&self, point: Point) -> Point {
        Point::new(
            (point.x - self.x) / self.zoom,
            (point.y - self.y) / self.zoom,
        )
    }

    /// 返回大小为 `screen_size` 的画布当前可见的流程空间区域。
    pub fn world_rect(&self, screen_size: Size) -> Rect {
        let min = self.screen_to_world(Point::ZERO);
        let max = self.screen_to_world(Point::new(screen_size.width, screen_size.height));
        Rect::from_min_max(min, max)
    }

    /// 按屏幕像素增量移动相机。
    pub fn pan_by(&mut self, delta: Point) {
        self.x += delta.x;
        self.y += delta.y;
    }

    /// 围绕固定的屏幕空间锚点缩放，使指针下方的流程空间点保持不动。
    /// `factor` 是缩放倍数，例如 `1.1`。
    pub fn zoom_at(&mut self, screen_anchor: Point, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        self.set_zoom_at(
            screen_anchor,
            (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM),
        );
    }

    /// 设置绝对缩放比例，同时保持锚点下方的流程空间点不动。
    pub fn set_zoom_at(&mut self, screen_anchor: Point, zoom: f32) {
        if !zoom.is_finite() || zoom <= 0.0 {
            return;
        }
        let next_zoom = zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        if next_zoom == self.zoom {
            return;
        }
        let world_anchor = self.screen_to_world(screen_anchor);
        self.zoom = next_zoom;
        self.x = screen_anchor.x - world_anchor.x * next_zoom;
        self.y = screen_anchor.y - world_anchor.y * next_zoom;
    }

    /// 计算一个视口，使 `bounds` 在留出 `padding` 边距后完整适配
    /// `screen_size`。
    pub fn fit(bounds: Rect, screen_size: Size, padding: f32) -> Self {
        let available_width = (screen_size.width - padding * 2.0).max(1.0);
        let available_height = (screen_size.height - padding * 2.0).max(1.0);
        let bounds_width = bounds.size.width.max(1.0);
        let bounds_height = bounds.size.height.max(1.0);
        let zoom = (available_width / bounds_width)
            .min(available_height / bounds_height)
            .clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let center = bounds.center();
        Self {
            x: screen_size.width * 0.5 - center.x * zoom,
            y: screen_size.height * 0.5 - center.y * zoom,
            zoom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_and_world_round_trip() {
        let viewport = Viewport::new(40.0, -18.0, 1.75);
        let world = Point::new(123.5, -32.25);
        let screen = viewport.world_to_screen(world);
        let back = viewport.screen_to_world(screen);
        assert!((back.x - world.x).abs() < 1e-4);
        assert!((back.y - world.y).abs() < 1e-4);
    }

    #[test]
    fn zoom_keeps_anchor_fixed() {
        let mut viewport = Viewport::new(20.0, 30.0, 1.0);
        let anchor = Point::new(300.0, 220.0);
        let before = viewport.screen_to_world(anchor);
        viewport.zoom_at(anchor, 1.5);
        let after = viewport.screen_to_world(anchor);
        assert!((before.x - after.x).abs() < 1e-4);
        assert!((before.y - after.y).abs() < 1e-4);
        assert!((viewport.zoom - 1.5).abs() < 1e-6);
    }

    #[test]
    fn zoom_is_clamped() {
        let mut viewport = Viewport::default();
        viewport.zoom_at(Point::new(100.0, 100.0), 1000.0);
        assert_eq!(viewport.zoom, Viewport::MAX_ZOOM);
        viewport.zoom_at(Point::new(100.0, 100.0), 0.0001);
        assert_eq!(viewport.zoom, Viewport::MIN_ZOOM);
    }

    #[test]
    fn repeated_zoom_at_a_limit_does_not_move_the_camera() {
        for (zoom, factor) in [(Viewport::MAX_ZOOM, 1.35), (Viewport::MIN_ZOOM, 0.7)] {
            let original = Viewport::new(-436.125, 0.0123, zoom);
            let mut viewport = original;
            viewport.zoom_at(Point::new(531.234, 832.35), factor);
            assert_eq!(viewport, original);
        }
    }

    #[test]
    fn fit_centers_bounds() {
        let bounds = Rect::from_min_max(Point::new(100.0, 50.0), Point::new(700.0, 350.0));
        let screen = Size::new(1200.0, 800.0);
        let viewport = Viewport::fit(bounds, screen, 40.0);
        let center = viewport.world_to_screen(bounds.center());
        assert!((center.x - 600.0).abs() < 1e-3);
        assert!((center.y - 400.0).abs() < 1e-3);
        // 这组边界在 1.67 倍缩放下即可容纳，因此 `fit` 允许放大到 1 倍以上。
        assert!(viewport.zoom > 1.0 && viewport.zoom <= Viewport::MAX_ZOOM);
        let visible = viewport.world_rect(screen).expand(1e-3);
        assert!(visible.contains(bounds.min()));
        assert!(visible.contains(bounds.max()));
    }
}
