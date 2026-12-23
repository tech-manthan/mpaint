//! Guessing where the pen is going, so the line can be drawn a little ahead
//! of the last sample and the gap between pen tip and line looks smaller.
//!
//! The guess is only ever shown, never kept: the next real samples replace
//! it. It follows the pen's recent speed in a straight line and gives up when
//! the samples have no times, when the pen is slow or when it is turning
//! hard, because a wrong guess that jumps around is worse than none.

use crate::input::PenSample;

/// How many recent samples the guess looks at.
const KEEP: usize = 6;
/// Samples older than this, before the newest, are not used.
const WINDOW_MS: f64 = 40.0;
/// Below this speed, in pixels per millisecond, there is nothing to guess.
const MIN_SPEED: f32 = 0.05;

/// Keeps the last few samples of a stroke and extends them.
#[derive(Clone, Debug, Default)]
pub struct Predictor {
    recent: Vec<PenSample>,
}

impl Predictor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a real sample.
    pub fn push(&mut self, s: PenSample) {
        if !s.is_valid() {
            return;
        }
        // Samples with the same or an older time add nothing to the speed.
        if let Some(last) = self.recent.last()
            && s.time_ms <= last.time_ms
        {
            if let Some(l) = self.recent.last_mut() {
                *l = s;
            }
            return;
        }
        if self.recent.len() == KEEP {
            self.recent.remove(0);
        }
        self.recent.push(s);
    }

    /// Up to a few samples on a straight line from the last real one, out to
    /// where the pen should be `ahead_ms` later, at most `max_px` away.
    /// Empty when there is nothing sensible to guess.
    pub fn predict(&self, ahead_ms: f32, max_px: f32) -> Vec<PenSample> {
        let (Some(last), true) = (self.recent.last().copied(), ahead_ms > 0.0 && max_px > 0.0)
        else {
            return Vec::new();
        };
        let used: Vec<&PenSample> = self
            .recent
            .iter()
            .filter(|s| last.time_ms - s.time_ms <= WINDOW_MS)
            .collect();
        let Some(first) = used.first() else {
            return Vec::new();
        };
        let span = (last.time_ms - first.time_ms) as f32;
        if used.len() < 3 || span <= 0.5 {
            return Vec::new();
        }
        // Average velocity over the window.
        let vx = (last.x - first.x) / span;
        let vy = (last.y - first.y) / span;
        let speed = vx.hypot(vy);
        if !speed.is_finite() || speed < MIN_SPEED {
            return Vec::new();
        }
        // If the last step turns far from the average direction the pen is
        // curving; guess less.
        let Some(prev) = used.len().checked_sub(2).and_then(|i| used.get(i)) else {
            return Vec::new();
        };
        let (sx, sy) = (last.x - prev.x, last.y - prev.y);
        let step = sx.hypot(sy);
        let agree = if step > 0.0 {
            ((sx * vx + sy * vy) / (step * speed)).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        if agree < 0.5 {
            return Vec::new();
        }
        let reach = (speed * ahead_ms * agree).min(max_px);
        if reach < 1.0 {
            return Vec::new();
        }
        let (ux, uy) = (vx / speed, vy / speed);
        let steps = ((reach / 8.0).ceil() as usize).clamp(1, 4);
        (1..=steps)
            .map(|i| {
                let f = i as f32 / steps as f32;
                PenSample {
                    x: last.x + ux * reach * f,
                    y: last.y + uy * reach * f,
                    time_ms: last.time_ms + f64::from(ahead_ms * f),
                    ..last
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize, dx: f32, dt: f64) -> Predictor {
        let mut p = Predictor::new();
        for i in 0..n {
            p.push(PenSample::new(i as f32 * dx, 0.0, 0.5).at_time(i as f64 * dt));
        }
        p
    }

    #[test]
    fn straight_fast_line_is_extended_ahead() {
        // 2 px per ms to the right.
        let g = line(6, 8.0, 4.0).predict(10.0, 100.0);
        let end = g.last().copied().unwrap();
        assert!((end.x - (40.0 + 20.0)).abs() < 0.01, "{end:?}");
        assert_eq!(end.y, 0.0);
        assert_eq!(end.pressure, 0.5);
        assert!(g.windows(2).all(|w| w[1].x > w[0].x));
    }

    #[test]
    fn guess_is_capped() {
        let g = line(6, 8.0, 4.0).predict(100.0, 15.0);
        assert!((g.last().unwrap().x - 55.0).abs() < 0.01);
    }

    #[test]
    fn no_guess_without_times_or_speed_or_samples() {
        assert!(line(6, 8.0, 0.0).predict(10.0, 100.0).is_empty());
        assert!(line(6, 0.01, 4.0).predict(10.0, 100.0).is_empty());
        assert!(line(2, 8.0, 4.0).predict(10.0, 100.0).is_empty());
        assert!(line(6, 8.0, 4.0).predict(0.0, 100.0).is_empty());
    }

    #[test]
    fn sharp_turn_stops_the_guess() {
        let mut p = line(5, 8.0, 4.0);
        // Last step goes straight back.
        p.push(PenSample::new(20.0, 0.0, 0.5).at_time(20.0));
        assert!(p.predict(10.0, 100.0).is_empty());
    }

    #[test]
    fn only_recent_samples_count() {
        let mut p = Predictor::new();
        // An old slow part, then a fast one long after.
        p.push(PenSample::new(0.0, 0.0, 1.0).at_time(0.0));
        for i in 0..4 {
            p.push(
                PenSample::new(100.0 + i as f32 * 10.0, 0.0, 1.0).at_time(500.0 + i as f64 * 5.0),
            );
        }
        let g = p.predict(5.0, 100.0);
        // 2 px per ms from the recent part only.
        assert!((g.last().unwrap().x - 140.0).abs() < 0.01, "{g:?}");
    }
}
