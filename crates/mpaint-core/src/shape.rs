//! QuickShape: a hand-drawn line, ellipse or box made neat when the pen
//! holds still at the end of the stroke.
//!
//! [`fit`] looks at a stroke's points and returns the shape they were meant
//! to be, or nothing when they look like free drawing. The shape then turns
//! back into evenly spaced pen samples ([`Shape::samples`]) and is painted
//! with the same brush, so it looks hand-made, only straight.

use crate::geom::Point;
use crate::input::PenSample;

/// What a stroke was meant to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// A straight line from `from` to `to`.
    Line { from: Point, to: Point },
    /// An ellipse around `center` with half-widths `rx` and `ry`, turned by
    /// `angle` radians. A circle has `rx == ry`.
    Ellipse {
        center: Point,
        rx: f32,
        ry: f32,
        angle: f32,
    },
    /// A box with these corners, in drawing order.
    Rect { corners: [Point; 4] },
}

/// Numbers that say which shape a stroke is, for the app and C callers.
impl Shape {
    pub fn kind(&self) -> u32 {
        match self {
            Shape::Line { .. } => 1,
            Shape::Ellipse { .. } => 2,
            Shape::Rect { .. } => 3,
        }
    }

    /// The same shape with its end moved to `p`: a line follows the pen
    /// after it has snapped. Other shapes stay as they are.
    pub fn with_end(self, p: Point) -> Shape {
        match self {
            Shape::Line { from, .. } => Shape::Line { from, to: p },
            other => other,
        }
    }

    /// Pen samples along the shape, about `step` pixels apart, all at
    /// `pressure`. A closed shape ends where it starts.
    pub fn samples(&self, pressure: f32, step: f32) -> Vec<PenSample> {
        let step = if step.is_finite() { step.max(0.5) } else { 2.0 };
        let mut pts = Vec::new();
        let mut segment = |a: Point, b: Point, last: bool| {
            let n = ((a.distance(b) / step).ceil() as usize).max(1);
            for i in 0..n + usize::from(last) {
                pts.push(a.lerp(b, i as f32 / n as f32));
            }
        };
        match *self {
            Shape::Line { from, to } => segment(from, to, true),
            Shape::Rect { corners } => {
                let next = corners.iter().cycle().skip(1);
                for (i, (a, b)) in corners.iter().zip(next).enumerate() {
                    segment(*a, *b, i == 3);
                }
            }
            Shape::Ellipse {
                center,
                rx,
                ry,
                angle,
            } => {
                // Ramanujan's perimeter, for the number of samples.
                let h = ((rx - ry) / (rx + ry).max(1e-3)).powi(2);
                let perimeter = std::f32::consts::PI
                    * (rx + ry)
                    * (1.0 + 3.0 * h / (10.0 + (4.0 - 3.0 * h).max(0.0).sqrt()));
                let n = ((perimeter / step).ceil() as usize).clamp(12, 20_000);
                let (s, c) = angle.sin_cos();
                for i in 0..=n {
                    let t = i as f32 / n as f32 * std::f32::consts::TAU;
                    let (x, y) = (rx * t.cos(), ry * t.sin());
                    pts.push(Point::new(
                        center.x + x * c - y * s,
                        center.y + x * s + y * c,
                    ));
                }
            }
        }
        pts.into_iter()
            .enumerate()
            .map(|(i, p)| PenSample::new(p.x, p.y, pressure).at_time(i as f64))
            .collect()
    }
}

fn path_length(pts: &[Point]) -> f32 {
    pts.iter()
        .zip(pts.iter().skip(1))
        .map(|(a, b)| a.distance(*b))
        .sum()
}

/// Distance from `p` to the line through `a` and `b`.
fn line_distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return p.distance(a);
    }
    ((p.x - a.x) * dy - (p.y - a.y) * dx).abs() / len
}

/// The middle of the points and the angle of their main axis.
fn principal(pts: &[Point]) -> (Point, f32) {
    let n = pts.len() as f32;
    let cx = pts.iter().map(|p| p.x).sum::<f32>() / n;
    let cy = pts.iter().map(|p| p.y).sum::<f32>() / n;
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for p in pts {
        let (x, y) = (p.x - cx, p.y - cy);
        sxx += x * x;
        syy += y * y;
        sxy += x * y;
    }
    (Point::new(cx, cy), 0.5 * (2.0 * sxy).atan2(sxx - syy))
}

/// The points spaced evenly along the path, so slow parts of a stroke
/// (many samples close together) don't weigh more than fast ones.
fn resample(pts: &[Point], count: usize) -> Vec<Point> {
    let total = path_length(pts);
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
        return Vec::new();
    };
    if total <= 0.0 || count < 2 {
        return pts.to_vec();
    }
    let step = total / (count - 1) as f32;
    let mut out = vec![*first];
    let mut want = step;
    let mut walked = 0.0;
    for (a, b) in pts.iter().zip(pts.iter().skip(1)) {
        let d = a.distance(*b);
        while d > 0.0 && walked + d >= want && out.len() < count {
            out.push(a.lerp(*b, (want - walked) / d));
            want += step;
        }
        walked += d;
    }
    while out.len() < count {
        out.push(*last);
    }
    out
}

/// The shape a stroke was meant to be, or `None` for free drawing.
pub fn fit(points: &[Point]) -> Option<Shape> {
    let raw: Vec<Point> = points
        .iter()
        .copied()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .collect();
    let length = path_length(&raw);
    if raw.len() < 2 || length < 12.0 {
        return None;
    }
    let pts = resample(&raw, 128);
    let (first, last) = (*pts.first()?, *pts.last()?);
    let chord = first.distance(last);

    // A line: everything near the line from start to end.
    if chord > 0.8 * length {
        let worst = pts
            .iter()
            .map(|p| line_distance(*p, first, last))
            .fold(0.0, f32::max);
        if worst < (0.06 * chord).max(3.0) {
            return Some(Shape::Line {
                from: first,
                to: last,
            });
        }
        return None;
    }

    // Closed shapes end near where they start.
    if chord > 0.25 * length {
        return None;
    }
    if length / std::f32::consts::TAU < 4.0 {
        return None;
    }
    // Turn the points so the shape's main axis lies along x.
    let (mid, angle) = principal(&pts);
    let (s, c) = angle.sin_cos();
    let local: Vec<(f32, f32)> = pts
        .iter()
        .map(|p| {
            let (x, y) = (p.x - mid.x, p.y - mid.y);
            (x * c + y * s, -x * s + y * c)
        })
        .collect();
    let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for (x, y) in &local {
        x0 = x0.min(*x);
        x1 = x1.max(*x);
        y0 = y0.min(*y);
        y1 = y1.max(*y);
    }
    let (w, h) = (x1 - x0, y1 - y0);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let to_world = |x: f32, y: f32| Point::new(mid.x + x * c - y * s, mid.y + x * s + y * c);
    let center = to_world(mx, my);

    // An ellipse that fills the points' extent.
    let (mut rx, mut ry) = (w / 2.0, h / 2.0);
    let ellipse_err = if rx > 1.0 && ry > 1.0 {
        local
            .iter()
            .map(|(x, y)| (((x - mx) / rx).hypot((y - my) / ry) - 1.0).abs())
            .sum::<f32>()
            / local.len() as f32
    } else {
        f32::MAX
    };

    let rect_err = if w > 2.0 && h > 2.0 {
        local
            .iter()
            .map(|(x, y)| {
                let d = (x - x0)
                    .abs()
                    .min((x1 - x).abs())
                    .min((y - y0).abs())
                    .min((y1 - y).abs());
                d / w.min(h)
            })
            .sum::<f32>()
            / local.len() as f32
    } else {
        f32::MAX
    };

    if rect_err < 0.05 && rect_err * 2.0 < ellipse_err {
        return Some(Shape::Rect {
            corners: [
                to_world(x0, y0),
                to_world(x1, y0),
                to_world(x1, y1),
                to_world(x0, y1),
            ],
        });
    }
    if ellipse_err < 0.1 {
        // Nearly round: a true circle.
        if (rx - ry).abs() < 0.12 * rx.max(ry) {
            let r = (rx + ry) / 2.0;
            rx = r;
            ry = r;
        }
        return Some(Shape::Ellipse {
            center,
            rx,
            ry,
            angle,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wobble(i: usize) -> f32 {
        ((i * 7919) % 13) as f32 / 13.0 - 0.5
    }

    #[test]
    fn shaky_line_becomes_straight() {
        let pts: Vec<Point> = (0..60)
            .map(|i| {
                Point::new(
                    10.0 + i as f32 * 5.0,
                    50.0 + i as f32 * 2.0 + wobble(i) * 4.0,
                )
            })
            .collect();
        let Some(Shape::Line { from, to }) = fit(&pts) else {
            panic!("not a line: {:?}", fit(&pts));
        };
        assert!(from.distance(pts[0]) < 1.0 && to.distance(pts[59]) < 1.0);
    }

    #[test]
    fn rough_circle_becomes_a_circle() {
        let pts: Vec<Point> = (0..=90)
            .map(|i| {
                let t = i as f32 / 90.0 * std::f32::consts::TAU * 0.97;
                let r = 80.0 + wobble(i) * 5.0;
                Point::new(200.0 + r * t.cos(), 150.0 + r * t.sin())
            })
            .collect();
        match fit(&pts) {
            Some(Shape::Ellipse { center, rx, ry, .. }) => {
                assert!(
                    center.distance(Point::new(200.0, 150.0)) < 6.0,
                    "{center:?}"
                );
                assert_eq!(rx, ry);
                assert!((rx - 80.0).abs() < 6.0, "{rx}");
            }
            other => panic!("not a circle: {other:?}"),
        }
    }

    #[test]
    fn long_oval_stays_an_ellipse() {
        let pts: Vec<Point> = (0..=120)
            .map(|i| {
                let t = i as f32 / 120.0 * std::f32::consts::TAU;
                Point::new(300.0 + 150.0 * t.cos(), 100.0 + 50.0 * t.sin())
            })
            .collect();
        match fit(&pts) {
            Some(Shape::Ellipse { rx, ry, .. }) => {
                let (big, small) = (rx.max(ry), rx.min(ry));
                assert!(
                    (big - 150.0).abs() < 8.0 && (small - 50.0).abs() < 5.0,
                    "{rx} {ry}"
                );
            }
            other => panic!("not an ellipse: {other:?}"),
        }
    }

    #[test]
    fn rough_box_becomes_a_box() {
        let corners = [
            (0.0, 0.0),
            (200.0, 0.0),
            (200.0, 120.0),
            (0.0, 120.0),
            (0.0, 0.0),
        ];
        let mut pts = Vec::new();
        for w in corners.windows(2) {
            for i in 0..30 {
                let t = i as f32 / 30.0;
                pts.push(Point::new(
                    50.0 + w[0].0 + (w[1].0 - w[0].0) * t + wobble(i) * 2.0,
                    60.0 + w[0].1 + (w[1].1 - w[0].1) * t + wobble(i + 3) * 2.0,
                ));
            }
        }
        match fit(&pts) {
            Some(Shape::Rect { corners }) => {
                let xs: Vec<f32> = corners.iter().map(|p| p.x).collect();
                let ys: Vec<f32> = corners.iter().map(|p| p.y).collect();
                let w = xs.iter().copied().fold(f32::MIN, f32::max)
                    - xs.iter().copied().fold(f32::MAX, f32::min);
                let h = ys.iter().copied().fold(f32::MIN, f32::max)
                    - ys.iter().copied().fold(f32::MAX, f32::min);
                assert!(
                    (w - 200.0).abs() < 6.0 && (h - 120.0).abs() < 6.0,
                    "{w} {h}"
                );
            }
            other => panic!("not a box: {other:?}"),
        }
    }

    #[test]
    fn scribbles_and_tiny_strokes_stay_as_drawn() {
        let zigzag: Vec<Point> = (0..40)
            .map(|i| Point::new(i as f32 * 8.0, if i % 2 == 0 { 0.0 } else { 40.0 }))
            .collect();
        assert_eq!(fit(&zigzag), None);
        let s_curve: Vec<Point> = (0..80)
            .map(|i| {
                let t = i as f32 / 79.0;
                Point::new(t * 300.0, (t * std::f32::consts::TAU).sin() * 80.0)
            })
            .collect();
        assert_eq!(fit(&s_curve), None);
        assert_eq!(fit(&[Point::new(0.0, 0.0), Point::new(3.0, 0.0)]), None);
        assert_eq!(fit(&[]), None);
    }

    #[test]
    fn samples_follow_the_shape() {
        let line = Shape::Line {
            from: Point::new(0.0, 0.0),
            to: Point::new(100.0, 0.0),
        };
        let s = line.samples(0.6, 5.0);
        assert_eq!(s.len(), 21);
        assert_eq!((s[0].x, s[20].x, s[7].pressure), (0.0, 100.0, 0.6));
        let moved = line.with_end(Point::new(0.0, 50.0));
        assert_eq!(moved.samples(1.0, 5.0).last().map(|p| p.y), Some(50.0));
        let circle = Shape::Ellipse {
            center: Point::new(0.0, 0.0),
            rx: 50.0,
            ry: 50.0,
            angle: 0.0,
        };
        let c = circle.samples(1.0, 2.0);
        assert!(c.iter().all(|p| (p.x.hypot(p.y) - 50.0).abs() < 0.01));
        assert!(
            c.first()
                .unwrap()
                .point()
                .distance(c.last().unwrap().point())
                < 0.01
        );
    }
}
