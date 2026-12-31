//! Liquify: pushes, twirls, pinches and swells a layer's pixels with a
//! brush, like warping wet paint.
//!
//! A [`Liquify`] keeps the layer as it was when the warp started and a
//! displacement field on a coarse grid. Each brush move changes the field
//! near the brush and redraws only that part of the picture, sampling the
//! original through the field, so many small moves never blur the paint more
//! than once.

/// What a liquify brush move does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiquifyMode {
    /// Pushes the paint along with the brush.
    #[default]
    Push,
    /// Turns the paint under the brush clockwise.
    TwirlRight,
    /// Turns the paint under the brush anticlockwise.
    TwirlLeft,
    /// Pulls the paint in toward the brush centre.
    Pinch,
    /// Swells the paint out from the brush centre.
    Expand,
    /// Brings the paint back to how it was.
    Restore,
}

impl LiquifyMode {
    /// The mode for a C API number: 0 push, 1 twirl right, 2 twirl left,
    /// 3 pinch, 4 expand, 5 restore.
    pub fn from_number(n: u32) -> Self {
        match n {
            1 => Self::TwirlRight,
            2 => Self::TwirlLeft,
            3 => Self::Pinch,
            4 => Self::Expand,
            5 => Self::Restore,
            _ => Self::Push,
        }
    }
}

/// Pixels between displacement grid points.
const STEP: u32 = 4;

/// A warp in progress over a premultiplied RGBA picture.
#[derive(Clone, Debug)]
pub struct Liquify {
    width: u32,
    height: u32,
    original: Vec<u8>,
    out: Vec<u8>,
    gw: u32,
    gh: u32,
    /// Where each grid point samples from, as an offset back into the original.
    field: Vec<[f32; 2]>,
    changed: bool,
}

/// A rectangle of pixels, `x1` and `y1` not included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl Liquify {
    /// Starts a warp of a `width` by `height` premultiplied RGBA picture.
    /// `None` when the buffer is the wrong size.
    pub fn new(width: u32, height: u32, original: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 || original.len() != width as usize * height as usize * 4 {
            return None;
        }
        let gw = width.div_ceil(STEP) + 1;
        let gh = height.div_ceil(STEP) + 1;
        Some(Self {
            width,
            height,
            out: original.clone(),
            original,
            gw,
            gh,
            field: vec![[0.0; 2]; gw as usize * gh as usize],
            changed: false,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The picture as warped so far.
    pub fn image(&self) -> &[u8] {
        &self.out
    }

    /// The picture before the warp.
    pub fn original(&self) -> &[u8] {
        &self.original
    }

    /// Whether any move has changed the picture.
    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// One brush move at (`x`, `y`) that travelled (`dx`, `dy`) since the
    /// last, with a `radius` in pixels and a `strength` from 0 to 1.
    /// Returns the pixels that were redrawn.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        radius: f32,
        strength: f32,
        mode: LiquifyMode,
    ) -> Option<PixelRect> {
        let finite = [x, y, dx, dy, radius, strength]
            .iter()
            .all(|v| v.is_finite());
        if !finite || radius < 1.0 {
            return None;
        }
        let radius = radius.min(4096.0);
        let strength = strength.clamp(0.0, 1.0);
        // Large jumps would tear the paint; split them into smaller moves.
        let travel = dx.hypot(dy);
        let parts = if mode == LiquifyMode::Push {
            (travel / (radius * 0.25)).ceil().clamp(1.0, 32.0) as u32
        } else {
            1
        };
        let mut dirty: Option<PixelRect> = None;
        for i in 0..parts {
            let t = (i + 1) as f32 / parts as f32;
            let (px, py) = (x - dx * (1.0 - t), y - dy * (1.0 - t));
            let (sx, sy) = (dx / parts as f32, dy / parts as f32);
            if let Some(r) = self.move_field(px, py, sx, sy, radius, strength, mode) {
                dirty = Some(match dirty {
                    None => r,
                    Some(d) => PixelRect {
                        x0: d.x0.min(r.x0),
                        y0: d.y0.min(r.y0),
                        x1: d.x1.max(r.x1),
                        y1: d.y1.max(r.y1),
                    },
                });
            }
        }
        let rect = dirty?;
        self.render(rect);
        self.changed = true;
        Some(rect)
    }

    #[allow(clippy::too_many_arguments)]
    fn move_field(
        &mut self,
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        radius: f32,
        strength: f32,
        mode: LiquifyMode,
    ) -> Option<PixelRect> {
        let s = STEP as f32;
        let gx0 = ((x - radius) / s).floor().max(0.0) as u32;
        let gy0 = ((y - radius) / s).floor().max(0.0) as u32;
        let gx1 = (((x + radius) / s).ceil().max(0.0) as u32).min(self.gw - 1);
        let gy1 = (((y + radius) / s).ceil().max(0.0) as u32).min(self.gh - 1);
        if gx0 > gx1 || gy0 > gy1 {
            return None;
        }
        let r2 = radius * radius;
        for gy in gy0..=gy1 {
            for gx in gx0..=gx1 {
                let (px, py) = (gx as f32 * s, gy as f32 * s);
                let (ox, oy) = (px - x, py - y);
                let d2 = ox * ox + oy * oy;
                if d2 >= r2 {
                    continue;
                }
                // Smooth falloff: full in the middle, nothing at the rim.
                let f = 1.0 - d2 / r2;
                let w = f * f * strength;
                let Some(v) = self.field.get_mut((gy * self.gw + gx) as usize) else {
                    continue;
                };
                match mode {
                    LiquifyMode::Push => {
                        v[0] += dx * w;
                        v[1] += dy * w;
                    }
                    LiquifyMode::TwirlRight | LiquifyMode::TwirlLeft => {
                        let turn = if mode == LiquifyMode::TwirlRight {
                            0.12
                        } else {
                            -0.12
                        } * w;
                        // Sampling from a point turned the other way turns the paint.
                        let (sn, cs) = (-turn).sin_cos();
                        let (bx, by) = (ox - v[0], oy - v[1]);
                        let (rx, ry) = (bx * cs - by * sn, bx * sn + by * cs);
                        v[0] = ox - rx;
                        v[1] = oy - ry;
                    }
                    LiquifyMode::Pinch => {
                        v[0] -= ox * 0.08 * w;
                        v[1] -= oy * 0.08 * w;
                    }
                    LiquifyMode::Expand => {
                        v[0] += ox * 0.08 * w;
                        v[1] += oy * 0.08 * w;
                    }
                    LiquifyMode::Restore => {
                        let k = 1.0 - (w * 0.35).min(1.0);
                        v[0] *= k;
                        v[1] *= k;
                        if v[0].abs() < 0.05 && v[1].abs() < 0.05 {
                            *v = [0.0; 2];
                        }
                    }
                }
            }
        }
        // Pixels between the outer grid points are affected.
        let x0 = gx0.saturating_sub(1) * STEP;
        let y0 = gy0.saturating_sub(1) * STEP;
        let x1 = ((gx1 + 1) * STEP).min(self.width);
        let y1 = ((gy1 + 1) * STEP).min(self.height);
        (x0 < x1 && y0 < y1).then_some(PixelRect { x0, y0, x1, y1 })
    }

    fn field_at(&self, x: f32, y: f32) -> [f32; 2] {
        let s = STEP as f32;
        let (fx, fy) = (x / s, y / s);
        let (ix, iy) = (fx.floor() as u32, fy.floor() as u32);
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let g = |gx: u32, gy: u32| {
            let gx = gx.min(self.gw - 1);
            let gy = gy.min(self.gh - 1);
            self.field
                .get((gy * self.gw + gx) as usize)
                .copied()
                .unwrap_or([0.0; 2])
        };
        let (a, b, c, d) = (g(ix, iy), g(ix + 1, iy), g(ix, iy + 1), g(ix + 1, iy + 1));
        let lerp = |p: f32, q: f32, t: f32| p + (q - p) * t;
        [
            lerp(lerp(a[0], b[0], tx), lerp(c[0], d[0], tx), ty),
            lerp(lerp(a[1], b[1], tx), lerp(c[1], d[1], tx), ty),
        ]
    }

    fn sample(&self, x: f32, y: f32) -> [u8; 4] {
        let maxx = (self.width - 1) as f32;
        let maxy = (self.height - 1) as f32;
        let (x, y) = (x.clamp(0.0, maxx), y.clamp(0.0, maxy));
        let (ix, iy) = (x.floor() as u32, y.floor() as u32);
        let (tx, ty) = (x - ix as f32, y - iy as f32);
        let w = self.width;
        let px = |px: u32, py: u32| -> [f32; 4] {
            let px = px.min(w - 1);
            let py = py.min(self.height - 1);
            let i = (py as usize * w as usize + px as usize) * 4;
            match self
                .original
                .get(i..i + 4)
                .and_then(|p| <[u8; 4]>::try_from(p).ok())
            {
                Some(p) => p.map(f32::from),
                None => [0.0; 4],
            }
        };
        let (a, b, c, d) = (
            px(ix, iy),
            px(ix + 1, iy),
            px(ix, iy + 1),
            px(ix + 1, iy + 1),
        );
        let mut out = [0u8; 4];
        for (k, o) in out.iter_mut().enumerate() {
            let get = |p: &[f32; 4]| p.get(k).copied().unwrap_or(0.0);
            let top = get(&a) + (get(&b) - get(&a)) * tx;
            let bottom = get(&c) + (get(&d) - get(&c)) * tx;
            *o = (top + (bottom - top) * ty).round().clamp(0.0, 255.0) as u8;
        }
        out
    }

    fn render(&mut self, r: PixelRect) {
        let w = self.width as usize;
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let d = self.field_at(x as f32, y as f32);
                let p = if d[0].abs() < 1e-3 && d[1].abs() < 1e-3 {
                    let i = (y as usize * w + x as usize) * 4;
                    match self
                        .original
                        .get(i..i + 4)
                        .and_then(|p| <[u8; 4]>::try_from(p).ok())
                    {
                        Some(p) => p,
                        None => continue,
                    }
                } else {
                    self.sample(x as f32 - d[0], y as f32 - d[1])
                };
                let i = (y as usize * w + x as usize) * 4;
                if let Some(o) = self.out.get_mut(i..i + 4) {
                    o.copy_from_slice(&p);
                }
            }
        }
    }
}

/// A whole-layer warp: a mesh of points pulled into a new shape, or pins
/// that move part of the picture while the rest bends to follow.
#[derive(Clone, Debug, PartialEq)]
pub enum Warp {
    /// A `cols` by `rows` grid of points over the box `x0, y0` to `x1, y1`,
    /// row by row, each where it has been dragged to. The picture between
    /// them follows smoothly; outside the box it fades back to unmoved.
    Mesh {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        cols: u32,
        rows: u32,
        points: Vec<[f32; 2]>,
    },
    /// Pins put on the picture at `from` and dragged to `to`. Pins that
    /// stay put hold their part of the picture still.
    Pins {
        from: Vec<[f32; 2]>,
        to: Vec<[f32; 2]>,
    },
}

fn catmull(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    0.5 * (2.0 * p1
        + (p2 - p0) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t2 * t)
}

impl Warp {
    /// Where the point `s` of the picture goes.
    pub fn map(&self, s: [f32; 2]) -> [f32; 2] {
        match self {
            Warp::Mesh {
                x0,
                y0,
                x1,
                y1,
                cols,
                rows,
                points,
            } => {
                let (cols, rows) = (*cols as usize, *rows as usize);
                if cols < 2 || rows < 2 || points.len() != cols * rows || x1 <= x0 || y1 <= y0 {
                    return s;
                }
                let home = |c: usize, r: usize| {
                    [
                        x0 + (x1 - x0) * c as f32 / (cols - 1) as f32,
                        y0 + (y1 - y0) * r as f32 / (rows - 1) as f32,
                    ]
                };
                let disp = |c: isize, r: isize| -> [f32; 2] {
                    let c = c.clamp(0, cols as isize - 1) as usize;
                    let r = r.clamp(0, rows as isize - 1) as usize;
                    let h = home(c, r);
                    let p = points.get(r * cols + c).copied().unwrap_or(h);
                    [p[0] - h[0], p[1] - h[1]]
                };
                let u = ((s[0] - x0) / (x1 - x0)).clamp(0.0, 1.0) * (cols - 1) as f32;
                let v = ((s[1] - y0) / (y1 - y0)).clamp(0.0, 1.0) * (rows - 1) as f32;
                let (ci, ri) = (
                    (u.floor() as isize).min(cols as isize - 2),
                    (v.floor() as isize).min(rows as isize - 2),
                );
                let (tu, tv) = (u - ci as f32, v - ri as f32);
                let mut d = [0f32; 2];
                for (k, dk) in d.iter_mut().enumerate() {
                    let row = |r: isize| {
                        let g = |c: isize| disp(c, r).get(k).copied().unwrap_or(0.0);
                        catmull(g(ci - 1), g(ci), g(ci + 1), g(ci + 2), tu)
                    };
                    *dk = catmull(row(ri - 1), row(ri), row(ri + 1), row(ri + 2), tv);
                }
                // Past the box, fade out over a quarter of its size.
                let fade = (x1 - x0).max(y1 - y0) * 0.25;
                let out = (x0 - s[0])
                    .max(s[0] - x1)
                    .max(y0 - s[1])
                    .max(s[1] - y1)
                    .max(0.0);
                let k = if fade > 0.0 {
                    (1.0 - out / fade).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let k = k * k * (3.0 - 2.0 * k);
                [s[0] + d[0] * k, s[1] + d[1] * k]
            }
            Warp::Pins { from, to } => pins_map(from, to, s),
        }
    }
}

/// Moving-least-squares similarity warp (Schaefer, McPhail and Warren,
/// 2006): each point follows the pins near it most, turning and scaling as
/// they do.
fn pins_map(from: &[[f32; 2]], to: &[[f32; 2]], v: [f32; 2]) -> [f32; 2] {
    let n = from.len().min(to.len());
    if n == 0 {
        return v;
    }
    if let ([p], [q]) = (from, to) {
        return [v[0] + q[0] - p[0], v[1] + q[1] - p[1]];
    }
    let mut w = Vec::with_capacity(n);
    for (p, q) in from.iter().zip(to).take(n) {
        let d2 = (p[0] - v[0]).powi(2) + (p[1] - v[1]).powi(2);
        if d2 < 1e-6 {
            return *q;
        }
        w.push(1.0 / d2);
    }
    let sw: f32 = w.iter().sum();
    let mut ps = [0f32; 2];
    let mut qs = [0f32; 2];
    for ((p, q), wi) in from.iter().zip(to).zip(&w) {
        ps = [ps[0] + p[0] * wi, ps[1] + p[1] * wi];
        qs = [qs[0] + q[0] * wi, qs[1] + q[1] * wi];
    }
    ps = [ps[0] / sw, ps[1] / sw];
    qs = [qs[0] / sw, qs[1] / sw];
    let (mut a, mut b, mut mu) = (0f32, 0f32, 0f32);
    for ((p, q), wi) in from.iter().zip(to).zip(&w) {
        let ph = [p[0] - ps[0], p[1] - ps[1]];
        let qh = [q[0] - qs[0], q[1] - qs[1]];
        a += wi * (ph[0] * qh[0] + ph[1] * qh[1]);
        b += wi * (ph[0] * qh[1] - ph[1] * qh[0]);
        mu += wi * (ph[0] * ph[0] + ph[1] * ph[1]);
    }
    if mu < 1e-9 {
        return [v[0] + qs[0] - ps[0], v[1] + qs[1] - ps[1]];
    }
    // Rigid: keep the turn, drop the scaling, so the paint doesn't swell.
    let len = a.hypot(b).max(1e-9);
    let (c, sn) = (a / len, b / len);
    let d = [v[0] - ps[0], v[1] - ps[1]];
    [qs[0] + c * d[0] - sn * d[1], qs[1] + sn * d[0] + c * d[1]]
}

impl Liquify {
    /// Replaces the whole warp with `warp`, measured from the picture as it
    /// was when the liquify started, and redraws everything.
    pub fn set_warp(&mut self, warp: &Warp) -> PixelRect {
        let s = STEP as f32;
        let gw = self.gw;
        for gy in 0..self.gh {
            for gx in 0..gw {
                let p = [gx as f32 * s, gy as f32 * s];
                // The point that lands here: solve map(q) = p a few times.
                let mut q = p;
                for _ in 0..4 {
                    let m = warp.map(q);
                    q = [q[0] + (p[0] - m[0]), q[1] + (p[1] - m[1])];
                }
                if let Some(f) = self.field.get_mut((gy * gw + gx) as usize) {
                    *f = [p[0] - q[0], p[1] - q[1]];
                }
            }
        }
        let all = PixelRect {
            x0: 0,
            y0: 0,
            x1: self.width,
            y1: self.height,
        };
        self.render(all);
        self.changed = true;
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 64 by 64 picture with an 8 px black square at (28, 28).
    fn square() -> Liquify {
        let mut img = vec![0u8; 64 * 64 * 4];
        for y in 28..36 {
            for x in 28..36 {
                let i = (y * 64 + x) * 4;
                img[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        Liquify::new(64, 64, img).unwrap()
    }

    fn alpha(l: &Liquify, x: usize, y: usize) -> u8 {
        l.image()[(y * 64 + x) * 4 + 3]
    }

    #[test]
    fn push_moves_paint_with_the_brush() {
        let mut l = square();
        assert!(!l.is_changed());
        let r = l
            .apply(36.0, 32.0, 6.0, 0.0, 16.0, 1.0, LiquifyMode::Push)
            .unwrap();
        assert!(r.x0 <= 28 && r.x1 >= 40);
        assert!(l.is_changed());
        // Paint now reaches further right than it did.
        assert!(
            alpha(&l, 38, 32) > 100,
            "pushed right: {}",
            alpha(&l, 38, 32)
        );
        // The original is untouched.
        assert_eq!(l.original()[(32 * 64 + 38) * 4 + 3], 0);
        // Far away nothing changed.
        assert_eq!(alpha(&l, 2, 2), 0);
    }

    #[test]
    fn expand_swells_and_restore_brings_it_back() {
        let mut l = square();
        for _ in 0..8 {
            l.apply(32.0, 32.0, 0.0, 0.0, 14.0, 1.0, LiquifyMode::Expand);
        }
        assert!(alpha(&l, 37, 32) > 100, "swelled: {}", alpha(&l, 37, 32));
        for _ in 0..80 {
            l.apply(32.0, 32.0, 0.0, 0.0, 20.0, 1.0, LiquifyMode::Restore);
        }
        assert_eq!(l.image(), l.original(), "restored");
    }

    #[test]
    fn pinch_and_twirl_change_the_picture_and_bad_input_does_not() {
        let mut l = square();
        assert!(
            l.apply(f32::NAN, 0.0, 0.0, 0.0, 10.0, 1.0, LiquifyMode::Push)
                .is_none()
        );
        assert!(
            l.apply(30.0, 30.0, 0.0, 0.0, 0.5, 1.0, LiquifyMode::Push)
                .is_none()
        );
        assert!(
            l.apply(500.0, 500.0, 0.0, 0.0, 10.0, 1.0, LiquifyMode::Push)
                .is_none()
        );
        assert!(!l.is_changed());
        let before = l.image().to_vec();
        l.apply(34.0, 34.0, 0.0, 0.0, 12.0, 1.0, LiquifyMode::TwirlRight);
        assert_ne!(l.image(), &before[..]);
        let mut p = square();
        for _ in 0..8 {
            p.apply(32.0, 32.0, 0.0, 0.0, 14.0, 1.0, LiquifyMode::Pinch);
        }
        // The square shrinks: its corner pixel is now thinner.
        assert!(alpha(&p, 28, 28) < 200, "pinched: {}", alpha(&p, 28, 28));
        assert!(Liquify::new(4, 4, vec![0; 3]).is_none());
        assert_eq!(LiquifyMode::from_number(4), LiquifyMode::Expand);
        assert_eq!(LiquifyMode::from_number(99), LiquifyMode::Push);
    }

    #[test]
    fn pins_and_meshes_move_the_paint_where_they_are_dragged() {
        // A 64x64 picture with a dot at (16, 32).
        let mut img = vec![0u8; 64 * 64 * 4];
        for y in 30..34 {
            for x in 14..18 {
                img[(y * 64 + x) * 4 + 3] = 255;
            }
        }
        let alpha = |l: &Liquify, x: usize, y: usize| l.image()[(y * 64 + x) * 4 + 3];
        let mut l = Liquify::new(64, 64, img.clone()).unwrap();
        // One pin dragged 20 to the right moves everything.
        l.set_warp(&Warp::Pins {
            from: vec![[16.0, 32.0]],
            to: vec![[36.0, 32.0]],
        });
        assert!(alpha(&l, 36, 32) > 200);
        assert_eq!(alpha(&l, 16, 32), 0);
        // A pin held still on the right keeps the right side while the
        // dragged pin moves the left.
        l.set_warp(&Warp::Pins {
            from: vec![[16.0, 32.0], [56.0, 32.0]],
            to: vec![[16.0, 20.0], [56.0, 32.0]],
        });
        assert!(alpha(&l, 16, 20) > 200, "dot followed its pin");
        assert_eq!(
            l.set_warp(&Warp::Pins {
                from: vec![],
                to: vec![]
            })
            .x1,
            64
        );
        assert!(alpha(&l, 16, 32) > 200, "no pins: back as it was");
        // A 2x2 mesh over the picture with every point moved down 8.
        let pts = vec![[0.0, 8.0], [64.0, 8.0], [0.0, 72.0], [64.0, 72.0]];
        l.set_warp(&Warp::Mesh {
            x0: 0.0,
            y0: 0.0,
            x1: 64.0,
            y1: 64.0,
            cols: 2,
            rows: 2,
            points: pts,
        });
        assert!(alpha(&l, 16, 40) > 200);
    }
}
