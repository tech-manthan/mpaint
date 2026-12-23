//! Paper grain: a tiling 256 x 256 texture that brushes multiply their
//! coverage by, so pencil and charcoal catch only the "tops" of the paper.
//!
//! The texture is made here from fixed integer maths, not shipped as an
//! image, so there is nothing to license and the CPU and GPU renderers use
//! byte-for-byte the same data (the GPU gets a copy at start).

use std::sync::OnceLock;

/// Width and height of the grain texture in texels.
pub const GRAIN_SIZE: u32 = 256;

/// A small integer hash (from the PCG family): the same on every platform.
fn hash(x: u32, y: u32, seed: u32) -> u32 {
    let mut v = x
        .wrapping_mul(0x8da6_b343)
        .wrapping_add(y.wrapping_mul(0xd816_3841))
        .wrapping_add(seed.wrapping_mul(0xcb1a_b31f));
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb_352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846c_a68b);
    v ^ (v >> 16)
}

fn rand01(x: u32, y: u32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

/// Smoothly interpolated noise on a lattice of `cell` pixels that wraps
/// every `GRAIN_SIZE` pixels.
fn value_noise(x: u32, y: u32, cell: u32, seed: u32) -> f32 {
    let n = GRAIN_SIZE / cell;
    let (cx, cy) = (x / cell, y / cell);
    let fx = (x % cell) as f32 / cell as f32;
    let fy = (y % cell) as f32 / cell as f32;
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let at = |i: u32, j: u32| rand01(i % n, j % n, seed);
    let top = at(cx, cy) + (at(cx + 1, cy) - at(cx, cy)) * sx;
    let bottom = at(cx, cy + 1) + (at(cx + 1, cy + 1) - at(cx, cy + 1)) * sx;
    top + (bottom - top) * sy
}

fn make() -> Vec<u8> {
    let mut v = Vec::with_capacity((GRAIN_SIZE * GRAIN_SIZE) as usize);
    let mut lo = f32::MAX;
    let mut hi = f32::MIN;
    for y in 0..GRAIN_SIZE {
        for x in 0..GRAIN_SIZE {
            let g = 0.30 * value_noise(x, y, 32, 1)
                + 0.30 * value_noise(x, y, 8, 2)
                + 0.25 * value_noise(x, y, 2, 3)
                + 0.15 * rand01(x, y, 4);
            lo = lo.min(g);
            hi = hi.max(g);
            v.push(g);
        }
    }
    let span = (hi - lo).max(1e-6);
    v.into_iter()
        .map(|g| {
            // Stretch to 0..1 and lift: most of the paper takes some colour,
            // the pits take little.
            let t = ((g - lo) / span).clamp(0.0, 1.0);
            // t^0.75 from square roots, which are exact on every platform.
            let r = t.sqrt();
            let t = r * r.sqrt();
            (t * 255.0).round() as u8
        })
        .collect()
}

/// The grain texture, row by row, one byte per texel (0 = a pit that takes
/// no paint, 255 = a top that takes it all).
pub fn grain_texture() -> &'static [u8] {
    static TEX: OnceLock<Vec<u8>> = OnceLock::new();
    TEX.get_or_init(make)
}

/// Grain value (0..=1) under the pixel centre at canvas (`x`, `y`) when one
/// texel covers `scale` pixels. Same lookup as the GPU shader.
pub fn grain_at(x: f32, y: f32, scale: f32) -> f32 {
    let n = GRAIN_SIZE as i32;
    let ix = ((x / scale).floor() as i32).rem_euclid(n);
    let iy = ((y / scale).floor() as i32).rem_euclid(n);
    let i = (iy * n + ix) as usize;
    grain_texture()
        .get(i)
        .map_or(1.0, |&b| f32::from(b) / 255.0)
}

/// Coverage after grain of `strength` (0 = none, 1 = only the grain).
pub fn apply_grain(coverage: f32, strength: f32, grain: f32) -> f32 {
    coverage * (1.0 - strength * (1.0 - grain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_is_stable_and_spread() {
        let t = grain_texture();
        assert_eq!(t.len(), (GRAIN_SIZE * GRAIN_SIZE) as usize);
        assert_eq!(t.iter().copied().min(), Some(0));
        assert_eq!(t.iter().copied().max(), Some(255));
        let mean = t.iter().map(|&b| u64::from(b)).sum::<u64>() / t.len() as u64;
        assert!((100..200).contains(&mean), "mean {mean}");
        // Fixed maths: the same bytes everywhere. Changing the texture
        // changes how saved strokes would repaint, so this pins it.
        let sum: u64 = t
            .iter()
            .enumerate()
            .map(|(i, &b)| (i as u64 % 97 + 1) * u64::from(b))
            .sum();
        assert_eq!(sum, PINNED_SUM);
    }

    const PINNED_SUM: u64 = 474_948_591;

    #[test]
    fn lookup_wraps() {
        let s = GRAIN_SIZE as f32;
        assert_eq!(grain_at(3.5, 7.5, 1.0), grain_at(3.5 + s, 7.5 - s, 1.0));
        assert_eq!(grain_at(1.5, 1.5, 2.0), grain_at(0.5, 0.5, 2.0));
        assert_eq!(apply_grain(0.8, 0.0, 0.1), 0.8);
        assert!((apply_grain(1.0, 1.0, 0.25) - 0.25).abs() < 1e-6);
    }
}
