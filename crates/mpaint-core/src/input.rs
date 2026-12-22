//! Pen, finger and mouse samples as they arrive from the platform.

/// What produced a sample. Apps use it for pen-only drawing and palm rejection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum PointerKind {
    #[default]
    Pen = 0,
    Finger = 1,
    Mouse = 2,
    Eraser = 3,
}

impl PointerKind {
    pub fn from_f32(v: f32) -> PointerKind {
        match v as i32 {
            1 => PointerKind::Finger,
            2 => PointerKind::Mouse,
            3 => PointerKind::Eraser,
            _ => PointerKind::Pen,
        }
    }

    /// Whether this kind reports real pressure.
    pub fn has_pressure(self) -> bool {
        matches!(self, PointerKind::Pen | PointerKind::Eraser)
    }
}

/// One input sample in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenSample {
    pub x: f32,
    pub y: f32,
    /// 0..=1. Devices without pressure send 1, or use [`PenSample::with_default_pressure`].
    pub pressure: f32,
    /// Tilt from vertical along x and y, in radians.
    pub tilt_x: f32,
    pub tilt_y: f32,
    /// Milliseconds on any steady clock; only differences are used.
    pub time_ms: f64,
    pub kind: PointerKind,
}

/// Number of `f32` values per sample in the flat layout used across the FFI:
/// `x, y, pressure, tilt_x, tilt_y, time_ms, kind`.
pub const SAMPLE_STRIDE: usize = 7;

impl PenSample {
    pub fn new(x: f32, y: f32, pressure: f32) -> Self {
        Self {
            x,
            y,
            pressure,
            tilt_x: 0.0,
            tilt_y: 0.0,
            time_ms: 0.0,
            kind: PointerKind::Pen,
        }
    }

    pub fn at_time(mut self, time_ms: f64) -> Self {
        self.time_ms = time_ms;
        self
    }

    pub fn point(&self) -> crate::Point {
        crate::Point::new(self.x, self.y)
    }

    /// True when every number is finite, so the sample is safe to use.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.pressure.is_finite()
            && self.tilt_x.is_finite()
            && self.tilt_y.is_finite()
            && self.time_ms.is_finite()
    }

    /// Fingers and mice have no pressure; give them a steady middle value.
    pub fn with_default_pressure(mut self) -> Self {
        if !self.kind.has_pressure() {
            self.pressure = 0.5;
        }
        self.pressure = self.pressure.clamp(0.0, 1.0);
        self
    }

    /// Reads samples from the flat FFI layout. Incomplete or invalid samples
    /// are dropped rather than reported, because they come straight from
    /// platform input and must never stop a stroke.
    pub fn from_flat(values: &[f32]) -> Vec<PenSample> {
        values
            .chunks_exact(SAMPLE_STRIDE)
            .filter_map(|c| match c {
                [x, y, p, tx, ty, t, k] => Some(PenSample {
                    x: *x,
                    y: *y,
                    pressure: *p,
                    tilt_x: *tx,
                    tilt_y: *ty,
                    time_ms: f64::from(*t),
                    kind: PointerKind::from_f32(*k),
                }),
                _ => None,
            })
            .filter(PenSample::is_valid)
            .map(PenSample::with_default_pressure)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_layout_round_trip() {
        let v = [
            1.0, 2.0, 0.3, 0.1, 0.2, 16.0, 0.0, 5.0, 6.0, 0.9, 0.0, 0.0, 32.0, 1.0, 9.0,
        ];
        let s = PenSample::from_flat(&v);
        assert_eq!(s.len(), 2, "trailing partial sample is dropped");
        assert_eq!(s[0].x, 1.0);
        assert_eq!(s[0].pressure, 0.3);
        assert_eq!(s[1].kind, PointerKind::Finger);
        assert_eq!(s[1].pressure, 0.5, "fingers get default pressure");
    }

    #[test]
    fn invalid_samples_are_dropped() {
        let v = [f32::NAN, 2.0, 0.3, 0.0, 0.0, 0.0, 0.0];
        assert!(PenSample::from_flat(&v).is_empty());
    }

    #[test]
    fn pressure_is_clamped() {
        let v = [0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(PenSample::from_flat(&v)[0].pressure, 1.0);
    }
}
