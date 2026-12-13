//! An RGBA colour in linear-ish 0..=1 components.
//!
//! Deliberately plain: no colour spaces, no gamma, no palette. The abstraction
//! layer hands a colour to the host and the host decides how to represent it.
//! Keeping it this small means every platform can convert it exactly.

/// Straight (non-premultiplied) RGBA, components in `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self::new(0.0, 0.0, 0.0, 0.0);
    pub const BLACK: Self = Self::new(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Self = Self::new(1.0, 1.0, 1.0, 1.0);

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Opaque colour from 8-bit channels.
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self::rgba(r, g, b, 1.0)
    }

    /// Colour from 8-bit channels plus an alpha in `0.0..=1.0`.
    pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self::new(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a.clamp(0.0, 1.0),
        )
    }

    /// Opaque colour from `0xRRGGBB`.
    pub fn from_hex(hex: u32) -> Self {
        Self::rgb(
            ((hex >> 16) & 0xff) as u8,
            ((hex >> 8) & 0xff) as u8,
            (hex & 0xff) as u8,
        )
    }

    /// Same colour with a different alpha, clamped to `0.0..=1.0`.
    pub fn with_alpha(self, a: f32) -> Self {
        Self { a: a.clamp(0.0, 1.0), ..self }
    }

    /// Multiplies the alpha, useful for fading a whole layer.
    pub fn fade(self, factor: f32) -> Self {
        self.with_alpha(self.a * factor)
    }

    pub fn to_hex(self) -> u32 {
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
        (channel(self.r) << 16) | (channel(self.g) << 8) | channel(self.b)
    }

    pub fn is_transparent(self) -> bool {
        self.a <= 0.0
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let color = Color::from_hex(0x1c1f26);
        assert_eq!(color.to_hex(), 0x1c1f26);
        assert!((color.r - 28.0 / 255.0).abs() < 1e-6);
        assert!((color.a - 1.0).abs() < 1e-6);
    }

    #[test]
    fn alpha_is_clamped() {
        assert_eq!(Color::rgb(0, 0, 0).with_alpha(5.0).a, 1.0);
        assert_eq!(Color::rgb(0, 0, 0).with_alpha(-1.0).a, 0.0);
        assert!(Color::rgb(0, 0, 0).with_alpha(0.0).is_transparent());
    }

    #[test]
    fn fade_multiplies_alpha() {
        let half = Color::WHITE.with_alpha(0.5);
        assert!((half.fade(0.5).a - 0.25).abs() < 1e-6);
    }
}
