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

/// A brush tip picture: how much paint each texel lays down, 0 to 255, row
/// by row. The tip is centred on the dab and sized so its square fits just
/// inside the dab's circle (the longer side is the diameter over the square
/// root of two), so it never reaches past the dab whichever way it turns.
/// It is turned with the dab's angle and squashed by its roundness like a
/// round tip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl Tip {
    /// The largest tip side, in texels.
    pub const MAX_SIDE: u32 = 512;

    /// A tip, or `None` when the size is 0, over [`Tip::MAX_SIDE`] or doesn't
    /// match the bytes.
    pub fn new(width: u32, height: u32, alpha: Vec<u8>) -> Option<Tip> {
        let ok = width > 0
            && height > 0
            && width <= Self::MAX_SIDE
            && height <= Self::MAX_SIDE
            && alpha.len() == (width * height) as usize;
        ok.then_some(Tip {
            width,
            height,
            alpha,
        })
    }

    fn texel(&self, x: i64, y: i64) -> f32 {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return 0.0;
        }
        self.alpha
            .get((y as usize) * self.width as usize + x as usize)
            .map_or(0.0, |&a| f32::from(a) / 255.0)
    }

    /// The tip at (`u`, `v`), each -1 to 1 across the longer side, bilinear
    /// between texel centres, 0 outside.
    pub fn sample(&self, u: f32, v: f32) -> f32 {
        let side = self.width.max(self.height) as f32;
        let px = (u * 0.5 + 0.5) * side - (side - self.width as f32) * 0.5 - 0.5;
        let py = (v * 0.5 + 0.5) * side - (side - self.height as f32) * 0.5 - 0.5;
        if !px.is_finite() || !py.is_finite() {
            return 0.0;
        }
        let (x0, y0) = (px.floor(), py.floor());
        let (fx, fy) = (px - x0, py - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        let a = self.texel(x0, y0) * (1.0 - fx) + self.texel(x0 + 1, y0) * fx;
        let b = self.texel(x0, y0 + 1) * (1.0 - fx) + self.texel(x0 + 1, y0 + 1) * fx;
        a * (1.0 - fy) + b * fy
    }
}

/// Coverage of a pixel centre at offset (`dx`, `dy`) from a dab centre for
/// a picture tip. The WGSL `tip_coverage` matches it.
pub fn tip_coverage(tip: &Tip, dx: f32, dy: f32, radius: f32, angle: f32, roundness: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    let (s, c) = angle.sin_cos();
    let u = dx * c + dy * s;
    let v = (-dx * s + dy * c) / roundness.clamp(0.05, 1.0);
    let k = std::f32::consts::SQRT_2 / radius;
    tip.sample(u * k, v * k)
}

impl Dab {
    /// Coverage of the pixel centre at (`px`, `py`) with a picture tip.
    pub fn tip_coverage_at(&self, tip: &Tip, px: f32, py: f32) -> f32 {
        tip_coverage(
            tip,
            px - self.x,
            py - self.y,
            self.radius,
            self.angle,
            self.roundness,
        )
    }

    /// Whether this is a pixel-art dab (see [`crate::Brush::pixel`]).
    pub fn is_pixel(&self) -> bool {
        self._pad[0] > 0.5
    }

    /// Coverage of the pixel centre at canvas position (`px`, `py`).
    pub fn coverage_at(&self, px: f32, py: f32) -> f32 {
        if self.is_pixel() {
            let inside = (px - self.x).abs() < self.radius && (py - self.y).abs() < self.radius;
            return if inside { 1.0 } else { 0.0 };
        }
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
    /// Direction of travel in radians, once the pen has moved.
    direction: f32,
    /// Random state for jitter and scatter: the same samples always give
    /// the same dabs.
    rng: u32,
    /// Pen speed, 0 (still) to 1 (fast), smoothed over recent samples.
    speed: f32,
}

/// Pen speed, in canvas pixels per millisecond, that counts as fully fast
/// for the speed dynamics.
const FAST: f32 = 3.0;

impl DabGenerator {
    pub fn new(brush: Brush, color: Color) -> Self {
        Self {
            brush: brush.sanitized(),
            color: color.sanitized(),
            last: None,
            next_at: 0.0,
            direction: 0.0,
            rng: 0x9E37_79B9,
            speed: 0.0,
        }
    }

    /// The next random number, 0 to 1 (xorshift).
    fn random(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Random number -1 to 1.
    fn signed(&mut self) -> f32 {
        self.random() * 2.0 - 1.0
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

    /// The dabs of one step along the stroke; returns the step's radius
    /// before jitter, which sets the distance to the next step.
    fn spot(&mut self, p: Point, pressure: f32, tilt: (f32, f32), out: &mut Vec<Dab>) -> f32 {
        let (angle, roundness) = self.shape(tilt.0, tilt.1);
        let angle = angle + self.brush.follow_direction * self.direction;
        let fast = self.speed;
        let radius = (self.brush.radius_at(pressure) * (1.0 - self.brush.speed_size * fast * 0.85))
            .max(0.25);
        let alpha = (self.color.a
            * self.brush.flow_at(pressure)
            * (1.0 - self.brush.speed_flow * fast * 0.85))
            .clamp(0.0, 1.0);
        for _ in 0..self.brush.count.max(1) {
            let b = &self.brush;
            let (scatter, size_j, flow_j, angle_j, light_j) = (
                b.scatter,
                b.size_jitter,
                b.flow_jitter,
                b.angle_jitter,
                b.lightness_jitter,
            );
            let (hue_j, sat_j, pixel) = (b.hue_jitter, b.saturation_jitter, b.pixel);
            let mut d = Dab {
                x: p.x,
                y: p.y,
                radius,
                hardness: b.hardness,
                color: [0.0; 4],
                angle,
                roundness,
                _pad: [if pixel { 1.0 } else { 0.0 }, 0.0],
            };
            let mut color = Color {
                a: alpha,
                ..self.color
            };
            if scatter > 0.0 {
                // Evenly over a disc of `scatter` radii.
                let r = scatter * radius * self.random().sqrt();
                let t = self.random() * std::f32::consts::TAU;
                d.x += r * t.cos();
                d.y += r * t.sin();
            }
            if size_j > 0.0 {
                d.radius = (radius * (1.0 - size_j * self.random())).max(0.25);
            }
            if flow_j > 0.0 {
                color.a *= 1.0 - flow_j * self.random();
            }
            if angle_j > 0.0 {
                d.angle += angle_j * std::f32::consts::PI * self.signed();
            }
            if light_j > 0.0 {
                let k = 1.0 + 0.5 * light_j * self.signed();
                color.r = (color.r * k).clamp(0.0, 1.0);
                color.g = (color.g * k).clamp(0.0, 1.0);
                color.b = (color.b * k).clamp(0.0, 1.0);
            }
            if hue_j > 0.0 || sat_j > 0.0 {
                let turn = 0.5 * hue_j * self.signed();
                let sat = 1.0 + sat_j * self.signed();
                let [r, g, bl] = jitter_hue_saturation([color.r, color.g, color.b], turn, sat);
                color.r = r;
                color.g = g;
                color.b = bl;
            }
            if pixel {
                // On whole pixels: an odd width centres on a pixel, an even
                // one on a corner.
                let side = (2.0 * d.radius).round().max(1.0);
                d.radius = side / 2.0;
                let snap = |v: f32| {
                    if side % 2.0 == 1.0 {
                        v.floor() + 0.5
                    } else {
                        v.round()
                    }
                };
                d.x = snap(d.x);
                d.y = snap(d.y);
            }
            d.color = color.premultiplied();
            out.push(d);
        }
        radius
    }

    /// Adds one sample and appends any dabs it completes to `out`.
    pub fn add(&mut self, s: PenSample, out: &mut Vec<Dab>) {
        let Some(prev) = self.last else {
            let r = self.spot(s.point(), s.pressure, (s.tilt_x, s.tilt_y), out);
            self.next_at = self.brush.step_for_radius(r);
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
        self.direction = (s.y - prev.y).atan2(s.x - prev.x);
        let dt = (s.time_ms - prev.time_ms) as f32;
        if dt > 0.0 && dt.is_finite() {
            let now = (seg / dt / FAST).clamp(0.0, 1.0);
            // Smoothed so one jumpy sample doesn't pinch the line.
            self.speed += (now - self.speed) * (dt / 40.0).clamp(0.1, 1.0);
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
            let r = self.spot(prev.point().lerp(s.point(), t), pressure, tilt, out);
            at += self.brush.step_for_radius(r);
            guard += 1;
        }
        self.next_at = (at - seg).max(0.0);
        self.last = Some(s);
    }
}

/// Turns the hue of straight RGB by `turn` (fractions of the wheel) and
/// scales its saturation by `sat`, keeping its lightness.
fn jitter_hue_saturation(c: [f32; 3], turn: f32, sat: f32) -> [f32; 3] {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= 1e-6 {
        return c;
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    } / 6.0;
    let h = (h + turn).rem_euclid(1.0);
    let s = (s * sat).clamp(0.0, 1.0);
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let ch = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [ch(h + 1.0 / 3.0), ch(h), ch(h - 1.0 / 3.0)].map(|v| v.clamp(0.0, 1.0))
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

    #[test]
    fn spray_scatters_many_dabs_the_same_way_each_time() {
        let spray = Brush::preset(crate::BrushPreset::Spray);
        let run = || {
            let mut g = DabGenerator::new(spray.clone(), Color::BLACK);
            let mut out = Vec::new();
            g.add(PenSample::new(0.0, 0.0, 1.0), &mut out);
            g.add(PenSample::new(60.0, 0.0, 1.0), &mut out);
            out
        };
        let a = run();
        assert_eq!(a, run(), "same samples, same dabs");
        assert_eq!(a.len() % spray.count as usize, 0);
        assert!(a.len() > 40);
        let off: f32 = a.iter().map(|d| d.y.abs()).fold(0.0, f32::max);
        let reach = spray.scatter * spray.radius;
        assert!(off > reach * 0.5 && off <= reach + 1e-3, "spread {off}");
        let sizes: Vec<f32> = a.iter().map(|d| d.radius).collect();
        assert!(sizes.iter().any(|r| *r < spray.radius * 0.8));
    }

    #[test]
    fn flat_brush_turns_with_the_stroke() {
        let flat = Brush::preset(crate::BrushPreset::FlatBrush);
        let mut g = DabGenerator::new(flat.clone(), Color::BLACK);
        let mut out = Vec::new();
        g.add(PenSample::new(0.0, 0.0, 1.0), &mut out);
        g.add(PenSample::new(0.0, 80.0, 1.0), &mut out);
        let down = out.last().map(|d| d.angle).unwrap_or_default();
        out.clear();
        g.add(PenSample::new(80.0, 80.0, 1.0), &mut out);
        let right = out.last().map(|d| d.angle).unwrap_or_default();
        let quarter = std::f32::consts::FRAC_PI_2;
        assert!((down - right - quarter).abs() < 1e-3, "{down} {right}");
    }

    #[test]
    fn fast_strokes_thin_and_lighten_with_speed_dynamics() {
        let b = Brush {
            radius: 10.0,
            spacing: 0.1,
            speed_size: 1.0,
            speed_flow: 1.0,
            tip: None,
            pixel: false,
            size_pressure: crate::brush::PressureCurve::NONE,
            flow_pressure: crate::brush::PressureCurve::NONE,
            ..Brush::default()
        };
        let run = |step_ms: f64| {
            let mut g = DabGenerator::new(b.clone(), Color::BLACK);
            let mut out = Vec::new();
            for i in 0..40 {
                let mut s = PenSample::new(i as f32 * 10.0, 0.0, 1.0);
                s.time_ms = i as f64 * step_ms;
                g.add(s, &mut out);
            }
            let last = out.last().copied().unwrap_or(out[0]);
            (last.radius, last.color[3])
        };
        let (slow_r, slow_a) = run(40.0);
        let (fast_r, fast_a) = run(1.0);
        assert!(fast_r < slow_r * 0.5, "fast {fast_r} slow {slow_r}");
        assert!(fast_a < slow_a * 0.5, "fast {fast_a} slow {slow_a}");
    }

    #[test]
    fn hue_jitter_changes_colour_but_keeps_greys() {
        assert_eq!(
            jitter_hue_saturation([0.5, 0.5, 0.5], 0.3, 2.0),
            [0.5, 0.5, 0.5]
        );
        let red = jitter_hue_saturation([1.0, 0.0, 0.0], 1.0 / 3.0, 1.0);
        assert!(red[1] > 0.99 && red[0] < 0.01, "{red:?}");
        let b = Brush {
            hue_jitter: 1.0,
            ..Brush::default()
        };
        let mut g = DabGenerator::new(b, Color::rgba(0.9, 0.2, 0.1, 1.0));
        let mut out = Vec::new();
        for i in 0..30 {
            g.add(PenSample::new(i as f32 * 4.0, 0.0, 1.0), &mut out);
        }
        let first = out[0].color;
        assert!(out.iter().any(|d| (d.color[1] - first[1]).abs() > 0.1));
    }
}
