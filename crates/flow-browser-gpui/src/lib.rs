//! Concrete implementation of `flow-ui-render`'s graphics interface for the
//! browser, built on GPUI.
//!
//! This crate is deliberately thin. It provides the pieces that only exist on
//! this platform:
//!
//! * the graphics implementation - turning abstract draw calls into GPUI paint
//!   operations
//! * node content rendering - the GPUI elements an application draws inside a
//!   node frame, which cannot be expressed as draw calls
//! * event translation - browser/GPUI events into the normalized input the
//!   abstraction layer consumes
//! * host services - font loading, cursor changes, window wiring
//!
//! Anything resembling a decision (what is visible, where an edge curves, what
//! a drag means, what is selected) belongs to `flow-ui-render` and must not be
//! duplicated here.