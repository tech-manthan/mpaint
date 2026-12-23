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
    /// How far dabs are thrown off the line, in dab radii, 0 to 20.
    pub scatter: f32,
    /// Dabs at each step, 1 to 16; with scatter, a spray.
    pub count: u32,
    /// How much each dab's size varies at random, 0 to 1.
    pub size_jitter: f32,
    /// How much each dab's flow varies at random, 0 to 1.
    pub flow_jitter: f32,
    /// How much each dab's tip turns at random, 0 to 1 (half a turn).
    pub angle_jitter: f32,
    /// How much the tip turns with the stroke's direction, 0 to 1, as a
    /// flat brush or a brush pen does.
    pub follow_direction: f32,
    /// How much each dab's colour gets lighter or darker at random, 0 to 1.
    pub lightness_jitter: f32,
}

/// Groups for showing the presets. Numbers never change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BrushCategory {
    Sketching = 0,
    Inking = 1,
    Painting = 2,
    Airbrush = 3,
    Texture = 4,
}

/// The brushes that ship with the library as examples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BrushPreset {
    Pencil = 0,
    Ink = 1,
    Airbrush = 2,
    Charcoal = 3,
    HardPencil = 4,
    SoftPencil = 5,
    TechnicalPen = 6,
    BrushPen = 7,
    Marker = 8,
    Fineliner = 9,
    Calligraphy = 10,
    RoundBrush = 11,
    FlatBrush = 12,
    Gouache = 13,
    Watercolour = 14,
    Oil = 15,
    HardAirbrush = 16,
    Spray = 17,
    Chalk = 18,
    Pastel = 19,
    Crayon = 20,
    Stipple = 21,
    Splatter = 22,
    Grass = 23,
}

impl BrushPreset {
    /// Every preset, by number.
    pub const ALL: [BrushPreset; 24] = [
        BrushPreset::Pencil,
        BrushPreset::Ink,
        BrushPreset::Airbrush,
        BrushPreset::Charcoal,
        BrushPreset::HardPencil,
        BrushPreset::SoftPencil,
        BrushPreset::TechnicalPen,
        BrushPreset::BrushPen,
        BrushPreset::Marker,
        BrushPreset::Fineliner,
        BrushPreset::Calligraphy,
        BrushPreset::RoundBrush,
        BrushPreset::FlatBrush,
        BrushPreset::Gouache,
        BrushPreset::Watercolour,
        BrushPreset::Oil,
        BrushPreset::HardAirbrush,
        BrushPreset::Spray,
        BrushPreset::Chalk,
        BrushPreset::Pastel,
        BrushPreset::Crayon,
        BrushPreset::Stipple,
        BrushPreset::Splatter,
        BrushPreset::Grass,
    ];

    pub fn from_u32(v: u32) -> Option<BrushPreset> {
        Self::ALL.get(v as usize).copied()
    }

    pub fn category(self) -> BrushCategory {
        match self {
            BrushPreset::Pencil => BrushCategory::Sketching,
            BrushPreset::Ink => BrushCategory::Inking,
            BrushPreset::Airbrush => BrushCategory::Airbrush,
            BrushPreset::Charcoal => BrushCategory::Texture,
            BrushPreset::HardPencil => BrushCategory::Sketching,
            BrushPreset::SoftPencil => BrushCategory::Sketching,
            BrushPreset::TechnicalPen => BrushCategory::Inking,
            BrushPreset::BrushPen => BrushCategory::Inking,
            BrushPreset::Marker => BrushCategory::Inking,
            BrushPreset::Fineliner => BrushCategory::Inking,
            BrushPreset::Calligraphy => BrushCategory::Inking,
            BrushPreset::RoundBrush => BrushCategory::Painting,
            BrushPreset::FlatBrush => BrushCategory::Painting,
            BrushPreset::Gouache => BrushCategory::Painting,
            BrushPreset::Watercolour => BrushCategory::Painting,
            BrushPreset::Oil => BrushCategory::Painting,
            BrushPreset::HardAirbrush => BrushCategory::Airbrush,
            BrushPreset::Spray => BrushCategory::Airbrush,
            BrushPreset::Chalk => BrushCategory::Texture,
            BrushPreset::Pastel => BrushCategory::Texture,
            BrushPreset::Crayon => BrushCategory::Texture,
            BrushPreset::Stipple => BrushCategory::Texture,
            BrushPreset::Splatter => BrushCategory::Texture,
            BrushPreset::Grass => BrushCategory::Texture,
        }
    }
}

impl Brush {
    pub fn preset(preset: BrushPreset) -> Brush {
        // Generated by tool/gen_presets.py with the Dart table.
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
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Ink => Brush {
                name: "Ink pen".into(),
                radius: 6.0,
                hardness: 1.0,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.08,
                size_pressure: PressureCurve::new(0.1, 1.2),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.35,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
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
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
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
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::HardPencil => Brush {
                name: "Hard pencil".into(),
                radius: 2.0,
                hardness: 0.9,
                flow: 0.55,
                opacity: 1.0,
                spacing: 0.12,
                size_pressure: PressureCurve::new(0.6, 1.0),
                flow_pressure: PressureCurve::new(0.2, 1.2),
                smoothing: 0.15,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.4,
                grain: 0.3,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::SoftPencil => Brush {
                name: "Soft pencil".into(),
                radius: 5.0,
                hardness: 0.6,
                flow: 0.85,
                opacity: 1.0,
                spacing: 0.1,
                size_pressure: PressureCurve::new(0.3, 1.0),
                flow_pressure: PressureCurve::new(0.2, 1.1),
                smoothing: 0.12,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.8,
                grain: 0.65,
                grain_scale: 1.2,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::TechnicalPen => Brush {
                name: "Technical pen".into(),
                radius: 2.5,
                hardness: 1.0,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.06,
                size_pressure: PressureCurve::new(0.9, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.4,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::BrushPen => Brush {
                name: "Brush pen".into(),
                radius: 9.0,
                hardness: 0.95,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.05,
                size_pressure: PressureCurve::new(0.05, 1.6),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.45,
                angle: 0.0,
                roundness: 0.75,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.6,
                lightness_jitter: 0.0,
            },
            BrushPreset::Marker => Brush {
                name: "Marker".into(),
                radius: 12.0,
                hardness: 0.85,
                flow: 0.3,
                opacity: 0.75,
                spacing: 0.06,
                size_pressure: PressureCurve::new(0.9, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.3,
                angle: 0.6,
                roundness: 0.45,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Fineliner => Brush {
                name: "Fineliner".into(),
                radius: 1.4,
                hardness: 1.0,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.08,
                size_pressure: PressureCurve::new(0.85, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.3,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Calligraphy => Brush {
                name: "Calligraphy nib".into(),
                radius: 10.0,
                hardness: 0.95,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.04,
                size_pressure: PressureCurve::new(0.55, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.3,
                angle: 0.785,
                roundness: 0.12,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::RoundBrush => Brush {
                name: "Round brush".into(),
                radius: 18.0,
                hardness: 0.7,
                flow: 0.9,
                opacity: 1.0,
                spacing: 0.08,
                size_pressure: PressureCurve::new(0.2, 1.0),
                flow_pressure: PressureCurve::new(0.5, 1.0),
                smoothing: 0.25,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::FlatBrush => Brush {
                name: "Flat brush".into(),
                radius: 20.0,
                hardness: 0.75,
                flow: 0.85,
                opacity: 1.0,
                spacing: 0.06,
                size_pressure: PressureCurve::new(0.6, 1.0),
                flow_pressure: PressureCurve::new(0.4, 1.0),
                smoothing: 0.25,
                angle: 1.571,
                roundness: 0.25,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 1.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Gouache => Brush {
                name: "Gouache".into(),
                radius: 22.0,
                hardness: 0.85,
                flow: 0.95,
                opacity: 1.0,
                spacing: 0.07,
                size_pressure: PressureCurve::new(0.4, 1.0),
                flow_pressure: PressureCurve::new(0.6, 1.0),
                smoothing: 0.2,
                angle: 0.0,
                roundness: 0.8,
                tilt_shape: 0.0,
                grain: 0.25,
                grain_scale: 2.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.05,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Watercolour => Brush {
                name: "Watercolour".into(),
                radius: 28.0,
                hardness: 0.35,
                flow: 0.16,
                opacity: 0.75,
                spacing: 0.05,
                size_pressure: PressureCurve::new(0.5, 1.0),
                flow_pressure: PressureCurve::new(0.4, 1.0),
                smoothing: 0.3,
                angle: 0.0,
                roundness: 0.85,
                tilt_shape: 0.0,
                grain: 0.5,
                grain_scale: 3.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.08,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.08,
            },
            BrushPreset::Oil => Brush {
                name: "Oil paint".into(),
                radius: 24.0,
                hardness: 0.6,
                flow: 1.0,
                opacity: 1.0,
                spacing: 0.06,
                size_pressure: PressureCurve::new(0.5, 1.0),
                flow_pressure: PressureCurve::new(0.7, 1.0),
                smoothing: 0.2,
                angle: 0.0,
                roundness: 0.6,
                tilt_shape: 0.0,
                grain: 0.3,
                grain_scale: 2.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.1,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.8,
                lightness_jitter: 0.0,
            },
            BrushPreset::HardAirbrush => Brush {
                name: "Hard airbrush".into(),
                radius: 25.0,
                hardness: 0.6,
                flow: 0.1,
                opacity: 1.0,
                spacing: 0.06,
                size_pressure: PressureCurve::new(0.8, 1.0),
                flow_pressure: PressureCurve::new(0.0, 1.3),
                smoothing: 0.25,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Spray => Brush {
                name: "Spray paint".into(),
                radius: 1.6,
                hardness: 0.9,
                flow: 0.85,
                opacity: 1.0,
                spacing: 1.2,
                size_pressure: PressureCurve::new(1.0, 1.0),
                flow_pressure: PressureCurve::new(0.3, 1.0),
                smoothing: 0.2,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 16.0,
                count: 14,
                size_jitter: 0.5,
                flow_jitter: 0.4,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Chalk => Brush {
                name: "Chalk".into(),
                radius: 12.0,
                hardness: 0.7,
                flow: 0.7,
                opacity: 1.0,
                spacing: 0.08,
                size_pressure: PressureCurve::new(0.5, 1.0),
                flow_pressure: PressureCurve::new(0.3, 1.0),
                smoothing: 0.1,
                angle: 0.0,
                roundness: 0.6,
                tilt_shape: 0.7,
                grain: 1.0,
                grain_scale: 2.5,
                scatter: 0.1,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Pastel => Brush {
                name: "Soft pastel".into(),
                radius: 16.0,
                hardness: 0.4,
                flow: 0.5,
                opacity: 1.0,
                spacing: 0.08,
                size_pressure: PressureCurve::new(0.5, 1.0),
                flow_pressure: PressureCurve::new(0.3, 1.0),
                smoothing: 0.1,
                angle: 0.0,
                roundness: 0.8,
                tilt_shape: 0.5,
                grain: 0.8,
                grain_scale: 2.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.15,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Crayon => Brush {
                name: "Crayon".into(),
                radius: 6.0,
                hardness: 0.6,
                flow: 0.85,
                opacity: 1.0,
                spacing: 0.1,
                size_pressure: PressureCurve::new(0.6, 1.0),
                flow_pressure: PressureCurve::new(0.4, 1.0),
                smoothing: 0.1,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.4,
                grain: 0.95,
                grain_scale: 1.0,
                scatter: 0.0,
                count: 1,
                size_jitter: 0.0,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Stipple => Brush {
                name: "Stipple".into(),
                radius: 2.0,
                hardness: 0.9,
                flow: 1.0,
                opacity: 1.0,
                spacing: 2.0,
                size_pressure: PressureCurve::new(0.7, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.1,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 4.0,
                count: 3,
                size_jitter: 0.6,
                flow_jitter: 0.0,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Splatter => Brush {
                name: "Splatter".into(),
                radius: 4.0,
                hardness: 0.85,
                flow: 0.9,
                opacity: 1.0,
                spacing: 2.5,
                size_pressure: PressureCurve::new(0.6, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.1,
                angle: 0.0,
                roundness: 1.0,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 6.0,
                count: 3,
                size_jitter: 0.9,
                flow_jitter: 0.3,
                angle_jitter: 0.0,
                follow_direction: 0.0,
                lightness_jitter: 0.0,
            },
            BrushPreset::Grass => Brush {
                name: "Grass".into(),
                radius: 11.0,
                hardness: 0.8,
                flow: 0.9,
                opacity: 1.0,
                spacing: 0.5,
                size_pressure: PressureCurve::new(0.6, 1.0),
                flow_pressure: PressureCurve::new(1.0, 1.0),
                smoothing: 0.1,
                angle: 1.571,
                roundness: 0.1,
                tilt_shape: 0.0,
                grain: 0.0,
                grain_scale: 1.0,
                scatter: 1.5,
                count: 3,
                size_jitter: 0.5,
                flow_jitter: 0.0,
                angle_jitter: 0.12,
                follow_direction: 0.0,
                lightness_jitter: 0.3,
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
        self.scatter = fix(self.scatter, 0.0, 20.0, 0.0);
        self.count = self.count.clamp(1, 16);
        self.size_jitter = fix(self.size_jitter, 0.0, 1.0, 0.0);
        self.flow_jitter = fix(self.flow_jitter, 0.0, 1.0, 0.0);
        self.angle_jitter = fix(self.angle_jitter, 0.0, 1.0, 0.0);
        self.follow_direction = fix(self.follow_direction, 0.0, 1.0, 0.0);
        self.lightness_jitter = fix(self.lightness_jitter, 0.0, 1.0, 0.0);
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
    fn every_preset_is_already_in_range() {
        for (i, p) in BrushPreset::ALL.iter().enumerate() {
            assert_eq!(*p as usize, i, "numbers follow ALL");
            assert_eq!(BrushPreset::from_u32(i as u32), Some(*p));
            let b = Brush::preset(*p);
            assert_eq!(b.clone().sanitized(), b, "{p:?}");
            assert!(!b.name.is_empty());
        }
        assert_eq!(BrushPreset::from_u32(BrushPreset::ALL.len() as u32), None);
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
