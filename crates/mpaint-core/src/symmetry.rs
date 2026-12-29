//! Symmetry: every dab is painted again mirrored, or turned around a centre,
//! so one stroke draws both halves of a face or every petal of a flower.

use crate::dab::Dab;
use crate::geom::Point;

/// How strokes repeat.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum SymmetryKind {
    /// Strokes are drawn once.
    #[default]
    Off,
    /// Mirrored across the up-down line through the centre (left and right).
    Vertical,
    /// Mirrored across the left-right line through the centre (top and bottom).
    Horizontal,
    /// Both: four copies.
    Quadrant,
    /// Turned round the centre this many times in all (2 to 64).
    Radial(u32),
    /// Turned like [`SymmetryKind::Radial`], and each copy mirrored too, like
    /// a kaleidoscope.
    Kaleidoscope(u32),
}

/// A symmetry and the point it works around, in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Symmetry {
    pub kind: SymmetryKind,
    pub center: Point,
}

impl Symmetry {
    pub fn new(kind: SymmetryKind, center: Point) -> Self {
        Self { kind, center }
    }

    pub fn is_off(&self) -> bool {
        matches!(self.kind, SymmetryKind::Off)
            || !self.center.x.is_finite()
            || !self.center.y.is_finite()
    }

    /// How many copies each dab becomes, itself included.
    pub fn copies(&self) -> usize {
        if self.is_off() {
            return 1;
        }
        match self.kind {
            SymmetryKind::Off => 1,
            SymmetryKind::Vertical | SymmetryKind::Horizontal => 2,
            SymmetryKind::Quadrant => 4,
            SymmetryKind::Radial(n) => n.clamp(2, 64) as usize,
            SymmetryKind::Kaleidoscope(n) => 2 * n.clamp(2, 64) as usize,
        }
    }

    /// The dabs and all their copies.
    pub fn apply(&self, dabs: &[Dab]) -> Vec<Dab> {
        if self.is_off() {
            return dabs.to_vec();
        }
        let c = self.center;
        let mirror_x = |d: &Dab| Dab {
            x: 2.0 * c.x - d.x,
            angle: std::f32::consts::PI - d.angle,
            ..*d
        };
        let mirror_y = |d: &Dab| Dab {
            y: 2.0 * c.y - d.y,
            angle: -d.angle,
            ..*d
        };
        let turn = |d: &Dab, a: f32| {
            let (s, co) = a.sin_cos();
            let (x, y) = (d.x - c.x, d.y - c.y);
            Dab {
                x: c.x + x * co - y * s,
                y: c.y + x * s + y * co,
                angle: d.angle + a,
                ..*d
            }
        };
        let mut out = Vec::with_capacity(dabs.len() * self.copies());
        for d in dabs {
            match self.kind {
                SymmetryKind::Off => out.push(*d),
                SymmetryKind::Vertical => out.extend([*d, mirror_x(d)]),
                SymmetryKind::Horizontal => out.extend([*d, mirror_y(d)]),
                SymmetryKind::Quadrant => {
                    let m = mirror_x(d);
                    out.extend([*d, m, mirror_y(d), mirror_y(&m)]);
                }
                SymmetryKind::Radial(n) | SymmetryKind::Kaleidoscope(n) => {
                    let n = n.clamp(2, 64);
                    let mirrored = mirror_x(d);
                    for i in 0..n {
                        let a = i as f32 * std::f32::consts::TAU / n as f32;
                        out.push(turn(d, a));
                        if matches!(self.kind, SymmetryKind::Kaleidoscope(_)) {
                            out.push(turn(&mirrored, a));
                        }
                    }
                }
            }
        }
        out
    }

    /// Lines to show where the symmetry works, as pairs of canvas points
    /// across a canvas of this size.
    pub fn guides(&self, width: f32, height: f32) -> Vec<(Point, Point)> {
        if self.is_off() {
            return Vec::new();
        }
        let c = self.center;
        let reach = width.hypot(height);
        let ray = |a: f32| (c, Point::new(c.x + reach * a.cos(), c.y + reach * a.sin()));
        let vertical = (Point::new(c.x, 0.0), Point::new(c.x, height));
        let horizontal = (Point::new(0.0, c.y), Point::new(width, c.y));
        match self.kind {
            SymmetryKind::Off => Vec::new(),
            SymmetryKind::Vertical => vec![vertical],
            SymmetryKind::Horizontal => vec![horizontal],
            SymmetryKind::Quadrant => vec![vertical, horizontal],
            SymmetryKind::Radial(n) | SymmetryKind::Kaleidoscope(n) => {
                let n = n.clamp(2, 64);
                // Lines between the copies, starting straight up.
                (0..n)
                    .map(|i| {
                        ray(-std::f32::consts::FRAC_PI_2
                            + i as f32 * std::f32::consts::TAU / n as f32)
                    })
                    .collect()
            }
        }
    }
}

/// For a drawing that wraps around (a seamless tile): each dab plus a copy
/// on the far side of every edge it crosses, so paint that leaves one edge
/// comes back in at the other.
pub fn wrap_around(dabs: &[Dab], width: f32, height: f32) -> Vec<Dab> {
    let mut out = Vec::with_capacity(dabs.len());
    for d in dabs {
        out.push(*d);
        let r = d.radius + 1.0;
        let xs: &[f32] = if d.x - r < 0.0 {
            &[0.0, 1.0]
        } else if d.x + r > width {
            &[0.0, -1.0]
        } else {
            &[0.0]
        };
        let ys: &[f32] = if d.y - r < 0.0 {
            &[0.0, 1.0]
        } else if d.y + r > height {
            &[0.0, -1.0]
        } else {
            &[0.0]
        };
        for &kx in xs {
            for &ky in ys {
                if kx == 0.0 && ky == 0.0 {
                    continue;
                }
                out.push(Dab {
                    x: d.x + kx * width,
                    y: d.y + ky * height,
                    ..*d
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dab(x: f32, y: f32) -> Dab {
        Dab {
            x,
            y,
            radius: 3.0,
            hardness: 1.0,
            color: [0.0, 0.0, 0.0, 1.0],
            angle: 0.3,
            roundness: 0.5,
            _pad: [0.0; 2],
        }
    }

    #[test]
    fn off_changes_nothing() {
        let s = Symmetry::default();
        assert_eq!(s.apply(&[dab(1.0, 2.0)]), vec![dab(1.0, 2.0)]);
        assert_eq!(s.copies(), 1);
    }

    #[test]
    fn mirrors_and_quadrants() {
        let c = Point::new(100.0, 50.0);
        let v = Symmetry::new(SymmetryKind::Vertical, c).apply(&[dab(80.0, 20.0)]);
        assert_eq!((v[1].x, v[1].y), (120.0, 20.0));
        assert!((v[1].angle - (std::f32::consts::PI - 0.3)).abs() < 1e-6);
        let h = Symmetry::new(SymmetryKind::Horizontal, c).apply(&[dab(80.0, 20.0)]);
        assert_eq!((h[1].x, h[1].y), (80.0, 80.0));
        let q = Symmetry::new(SymmetryKind::Quadrant, c).apply(&[dab(80.0, 20.0)]);
        let pts: Vec<(f32, f32)> = q.iter().map(|d| (d.x, d.y)).collect();
        assert_eq!(
            pts,
            vec![(80.0, 20.0), (120.0, 20.0), (80.0, 80.0), (120.0, 80.0)]
        );
    }

    #[test]
    fn radial_turns_round_the_centre() {
        let c = Point::new(0.0, 0.0);
        let r = Symmetry::new(SymmetryKind::Radial(4), c).apply(&[dab(10.0, 0.0)]);
        let pts: Vec<(i32, i32)> = r
            .iter()
            .map(|d| (d.x.round() as i32, d.y.round() as i32))
            .collect();
        assert_eq!(pts, vec![(10, 0), (0, 10), (-10, 0), (0, -10)]);
        let k = Symmetry::new(SymmetryKind::Kaleidoscope(3), c);
        assert_eq!(k.apply(&[dab(10.0, 1.0)]).len(), 6);
        assert_eq!(k.copies(), 6);
        // Counts are kept sensible.
        assert_eq!(Symmetry::new(SymmetryKind::Radial(1000), c).copies(), 64);
        assert_eq!(Symmetry::new(SymmetryKind::Radial(0), c).copies(), 2);
    }

    #[test]
    fn guides_cross_the_canvas() {
        let s = Symmetry::new(SymmetryKind::Quadrant, Point::new(50.0, 40.0));
        assert_eq!(s.guides(100.0, 80.0).len(), 2);
        assert_eq!(
            Symmetry::new(SymmetryKind::Radial(6), Point::new(50.0, 40.0))
                .guides(100.0, 80.0)
                .len(),
            6
        );
        assert!(Symmetry::new(SymmetryKind::Vertical, Point::new(f32::NAN, 0.0)).is_off());
    }

    #[test]
    fn wrapping_copies_dabs_across_the_edges() {
        let d = Dab {
            x: 98.0,
            y: 1.0,
            radius: 5.0,
            hardness: 1.0,
            color: [0.0, 0.0, 0.0, 1.0],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        };
        let out = wrap_around(&[d], 100.0, 100.0);
        assert_eq!(out.len(), 4, "the corner dab shows in all four corners");
        assert!(
            out.iter()
                .any(|o| (o.x - -2.0).abs() < 1e-4 && (o.y - 101.0).abs() < 1e-4)
        );
        let middle = Dab {
            x: 50.0,
            y: 50.0,
            ..d
        };
        assert_eq!(wrap_around(&[middle], 100.0, 100.0).len(), 1);
    }
}
