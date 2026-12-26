//! Selections: a mask with one byte per canvas pixel (255 = fully selected)
//! that limits painting, erasing, smudging, filling and clearing.
//!
//! A lasso is drawn with soft edges: each pixel gets the share of it that
//! lies inside the outline, measured on four lines per pixel with exact
//! widths along each line, using the even-odd rule.

/// How many lines per pixel the lasso is measured on.
const SUB: usize = 4;

/// A selection mask the size of the canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    width: u32,
    height: u32,
    mask: Vec<u8>,
}

/// How a new selection meets the one already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombineMode {
    Replace,
    Add,
    Subtract,
}

/// Pixel bounds of a selection: `x0..x1`, `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionBounds {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

impl Selection {
    /// Everything selected.
    pub fn all(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            mask: vec![255; width as usize * height as usize],
        }
    }

    /// Nothing selected.
    pub fn none(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            mask: vec![0; width as usize * height as usize],
        }
    }

    /// From a mask of `width * height` bytes; `None` if the size is wrong.
    pub fn from_mask(width: u32, height: u32, mask: Vec<u8>) -> Option<Self> {
        (mask.len() == width as usize * height as usize).then_some(Self {
            width,
            height,
            mask,
        })
    }

    /// The area inside a closed outline given in canvas pixels. Points that
    /// are not finite are skipped; fewer than three points select nothing.
    pub fn lasso(width: u32, height: u32, points: &[[f32; 2]]) -> Self {
        let mut sel = Self::none(width, height);
        let pts: Vec<[f32; 2]> = points
            .iter()
            .copied()
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .collect();
        if pts.len() < 3 || width == 0 || height == 0 {
            return sel;
        }
        let edges: Vec<([f32; 2], [f32; 2])> = pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(a, b)| (*a, *b))
            .filter(|(a, b)| a[1] != b[1])
            .collect();
        let ymin = pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        let ymax = pts.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
        let row0 = ymin.floor().max(0.0) as u32;
        let row1 = (ymax.ceil().max(0.0) as u32).min(height);
        let w = width as usize;
        let mut acc = vec![0f32; w];
        let mut xs: Vec<f32> = Vec::new();
        for row in row0..row1 {
            acc.iter_mut().for_each(|a| *a = 0.0);
            for s in 0..SUB {
                let y = row as f32 + (s as f32 + 0.5) / SUB as f32;
                xs.clear();
                for (a, b) in &edges {
                    let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
                    // Half-open in y so a shared vertex counts once.
                    if y >= lo[1] && y < hi[1] {
                        let t = (y - lo[1]) / (hi[1] - lo[1]);
                        xs.push(lo[0] + t * (hi[0] - lo[0]));
                    }
                }
                xs.sort_by(f32::total_cmp);
                for pair in xs.chunks(2) {
                    let [xa, xb] = pair else { continue };
                    let xa = xa.clamp(0.0, width as f32);
                    let xb = xb.clamp(0.0, width as f32);
                    if xb <= xa {
                        continue;
                    }
                    let first = xa.floor() as usize;
                    let last = (xb.ceil() as usize).min(w);
                    for px in first..last {
                        let l = (px as f32).max(xa);
                        let r = (px as f32 + 1.0).min(xb);
                        if let Some(v) = acc.get_mut(px) {
                            *v += (r - l).max(0.0) / SUB as f32;
                        }
                    }
                }
            }
            let start = row as usize * w;
            if let Some(out) = sel.mask.get_mut(start..start + w) {
                for (o, a) in out.iter_mut().zip(&acc) {
                    *o = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
        sel
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn mask(&self) -> &[u8] {
        &self.mask
    }

    /// The mask value at a pixel; 0 outside the canvas.
    pub fn at(&self, x: i64, y: i64) -> u8 {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return 0;
        }
        self.mask
            .get(y as usize * self.width as usize + x as usize)
            .copied()
            .unwrap_or(0)
    }

    /// How selected the pixel holding canvas point (`x`, `y`) is, 0 to 1.
    pub fn amount(&self, x: f32, y: f32) -> f32 {
        f32::from(self.at(x.floor() as i64, y.floor() as i64)) / 255.0
    }

    pub fn invert(&mut self) {
        self.mask.iter_mut().for_each(|v| *v = 255 - *v);
    }

    /// Adds `other` (the larger value wins). Sizes must match.
    pub fn add(&mut self, other: &Selection) {
        if self.same_size(other) {
            for (a, b) in self.mask.iter_mut().zip(&other.mask) {
                *a = (*a).max(*b);
            }
        }
    }

    /// Takes `other` away. Sizes must match.
    pub fn subtract(&mut self, other: &Selection) {
        if self.same_size(other) {
            for (a, b) in self.mask.iter_mut().zip(&other.mask) {
                *a = ((u16::from(*a) * u16::from(255 - *b) + 127) / 255) as u8;
            }
        }
    }

    /// Softens the edge over about `radius` pixels.
    pub fn feather(&mut self, radius: f32) {
        if !radius.is_finite() || radius < 0.5 {
            return;
        }
        let mut img: Vec<u8> = self.mask.iter().flat_map(|v| [*v; 4]).collect();
        crate::filter::gaussian(&mut img, self.width, self.height, radius.min(250.0));
        for (m, p) in self.mask.iter_mut().zip(img.as_chunks::<4>().0) {
            *m = p[3];
        }
    }

    /// Combines `other` in as `mode` says: replace, add or subtract.
    pub fn combine(
        current: Option<&Selection>,
        other: Selection,
        mode: CombineMode,
    ) -> Option<Selection> {
        match (mode, current) {
            (CombineMode::Add, Some(s)) => {
                let mut s = s.clone();
                s.add(&other);
                Some(s)
            }
            (CombineMode::Subtract, Some(s)) => {
                let mut s = s.clone();
                s.subtract(&other);
                Some(s)
            }
            (CombineMode::Subtract, None) => None,
            _ => Some(other),
        }
    }

    /// The selection's edges as closed outlines in canvas pixels, for
    /// drawing marching ants. Big selections are traced on a smaller copy
    /// (at most `max_side` pixels across), so outlines stay quick to make
    /// and draw; points are thinned to about one per traced pixel of turn.
    pub fn outlines(&self, max_side: u32) -> Vec<Vec<[f32; 2]>> {
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 {
            return Vec::new();
        }
        let step = (w.max(h)).div_ceil(max_side.max(16) as usize).max(1);
        let (gw, gh) = (w.div_ceil(step), h.div_ceil(step));
        // Inside where the average over each step x step block is at least half.
        let mut inside = vec![false; gw * gh];
        for (gy, row) in inside.chunks_mut(gw).enumerate() {
            for (gx, v) in row.iter_mut().enumerate() {
                let mut sum = 0u32;
                let mut n = 0u32;
                for y in gy * step..((gy + 1) * step).min(h) {
                    let a = y * w + gx * step;
                    let b = y * w + ((gx + 1) * step).min(w);
                    if let Some(r) = self.mask.get(a..b) {
                        sum += r.iter().map(|v| u32::from(*v)).sum::<u32>();
                        n += r.len() as u32;
                    }
                }
                *v = n > 0 && sum >= n * 128;
            }
        }
        let at = |x: i64, y: i64| -> bool {
            x >= 0
                && y >= 0
                && (x as usize) < gw
                && (y as usize) < gh
                && inside
                    .get(y as usize * gw + x as usize)
                    .copied()
                    .unwrap_or(false)
        };
        // Marching squares on corners at block centres, with a border of
        // outside around the grid so every outline closes. Points are kept
        // doubled, so cell edge middles are whole numbers.
        let mut segments: Vec<((i64, i64), (i64, i64))> = Vec::new();
        for y in -1..gh as i64 {
            for x in -1..gw as i64 {
                let case = (u8::from(at(x, y)) << 3)
                    | (u8::from(at(x + 1, y)) << 2)
                    | (u8::from(at(x + 1, y + 1)) << 1)
                    | u8::from(at(x, y + 1));
                let top = (2 * x + 1, 2 * y);
                let right = (2 * x + 2, 2 * y + 1);
                let bottom = (2 * x + 1, 2 * y + 2);
                let left = (2 * x, 2 * y + 1);
                let mut seg = |a, b| segments.push((a, b));
                match case {
                    1 | 14 => seg(left, bottom),
                    2 | 13 => seg(bottom, right),
                    3 | 12 => seg(left, right),
                    4 | 11 => seg(top, right),
                    6 | 9 => seg(top, bottom),
                    7 | 8 => seg(left, top),
                    5 => {
                        seg(left, top);
                        seg(bottom, right);
                    }
                    10 => {
                        seg(top, right);
                        seg(left, bottom);
                    }
                    _ => {}
                }
            }
        }
        // Join segments end to end into loops.
        let mut by_point: std::collections::HashMap<(i64, i64), Vec<usize>> =
            std::collections::HashMap::new();
        for (i, (a, b)) in segments.iter().enumerate() {
            by_point.entry(*a).or_default().push(i);
            by_point.entry(*b).or_default().push(i);
        }
        let mut used = vec![false; segments.len()];
        let scale = step as f32;
        let mut out = Vec::new();
        for start in 0..segments.len() {
            if used.get(start).copied().unwrap_or(true) {
                continue;
            }
            let Some(&(first, mut cur)) = segments.get(start) else {
                continue;
            };
            if let Some(u) = used.get_mut(start) {
                *u = true;
            }
            let mut pts = vec![first, cur];
            loop {
                let next = by_point.get(&cur).and_then(|ids| {
                    ids.iter()
                        .copied()
                        .find(|i| !used.get(*i).copied().unwrap_or(true))
                });
                let Some(i) = next else { break };
                if let Some(u) = used.get_mut(i) {
                    *u = true;
                }
                let Some(&(a, b)) = segments.get(i) else {
                    break;
                };
                cur = if a == cur { b } else { a };
                if cur == first {
                    break;
                }
                pts.push(cur);
            }
            if pts.len() < 3 {
                continue;
            }
            let pts: Vec<[f32; 2]> = pts
                .into_iter()
                .map(|(x, y)| {
                    [
                        ((x as f32 / 2.0 + 0.5) * scale).clamp(0.0, w as f32),
                        ((y as f32 / 2.0 + 0.5) * scale).clamp(0.0, h as f32),
                    ]
                })
                .collect();
            out.push(simplify(&pts, 0.6 * scale));
        }
        out
    }

    fn same_size(&self, other: &Selection) -> bool {
        self.width == other.width && self.height == other.height
    }

    pub fn is_empty(&self) -> bool {
        self.mask.iter().all(|v| *v == 0)
    }

    /// The smallest box holding every selected pixel, or `None` if nothing
    /// is selected.
    pub fn bounds(&self) -> Option<SelectionBounds> {
        let w = self.width as usize;
        if w == 0 {
            return None;
        }
        let mut b: Option<SelectionBounds> = None;
        for (y, row) in self.mask.chunks(w).enumerate() {
            let Some(first) = row.iter().position(|v| *v != 0) else {
                continue;
            };
            let last = row.iter().rposition(|v| *v != 0).unwrap_or(first);
            let (y, first, last) = (y as u32, first as u32, last as u32 + 1);
            b = Some(match b {
                None => SelectionBounds {
                    x0: first,
                    y0: y,
                    x1: last,
                    y1: y + 1,
                },
                Some(b) => SelectionBounds {
                    x0: b.x0.min(first),
                    y0: b.y0,
                    x1: b.x1.max(last),
                    y1: y + 1,
                },
            });
        }
        b
    }
}

/// Drops points that stay within `tolerance` of the line through their
/// neighbours (Douglas and Peucker), on a closed outline.
fn simplify(pts: &[[f32; 2]], tolerance: f32) -> Vec<[f32; 2]> {
    if pts.len() < 4 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    let last = pts.len() - 1;
    if let Some(k) = keep.first_mut() {
        *k = true;
    }
    // Split the loop at the point farthest from the start.
    let first = pts.first().copied().unwrap_or([0.0; 2]);
    let far = pts
        .iter()
        .enumerate()
        .max_by(|a, b| dist2(*a.1, first).total_cmp(&dist2(*b.1, first)))
        .map_or(last, |(i, _)| i);
    if let Some(k) = keep.get_mut(far) {
        *k = true;
    }
    let mut stack = vec![(0usize, far), (far, last)];
    if let Some(k) = keep.get_mut(last) {
        *k = true;
    }
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (Some(&pa), Some(&pb)) = (pts.get(a), pts.get(b)) else {
            continue;
        };
        let mut best = (0.0f32, a);
        for (i, p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let d = line_dist(*p, pa, pb);
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tolerance {
            if let Some(k) = keep.get_mut(best.1) {
                *k = true;
            }
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    pts.iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

fn line_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-6 {
        return dist2(p, a).sqrt();
    }
    ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / len
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_lasso_selects_its_inside() {
        let s = Selection::lasso(
            20,
            20,
            &[[4.0, 4.0], [12.0, 4.0], [12.0, 10.0], [4.0, 10.0]],
        );
        assert_eq!(s.at(5, 5), 255);
        assert_eq!(s.at(11, 9), 255);
        assert_eq!(s.at(3, 5), 0);
        assert_eq!(s.at(12, 5), 0);
        assert_eq!(s.at(5, 10), 0);
        let total: u32 = s.mask().iter().map(|v| u32::from(*v)).sum();
        assert_eq!(total, 8 * 6 * 255);
        assert_eq!(
            s.bounds(),
            Some(SelectionBounds {
                x0: 4,
                y0: 4,
                x1: 12,
                y1: 10
            })
        );
    }

    #[test]
    fn edges_are_soft_and_half_pixels_count_half() {
        let s = Selection::lasso(10, 10, &[[2.5, 2.0], [6.0, 2.0], [6.0, 6.0], [2.5, 6.0]]);
        assert_eq!(s.at(2, 3), 128);
        assert_eq!(s.at(3, 3), 255);
        // A triangle's slanted edge gives in-between values.
        let t = Selection::lasso(20, 20, &[[0.0, 0.0], [20.0, 0.0], [0.0, 20.0]]);
        let edge = t.at(9, 10);
        assert!(edge > 0 && edge < 255, "{edge}");
    }

    #[test]
    fn crossing_outlines_use_even_odd_and_clip_to_the_canvas() {
        // A bow tie: the left and right triangles, not the top and bottom.
        let s = Selection::lasso(
            20,
            20,
            &[[0.0, 0.0], [20.0, 20.0], [20.0, 0.0], [0.0, 20.0]],
        );
        assert_eq!(s.at(10, 2), 0);
        assert_eq!(s.at(1, 10), 255);
        assert_eq!(s.at(18, 10), 255);
        let big = Selection::lasso(
            8,
            8,
            &[[-5.0, -5.0], [50.0, -5.0], [50.0, 50.0], [-5.0, 50.0]],
        );
        assert_eq!(big, Selection::all(8, 8));
        assert!(Selection::lasso(8, 8, &[[1.0, 1.0], [5.0, 5.0]]).is_empty());
        assert!(Selection::lasso(8, 8, &[[1.0, f32::NAN], [5.0, 5.0], [1.0, 5.0]]).is_empty());
    }

    #[test]
    fn invert_add_and_subtract() {
        let a = Selection::lasso(10, 10, &[[0.0, 0.0], [5.0, 0.0], [5.0, 10.0], [0.0, 10.0]]);
        let b = Selection::lasso(
            10,
            10,
            &[[5.0, 0.0], [10.0, 0.0], [10.0, 10.0], [5.0, 10.0]],
        );
        let mut c = a.clone();
        c.add(&b);
        assert_eq!(c, Selection::all(10, 10));
        c.subtract(&a);
        assert_eq!(c, b);
        let mut d = a.clone();
        d.invert();
        assert_eq!(d, b);
        assert_eq!(Selection::none(4, 4).bounds(), None);
        assert!(Selection::from_mask(4, 4, vec![0; 15]).is_none());
    }

    #[test]
    fn feather_softens_the_edge_only() {
        let mut s = Selection::none(40, 40);
        for y in 10..30 {
            for x in 10..30 {
                s.mask[y * 40 + x] = 255;
            }
        }
        s.feather(3.0);
        assert_eq!(s.at(20, 20), 255);
        assert_eq!(s.at(0, 0), 0);
        let edge = s.at(10, 20);
        assert!(edge > 60 && edge < 200, "{edge}");
        assert!(s.at(8, 20) > 0);
    }

    #[test]
    fn combine_modes() {
        let a = Selection::all(4, 4);
        let b = Selection::none(4, 4);
        assert_eq!(
            Selection::combine(Some(&a), b.clone(), CombineMode::Add),
            Some(a.clone())
        );
        assert!(
            Selection::combine(Some(&a), a.clone(), CombineMode::Subtract)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            Selection::combine(None, b.clone(), CombineMode::Subtract),
            None
        );
        assert_eq!(
            Selection::combine(Some(&a), b.clone(), CombineMode::Replace),
            Some(b)
        );
    }

    #[test]
    fn outlines_trace_each_area() {
        let mut s = Selection::none(100, 100);
        for y in 10..40 {
            for x in 10..40 {
                s.mask[y * 100 + x] = 255;
            }
        }
        for y in 60..90 {
            for x in 50..95 {
                s.mask[y * 100 + x] = 255;
            }
        }
        let o = s.outlines(1024);
        assert_eq!(o.len(), 2);
        for l in &o {
            // A box needs only its corners (and a few around them).
            assert!(l.len() >= 4 && l.len() <= 12, "{}", l.len());
        }
        let xs: Vec<f32> = o.iter().flatten().map(|p| p[0]).collect();
        let min = xs.iter().copied().fold(f32::MAX, f32::min);
        let max = xs.iter().copied().fold(f32::MIN, f32::max);
        assert!(
            (min - 10.0).abs() <= 1.0 && (max - 95.0).abs() <= 1.0,
            "{min} {max}"
        );
        // A hole gives an outline of its own.
        let mut ring = Selection::all(50, 50);
        for y in 20..30 {
            for x in 20..30 {
                ring.mask[y * 50 + x] = 0;
            }
        }
        assert_eq!(ring.outlines(1024).len(), 2);
        assert!(Selection::none(10, 10).outlines(1024).is_empty());
        // A big selection is traced on a smaller grid.
        let big = Selection::all(4000, 3000);
        let o = big.outlines(500);
        assert_eq!(o.len(), 1);
        assert!(o[0].iter().any(|p| p[0] >= 3990.0));
    }
}
