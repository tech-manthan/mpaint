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

    /// A stable lower-case name, used in files. Never changes.
    pub fn key(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Multiply => "multiply",
            BlendMode::Screen => "screen",
            BlendMode::Overlay => "overlay",
            BlendMode::Darken => "darken",
            BlendMode::Lighten => "lighten",
            BlendMode::ColorDodge => "color-dodge",
            BlendMode::ColorBurn => "color-burn",
            BlendMode::HardLight => "hard-light",
            BlendMode::SoftLight => "soft-light",
            BlendMode::Difference => "difference",
            BlendMode::Exclusion => "exclusion",
            BlendMode::Hue => "hue",
            BlendMode::Saturation => "saturation",
            BlendMode::Color => "color",
            BlendMode::Luminosity => "luminosity",
            BlendMode::Add => "add",
            BlendMode::Subtract => "subtract",
            BlendMode::Divide => "divide",
            BlendMode::LinearBurn => "linear-burn",
            BlendMode::LinearDodge => "linear-dodge",
            BlendMode::LinearLight => "linear-light",
            BlendMode::VividLight => "vivid-light",
            BlendMode::PinLight => "pin-light",
            BlendMode::HardMix => "hard-mix",
            BlendMode::DarkerColor => "darker-color",
            BlendMode::LighterColor => "lighter-color",
        }
    }

    /// The mode for a name from [`BlendMode::key`].
    pub fn from_key(key: &str) -> Option<BlendMode> {
        BlendMode::ALL.iter().copied().find(|m| m.key() == key)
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
            assert_eq!(BlendMode::from_key(m.key()), Some(*m));
        }
        assert_eq!(BlendMode::from_u32(27), None);
    }
}

// ---------------------------------------------------------------- maths ---
//
// Separable and non-separable blend functions as in the W3C Compositing and
// Blending spec, plus the usual painting-app extras (add, subtract, divide,
// linear and vivid light, pin light, hard mix, darker and lighter colour).
// The GPU shader `composite.wgsl` has the same formulas; tests compare them.

fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(c: [f32; 3]) -> [f32; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut out = c;
    if n < 0.0 {
        let d = (l - n).max(1e-6);
        out = out.map(|v| l + (v - l) * l / d);
    }
    if x > 1.0 {
        let d = (x - l).max(1e-6);
        out = out.map(|v| l + (v - l) * (1.0 - l) / d);
    }
    out
}

fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mx = c[0].max(c[1]).max(c[2]);
    let mn = c[0].min(c[1]).min(c[2]);
    let range = mx - mn;
    if range <= 1e-6 {
        return [0.0; 3];
    }
    c.map(|v| (v - mn) * s / range)
}

fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 {
        0.0
    } else if s >= 1.0 {
        1.0
    } else {
        (b / (1.0 - s)).min(1.0)
    }
}

fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 {
        1.0
    } else if s <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - b) / s).min(1.0)
    }
}

fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b * 2.0 * s
    } else {
        let t = 2.0 * s - 1.0;
        b + t - b * t
    }
}

fn soft_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b - (1.0 - 2.0 * s) * b * (1.0 - b)
    } else {
        let d = if b <= 0.25 {
            ((16.0 * b - 12.0) * b + 4.0) * b
        } else {
            b.sqrt()
        };
        b + (2.0 * s - 1.0) * (d - b)
    }
}

fn separable(mode: BlendMode, b: f32, s: f32) -> f32 {
    match mode {
        BlendMode::Multiply => b * s,
        BlendMode::Screen => b + s - b * s,
        BlendMode::Overlay => hard_light(s, b),
        BlendMode::Darken => b.min(s),
        BlendMode::Lighten => b.max(s),
        BlendMode::ColorDodge => dodge(b, s),
        BlendMode::ColorBurn => burn(b, s),
        BlendMode::HardLight => hard_light(b, s),
        BlendMode::SoftLight => soft_light(b, s),
        BlendMode::Difference => (b - s).abs(),
        BlendMode::Exclusion => b + s - 2.0 * b * s,
        BlendMode::Add | BlendMode::LinearDodge => (b + s).min(1.0),
        BlendMode::Subtract => (b - s).max(0.0),
        BlendMode::Divide => {
            if s <= 0.0 {
                if b > 0.0 { 1.0 } else { 0.0 }
            } else {
                (b / s).min(1.0)
            }
        }
        BlendMode::LinearBurn => (b + s - 1.0).max(0.0),
        BlendMode::LinearLight => (b + 2.0 * s - 1.0).clamp(0.0, 1.0),
        BlendMode::VividLight => {
            if s <= 0.5 {
                burn(b, 2.0 * s)
            } else {
                dodge(b, 2.0 * s - 1.0)
            }
        }
        BlendMode::PinLight => {
            if s <= 0.5 {
                b.min(2.0 * s)
            } else {
                b.max(2.0 * s - 1.0)
            }
        }
        BlendMode::HardMix => {
            if b + s >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        _ => s,
    }
}

/// The blend function B(Cb, Cs) on straight colours.
pub fn blend_color(mode: BlendMode, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
    match mode {
        BlendMode::Normal => s,
        BlendMode::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        BlendMode::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        BlendMode::Color => set_lum(s, lum(b)),
        BlendMode::Luminosity => set_lum(b, lum(s)),
        BlendMode::DarkerColor => {
            if lum(s) < lum(b) {
                s
            } else {
                b
            }
        }
        BlendMode::LighterColor => {
            if lum(s) > lum(b) {
                s
            } else {
                b
            }
        }
        m => [
            separable(m, b[0], s[0]),
            separable(m, b[1], s[1]),
            separable(m, b[2], s[2]),
        ],
    }
}

/// Composites premultiplied `src` (scaled by `opacity`) onto premultiplied
/// `below` with a blend mode.
pub fn composite(mode: BlendMode, below: [f32; 4], src: [f32; 4], opacity: f32) -> [f32; 4] {
    let a_s = src[3] * opacity;
    let a_b = below[3];
    if a_s <= 0.0 {
        return below;
    }
    let unpremul = |c: [f32; 4]| -> [f32; 3] {
        if c[3] > 0.0 {
            [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
        } else {
            [0.0; 3]
        }
    };
    let cs = unpremul(src);
    let cb = unpremul(below);
    let mixed = blend_color(mode, cb, cs);
    let ch = |s: f32, b: f32, m: f32| s * opacity * (1.0 - a_b) + b * (1.0 - a_s) + a_s * a_b * m;
    [
        ch(src[0], below[0], mixed[0]),
        ch(src[1], below[1], mixed[1]),
        ch(src[2], below[2], mixed[2]),
        a_s + a_b * (1.0 - a_s),
    ]
}

#[cfg(test)]
mod maths_tests {
    use super::*;

    #[test]
    fn normal_is_over() {
        let b = [0.2, 0.4, 0.6, 1.0];
        let s = [0.5, 0.0, 0.0, 0.5];
        let o = composite(BlendMode::Normal, b, s, 1.0);
        for i in 0..4 {
            assert!((o[i] - (s[i] + b[i] * 0.5)).abs() < 1e-6);
        }
    }

    #[test]
    fn multiply_white_is_identity_and_black_is_black() {
        let b = [0.3, 0.5, 0.7, 1.0];
        let white = composite(BlendMode::Multiply, b, [1.0, 1.0, 1.0, 1.0], 1.0);
        assert!(white.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6));
        let black = composite(BlendMode::Multiply, b, [0.0, 0.0, 0.0, 1.0], 1.0);
        assert!(black[..3].iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn every_mode_stays_in_range() {
        let samples = [0.0f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0];
        for mode in BlendMode::ALL {
            for &x in &samples {
                for &y in &samples {
                    let o = composite(
                        mode,
                        [x * 0.8, y * 0.8, 0.3 * 0.8, 0.8],
                        [y * 0.6, x * 0.6, 0.5 * 0.6, 0.6],
                        0.9,
                    );
                    for v in o {
                        assert!(
                            v.is_finite() && (-1e-5..=1.0 + 1e-5).contains(&v),
                            "{mode:?} gave {o:?}"
                        );
                    }
                    assert!(
                        o[0] <= o[3] + 1e-5 && o[1] <= o[3] + 1e-5,
                        "{mode:?} not premultiplied: {o:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn transparent_source_changes_nothing() {
        let b = [0.1, 0.2, 0.3, 0.9];
        for mode in BlendMode::ALL {
            assert_eq!(composite(mode, b, [0.0; 4], 1.0), b);
        }
    }

    #[test]
    fn luminosity_keeps_hue_of_below() {
        let o = blend_color(BlendMode::Luminosity, [1.0, 0.0, 0.0], [0.5, 0.5, 0.5]);
        assert!(o[0] > o[1] && o[0] > o[2]);
        assert!((lum(o) - 0.5).abs() < 1e-4);
    }
}
