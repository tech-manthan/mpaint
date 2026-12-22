//! Dabs: the single brush stamps a stroke is made of, and the shared coverage
//! maths every renderer uses.

use crate::brush::Brush;
use crate::color::Color;
use crate::geom::{Point, Rect};
use crate::input::PenSample;

/// One stamp of the brush. The layout is shared with the GPU as an instance
/// buffer, so it is `repr(C)` and 32 bytes.
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Dab {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hardness: f32,
    /// Premultiplied colour; alpha already includes flow and pressure.
    pub color: [f32; 4],
    /// Rotation of the tip in radians.
    pub angle: f32,
    /// Height of the tip over its width: 1 is round, 0.1 a flat chisel.
    pub roundness: f32,
    pub _pad: [f32; 2],
}

impl Dab {
    pub fn bounds(&self) -> Rect {
        Rect::around(Point::new(self.x, self.y), self.radius + 1.0)
    }
}

/// How much of a pixel a dab covers, 0..=1, for a pixel centre at `dist`
/// pixels from the dab centre.
///
/// The edge falls from 1 to 0 over `radius * (1 - hardness)` pixels, and never
/// over less than one pixel, so hard brushes stay anti-aliased. The GPU
/// shaders use the same formula (see `mpaint-gpu`'s `stamp.wgsl`).
pub fn coverage(dist: f32, radius: f32, hardness: f32) -> f32 {
    coverage_impl(dist, radius, hardness)
}

/// Distance from the dab centre in "round" units for an elliptical tip:
/// the offset is rotated into the tip's frame and its short axis stretched,
/// so `coverage` can treat it as a round tip.
pub fn tip_distance(dx: f32, dy: f32, angle: f32, roundness: f32) -> f32 {
    let (s, c) = angle.sin_cos();
    let u = dx * c + dy * s;
    let v = -dx * s + dy * c;
    u.hypot(v / roundness.clamp(0.05, 1.0))
}

impl Dab {
    /// Coverage of the pixel centre at canvas position (`px`, `py`).
    pub fn coverage_at(&self, px: f32, py: f32) -> f32 {
        coverage(
            tip_distance(px - self.x, py - self.y, self.angle, self.roundness),
            self.radius,
            self.hardness,
        )
    }
}

fn coverage_impl(dist: f32, radius: f32, hardness: f32) -> f32 {
    let edge = (radius * (1.0 - hardness)).max(1.0);
    let t = ((radius - dist) / edge).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Turns pen samples into evenly spaced dabs.
#[derive(Clone, Debug)]
pub struct DabGenerator {
    brush: Brush,
    color: Color,
    last: Option<PenSample>,
    /// Distance along the next segment where the next dab goes.
    next_at: f32,
}

impl DabGenerator {
    pub fn new(brush: Brush, color: Color) -> Self {
        Self {
            brush: brush.sanitized(),
            color: color.sanitized(),
            last: None,
            next_at: 0.0,
        }
    }

    pub fn brush(&self) -> &Brush {
        &self.brush
    }

    /// Tip angle and roundness for a pen tilt.
    fn shape(&self, tilt_x: f32, tilt_y: f32) -> (f32, f32) {
        let b = &self.brush;
        let amount = (tilt_x.hypot(tilt_y) / std::f32::consts::FRAC_PI_2).clamp(0.0, 1.0);
        if b.tilt_shape <= 0.0 || amount <= 0.0 {
            return (b.angle, b.roundness);
        }
        let azimuth = tilt_y.atan2(tilt_x);
        (
            azimuth + std::f32::consts::FRAC_PI_2,
            b.roundness * (1.0 - b.tilt_shape * amount),
        )
    }

    fn dab(&self, p: Point, pressure: f32, tilt: (f32, f32)) -> Dab {
        let (angle, roundness) = self.shape(tilt.0, tilt.1);
        let radius = self.brush.radius_at(pressure);
        let alpha = (self.color.a * self.brush.flow_at(pressure)).clamp(0.0, 1.0);
        let c = Color {
            a: alpha,
            ..self.color
        }
        .premultiplied();
        Dab {
            x: p.x,
            y: p.y,
            radius,
            hardness: self.brush.hardness,
            color: c,
            angle,
            roundness,
            _pad: [0.0; 2],
        }
    }

    /// Adds one sample and appends any dabs it completes to `out`.
    pub fn add(&mut self, s: PenSample, out: &mut Vec<Dab>) {
        let Some(prev) = self.last else {
            out.push(self.dab(s.point(), s.pressure, (s.tilt_x, s.tilt_y)));
            self.next_at = self.brush.step_for_radius(self.brush.radius_at(s.pressure));
            self.last = Some(s);
            return;
        };
        let seg = prev.point().distance(s.point());
        if seg <= f32::EPSILON {
            // Same place: keep the newer pressure for the next segment.
            self.last = Some(PenSample {
                pressure: s.pressure,
                ..prev
            });
            return;
        }
        let mut at = self.next_at;
        // Bounded so a wild sample can never stall the stroke thread.
        let mut guard = 0u32;
        while at <= seg && guard < 100_000 {
            let t = at / seg;
            let pressure = prev.pressure + (s.pressure - prev.pressure) * t;
            let tilt = (
                prev.tilt_x + (s.tilt_x - prev.tilt_x) * t,
                prev.tilt_y + (s.tilt_y - prev.tilt_y) * t,
            );
            let dab = self.dab(prev.point().lerp(s.point(), t), pressure, tilt);
            at += self.brush.step_for_radius(dab.radius);
            out.push(dab);
            guard += 1;
        }
        self.next_at = (at - seg).max(0.0);
        self.last = Some(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brush() -> Brush {
        Brush {
            radius: 5.0,
            spacing: 0.2,
            ..Brush::default()
        }
    }

    #[test]
    fn coverage_shape() {
        assert_eq!(coverage(0.0, 10.0, 1.0), 1.0);
        assert_eq!(coverage(10.5, 10.0, 1.0), 0.0);
        let soft_mid = coverage(5.0, 10.0, 0.0);
        assert!(soft_mid > 0.3 && soft_mid < 0.7);
        // Monotonic falling.
        let mut last = 1.0;
        for i in 0..=40 {
            let c = coverage(i as f32 * 0.25, 10.0, 0.5);
            assert!(c <= last + 1e-6);
            last = c;
        }
    }

    #[test]
    fn first_sample_makes_a_dab() {
        let mut g = DabGenerator::new(brush(), Color::BLACK);
        let mut out = Vec::new();
        g.add(PenSample::new(10.0, 10.0, 1.0), &mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn spacing_is_even_across_samples() {
        let mut g = DabGenerator::new(
            Brush {
                size_pressure: crate::PressureCurve::NONE,
                ..brush()
            },
            Color::BLACK,
        );
        let mut out = Vec::new();
        // Many short segments must give the same spacing as one long one.
        for i in 0..=100 {
            g.add(PenSample::new(i as f32 * 0.37, 0.0, 1.0), &mut out);
        }
        let step = 5.0 * 2.0 * 0.2;
        for w in out.windows(2) {
            if let [a, b] = w {
                assert!(((b.x - a.x) - step).abs() < 1e-3, "gap {}", b.x - a.x);
            }
        }
        assert_eq!(out.len(), (37.0f32 / step).floor() as usize + 1);
    }

    #[test]
    fn pressure_changes_size_and_alpha() {
        let mut g = DabGenerator::new(brush(), Color::BLACK);
        let mut out = Vec::new();
        g.add(PenSample::new(0.0, 0.0, 0.0), &mut out);
        g.add(PenSample::new(50.0, 0.0, 1.0), &mut out);
        let (Some(first), Some(last)) = (out.first(), out.last()) else {
            panic!("no dabs")
        };
        assert!(last.radius > first.radius);
        assert!(last.color[3] > first.color[3]);
    }

    #[test]
    fn tilt_flattens_the_tip_when_the_brush_asks() {
        let mut g = DabGenerator::new(
            Brush {
                tilt_shape: 1.0,
                ..brush()
            },
            Color::BLACK,
        );
        let mut out = Vec::new();
        let mut s = PenSample::new(0.0, 0.0, 1.0);
        s.tilt_x = 0.8;
        g.add(s, &mut out);
        assert!(out[0].roundness < 0.6);
        let mut flat = DabGenerator::new(
            Brush {
                tilt_shape: 0.0,
                ..brush()
            },
            Color::BLACK,
        );
        let mut out2 = Vec::new();
        flat.add(s, &mut out2);
        assert_eq!(out2[0].roundness, 1.0);
    }

    #[test]
    fn elliptical_tip_covers_long_axis_only() {
        let d = Dab {
            x: 0.0,
            y: 0.0,
            radius: 10.0,
            hardness: 1.0,
            color: [0.0, 0.0, 0.0, 1.0],
            angle: 0.0,
            roundness: 0.3,
            _pad: [0.0; 2],
        };
        assert!(d.coverage_at(8.0, 0.0) > 0.9, "inside along the width");
        assert_eq!(d.coverage_at(0.0, 8.0), 0.0, "outside across the height");
        let turned = Dab {
            angle: std::f32::consts::FRAC_PI_2,
            ..d
        };
        assert!(turned.coverage_at(0.0, 8.0) > 0.9);
    }

    #[test]
    fn repeated_point_adds_nothing() {
        let mut g = DabGenerator::new(brush(), Color::BLACK);
        let mut out = Vec::new();
        for _ in 0..10 {
            g.add(PenSample::new(3.0, 3.0, 1.0), &mut out);
        }
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn dab_colour_is_premultiplied() {
        let mut g = DabGenerator::new(
            Brush {
                flow: 0.5,
                flow_pressure: crate::PressureCurve::NONE,
                ..brush()
            },
            Color::rgba(1.0, 0.5, 0.0, 1.0),
        );
        let mut out = Vec::new();
        g.add(PenSample::new(0.0, 0.0, 1.0), &mut out);
        let c = out[0].color;
        assert!(
            (c[0] - 0.5).abs() < 1e-6 && (c[1] - 0.25).abs() < 1e-6 && (c[3] - 0.5).abs() < 1e-6
        );
    }
}
