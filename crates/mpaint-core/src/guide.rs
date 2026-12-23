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
}

impl GuideKind {
    /// Kind number used across the C API: 0 off, 1 grid, 2 isometric,
    /// 3 one-point, 4 two-point perspective.
    pub fn number(&self) -> u32 {
        match self {
            GuideKind::Off => 0,
            GuideKind::Grid { .. } => 1,
            GuideKind::Isometric { .. } => 2,
            GuideKind::OnePoint { .. } => 3,
            GuideKind::TwoPoint { .. } => 4,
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

/// Keeps one stroke on a guide line: samples are held until the pen has
/// moved far enough to tell which way it is going, then every sample is
/// moved onto the line through the stroke's start in that direction.
#[derive(Clone, Debug)]
pub struct Assist {
    guides: Guides,
    start: Option<Point>,
    dir: Option<Point>,
    held: Vec<PenSample>,
}

impl Assist {
    /// `None` when the guides don't snap strokes.
    pub fn new(guides: Guides) -> Option<Self> {
        (guides.assist && guides.kind != GuideKind::Off).then_some(Self {
            guides,
            start: None,
            dir: None,
            held: Vec::new(),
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
        for s in samples.iter().copied().filter(PenSample::is_valid) {
            if self.dir.is_some() {
                out.push(self.snap(s));
                continue;
            }
            let start = *self.start.get_or_insert(s.point());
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
    fn dots_and_off_guides_pass_through() {
        assert!(Assist::new(Guides::new(GuideKind::Grid { size: 10.0 }, false)).is_none());
        assert!(Assist::new(Guides::new(GuideKind::Off, true)).is_none());
        let mut a = Assist::new(Guides::new(GuideKind::Isometric { size: 40.0 }, true)).unwrap();
        let dot = [PenSample::new(5.0, 5.0, 1.0), PenSample::new(6.0, 5.5, 1.0)];
        assert!(a.push(&dot).is_empty());
        assert_eq!(a.finish().len(), 2);
    }
}
