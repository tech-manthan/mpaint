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
}
