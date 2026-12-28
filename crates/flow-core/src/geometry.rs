//! 2D primitives shared by every layer above the core.
//!
//! These are plain value types with no dependencies: a point, a size and an
//! axis-aligned rectangle. They are used both in flow space (the diagram's own
//! coordinates) and in screen space (pixels), so nothing here assumes which one
//! a value means -- the caller decides.

use std::ops::{Add, Mul, Sub};

/// A point in flow space or screen space.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    pub fn distance_to(self, other: Self) -> f32 {
        (other - self).length()
    }

    pub fn normalized(self) -> Self {
        let length = self.length();
        if length <= f32::EPSILON {
            Self::ZERO
        } else {
            self * (1.0 / length)
        }
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        self + (other - self) * t
    }
}

impl Add for Point {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for Point {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Mul<f32> for Point {
    type Output = Self;

    fn mul(self, rhs: f32) -> Self {
        Self::new(self.x * rhs, self.y * rhs)
    }
}

impl From<(f32, f32)> for Point {
    fn from((x, y): (f32, f32)) -> Self {
        Self::new(x, y)
    }
}

/// A width and a height.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const ZERO: Self = Self {
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }

    pub fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

impl Mul<f32> for Size {
    type Output = Self;

    fn mul(self, rhs: f32) -> Self {
        Self::new(self.width * rhs, self.height * rhs)
    }
}

/// An axis-aligned rectangle, positioned by its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub const fn new(origin: Point, size: Size) -> Self {
        Self { origin, size }
    }

    pub fn from_min_max(min: Point, max: Point) -> Self {
        Self::new(min, Size::new(max.x - min.x, max.y - min.y))
    }

    pub fn from_points(a: Point, b: Point) -> Self {
        Self::from_min_max(
            Point::new(a.x.min(b.x), a.y.min(b.y)),
            Point::new(a.x.max(b.x), a.y.max(b.y)),
        )
    }

    pub fn min(self) -> Point {
        self.origin
    }

    pub fn max(self) -> Point {
        Point::new(
            self.origin.x + self.size.width,
            self.origin.y + self.size.height,
        )
    }

    pub fn center(self) -> Point {
        Point::new(
            self.origin.x + self.size.width * 0.5,
            self.origin.y + self.size.height * 0.5,
        )
    }

    pub fn contains(self, point: Point) -> bool {
        let max = self.max();
        point.x >= self.origin.x
            && point.x <= max.x
            && point.y >= self.origin.y
            && point.y <= max.y
    }

    pub fn intersects(self, other: Self) -> bool {
        let a_max = self.max();
        let b_max = other.max();
        self.origin.x <= b_max.x
            && other.origin.x <= a_max.x
            && self.origin.y <= b_max.y
            && other.origin.y <= a_max.y
    }

    pub fn union(self, other: Self) -> Self {
        let min = Point::new(
            self.origin.x.min(other.origin.x),
            self.origin.y.min(other.origin.y),
        );
        let max = Point::new(
            self.max().x.max(other.max().x),
            self.max().y.max(other.max().y),
        );
        Self::from_min_max(min, max)
    }

    /// Grows the rectangle by `by` on every side.
    pub fn expand(self, by: f32) -> Self {
        Self::new(
            Point::new(self.origin.x - by, self.origin.y - by),
            Size::new(self.size.width + by * 2.0, self.size.height + by * 2.0),
        )
    }

    pub fn translated(self, by: Point) -> Self {
        Self::new(self.origin + by, self.size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_basics_hold() {
        let rect = Rect::new(Point::new(10.0, 20.0), Size::new(100.0, 50.0));
        assert_eq!(rect.min(), Point::new(10.0, 20.0));
        assert_eq!(rect.max(), Point::new(110.0, 70.0));
        assert_eq!(rect.center(), Point::new(60.0, 45.0));
        assert!(rect.contains(Point::new(60.0, 45.0)));
        assert!(!rect.contains(Point::new(200.0, 45.0)));
    }

    #[test]
    fn rects_intersect_only_when_overlapping() {
        let a = Rect::new(Point::new(0.0, 0.0), Size::new(100.0, 100.0));
        let overlapping = Rect::new(Point::new(50.0, 50.0), Size::new(100.0, 100.0));
        let disjoint = Rect::new(Point::new(200.0, 200.0), Size::new(10.0, 10.0));

        assert!(a.intersects(overlapping));
        assert!(overlapping.intersects(a));
        assert!(!a.intersects(disjoint));
    }

    #[test]
    fn union_covers_both() {
        let a = Rect::new(Point::new(0.0, 0.0), Size::new(10.0, 10.0));
        let b = Rect::new(Point::new(20.0, 30.0), Size::new(10.0, 10.0));
        let union = a.union(b);
        assert_eq!(union.min(), Point::new(0.0, 0.0));
        assert_eq!(union.max(), Point::new(30.0, 40.0));
    }

    #[test]
    fn point_normalization_handles_zero() {
        assert_eq!(Point::ZERO.normalized(), Point::ZERO);
        let unit = Point::new(3.0, 4.0).normalized();
        assert!((unit.length() - 1.0).abs() < 1e-6);
    }
}
