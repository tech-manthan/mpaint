//! The view transform: how the canvas is placed, zoomed and rotated on screen.

use crate::geom::Point;

/// A 2D affine map from canvas pixels to view pixels:
/// `vx = a*x + c*y + tx`, `vy = b*x + d*y + ty`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewTransform {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for ViewTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl ViewTransform {
    pub const IDENTITY: ViewTransform = ViewTransform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    /// Scale, then rotate (radians, clockwise on screen), then move.
    pub fn new(scale: f32, rotation: f32, tx: f32, ty: f32) -> Self {
        let (s, c) = rotation.sin_cos();
        ViewTransform {
            a: scale * c,
            b: scale * s,
            c: -scale * s,
            d: scale * c,
            tx,
            ty,
        }
    }

    /// Fits a canvas inside a view with a margin, centred, not rotated.
    pub fn fit(canvas_w: f32, canvas_h: f32, view_w: f32, view_h: f32, margin: f32) -> Self {
        let avail_w = (view_w - 2.0 * margin).max(1.0);
        let avail_h = (view_h - 2.0 * margin).max(1.0);
        let scale = (avail_w / canvas_w.max(1.0)).min(avail_h / canvas_h.max(1.0));
        let tx = (view_w - canvas_w * scale) * 0.5;
        let ty = (view_h - canvas_h * scale) * 0.5;
        ViewTransform::new(scale, 0.0, tx, ty)
    }

    pub fn apply(&self, p: Point) -> Point {
        Point::new(
            self.a * p.x + self.c * p.y + self.tx,
            self.b * p.x + self.d * p.y + self.ty,
        )
    }

    pub fn determinant(&self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// The inverse map, or `None` when the transform squashes the canvas flat.
    pub fn inverse(&self) -> Option<ViewTransform> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let a = self.d * inv;
        let b = -self.b * inv;
        let c = -self.c * inv;
        let d = self.a * inv;
        Some(ViewTransform {
            a,
            b,
            c,
            d,
            tx: -(a * self.tx + c * self.ty),
            ty: -(b * self.tx + d * self.ty),
        })
    }

    pub fn is_valid(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.tx, self.ty]
            .iter()
            .all(|v| v.is_finite())
            && self.inverse().is_some()
    }

    /// Uniform scale factor (length of a canvas pixel on screen).
    pub fn scale(&self) -> f32 {
        self.determinant().abs().sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_round_trips() {
        let t = ViewTransform::new(2.5, 0.7, 30.0, -12.0);
        let i = t.inverse().unwrap();
        let p = Point::new(123.0, 45.0);
        let q = i.apply(t.apply(p));
        assert!(p.distance(q) < 1e-3);
    }

    #[test]
    fn fit_centres_canvas() {
        let t = ViewTransform::fit(100.0, 50.0, 400.0, 400.0, 0.0);
        assert_eq!(t.apply(Point::new(0.0, 0.0)), Point::new(0.0, 100.0));
        assert_eq!(t.apply(Point::new(100.0, 50.0)), Point::new(400.0, 300.0));
    }

    #[test]
    fn flat_transform_has_no_inverse() {
        let t = ViewTransform::new(0.0, 0.0, 0.0, 0.0);
        assert!(t.inverse().is_none());
        assert!(!t.is_valid());
    }
}
