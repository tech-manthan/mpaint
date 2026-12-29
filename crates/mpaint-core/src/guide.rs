//! Drawing guides: a grid, an isometric grid or perspective lines shown over
//! the canvas, and drawing assist, which keeps a stroke straight along the
//! guide direction it starts closest to.

use crate::geom::Point;
use crate::input::PenSample;

/// Which guide is shown. Sizes and points are in canvas pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GuideKind {
    #[default]
    Off,
    /// Square grid with `size` pixel cells.
    Grid { size: f32 },
    /// Lines at 30°, 90° and 150°, `size` pixels apart.
    Isometric { size: f32 },
    /// One vanishing point on a horizon.
    OnePoint { vp: Point },
    /// Two vanishing points on a horizon, with vertical lines.
    TwoPoint { left: Point, right: Point },
    /// Two vanishing points on a horizon and a third above or below, for
    /// looking up at or down on tall things.
    ThreePoint {
        left: Point,
        right: Point,
        third: Point,
    },
    /// A straight edge from `a` to `b`: strokes started near it run along
    /// it, and others run parallel to it.
    Ruler { a: Point, b: Point },
    /// An ellipse ruler round `center`, with `major` the end of one axis and
    /// `minor` a point at the other axis's distance: strokes started near it
    /// run round it, and others run round an ellipse of the same shape
    /// through where they start, for wheels, plates and eyes.
    Ellipse {
        center: Point,
        major: Point,
        minor: Point,
    },
}

/// How close to a ruler, in canvas pixels, a stroke must start to be drawn
/// right along it.
pub const RULER_REACH: f32 = 48.0;

impl GuideKind {
    /// Kind number used across the C API: 0 off, 1 grid, 2 isometric,
    /// 3 one-point, 4 two-point, 5 three-point perspective, 6 ruler,
    /// 7 ellipse.
    pub fn number(&self) -> u32 {
        match self {
            GuideKind::Off => 0,
            GuideKind::Grid { .. } => 1,
            GuideKind::Isometric { .. } => 2,
            GuideKind::OnePoint { .. } => 3,
            GuideKind::TwoPoint { .. } => 4,
            GuideKind::ThreePoint { .. } => 5,
            GuideKind::Ruler { .. } => 6,
            GuideKind::Ellipse { .. } => 7,
        }
    }
}

/// The guide and whether strokes snap to it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Guides {
    pub kind: GuideKind,
    /// Drawing assist: strokes follow a guide direction.
    pub assist: bool,
}

/// Distance the pen must travel before a direction is chosen.
const DECIDE_PX: f32 = 14.0;

fn unit(x: f32, y: f32) -> Option<Point> {
    let len = x.hypot(y);
    (len > 1e-3 && len.is_finite()).then(|| Point::new(x / len, y / len))
}

impl Guides {
    pub fn new(kind: GuideKind, assist: bool) -> Self {
        Self { kind, assist }
    }

    /// The directions a stroke starting at `p` may follow.
    pub fn directions(&self, p: Point) -> Vec<Point> {
        let horizontal = Point::new(1.0, 0.0);
        let vertical = Point::new(0.0, 1.0);
        let toward = |vp: Point| unit(vp.x - p.x, vp.y - p.y);
        match self.kind {
            GuideKind::Off => Vec::new(),
            GuideKind::Grid { .. } => vec![horizontal, vertical],
            GuideKind::Isometric { .. } => {
                let (s, c) = std::f32::consts::FRAC_PI_6.sin_cos();
                vec![vertical, Point::new(c, s), Point::new(-c, s)]
            }
            GuideKind::OnePoint { vp } => {
                let mut d = vec![horizontal, vertical];
                d.extend(toward(vp));
                d
            }
            GuideKind::TwoPoint { left, right } => {
                let mut d = vec![vertical];
                d.extend(toward(left));
                d.extend(toward(right));
                d
            }
            GuideKind::ThreePoint { left, right, third } => [left, right, third]
                .into_iter()
                .filter_map(toward)
                .collect(),
            GuideKind::Ruler { a, b } => unit(b.x - a.x, b.y - a.y).into_iter().collect(),
            // Ellipse strokes are moved round the ellipse, not along a line.
            GuideKind::Ellipse { .. } => Vec::new(),
        }
    }

    /// Where a stroke starting at `p` is anchored: on the ruler when it
    /// starts close enough to it, otherwise where it starts.
    pub fn anchor(&self, p: Point) -> Point {
        let GuideKind::Ruler { a, b } = self.kind else {
            return p;
        };
        let Some(d) = unit(b.x - a.x, b.y - a.y) else {
            return p;
        };
        let t = (p.x - a.x) * d.x + (p.y - a.y) * d.y;
        let on = Point::new(a.x + d.x * t, a.y + d.y * t);
        if (p.x - on.x).hypot(p.y - on.y) <= RULER_REACH {
            on
        } else {
            p
        }
    }

    /// The direction among [`Self::directions`] closest to `motion`.
    pub fn closest(&self, from: Point, motion: Point) -> Option<Point> {
        let m = unit(motion.x, motion.y)?;
        self.directions(from).into_iter().max_by(|a, b| {
            let da = (a.x * m.x + a.y * m.y).abs();
            let db = (b.x * m.x + b.y * m.y).abs();
            da.total_cmp(&db)
        })
    }
}

/// An ellipse ruler in its own frame: centre, unit major axis, radii.
#[derive(Clone, Copy, Debug)]
struct EllipseFrame {
    c: Point,
    u: Point,
    rx: f32,
    ry: f32,
}

impl EllipseFrame {
    fn new(center: Point, major: Point, minor: Point) -> Option<Self> {
        let u = unit(major.x - center.x, major.y - center.y)?;
        let rx = (major.x - center.x).hypot(major.y - center.y);
        // The minor radius is the minor point's distance from the major axis.
        let ry = ((minor.x - center.x) * -u.y + (minor.y - center.y) * u.x).abs();
        (rx > 1.0 && ry > 1.0 && rx.is_finite() && ry.is_finite()).then_some(Self {
            c: center,
            u,
            rx,
            ry,
        })
    }

    /// `p` in the frame where the ellipse is the unit circle.
    fn to_unit(&self, p: Point) -> Point {
        let (dx, dy) = (p.x - self.c.x, p.y - self.c.y);
        Point::new(
            (dx * self.u.x + dy * self.u.y) / self.rx,
            (-dx * self.u.y + dy * self.u.x) / self.ry,
        )
    }

    fn from_unit(&self, q: Point) -> Point {
        let (a, b) = (q.x * self.rx, q.y * self.ry);
        Point::new(
            self.c.x + a * self.u.x - b * self.u.y,
            self.c.y + a * self.u.y + b * self.u.x,
        )
    }

    /// How far round `p` is, as an ellipse of this shape scaled by the
    /// returned size (1 is the ruler itself).
    fn scale_of(&self, p: Point) -> f32 {
        let q = self.to_unit(p);
        q.x.hypot(q.y)
    }

    /// The point on the ellipse scaled by `k` in the direction of `p`.
    fn snap(&self, p: Point, k: f32) -> Point {
        let q = self.to_unit(p);
        let len = q.x.hypot(q.y);
        if len < 1e-6 {
            return self.from_unit(Point::new(k, 0.0));
        }
        self.from_unit(Point::new(q.x / len * k, q.y / len * k))
    }
}

/// Keeps one stroke on a guide line: samples are held until the pen has
/// moved far enough to tell which way it is going, then every sample is
/// moved onto the line through the stroke's start in that direction.
#[derive(Clone, Debug)]
pub struct Assist {
    guides: Guides,
    start: Option<Point>,
    dir: Option<Point>,
    held: Vec<PenSample>,
    /// For an ellipse ruler: its frame, and the scale this stroke runs at.
    ellipse: Option<(EllipseFrame, Option<f32>)>,
}

impl Assist {
    /// `None` when the guides don't snap strokes.
    pub fn new(guides: Guides) -> Option<Self> {
        let ellipse = match guides.kind {
            GuideKind::Ellipse {
                center,
                major,
                minor,
            } => Some((EllipseFrame::new(center, major, minor)?, None)),
            _ => None,
        };
        (guides.assist && guides.kind != GuideKind::Off).then_some(Self {
            guides,
            start: None,
            dir: None,
            held: Vec::new(),
            ellipse,
        })
    }

    fn snap(&self, s: PenSample) -> PenSample {
        match (self.start, self.dir) {
            (Some(o), Some(d)) => {
                let t = (s.x - o.x) * d.x + (s.y - o.y) * d.y;
                PenSample {
                    x: o.x + d.x * t,
                    y: o.y + d.y * t,
                    ..s
                }
            }
            _ => s,
        }
    }

    /// Takes the pen's samples and returns those ready to draw, on the line.
    pub fn push(&mut self, samples: &[PenSample]) -> Vec<PenSample> {
        let mut out = Vec::new();
        if let Some((frame, scale)) = &mut self.ellipse {
            for s in samples.iter().copied().filter(PenSample::is_valid) {
                // The stroke keeps the scale it starts at, or the ruler's
                // own when it starts close to it.
                let k = *scale.get_or_insert_with(|| {
                    let k = frame.scale_of(s.point());
                    let near = frame.snap(s.point(), 1.0);
                    if (near.x - s.x).hypot(near.y - s.y) <= RULER_REACH {
                        1.0
                    } else {
                        k.max(0.02)
                    }
                });
                let p = frame.snap(s.point(), k);
                out.push(PenSample {
                    x: p.x,
                    y: p.y,
                    ..s
                });
            }
            return out;
        }
        for s in samples.iter().copied().filter(PenSample::is_valid) {
            if self.dir.is_some() {
                out.push(self.snap(s));
                continue;
            }
            let start = *self
                .start
                .get_or_insert_with(|| self.guides.anchor(s.point()));
            self.held.push(s);
            let motion = Point::new(s.x - start.x, s.y - start.y);
            if motion.x.hypot(motion.y) >= DECIDE_PX {
                self.dir = self.guides.closest(start, motion);
                let held = std::mem::take(&mut self.held);
                out.extend(held.into_iter().map(|h| self.snap(h)));
            }
        }
        out
    }

    /// Ends the stroke: a dot or a very short stroke is drawn as it was.
    pub fn finish(&mut self) -> Vec<PenSample> {
        std::mem::take(&mut self.held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wobbly(dx: f32, dy: f32) -> Vec<PenSample> {
        (0..40)
            .map(|i| {
                let t = i as f32;
                PenSample::new(100.0 + dx * t + (t * 0.7).sin() * 2.0, 100.0 + dy * t, 1.0)
            })
            .collect()
    }

    #[test]
    fn grid_assist_makes_straight_lines() {
        let mut a = Assist::new(Guides::new(GuideKind::Grid { size: 50.0 }, true)).unwrap();
        let out = a.push(&wobbly(3.0, 0.4));
        assert!(out.len() > 30);
        assert!(
            out.iter().all(|s| (s.y - 100.0).abs() < 1e-3),
            "kept on y = 100"
        );
        assert!(a.finish().is_empty());
    }

    #[test]
    fn perspective_lines_point_at_the_vanishing_point() {
        let vp = Point::new(500.0, 100.0);
        let g = Guides::new(GuideKind::OnePoint { vp }, true);
        let mut a = Assist::new(g).unwrap();
        // Heading roughly at the vanishing point, from below left.
        let samples: Vec<_> = (0..30)
            .map(|i| {
                PenSample::new(
                    100.0 + i as f32 * 4.0,
                    300.0 - i as f32 * 1.8 + (i % 3) as f32,
                    1.0,
                )
            })
            .collect();
        let out = a.push(&samples);
        let last = out.last().unwrap();
        // The line from the start through `last` passes through the point.
        let (sx, sy) = (100.0f32, 300.0f32);
        let cross = (last.x - sx) * (vp.y - sy) - (last.y - sy) * (vp.x - sx);
        assert!(
            cross.abs() < 1e-2 * (vp.x - sx).hypot(vp.y - sy),
            "off the line: {cross}"
        );
    }

    #[test]
    fn rulers_pull_close_strokes_onto_the_edge() {
        let ruler = GuideKind::Ruler {
            a: Point::new(0.0, 200.0),
            b: Point::new(400.0, 200.0),
        };
        assert_eq!(ruler.number(), 6);
        // Starts 20 px below the ruler: drawn right along it.
        let mut a = Assist::new(Guides::new(ruler, true)).unwrap();
        let near: Vec<_> = (0..30)
            .map(|i| PenSample::new(50.0 + i as f32 * 5.0, 220.0 + (i % 4) as f32, 1.0))
            .collect();
        let out = a.push(&near);
        assert!(
            out.iter().all(|s| (s.y - 200.0).abs() < 1e-3),
            "on the ruler"
        );
        // Starts far away: runs parallel through its own start.
        let mut b = Assist::new(Guides::new(ruler, true)).unwrap();
        let far: Vec<_> = (0..30)
            .map(|i| PenSample::new(50.0 + i as f32 * 5.0, 400.0 + (i % 4) as f32, 1.0))
            .collect();
        let out = b.push(&far);
        assert!(out.iter().all(|s| (s.y - 400.0).abs() < 1e-3), "parallel");
    }

    #[test]
    fn three_point_perspective_offers_three_directions() {
        let g = Guides::new(
            GuideKind::ThreePoint {
                left: Point::new(-500.0, 300.0),
                right: Point::new(1500.0, 300.0),
                third: Point::new(500.0, 3000.0),
            },
            true,
        );
        assert_eq!(g.kind.number(), 5);
        let d = g.directions(Point::new(500.0, 500.0));
        assert_eq!(d.len(), 3);
        // The third heads (nearly) straight down to the point below.
        assert!(d.iter().any(|v| v.y > 0.99));
    }

    #[test]
    fn dots_and_off_guides_pass_through() {
        assert!(Assist::new(Guides::new(GuideKind::Grid { size: 10.0 }, false)).is_none());
        assert!(Assist::new(Guides::new(GuideKind::Off, true)).is_none());
        let mut a = Assist::new(Guides::new(GuideKind::Isometric { size: 40.0 }, true)).unwrap();
        let dot = [PenSample::new(5.0, 5.0, 1.0), PenSample::new(6.0, 5.5, 1.0)];
        assert!(a.push(&dot).is_empty());
        assert_eq!(a.finish().len(), 2);
    }

    #[test]
    fn ellipse_ruler_keeps_strokes_on_the_ellipse_and_concentric_ones() {
        let g = Guides::new(
            GuideKind::Ellipse {
                center: Point::new(200.0, 200.0),
                major: Point::new(300.0, 200.0),
                minor: Point::new(200.0, 150.0),
            },
            true,
        );
        // Started near the ruler: lands on it (rx 100, ry 50).
        let mut a = Assist::new(g).unwrap();
        let near: Vec<_> = (0..30)
            .map(|i| {
                let t = i as f32 * 0.1;
                PenSample::new(200.0 + 110.0 * t.cos(), 200.0 + 40.0 * t.sin(), 1.0)
            })
            .collect();
        for s in a.push(&near) {
            let (x, y) = ((s.x - 200.0) / 100.0, (s.y - 200.0) / 50.0);
            assert!((x.hypot(y) - 1.0).abs() < 1e-3, "on the ruler: {s:?}");
        }
        // Started far inside: runs round half-size.
        let mut b = Assist::new(g).unwrap();
        let inner: Vec<_> = (0..20)
            .map(|i| {
                let t = i as f32 * 0.2;
                PenSample::new(200.0 + 40.0 * t.cos() + 3.0, 200.0 + 20.0 * t.sin(), 1.0)
            })
            .collect();
        let out = b.push(&inner);
        let k = ((out[0].x - 200.0) / 100.0).hypot((out[0].y - 200.0) / 50.0);
        for s in &out {
            let (x, y) = ((s.x - 200.0) / 100.0, (s.y - 200.0) / 50.0);
            assert!((x.hypot(y) - k).abs() < 1e-3);
        }
        assert!(k > 0.35 && k < 0.5, "a smaller one: {k}");
        assert!(b.finish().is_empty());
        // A flat ellipse does nothing.
        let flat = Guides::new(
            GuideKind::Ellipse {
                center: Point::new(0.0, 0.0),
                major: Point::new(100.0, 0.0),
                minor: Point::new(50.0, 0.0),
            },
            true,
        );
        assert!(Assist::new(flat).is_none());
    }
}
