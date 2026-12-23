//! The brush model: how big, how solid and how spaced the dabs of a stroke are,
//! and how pen pressure changes them.

/// Maps pen pressure (0..=1) to a factor (min..=1): `min + (1 - min) * p^gamma`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressureCurve {
    /// Factor at zero pressure. 1 means pressure has no effect.
    pub min: f32,
    /// Shape of the curve. Above 1 needs a firmer press, below 1 a lighter one.
    pub gamma: f32,
}

impl PressureCurve {
    /// Pressure has no effect.
    pub const NONE: PressureCurve = PressureCurve {
        min: 1.0,
        gamma: 1.0,
    };

    pub const fn new(min: f32, gamma: f32) -> Self {
        Self { min, gamma }
    }

    pub fn eval(&self, pressure: f32) -> f32 {
        let p = if pressure.is_finite() {
            pressure.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let min = if self.min.is_finite() {
            self.min.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let gamma = if self.gamma.is_finite() && self.gamma > 0.0 {
            self.gamma
        } else {
            1.0
        };
        min + (1.0 - min) * p.powf(gamma)
    }
}

/// A round brush. Later phases add tip shapes, grain and more dynamics.
#[derive(Clone, Debug, PartialEq)]
pub struct Brush {
    pub name: String,
    /// Dab radius in canvas pixels at full pressure.
    pub radius: f32,
    /// Edge hardness, 0 (soft) to 1 (hard with a one-pixel smooth edge).
    pub hardness: f32,
    /// Alpha of each dab before pressure, 0..=1.
    pub flow: f32,
    /// Most opacity a single stroke can reach, applied when the stroke is merged.
    pub opacity: f32,
    /// Distance between dabs as a fraction of the dab's diameter.
    pub spacing: f32,
    /// Pressure to size.
    pub size_pressure: PressureCurve,
    /// Pressure to flow.
    pub flow_pressure: PressureCurve,
    /// Stroke smoothing, 0 (none) to 1 (heavy).
    pub smoothing: f32,
    /// Tip rotation in radians.
    pub angle: f32,
    /// Tip height over width: 1 is round, small values a flat chisel.
    pub roundness: f32,
    /// How much pen tilt flattens the tip along the tilt, 0 (none) to 1, as
    /// when shading with the side of a pencil.
    pub tilt_shape: f32,
    /// How much paper grain shows in the stroke, 0 (none) to 1.
    pub grain: f32,
    /// Size of the grain: pixels per grain texel, 0.5 to 16.
    pub grain_scale: f32,
}

/// The brushes that ship with the library as examples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BrushPreset {
    Pencil = 0,
    Ink = 1,
    Airbrush = 2,
    Charcoal = 3,
}

impl BrushPreset {
    pub fn from_u32(v: u32) -> Option<BrushPreset> {
        match v {
            0 => Some(BrushPreset::Pencil),
            1 => Some(BrushPreset::Ink),
            2 => Some(BrushPreset::Airbrush),
            3 => Some(BrushPreset::Charcoal),
            _ => None,
        }
    }
}

impl Brush {
    pub fn preset(preset: BrushPreset) -> Brush {
        match preset {
            BrushPreset::Pencil => Brush {
                name: "Pencil".into(),
                radius: 3.0,
                hardness: 0.8,
                flow: 0.8,
                opacity: 1.0,
                spacing: 0.12,
                size_pressure: PressureCurve::new(0.35, 1.0),
                flow_pressure: PressureCurve::new(0.25, 1.3),
                smoothing: 0.15,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.6,
                grain: 0.45,
                grain_scale: 1.0,
            },
            BrushPreset::Ink => Brush {
                name: "Ink".into(),
                radius: 6.0,
                hardness: 1.0,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.08,
                size_pressure: PressureCurve::new(0.1, 1.2),
                flow_pressure: PressureCurve::NONE,
                smoothing: 0.35,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
            },
            BrushPreset::Airbrush => Brush {
                name: "Airbrush".into(),
                radius: 40.0,
                hardness: 0.0,
                flow: 0.06,
                opacity: 1.0,
                spacing: 0.06,
                size_pressure: PressureCurve::new(0.8, 1.0),
                flow_pressure: PressureCurve::new(0.0, 1.5),
                smoothing: 0.25,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
            },
            BrushPreset::Charcoal => Brush {
                name: "Charcoal".into(),
                radius: 14.0,
                hardness: 0.55,
                flow: 0.55,
                opacity: 1.0,
                spacing: 0.1,
                size_pressure: PressureCurve::new(0.5, 1.0),
                flow_pressure: PressureCurve::new(0.15, 1.2),
                smoothing: 0.1,
                angle: 0.0,
                roundness: 0.7,
                tilt_shape: 0.5,
                grain: 0.9,
                grain_scale: 1.5,
            },
        }
    }

    /// The same brush with every value pulled into its allowed range, so a
    /// brush from a file or the FFI can never produce NaN or zero spacing.
    pub fn sanitized(mut self) -> Brush {
        let fix = |v: f32, lo: f32, hi: f32, default: f32| {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                default
            }
        };
        self.radius = fix(self.radius, 0.25, 2000.0, 4.0);
        self.hardness = fix(self.hardness, 0.0, 1.0, 0.8);
        self.flow = fix(self.flow, 0.0, 1.0, 1.0);
        self.opacity = fix(self.opacity, 0.0, 1.0, 1.0);
        self.spacing = fix(self.spacing, 0.01, 4.0, 0.1);
        self.smoothing = fix(self.smoothing, 0.0, 1.0, 0.0);
        self.angle = if self.angle.is_finite() {
            self.angle % std::f32::consts::TAU
        } else {
            0.0
        };
        self.roundness = fix(self.roundness, 0.05, 1.0, 1.0);
        self.tilt_shape = fix(self.tilt_shape, 0.0, 1.0, 0.0);
        self.grain = fix(self.grain, 0.0, 1.0, 0.0);
        self.grain_scale = fix(self.grain_scale, 0.5, 16.0, 1.0);
        self
    }

    pub fn radius_at(&self, pressure: f32) -> f32 {
        (self.radius * self.size_pressure.eval(pressure)).max(0.25)
    }

    pub fn flow_at(&self, pressure: f32) -> f32 {
        self.flow * self.flow_pressure.eval(pressure)
    }

    /// Distance to the next dab when the current dab has `radius`.
    pub fn step_for_radius(&self, radius: f32) -> f32 {
        (self.spacing * radius * 2.0).max(0.5)
    }
}

impl Default for Brush {
    fn default() -> Self {
        Brush::preset(BrushPreset::Pencil)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_endpoints() {
        let c = PressureCurve::new(0.2, 2.0);
        assert!((c.eval(0.0) - 0.2).abs() < 1e-6);
        assert!((c.eval(1.0) - 1.0).abs() < 1e-6);
        assert!((c.eval(0.5) - (0.2 + 0.8 * 0.25)).abs() < 1e-6);
        assert_eq!(PressureCurve::NONE.eval(0.0), 1.0);
    }

    #[test]
    fn curve_survives_bad_input() {
        let c = PressureCurve::new(f32::NAN, -3.0);
        assert!(c.eval(f32::NAN).is_finite());
    }

    #[test]
    fn sanitize_fixes_zero_spacing() {
        let b = Brush {
            spacing: 0.0,
            radius: f32::INFINITY,
            ..Brush::default()
        }
        .sanitized();
        assert!(b.spacing > 0.0);
        assert!(b.radius.is_finite());
    }

    #[test]
    fn step_never_zero() {
        let b = Brush {
            radius: 0.25,
            spacing: 0.01,
            ..Brush::default()
        };
        assert!(b.step_for_radius(0.25) >= 0.5);
    }
}
