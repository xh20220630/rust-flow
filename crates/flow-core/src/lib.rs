//! Platform-agnostic core of a flow diagram library.
//!
//! This crate holds **data and algorithms only**:
//!
//! * the graph model (nodes, ports, edges)
//! * the store that owns it
//! * geometry math
//! * edge routing and connection rules
//! * spatial queries
//!
//! It must not depend on a rendering framework or on any host environment.
//! Concretely, `gpui`, `web-sys`, `js-sys` and `wasm-bindgen` are forbidden
//! dependencies here, so this crate builds and tests as plain Rust on any
//! target. Rendering, input handling and gestures belong to the abstraction
//! layer (`flow-ui-render`) and to concrete platform implementations.
//!
//! # Coordinate spaces
//!
//! * **flow space** - the diagram's own coordinate system, independent of zoom.
//! * **screen space** - pixels inside a viewport, produced by the host.
//!
//! Nothing in this crate assumes a display exists.

pub mod geometry;

pub use geometry::{Point, Rect, Size};