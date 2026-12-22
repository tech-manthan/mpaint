//! Layer blend modes.
//!
//! The numbers are part of the file format and the shaders, so they are fixed
//! once and never renumbered. New modes only ever get new numbers.

/// How a layer combines with what is below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum BlendMode {
    #[default]
    Normal = 0,
    Multiply = 1,
    Screen = 2,
    Overlay = 3,
    Darken = 4,
    Lighten = 5,
    ColorDodge = 6,
    ColorBurn = 7,
    HardLight = 8,
    SoftLight = 9,
    Difference = 10,
    Exclusion = 11,
    Hue = 12,
    Saturation = 13,
    Color = 14,
    Luminosity = 15,
    Add = 16,
    Subtract = 17,
    Divide = 18,
    LinearBurn = 19,
    LinearDodge = 20,
    LinearLight = 21,
    VividLight = 22,
    PinLight = 23,
    HardMix = 24,
    DarkerColor = 25,
    LighterColor = 26,
}

impl BlendMode {
    /// Every mode, in number order.
    pub const ALL: [BlendMode; 27] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
        BlendMode::Add,
        BlendMode::Subtract,
        BlendMode::Divide,
        BlendMode::LinearBurn,
        BlendMode::LinearDodge,
        BlendMode::LinearLight,
        BlendMode::VividLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        BlendMode::DarkerColor,
        BlendMode::LighterColor,
    ];

    pub fn from_u32(v: u32) -> Option<BlendMode> {
        BlendMode::ALL.get(v as usize).copied()
    }

    pub fn as_u32(self) -> u32 {
        self as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_match_positions() {
        for (i, m) in BlendMode::ALL.iter().enumerate() {
            assert_eq!(m.as_u32() as usize, i);
            assert_eq!(BlendMode::from_u32(i as u32), Some(*m));
        }
        assert_eq!(BlendMode::from_u32(27), None);
    }
}
