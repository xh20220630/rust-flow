//! UI and rendering abstraction for flow graphs.
//!
//! This crate sits between the pure graph core and a concrete host
//! implementation. It owns two concerns:
//!
//! * **Graphics abstraction** - the drawing interface a host must implement
//!   ([`graphics::Graphics`]), plus the shared visual tokens in [`theme`].
//! * **Interaction** - the gesture state machine, hit-test policies, selection
//!   model and thresholds. It never listens to events itself; it consumes
//!   normalized input and reports what the user wants to do.
//!
//! It knows nothing about GPUI, the DOM, GPUs or windows. A concrete crate such
//! as `flow-browser-gpui` implements the graphics interface on its platform.
//!
//! # Layering
//!
//! ```text
//! flow-browser-gpui   concrete implementation (browser + GPUI)
//!         |
//! flow-ui-render      abstraction (this crate): graphics interface + interaction
//!         |
//! flow-core           pure data and algorithms
//! ```

pub mod color;
pub mod graphics;
pub mod theme;

pub use color::Color;
pub use graphics::Graphics;
pub use theme::Theme;