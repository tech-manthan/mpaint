//! Stroke smoothing.
//!
//! A "pulled string" smoother: the drawn point follows the pen at a distance
//! that grows with the smoothing amount, which removes hand jitter without the
//! time lag of a plain moving average. When the pen lifts, [`Smoother::finish`]
//! catches the line up to where the pen really was.

use crate::input::PenSample;

#[derive(Clone, Debug)]
pub struct Smoother {
    /// String length in canvas pixels; 0 turns smoothing off.
    string: f32,
    pos: Option<PenSample>,
    last_raw: Option<PenSample>,
}

impl Smoother {
    /// `amount` 0..=1 is scaled to a string of up to `max_px` pixels.
    pub fn new(amount: f32, max_px: f32) -> Self {
        let a = if amount.is_finite() {
            amount.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            string: a * max_px.max(0.0),
            pos: None,
            last_raw: None,
        }
    }

    /// Feeds one raw sample; returns the smoothed sample to draw, if the pen
    /// moved far enough to pull the string.
    pub fn push(&mut self, raw: PenSample) -> Option<PenSample> {
        self.last_raw = Some(raw);
        let Some(pos) = self.pos else {
            self.pos = Some(raw);
            return Some(raw);
        };
        if self.string <= 0.0 {
            self.pos = Some(raw);
            return Some(raw);
        }
        let d = pos.point().distance(raw.point());
        if d <= self.string {
            return None;
        }
        let t = (d - self.string) / d;
        let p = pos.point().lerp(raw.point(), t);
        let next = PenSample {
            x: p.x,
            y: p.y,
            pressure: pos.pressure + (raw.pressure - pos.pressure) * t,
            tilt_x: raw.tilt_x,
            tilt_y: raw.tilt_y,
            time_ms: raw.time_ms,
            kind: raw.kind,
        };
        self.pos = Some(next);
        Some(next)
    }

    /// Ends the stroke: returns the last raw sample if the smoothed point
    /// still trails it, so the line ends where the pen lifted.
    pub fn finish(&mut self) -> Option<PenSample> {
        let (Some(pos), Some(raw)) = (self.pos.take(), self.last_raw.take()) else {
            return None;
        };
        (pos.point().distance(raw.point()) > 0.01).then_some(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_passes_through() {
        let mut s = Smoother::new(0.0, 30.0);
        for i in 0..5 {
            let p = PenSample::new(i as f32, 0.0, 1.0);
            assert_eq!(s.push(p), Some(p));
        }
        assert_eq!(s.finish(), None);
    }

    #[test]
    fn jitter_inside_string_is_ignored() {
        let mut s = Smoother::new(1.0, 10.0);
        assert!(s.push(PenSample::new(0.0, 0.0, 1.0)).is_some());
        for i in 0..20 {
            let j = if i % 2 == 0 { 3.0 } else { -3.0 };
            assert!(s.push(PenSample::new(j, -j, 1.0)).is_none());
        }
    }

    #[test]
    fn trails_by_string_then_catches_up() {
        let mut s = Smoother::new(1.0, 10.0);
        s.push(PenSample::new(0.0, 0.0, 1.0));
        let out = s.push(PenSample::new(30.0, 0.0, 1.0));
        assert!(matches!(out, Some(p) if (p.x - 20.0).abs() < 1e-4));
        let end = s.finish();
        assert!(matches!(end, Some(p) if p.x == 30.0));
    }
}
