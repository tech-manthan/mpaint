//! Colours. MPaint paints in gamma-encoded sRGB values with premultiplied
//! alpha, as most painting apps do, so a 50% grey brush looks 50% grey.

/// A straight (not premultiplied) RGBA colour with channels in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const BLACK: Color = Color::rgba(0.0, 0.0, 0.0, 1.0);
    pub const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::rgba(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            f32::from(a) / 255.0,
        )
    }

    /// Unpacks 0xAARRGGBB, the layout Flutter's `Color.value` uses.
    pub fn from_argb32(v: u32) -> Self {
        let [a, r, g, b] = v.to_be_bytes();
        Self::from_rgba8(r, g, b, a)
    }

    /// Packs to 0xAARRGGBB, rounding each channel to 8 bits.
    pub fn to_argb32(self) -> u32 {
        let c = self.sanitized();
        let q = |v: f32| (v * 255.0).round() as u8;
        u32::from_be_bytes([q(c.a), q(c.r), q(c.g), q(c.b)])
    }

    /// Clamps every channel into 0..=1 and replaces NaN with 0.
    pub fn sanitized(self) -> Self {
        let c = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        Self::rgba(c(self.r), c(self.g), c(self.b), c(self.a))
    }

    pub fn premultiplied(self) -> [f32; 4] {
        [self.r * self.a, self.g * self.a, self.b * self.a, self.a]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argb_unpacks() {
        let c = Color::from_argb32(0xFF_FF_00_80);
        assert_eq!(c.to_argb32(), 0xFF_FF_00_80);
        assert_eq!(c.a, 1.0);
        assert_eq!(c.r, 1.0);
        assert_eq!(c.g, 0.0);
        assert!((c.b - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn sanitize_handles_nan() {
        let c = Color::rgba(f32::NAN, 2.0, -1.0, 0.5).sanitized();
        assert_eq!(c, Color::rgba(0.0, 1.0, 0.0, 0.5));
    }
}
