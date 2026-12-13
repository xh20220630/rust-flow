//! The drawing interface a host platform implements.
//!
//! This is the contract between the abstraction layer and a concrete backend
//! such as `flow-browser-gpui`. Everything here is expressed in **screen
//! space**: the caller has already applied the viewport transform, decided what
//! is visible and routed every edge, so an implementation only has to map these
//! calls onto whatever its platform offers.
//!
//! Implementations must treat these as paint operations for the current frame;
//! they do not need to retain anything.
//!
//! # Adding methods
//!
//! Every method added here must be implementable on every target platform
//! (canvas, native immediate mode, SVG export). Prefer composing simple shapes
//! over platform features: a dashed line, for instance, is better expressed by
//! emitting several segments than by adding a dash parameter.

use flow_core::{Point, Rect};

use crate::color::Color;

/// A minimal immediate-mode drawing interface.
pub trait Graphics {
    /// Fills a rectangle with optional rounded corners.
    ///
    /// `radius` is clamped by the implementation to half the shorter side.
    fn fill_rect(&mut self, rect: Rect, radius: f32, color: Color);

    /// Outlines a rectangle with optional rounded corners.
    fn stroke_rect(&mut self, rect: Rect, radius: f32, width: f32, color: Color);

    /// Fills a circle.
    fn fill_circle(&mut self, center: Point, radius: f32, color: Color);

    /// Outlines a circle.
    fn stroke_circle(&mut self, center: Point, radius: f32, width: f32, color: Color);

    /// Fills a closed polygon. Fewer than three points draws nothing.
    fn fill_polygon(&mut self, points: &[Point], color: Color);

    /// Strokes a single straight segment.
    fn stroke_line(&mut self, from: Point, to: Point, width: f32, color: Color);

    /// Strokes an open polyline. Fewer than two points draws nothing.
    fn stroke_polyline(&mut self, points: &[Point], width: f32, color: Color);

    /// Strokes a cubic bezier from `from` to `to` with two control points.
    ///
    /// Curves are pervasive in flow diagrams (every edge is one), so this gets a
    /// dedicated method instead of forcing implementations to flatten it.
    fn stroke_cubic(
        &mut self,
        from: Point,
        control_a: Point,
        control_b: Point,
        to: Point,
        width: f32,
        color: Color,
    );
}
