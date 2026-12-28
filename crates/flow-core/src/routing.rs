//! 边路由，以及基于三次贝塞尔路由的轻量几何查询。

use crate::geometry::{Point, Rect};

/// 流程空间中的三次贝塞尔路由。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicRoute {
    pub start: Point,
    pub control_a: Point,
    pub control_b: Point,
    pub end: Point,
}

impl CubicRoute {
    pub const fn new(start: Point, control_a: Point, control_b: Point, end: Point) -> Self {
        Self {
            start,
            control_a,
            control_b,
            end,
        }
    }

    /// 返回曲线上参数 `t`（范围 `0.0..=1.0`）对应的点。
    pub fn point_at(&self, t: f32) -> Point {
        let u = 1.0 - t;
        let uu = u * u;
        let tt = t * t;
        let a = uu * u;
        let b = 3.0 * uu * t;
        let c = 3.0 * u * tt;
        let d = tt * t;
        Point::new(
            self.start.x * a + self.control_a.x * b + self.control_b.x * c + self.end.x * d,
            self.start.y * a + self.control_a.y * b + self.control_b.y * c + self.end.y * d,
        )
    }

    /// 返回曲线中点，用于绘制边标签。
    pub fn midpoint(&self) -> Point {
        self.point_at(0.5)
    }

    /// 返回路由终点处的切线方向，用于绘制箭头。
    pub fn end_direction(&self) -> Point {
        (self.end - self.control_b).normalized()
    }

    /// 贝塞尔曲线位于控制点的凸包内，额外采样无法扩大这个保守包围盒。
    pub fn bounds(&self) -> Rect {
        let min_x = self
            .start
            .x
            .min(self.control_a.x)
            .min(self.control_b.x)
            .min(self.end.x);
        let max_x = self
            .start
            .x
            .max(self.control_a.x)
            .max(self.control_b.x)
            .max(self.end.x);
        let min_y = self
            .start
            .y
            .min(self.control_a.y)
            .min(self.control_b.y)
            .min(self.end.y);
        let max_y = self
            .start
            .y
            .max(self.control_a.y)
            .max(self.control_b.y)
            .max(self.end.y);

        Rect::from_min_max(Point::new(min_x, min_y), Point::new(max_x, max_y))
    }

    /// 返回点到曲线的近似距离，使用 24 段折线逼近。
    pub fn distance_to_point(&self, point: Point) -> f32 {
        let mut previous = self.start;
        let mut best = f32::INFINITY;
        for step in 1..=24 {
            let current = self.point_at(step as f32 / 24.0);
            best = best.min(distance_to_segment(point, previous, current));
            previous = current;
        }
        best
    }
}

/// 默认平滑路由：从源节点右侧端口出发，进入目标节点左侧端口。与 React Flow
/// 边使用的贝塞尔约定保持一致。
pub fn route_horizontal(source: Rect, target: Rect) -> CubicRoute {
    let start = Point::new(source.max().x, source.center().y);
    let end = Point::new(target.min().x, target.center().y);
    let handle = ((end.x - start.x).abs() * 0.5).max(48.0);
    CubicRoute::new(
        start,
        Point::new(start.x + handle, start.y),
        Point::new(end.x - handle, end.y),
        end,
    )
}

fn distance_to_segment(point: Point, a: Point, b: Point) -> f32 {
    let ab = b - a;
    let len_sq = ab.x * ab.x + ab.y * ab.y;
    if len_sq <= f32::EPSILON {
        return point.distance_to(a);
    }
    let t = (((point.x - a.x) * ab.x + (point.y - a.y) * ab.y) / len_sq).clamp(0.0, 1.0);
    point.distance_to(a + ab * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Size;

    #[test]
    fn horizontal_route_uses_right_to_left_ports() {
        let source = Rect::new(Point::new(0.0, 0.0), Size::new(200.0, 80.0));
        let target = Rect::new(Point::new(360.0, 120.0), Size::new(200.0, 80.0));
        let route = route_horizontal(source, target);
        assert_eq!(route.start, Point::new(200.0, 40.0));
        assert_eq!(route.end, Point::new(360.0, 160.0));
        assert!(route.control_a.x > route.start.x);
        assert!(route.control_b.x < route.end.x);
        assert!((route.point_at(0.0) - route.start).length() < 1e-6);
        assert!((route.point_at(1.0) - route.end).length() < 1e-6);
    }

    #[test]
    fn bounds_contain_sampled_curve() {
        let route = CubicRoute::new(
            Point::new(0.0, 100.0),
            Point::new(300.0, -100.0),
            Point::new(-100.0, 200.0),
            Point::new(120.0, 30.0),
        );
        let bounds = route.bounds();
        for step in 0..=100 {
            assert!(bounds.contains(route.point_at(step as f32 / 100.0)));
        }
    }

    #[test]
    fn distance_is_small_on_the_curve() {
        let route = route_horizontal(
            Rect::new(Point::new(0.0, 0.0), Size::new(100.0, 60.0)),
            Rect::new(Point::new(240.0, 120.0), Size::new(100.0, 60.0)),
        );
        assert!(route.distance_to_point(route.midpoint()) < 0.2);
        assert!(route.distance_to_point(Point::new(-300.0, -300.0)) > 100.0);
    }
}
