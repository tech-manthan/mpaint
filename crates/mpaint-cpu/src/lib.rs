//! # mpaint-cpu
//!
//! The CPU renderer: tiled layers in memory, dab stamping and compositing in
//! plain Rust. It paints the same pixels as `mpaint-gpu` and is the reference
//! the GPU results are tested against. It also serves devices with no usable
//! GPU, tests and servers.

#![forbid(unsafe_code)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

use std::collections::HashMap;

use mpaint_core::selection::Selection;
use mpaint_core::{BlendMode, Color, Dab, Rect, TILE_SIZE, TileCoord};

const TILE_PIXELS: usize = (TILE_SIZE * TILE_SIZE) as usize;

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The stroke in progress: premultiplied float pixels, tiled.
#[derive(Default, Clone)]
pub struct StrokeBuffer {
    tiles: HashMap<TileCoord, Vec<[f32; 4]>>,
    /// Paper grain strength and scale, applied when the stroke is shown or
    /// merged (see `mpaint_core::grain`).
    grain: (f32, f32),
    /// Painting happens only inside this, when set.
    selection: Option<std::sync::Arc<Selection>>,
    /// A picture tip in place of the round one.
    tip: Option<std::sync::Arc<mpaint_core::Tip>>,
}

impl StrokeBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
    }

    /// Sets the paper grain for this stroke: strength 0..=1 and pixels per
    /// grain texel.
    pub fn set_grain(&mut self, strength: f32, scale: f32) {
        self.grain = (strength.clamp(0.0, 1.0), scale.clamp(0.5, 16.0));
    }

    /// How much of the stroke shows at the pixel centre (`x`, `y`) after grain.
    pub fn grain_factor(&self, x: f32, y: f32) -> f32 {
        let (strength, scale) = self.grain;
        if strength <= 0.0 {
            1.0
        } else {
            mpaint_core::grain::apply_grain(
                1.0,
                strength,
                mpaint_core::grain::grain_at(x, y, scale),
            )
        }
    }

    /// Limits the dabs stamped from now on to a selection.
    pub fn set_selection(&mut self, selection: Option<std::sync::Arc<Selection>>) {
        self.selection = selection;
    }

    pub fn tiles(&self) -> impl Iterator<Item = (&TileCoord, &Vec<[f32; 4]>)> {
        self.tiles.iter()
    }

    /// Sets a picture tip for the dabs that follow, or `None` for round.
    pub fn set_tip(&mut self, tip: Option<std::sync::Arc<mpaint_core::Tip>>) {
        self.tip = tip;
    }

    /// Stamps dabs in order with premultiplied "over".
    pub fn stamp(&mut self, dabs: &[Dab]) {
        for dab in dabs {
            let b = dab.bounds();
            for tc in TileCoord::covering(&b) {
                let tile = self
                    .tiles
                    .entry(tc)
                    .or_insert_with(|| vec![[0.0; 4]; TILE_PIXELS]);
                stamp_into(
                    tile,
                    tc,
                    dab,
                    self.selection.as_deref(),
                    self.tip.as_deref(),
                );
            }
        }
    }

    /// Pixel at canvas position, transparent where nothing was painted.
    pub fn pixel(&self, x: i64, y: i64) -> [f32; 4] {
        let s = i64::from(TILE_SIZE);
        let tc = TileCoord::new(x.div_euclid(s) as i32, y.div_euclid(s) as i32);
        let i = (y.rem_euclid(s) * s + x.rem_euclid(s)) as usize;
        self.tiles
            .get(&tc)
            .and_then(|t| t.get(i))
            .copied()
            .unwrap_or([0.0; 4])
    }
}

fn stamp_into(
    tile: &mut [[f32; 4]],
    tc: TileCoord,
    dab: &Dab,
    sel: Option<&Selection>,
    tip: Option<&mpaint_core::Tip>,
) {
    let (ox, oy) = tc.origin();
    let r = dab.bounds().intersect(&tc.rect());
    if r.is_empty() {
        return;
    }
    let s = TILE_SIZE as i64;
    let x0 = (r.min.x.floor() as i64 - ox).clamp(0, s);
    let x1 = (r.max.x.ceil() as i64 - ox).clamp(0, s);
    let y0 = (r.min.y.floor() as i64 - oy).clamp(0, s);
    let y1 = (r.max.y.ceil() as i64 - oy).clamp(0, s);
    for ly in y0..y1 {
        let cy = (oy + ly) as f32 + 0.5;
        for lx in x0..x1 {
            let cx = (ox + lx) as f32 + 0.5;
            let shape = match tip {
                Some(t) => dab.tip_coverage_at(t, cx, cy),
                None => dab.coverage_at(cx, cy),
            };
            let c = shape * sel.map_or(1.0, |m| m.amount(cx, cy));
            if c <= 0.0 {
                continue;
            }
            if let Some(px) = tile.get_mut((ly * s + lx) as usize) {
                let sa = dab.color[3] * c;
                let k = 1.0 - sa;
                for (ch, dst) in px.iter_mut().enumerate() {
                    let src = dab.color.get(ch).copied().unwrap_or(0.0) * c;
                    *dst = src + *dst * k;
                }
            }
        }
    }
}

/// A raster layer: premultiplied RGBA8 tiles that exist only where painted.
#[derive(Default, Clone)]
pub struct Layer {
    tiles: HashMap<TileCoord, Vec<[u8; 4]>>,
    pub opacity: f32,
    pub visible: bool,
    pub blend: BlendMode,
    /// Shown only through the paint of the nearest unclipped layer below.
    pub clipped: bool,
    /// Strokes keep see-through parts see-through.
    pub alpha_locked: bool,
}

impl Layer {
    pub fn new() -> Self {
        Self {
            tiles: HashMap::new(),
            opacity: 1.0,
            visible: true,
            blend: BlendMode::Normal,
            clipped: false,
            alpha_locked: false,
        }
    }

    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    pub fn pixel(&self, x: i64, y: i64) -> [u8; 4] {
        let s = i64::from(TILE_SIZE);
        let tc = TileCoord::new(x.div_euclid(s) as i32, y.div_euclid(s) as i32);
        let i = (y.rem_euclid(s) * s + x.rem_euclid(s)) as usize;
        self.tiles
            .get(&tc)
            .and_then(|t| t.get(i))
            .copied()
            .unwrap_or([0; 4])
    }

    pub fn clear(&mut self) {
        self.tiles.clear();
    }

    /// Splits the layer by a selection, as the GPU lifts one to move it:
    /// (what is left behind, what is lifted), each channel times
    /// `255 - s` or `s` over 255, rounded.
    pub fn split(&self, sel: &Selection) -> (Layer, Layer) {
        let mut kept = Layer::new();
        let mut lifted = Layer::new();
        let s = i64::from(TILE_SIZE);
        for (tc, tile) in &self.tiles {
            let (ox, oy) = tc.origin();
            let mut k = tile.clone();
            let mut l = tile.clone();
            for (i, (kp, lp)) in k.iter_mut().zip(l.iter_mut()).enumerate() {
                let m = u16::from(sel.at(ox + i as i64 % s, oy + i as i64 / s));
                for (kv, lv) in kp.iter_mut().zip(lp.iter_mut()) {
                    let v = u16::from(*lv);
                    *lv = ((v * m + 127) / 255) as u8;
                    *kv = ((v * (255 - m) + 127) / 255) as u8;
                }
            }
            kept.tiles.insert(*tc, k);
            lifted.tiles.insert(*tc, l);
        }
        (kept, lifted)
    }

    /// Puts `top` over this layer with premultiplied "over", pixel by pixel.
    pub fn put_over(&mut self, top: &Layer) {
        for (tc, src) in &top.tiles {
            let dst = self
                .tiles
                .entry(*tc)
                .or_insert_with(|| vec![[0; 4]; TILE_PIXELS]);
            for (d, s) in dst.iter_mut().zip(src) {
                let k = 1.0 - f32::from(s[3]) / 255.0;
                for (dv, sv) in d.iter_mut().zip(s) {
                    *dv = to_u8(f32::from(*sv) / 255.0 + f32::from(*dv) / 255.0 * k);
                }
            }
        }
    }

    /// Merges a finished stroke into the layer with premultiplied "over" at
    /// `opacity`, the same maths as the GPU's fixed-function blend.
    pub fn merge_stroke(&mut self, stroke: &StrokeBuffer, opacity: f32) {
        let base = opacity.clamp(0.0, 1.0);
        let s = TILE_SIZE as usize;
        let locked = self.alpha_locked;
        for (tc, st) in stroke.tiles() {
            let (ox, oy) = tc.origin();
            if locked && !self.tiles.contains_key(tc) {
                continue;
            }
            let tile = self
                .tiles
                .entry(*tc)
                .or_insert_with(|| vec![[0; 4]; TILE_PIXELS]);
            for (i, (dst, src)) in tile.iter_mut().zip(st.iter()).enumerate() {
                let op = base
                    * stroke.grain_factor(
                        (ox + (i % s) as i64) as f32 + 0.5,
                        (oy + (i / s) as i64) as f32 + 0.5,
                    );
                let sa = src[3] * op;
                if sa <= 0.0 {
                    continue;
                }
                let k = 1.0 - sa;
                // Alpha lock: source atop, so coverage stays as it was.
                let da = if locked {
                    f32::from(dst[3]) / 255.0
                } else {
                    1.0
                };
                for ch in 0..if locked { 3 } else { 4 } {
                    let s = src.get(ch).copied().unwrap_or(0.0) * op * da;
                    if let Some(d) = dst.get_mut(ch) {
                        *d = to_u8(s + f32::from(*d) / 255.0 * k);
                    }
                }
            }
        }
    }
}

impl Layer {
    /// Removes paint under each dab, one dab at a time, as the GPU eraser
    /// does: `dst * (1 - coverage * alpha)`, rounded to 8 bits after each dab.
    pub fn erase(&mut self, dabs: &[Dab]) {
        self.erase_in(dabs, None);
    }

    /// [`Layer::erase`] limited to a selection.
    pub fn erase_in(&mut self, dabs: &[Dab], sel: Option<&Selection>) {
        let s = i64::from(TILE_SIZE);
        for dab in dabs {
            for tc in TileCoord::covering(&dab.bounds()) {
                let Some(tile) = self.tiles.get_mut(&tc) else {
                    continue;
                };
                let (ox, oy) = tc.origin();
                let r = dab.bounds().intersect(&tc.rect());
                let x0 = (r.min.x.floor() as i64 - ox).clamp(0, s);
                let x1 = (r.max.x.ceil() as i64 - ox).clamp(0, s);
                let y0 = (r.min.y.floor() as i64 - oy).clamp(0, s);
                let y1 = (r.max.y.ceil() as i64 - oy).clamp(0, s);
                for ly in y0..y1 {
                    for lx in x0..x1 {
                        // Same tip shape and grain as painting.
                        let (cx, cy) = ((ox + lx) as f32 + 0.5, (oy + ly) as f32 + 0.5);
                        let c = dab.coverage_at(cx, cy) * sel.map_or(1.0, |m| m.amount(cx, cy));
                        let k = 1.0 - c * dab.color[3];
                        if let Some(px) = tile.get_mut((ly * s + lx) as usize) {
                            for v in px.iter_mut() {
                                *v = to_u8(f32::from(*v) / 255.0 * k);
                            }
                        }
                    }
                }
            }
        }
    }
}

impl Layer {
    /// Smudges dab by dab, as the GPU does: each pixel under a dab becomes
    /// `mix(pixel, pixel delta behind, coverage * alpha)`, where `delta` is
    /// how far the dab moved since the one before (`prev`, updated) and the
    /// pixel behind is read bilinearly from the layer as it was before the
    /// dab, clamped to the `width` x `height` canvas.
    pub fn smudge(&mut self, dabs: &[Dab], width: u32, height: u32, prev: &mut Option<[f32; 2]>) {
        self.smudge_in(dabs, width, height, prev, None);
    }

    /// [`Layer::smudge`] limited to a selection.
    pub fn smudge_in(
        &mut self,
        dabs: &[Dab],
        width: u32,
        height: u32,
        prev: &mut Option<[f32; 2]>,
        sel: Option<&Selection>,
    ) {
        let (w, h) = (i64::from(width), i64::from(height));
        let canvas = Rect::new(0.0, 0.0, width as f32, height as f32);
        for dab in dabs {
            let Some(p) = prev.replace([dab.x, dab.y]) else {
                continue;
            };
            let (dx, dy) = (dab.x - p[0], dab.y - p[1]);
            if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
                continue;
            }
            let b = dab.bounds().intersect(&canvas);
            if b.is_empty() {
                continue;
            }
            let texel = |l: &Layer, x: i64, y: i64| -> [f32; 4] {
                l.pixel(x.clamp(0, w - 1), y.clamp(0, h - 1))
                    .map(|v| f32::from(v) / 255.0)
            };
            let x0 = b.min.x.floor() as i64;
            let x1 = b.max.x.ceil() as i64;
            let y0 = b.min.y.floor() as i64;
            let y1 = b.max.y.ceil() as i64;
            let mut out: Vec<(i64, i64, [u8; 4])> = Vec::new();
            for y in y0.max(0)..y1.min(h) {
                for x in x0.max(0)..x1.min(w) {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let k = dab.coverage_at(cx, cy)
                        * dab.color[3]
                        * sel.map_or(1.0, |m| m.amount(cx, cy));
                    if k <= 0.0 {
                        continue;
                    }
                    let here = texel(self, x, y);
                    let (qx, qy) = (cx - dx - 0.5, cy - dy - 0.5);
                    let (ix, iy) = (qx.floor() as i64, qy.floor() as i64);
                    let (fx, fy) = (qx - qx.floor(), qy - qy.floor());
                    let mix4 = |a: [f32; 4], b: [f32; 4], t: f32| {
                        let [a0, a1, a2, a3] = a;
                        let [b0, b1, b2, b3] = b;
                        [
                            a0 + (b0 - a0) * t,
                            a1 + (b1 - a1) * t,
                            a2 + (b2 - a2) * t,
                            a3 + (b3 - a3) * t,
                        ]
                    };
                    let top = mix4(texel(self, ix, iy), texel(self, ix + 1, iy), fx);
                    let bottom = mix4(texel(self, ix, iy + 1), texel(self, ix + 1, iy + 1), fx);
                    let there = mix4(top, bottom, fy);
                    out.push((x, y, mix4(here, there, k).map(to_u8)));
                }
            }
            let s = i64::from(TILE_SIZE);
            for (x, y, px) in out {
                let tc = TileCoord::new(x.div_euclid(s) as i32, y.div_euclid(s) as i32);
                let tile = self
                    .tiles
                    .entry(tc)
                    .or_insert_with(|| vec![[0; 4]; TILE_PIXELS]);
                if let Some(d) = tile.get_mut((y.rem_euclid(s) * s + x.rem_euclid(s)) as usize) {
                    *d = px;
                }
            }
        }
    }
}

impl Layer {
    /// The layer moved, scaled or rotated: each pixel of a `width` x
    /// `height` canvas reads the old layer at `inverse` of its centre,
    /// bilinearly, transparent outside the canvas, as the GPU does.
    pub fn transformed(
        &self,
        inverse: &mpaint_core::ViewTransform,
        width: u32,
        height: u32,
    ) -> Layer {
        let (w, h) = (i64::from(width), i64::from(height));
        let texel = |x: i64, y: i64| -> [f32; 4] {
            if x < 0 || y < 0 || x >= w || y >= h {
                [0.0; 4]
            } else {
                self.pixel(x, y).map(|v| f32::from(v) / 255.0)
            }
        };
        let lerp = |a: [f32; 4], b: [f32; 4], t: f32| {
            let [a0, a1, a2, a3] = a;
            let [b0, b1, b2, b3] = b;
            [
                a0 + (b0 - a0) * t,
                a1 + (b1 - a1) * t,
                a2 + (b2 - a2) * t,
                a3 + (b3 - a3) * t,
            ]
        };
        let mut out = Layer {
            tiles: HashMap::new(),
            ..self.clone()
        };
        let s = i64::from(TILE_SIZE);
        for y in 0..h {
            for x in 0..w {
                let p = inverse.apply(mpaint_core::Point::new(x as f32 + 0.5, y as f32 + 0.5));
                let (qx, qy) = (p.x - 0.5, p.y - 0.5);
                let (ix, iy) = (qx.floor() as i64, qy.floor() as i64);
                let (fx, fy) = (qx - qx.floor(), qy - qy.floor());
                let top = lerp(texel(ix, iy), texel(ix + 1, iy), fx);
                let bottom = lerp(texel(ix, iy + 1), texel(ix + 1, iy + 1), fx);
                let v = lerp(top, bottom, fy).map(to_u8);
                if v == [0; 4] {
                    continue;
                }
                let tc = TileCoord::new((x / s) as i32, (y / s) as i32);
                let tile = out
                    .tiles
                    .entry(tc)
                    .or_insert_with(|| vec![[0; 4]; TILE_PIXELS]);
                if let Some(d) = tile.get_mut(((y % s) * s + x % s) as usize) {
                    *d = v;
                }
            }
        }
        out
    }
}

/// Composites layers bottom to top over an opaque background into a
/// `width * height` RGBA8 image. `live` is a stroke in progress shown on the
/// layer at that index, as the display pass does.
pub fn composite(
    width: u32,
    height: u32,
    background: Color,
    layers: &[&Layer],
    live: Option<(usize, &StrokeBuffer, f32)>,
) -> Vec<u8> {
    let bg = background.sanitized().premultiplied();
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..i64::from(height) {
        for x in 0..i64::from(width) {
            let mut acc = bg;
            // Alpha of the current clip base here; None if it is hidden.
            let mut base: Option<f32> = None;
            for (li, layer) in layers.iter().enumerate() {
                if !layer.clipped {
                    base = layer
                        .visible
                        .then(|| f32::from(layer.pixel(x, y)[3]) / 255.0);
                }
                if !layer.visible {
                    continue;
                }
                let mut src = layer.pixel(x, y).map(|v| f32::from(v) / 255.0);
                if let Some((idx, stroke, op)) = live
                    && idx == li
                {
                    let g = stroke.grain_factor(x as f32 + 0.5, y as f32 + 0.5);
                    let st = stroke.pixel(x, y).map(|v| v * op * g);
                    let k = 1.0 - st[3];
                    src = if layer.alpha_locked {
                        [
                            st[0] * src[3] + src[0] * k,
                            st[1] * src[3] + src[1] * k,
                            st[2] * src[3] + src[2] * k,
                            src[3],
                        ]
                    } else {
                        [
                            st[0] + src[0] * k,
                            st[1] + src[1] * k,
                            st[2] + src[2] * k,
                            st[3] + src[3] * k,
                        ]
                    };
                }
                if layer.clipped {
                    let Some(m) = base else {
                        continue;
                    };
                    src = src.map(|v| v * m);
                }
                acc = mpaint_core::blend::composite(layer.blend, acc, src, layer.opacity);
            }
            out.extend(acc.map(to_u8));
        }
    }
    out
}

/// Area covered by a set of dabs.
pub fn dabs_bounds(dabs: &[Dab]) -> Rect {
    dabs.iter().fold(Rect::EMPTY, |r, d| r.union(&d.bounds()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpaint_core::{Brush, PenSample, StrokeBuilder, StrokeOptions};

    fn dab(x: f32, y: f32, r: f32) -> Dab {
        Dab {
            x,
            y,
            radius: r,
            hardness: 1.0,
            color: [0.0, 0.0, 0.0, 1.0],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        }
    }

    #[test]
    fn hard_dab_fills_centre_and_not_outside() {
        let mut s = StrokeBuffer::new();
        s.stamp(&[dab(100.0, 100.0, 10.0)]);
        assert!((s.pixel(100, 100)[3] - 1.0).abs() < 1e-6);
        assert_eq!(s.pixel(120, 100)[3], 0.0);
    }

    #[test]
    fn dab_across_tile_corner_is_seamless() {
        let mut s = StrokeBuffer::new();
        s.stamp(&[dab(256.0, 256.0, 20.0)]);
        assert_eq!(s.tiles().count(), 4);
        // Symmetric around the corner.
        let a = s.pixel(250, 250)[3];
        let b = s.pixel(261, 261)[3];
        assert!((a - b).abs() < 1e-6);
    }

    #[test]
    fn over_accumulates_to_limit() {
        let mut s = StrokeBuffer::new();
        let d = Dab {
            color: [0.0, 0.0, 0.0, 0.1],
            ..dab(10.0, 10.0, 5.0)
        };
        s.stamp(&vec![d; 100]);
        let a = s.pixel(10, 10)[3];
        assert!(a > 0.99 && a <= 1.0);
    }

    #[test]
    fn merge_and_composite() {
        let mut stroke = StrokeBuffer::new();
        stroke.stamp(&[Dab {
            color: [1.0, 0.0, 0.0, 1.0],
            ..dab(5.0, 5.0, 3.0)
        }]);
        let mut layer = Layer::new();
        layer.merge_stroke(&stroke, 0.5);
        assert_eq!(layer.pixel(5, 5), [128, 0, 0, 128]);
        let img = composite(10, 10, Color::WHITE, &[&layer], None);
        let i = (5 * 10 + 5) * 4;
        assert_eq!(&img[i..i + 4], &[255, 127, 127, 255]);
    }

    #[test]
    fn live_stroke_matches_merged_result() {
        let brush = Brush::default();
        let mut b = StrokeBuilder::new(brush, StrokeOptions::default());
        let samples: Vec<_> = (0..30)
            .map(|i| PenSample::new(10.0 + i as f32 * 3.0, 40.0, 0.8))
            .collect();
        let mut dabs = b.push(&samples);
        dabs.extend(b.finish());
        let mut stroke = StrokeBuffer::new();
        stroke.stamp(&dabs);
        let mut layer = Layer::new();
        let live = composite(128, 64, Color::WHITE, &[&layer], Some((0, &stroke, 1.0)));
        layer.merge_stroke(&stroke, 1.0);
        let merged = composite(128, 64, Color::WHITE, &[&layer], None);
        let max_diff = live
            .iter()
            .zip(&merged)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(max_diff <= 1, "live and merged differ by {max_diff}");
    }
}
