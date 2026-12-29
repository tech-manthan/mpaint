//! Wet paint: watercolour that keeps moving after it is put down. Each dab
//! leaves water and pigment on the paper; while the paper is wet the
//! pigment spreads into wet areas next to it, runs out to the drying edges
//! (so they come out darker) and settles into the paper grain, and the
//! water dries away over a few seconds.
//!
//! It runs on the CPU over a window round the wet area, at half size on
//! big canvases, on top of a copy of the layer, like [`crate::Liquify`].

use crate::{Dab, PixelRect, grain};

/// Water left that counts as dry.
const DRY: f32 = 0.004;

/// The painting in progress on one layer.
pub struct WetPaint {
    width: u32,
    height: u32,
    /// Canvas pixels per simulation cell along each side (1 or 2).
    cell: u32,
    base: Vec<u8>,
    image: Vec<u8>,
    /// The simulated area, in cells: x0, y0, width, height.
    win: (u32, u32, u32, u32),
    water: Vec<f32>,
    /// Pigment still moving in the water, premultiplied amounts.
    moving: Vec<[f32; 4]>,
    /// Pigment settled into the paper.
    settled: Vec<[f32; 4]>,
    /// Cells changed since the image was last brought up to date.
    dirty: Option<(u32, u32, u32, u32)>,
    changed: bool,
    /// How fast it dries: 1 is normal, 2 twice as fast.
    pub drying: f32,
    /// How much paper grain shows where the pigment settles, 0 to 1.
    pub granulation: f32,
}

impl WetPaint {
    /// Starts on a `width` by `height` premultiplied RGBA8 layer. `None` if
    /// the picture is the wrong size.
    pub fn new(width: u32, height: u32, base: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 || base.len() != width as usize * height as usize * 4 {
            return None;
        }
        let cell = if width.max(height) > 1500 { 2 } else { 1 };
        Some(Self {
            width,
            height,
            cell,
            image: base.clone(),
            base,
            win: (0, 0, 0, 0),
            water: Vec::new(),
            moving: Vec::new(),
            settled: Vec::new(),
            dirty: None,
            changed: false,
            drying: 1.0,
            granulation: 0.35,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The layer as it now looks, premultiplied RGBA8.
    pub fn image(&self) -> &[u8] {
        &self.image
    }

    /// The layer as it was before the paint.
    pub fn original(&self) -> &[u8] {
        &self.base
    }

    /// Whether any paint went down.
    pub fn is_changed(&self) -> bool {
        self.changed
    }

    /// Whether any water is left on the paper.
    pub fn is_wet(&self) -> bool {
        self.water.iter().any(|&w| w > DRY)
    }

    fn cells(&self) -> (u32, u32) {
        (
            self.width.div_ceil(self.cell),
            self.height.div_ceil(self.cell),
        )
    }

    /// Makes the window cover cells x0..x1, y0..y1 (plus a margin), keeping
    /// what is in it.
    fn cover(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
        let (cw, ch) = self.cells();
        let (wx, wy, ww, wh) = self.win;
        if ww > 0 && x0 >= wx && y0 >= wy && x1 <= wx + ww && y1 <= wy + wh {
            return;
        }
        let m = 24;
        let (nx0, ny0, nx1, ny1) = if ww == 0 {
            (
                x0.saturating_sub(m),
                y0.saturating_sub(m),
                (x1 + m).min(cw),
                (y1 + m).min(ch),
            )
        } else {
            (
                x0.min(wx).saturating_sub(m),
                y0.min(wy).saturating_sub(m),
                (x1.max(wx + ww) + m).min(cw),
                (y1.max(wy + wh) + m).min(ch),
            )
        };
        let (nw, nh) = (nx1 - nx0, ny1 - ny0);
        let n = nw as usize * nh as usize;
        let mut water = vec![0.0; n];
        let mut moving = vec![[0.0; 4]; n];
        let mut settled = vec![[0.0; 4]; n];
        for y in 0..wh {
            for x in 0..ww {
                let from = (y * ww + x) as usize;
                let to = ((y + wy - ny0) * nw + (x + wx - nx0)) as usize;
                if let (Some(w), Some(m), Some(s)) = (
                    self.water.get(from),
                    self.moving.get(from),
                    self.settled.get(from),
                ) && let (Some(tw), Some(tm), Some(ts)) =
                    (water.get_mut(to), moving.get_mut(to), settled.get_mut(to))
                {
                    *tw = *w;
                    *tm = *m;
                    *ts = *s;
                }
            }
        }
        self.win = (nx0, ny0, nw, nh);
        self.water = water;
        self.moving = moving;
        self.settled = settled;
    }

    fn mark(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
        self.dirty = Some(match self.dirty {
            None => (x0, y0, x1, y1),
            Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
        });
    }

    /// Puts down water and pigment for each dab. `wetness` (0 to 1) is how
    /// much water the brush carries.
    pub fn paint(&mut self, dabs: &[Dab], wetness: f32) {
        let wetness = if wetness.is_finite() {
            wetness.clamp(0.05, 1.0)
        } else {
            0.7
        };
        let (cw, ch) = self.cells();
        let s = self.cell as f32;
        for d in dabs {
            if !(d.x.is_finite() && d.y.is_finite() && d.radius.is_finite()) {
                continue;
            }
            let r = d.radius + 1.0;
            let x0 = ((d.x - r) / s).floor().max(0.0) as u32;
            let y0 = ((d.y - r) / s).floor().max(0.0) as u32;
            let x1 = (((d.x + r) / s).ceil().max(0.0) as u32).min(cw);
            let y1 = (((d.y + r) / s).ceil().max(0.0) as u32).min(ch);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            self.cover(x0, y0, x1, y1);
            let (wx, wy, ww, _) = self.win;
            let alpha = d.color[3];
            for cy in y0..y1 {
                for cx in x0..x1 {
                    let px = (cx as f32 + 0.5) * s;
                    let py = (cy as f32 + 0.5) * s;
                    let cov = d.coverage_at(px, py);
                    if cov <= 0.0 {
                        continue;
                    }
                    let i = ((cy - wy) * ww + (cx - wx)) as usize;
                    // Water and pigment go down with a firm edge, as from a
                    // loaded brush.
                    let t = ((cov - 0.08) / 0.3).clamp(0.0, 1.0);
                    let firm = t * t * (3.0 - 2.0 * t);
                    if let Some(w) = self.water.get_mut(i) {
                        *w = w.max(firm * wetness * (0.5 + 0.5 * alpha.sqrt().min(1.0)));
                    }
                    if let Some(p) = self.moving.get_mut(i) {
                        // The brush brings the wet paint up to its own
                        // strength rather than piling it up, so a stroke
                        // is even, not darkest down its middle.
                        // Over paint that is still wet the two mix.
                        let target = d.color.map(|v| v * 3.5);
                        let f = firm * 0.22;
                        for (c, v) in p.iter_mut().zip(target) {
                            *c += (v - *c) * f;
                        }
                    }
                }
            }
            self.mark(x0, y0, x1, y1);
            self.changed = true;
        }
    }

    /// Lets the paint move and dry for `seconds`. Returns the canvas
    /// pixels that changed, if any.
    pub fn step(&mut self, seconds: f32) -> Option<PixelRect> {
        let (wx, wy, ww, wh) = self.win;
        if ww < 3 || wh < 3 || !self.is_wet() {
            return self.flush();
        }
        let dt = if seconds.is_finite() {
            seconds.clamp(0.0, 0.1)
        } else {
            0.033
        };
        let substeps = 2;
        let h = dt / substeps as f32;
        let (w, hgt) = (ww as usize, wh as usize);
        let at = |x: usize, y: usize| y * w + x;
        let mut x0 = u32::MAX;
        let mut y0 = u32::MAX;
        let mut x1 = 0;
        let mut y1 = 0;
        for _ in 0..substeps {
            let water = self.water.clone();
            let moving = self.moving.clone();
            for y in 1..hgt - 1 {
                for x in 1..w - 1 {
                    let i = at(x, y);
                    let wi = water.get(i).copied().unwrap_or(0.0);
                    if wi <= DRY {
                        continue;
                    }
                    let n = [at(x - 1, y), at(x + 1, y), at(x, y - 1), at(x, y + 1)];
                    let wn = n.map(|j| water.get(j).copied().unwrap_or(0.0));
                    let pi = moving.get(i).copied().unwrap_or([0.0; 4]);
                    let mut dp = [0.0f32; 4];
                    let mut dw = 0.0;
                    let mut dry_sides = 0;
                    for (k, &j) in n.iter().enumerate() {
                        let wj = wn.get(k).copied().unwrap_or(0.0);
                        let pj = moving.get(j).copied().unwrap_or([0.0; 4]);
                        if wj <= DRY {
                            dry_sides += 1;
                        }
                        // Pigment spreads between wet cells.
                        let gate = wi.min(wj).max(0.0);
                        let spread = 0.7 * h * gate;
                        // It runs towards thinner water, so drying edges darken.
                        let pull_out = 14.0 * h * (wi - wj).max(0.0) * (wj > DRY) as u8 as f32;
                        let pull_in = 14.0 * h * (wj - wi).max(0.0) * (wi > DRY) as u8 as f32;
                        for c in 0..4 {
                            let (a, b) = (
                                pi.get(c).copied().unwrap_or(0.0),
                                pj.get(c).copied().unwrap_or(0.0),
                            );
                            if let Some(v) = dp.get_mut(c) {
                                *v += spread * (b - a) - pull_out * a + pull_in * b;
                            }
                        }
                        // Water levels out, and creeps a little onto dry paper.
                        let creep = if wj <= DRY { 0.0 } else { 1.0 };
                        dw += 1.0 * h * creep * (wj - wi);
                    }
                    if let Some(p) = self.moving.get_mut(i) {
                        for (c, d) in p.iter_mut().zip(dp) {
                            *c = (*c + d).max(0.0);
                        }
                    }
                    // Edges dry fastest.
                    let evap = 0.3 * self.drying * h * (1.0 + 2.5 * dry_sides as f32);
                    if let Some(wv) = self.water.get_mut(i) {
                        *wv = (*wv + dw - evap).max(0.0);
                    }
                    // Very wet paint creeps a little onto dry paper next door.
                    if wi > 0.6 {
                        for (k, &j) in n.iter().enumerate() {
                            if wn.get(k).copied().unwrap_or(0.0) <= DRY
                                && let Some(wv) = self.water.get_mut(j)
                            {
                                *wv += 0.02 * h * (wi - 0.6);
                            }
                        }
                    }
                }
            }
            // Pigment settles, faster as the water thins, and into the grain.
            let s = self.cell as f32;
            for y in 0..hgt {
                for x in 0..w {
                    let i = at(x, y);
                    let wi = self.water.get(i).copied().unwrap_or(0.0);
                    let Some(p) = self.moving.get(i).copied() else {
                        continue;
                    };
                    if p[3] <= 1e-5 && p.iter().all(|&v| v <= 1e-5) {
                        continue;
                    }
                    let rate = if wi <= DRY {
                        1.0
                    } else {
                        let g = grain::grain_at(
                            (x as f32 + wx as f32) * s,
                            (y as f32 + wy as f32) * s,
                            2.0,
                        );
                        let into_grain = 1.0 + self.granulation * 6.0 * (1.0 - g);
                        (h * into_grain * (0.05 + 3.0 * (1.0 - wi).powi(4))).min(1.0)
                    };
                    if let (Some(m), Some(st)) = (self.moving.get_mut(i), self.settled.get_mut(i)) {
                        for c in 0..4 {
                            if let (Some(mv), Some(sv)) = (m.get_mut(c), st.get_mut(c)) {
                                let d = *mv * rate;
                                *mv -= d;
                                *sv += d;
                            }
                        }
                    }
                    let (cx, cy) = (x as u32 + wx, y as u32 + wy);
                    x0 = x0.min(cx);
                    y0 = y0.min(cy);
                    x1 = x1.max(cx + 1);
                    y1 = y1.max(cy + 1);
                }
            }
        }
        if x0 < x1 {
            self.mark(x0, y0, x1, y1);
        }
        self.flush()
    }

    /// Dries everything at once.
    pub fn dry(&mut self) -> Option<PixelRect> {
        self.water.fill(0.0);
        for (m, s) in self.moving.iter_mut().zip(self.settled.iter_mut()) {
            for (a, b) in m.iter_mut().zip(s.iter_mut()) {
                *b += *a;
                *a = 0.0;
            }
        }
        let (wx, wy, ww, wh) = self.win;
        if ww > 0 {
            self.mark(wx, wy, wx + ww, wy + wh);
        }
        self.flush()
    }

    /// Brings the image up to date where it changed; returns that area in
    /// canvas pixels.
    fn flush(&mut self) -> Option<PixelRect> {
        let (cx0, cy0, cx1, cy1) = self.dirty.take()?;
        let s = self.cell;
        let px0 = (cx0 * s).saturating_sub(s);
        let py0 = (cy0 * s).saturating_sub(s);
        let px1 = ((cx1 + 1) * s).min(self.width);
        let py1 = ((cy1 + 1) * s).min(self.height);
        let (wx, wy, ww, wh) = self.win;
        let sample = |x: f32, y: f32| -> [f32; 4] {
            // Bilinear between cell centres, so half-size cells blend smoothly.
            let fx = x / s as f32 - 0.5 - wx as f32;
            let fy = y / s as f32 - 0.5 - wy as f32;
            let ix = fx.floor();
            let iy = fy.floor();
            let (tx, ty) = (fx - ix, fy - iy);
            let mut out = [0.0; 4];
            for (dx, dy, k) in [
                (0, 0, (1.0 - tx) * (1.0 - ty)),
                (1, 0, tx * (1.0 - ty)),
                (0, 1, (1.0 - tx) * ty),
                (1, 1, tx * ty),
            ] {
                let (gx, gy) = (ix as i64 + dx, iy as i64 + dy);
                if gx < 0 || gy < 0 || gx >= i64::from(ww) || gy >= i64::from(wh) {
                    continue;
                }
                let i = (gy as usize) * ww as usize + gx as usize;
                let (m, st) = (
                    self.moving.get(i).copied().unwrap_or([0.0; 4]),
                    self.settled.get(i).copied().unwrap_or([0.0; 4]),
                );
                for c in 0..4 {
                    if let (Some(o), Some(a), Some(b)) = (out.get_mut(c), m.get(c), st.get(c)) {
                        *o += k * (a * 0.85 + b);
                    }
                }
            }
            out
        };
        for y in py0..py1 {
            for x in px0..px1 {
                let p = sample(x as f32 + 0.5, y as f32 + 0.5);
                let amount = p[3];
                let i = ((y * self.width + x) * 4) as usize;
                let (Some(base), Some(dst)) = (self.base.get(i..i + 4), self.image.get(i..i + 4))
                else {
                    continue;
                };
                let _ = dst;
                // Thin washes stay see-through; heavy pigment saturates softly.
                let a = 1.0 - (-1.6 * amount).exp();
                let scale = if amount > 1e-6 { a / amount } else { 0.0 };
                let src = [p[0] * scale, p[1] * scale, p[2] * scale, a];
                let mut px = [0u8; 4];
                for c in 0..4 {
                    let b = f32::from(base.get(c).copied().unwrap_or(0)) / 255.0;
                    let v = src.get(c).copied().unwrap_or(0.0).min(1.0) + b * (1.0 - a);
                    if let Some(o) = px.get_mut(c) {
                        *o = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                }
                if let Some(dst) = self.image.get_mut(i..i + 4) {
                    dst.copy_from_slice(&px);
                }
            }
        }
        Some(PixelRect {
            x0: px0,
            y0: py0,
            x1: px1,
            y1: py1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dab(x: f32, y: f32, r: f32, color: [f32; 4]) -> Dab {
        Dab {
            x,
            y,
            radius: r,
            hardness: 0.6,
            color,
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        }
    }

    fn px(w: &WetPaint, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w.width() + x) * 4) as usize;
        w.image()[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn paint_spreads_darkens_at_the_edge_and_dries() {
        let (w, h) = (200, 120);
        let mut wet = WetPaint::new(w, h, vec![0; (w * h * 4) as usize]).unwrap();
        let blue = [0.02, 0.04, 0.12, 0.12];
        let dabs: Vec<Dab> = (0..30)
            .map(|i| dab(40.0 + i as f32 * 4.0, 60.0, 14.0, blue))
            .collect();
        wet.paint(&dabs, 0.9);
        assert!(wet.is_wet() && wet.is_changed());
        let first = wet.step(0.033);
        assert!(first.is_some());
        let mut steps = 0;
        while wet.is_wet() && steps < 600 {
            wet.step(0.05);
            steps += 1;
        }
        assert!(!wet.is_wet(), "dries in time ({steps} steps)");
        assert!(steps > 20, "but not at once ({steps} steps)");
        wet.dry();
        // Paint where the stroke went, with a darker line along its edge
        // than just inside it, as dried watercolour has.
        let profile: Vec<u8> = (40..80).map(|y| px(&wet, 100, y)[3]).collect();
        let middle = px(&wet, 100, 60)[3];
        assert!(middle > 20, "middle {middle}");
        let first = profile.iter().position(|&a| a > 0).unwrap();
        let edge = &profile[first..first + 4];
        assert!(
            edge.windows(2).any(|p| p[0] > p[1]),
            "darker edge {profile:?}"
        );
        assert_eq!(px(&wet, 100, 110)[3], 0, "far away stays clean");
        // Colour stays blue.
        let p = px(&wet, 100, 60);
        assert!(p[2] > p[0] && p[2] > p[1]);
    }

    #[test]
    fn wet_into_wet_mixes_and_big_canvases_use_half_cells() {
        let (w, h) = (2000, 100);
        let mut wet = WetPaint::new(w, h, vec![255; (w * h * 4) as usize]).unwrap();
        assert_eq!(wet.cell, 2);
        wet.paint(&[dab(50.0, 50.0, 20.0, [0.6, 0.0, 0.0, 0.6])], 1.0);
        wet.paint(&[dab(80.0, 50.0, 20.0, [0.0, 0.0, 0.6, 0.6])], 1.0);
        for _ in 0..20 {
            wet.step(0.05);
        }
        wet.dry();
        // Between them both colours show.
        let p = px(&wet, 65, 50);
        assert!(p[0] < 255 && p[1] < 230, "{p:?}");
        assert!(WetPaint::new(10, 10, vec![0; 3]).is_none());
        // Bad dabs are ignored.
        wet.paint(&[dab(f32::NAN, 1.0, 5.0, [1.0; 4])], 1.0);
    }
}

#[cfg(test)]
mod picture {
    use super::*;

    /// Writes a PPM of some wet strokes for a look (MPAINT_WET_OUT).
    #[test]
    #[ignore]
    fn wet_picture() {
        let Ok(out) = std::env::var("MPAINT_WET_OUT") else {
            return;
        };
        let (w, h) = (600, 300);
        let mut wet = WetPaint::new(w, h, vec![0; (w * h * 4) as usize]).unwrap();
        let mk = |x: f32, y: f32, r: f32, c: [f32; 4]| Dab {
            x,
            y,
            radius: r,
            hardness: 0.5,
            color: c,
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        };
        let stroke = |y0: f32, amp: f32, c: [f32; 4]| -> Vec<Dab> {
            (0..120)
                .map(|i| {
                    let t = i as f32 / 120.0;
                    mk(
                        60.0 + 480.0 * t,
                        y0 + amp * (t * std::f32::consts::TAU).sin(),
                        22.0,
                        c,
                    )
                })
                .collect()
        };
        wet.paint(&stroke(90.0, 30.0, [0.02, 0.05, 0.14, 0.14]), 0.9);
        for _ in 0..10 {
            wet.step(0.033);
        }
        wet.paint(&stroke(140.0, -30.0, [0.14, 0.03, 0.02, 0.14]), 0.9);
        for _ in 0..200 {
            wet.step(0.033);
        }
        wet.paint(&stroke(220.0, 10.0, [0.05, 0.10, 0.02, 0.12]), 0.6);
        while wet.is_wet() {
            wet.step(0.033);
        }
        wet.dry();
        let mut ppm = format!("P6 {w} {h} 255\n").into_bytes();
        for p in wet.image().chunks(4) {
            let a = f32::from(p[3]) / 255.0;
            for v in &p[..3] {
                ppm.push((f32::from(*v) + 255.0 * (1.0 - a)).min(255.0) as u8);
            }
        }
        std::fs::write(out, ppm).unwrap();
    }
}
