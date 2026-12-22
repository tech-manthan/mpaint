//! Building one stroke: samples in, dabs out.

use crate::brush::Brush;
use crate::color::Color;
use crate::dab::{Dab, DabGenerator};
use crate::geom::Rect;
use crate::input::PenSample;
use crate::smoothing::Smoother;

/// Per-stroke choices that are not part of the brush.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeOptions {
    pub color: Color,
    /// String length in pixels at full smoothing.
    pub max_smoothing_px: f32,
}

impl Default for StrokeOptions {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            max_smoothing_px: 24.0,
        }
    }
}

/// Turns the samples of one stroke into dabs, smoothing on the way, and keeps
/// the area the stroke has touched.
#[derive(Clone, Debug)]
pub struct StrokeBuilder {
    smoother: Smoother,
    dabs: DabGenerator,
    bounds: Rect,
    dab_count: u64,
}

impl StrokeBuilder {
    pub fn new(brush: Brush, options: StrokeOptions) -> Self {
        let brush = brush.sanitized();
        Self {
            smoother: Smoother::new(brush.smoothing, options.max_smoothing_px),
            dabs: DabGenerator::new(brush, options.color),
            bounds: Rect::EMPTY,
            dab_count: 0,
        }
    }

    pub fn brush(&self) -> &Brush {
        self.dabs.brush()
    }

    /// Adds samples and returns the new dabs.
    pub fn push(&mut self, samples: &[PenSample]) -> Vec<Dab> {
        let mut out = Vec::new();
        for s in samples.iter().copied().filter(PenSample::is_valid) {
            if let Some(sm) = self.smoother.push(s) {
                self.dabs.add(sm, &mut out);
            }
        }
        self.track(&out);
        out
    }

    /// Ends the stroke and returns its last dabs.
    pub fn finish(&mut self) -> Vec<Dab> {
        let mut out = Vec::new();
        if let Some(s) = self.smoother.finish() {
            self.dabs.add(s, &mut out);
        }
        self.track(&out);
        out
    }

    fn track(&mut self, dabs: &[Dab]) {
        for d in dabs {
            self.bounds = self.bounds.union(&d.bounds());
        }
        self.dab_count += dabs.len() as u64;
    }

    /// Everything the stroke has painted so far, in canvas pixels.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    pub fn dab_count(&self) -> u64 {
        self.dab_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_ends_at_pen_lift_even_when_smoothed() {
        let brush = Brush {
            smoothing: 1.0,
            ..Brush::default()
        };
        let mut s = StrokeBuilder::new(brush, StrokeOptions::default());
        let samples: Vec<_> = (0..=20)
            .map(|i| PenSample::new(i as f32 * 5.0, 0.0, 1.0))
            .collect();
        let mut dabs = s.push(&samples);
        dabs.extend(s.finish());
        let last = dabs.last().map(|d| d.x).unwrap_or_default();
        assert!(last > 95.0, "last dab at {last}");
        assert!(s.bounds().max.x >= 100.0);
        assert_eq!(s.dab_count(), dabs.len() as u64);
    }
}
