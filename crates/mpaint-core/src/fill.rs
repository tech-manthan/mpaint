//! Flood fill: which pixels a bucket fill reaches.

/// Pixels reachable from (`x`, `y`) through 4-connected neighbours whose
/// colour is within `tolerance` (0 to 255, per channel) of the start pixel,
/// in a `width` x `height` RGBA8 image. Returns one byte per pixel: 255
/// filled, 0 not. With `grow`, the area is widened by that many pixels so it
/// tucks under the soft edges of lines around it (1 or 2 is usual).
///
/// Runs in time and memory linear in the image; no recursion.
pub fn flood_fill(
    width: u32,
    height: u32,
    rgba: &[u8],
    x: u32,
    y: u32,
    tolerance: u8,
    grow: u32,
) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut mask = vec![0u8; w * h];
    if x as usize >= w || y as usize >= h || rgba.len() < w * h * 4 {
        return mask;
    }
    let px = |i: usize| -> [u8; 4] {
        rgba.get(i * 4..i * 4 + 4)
            .and_then(|p| p.try_into().ok())
            .unwrap_or([0; 4])
    };
    let start = px(y as usize * w + x as usize);
    let close = |i: usize| {
        let p = px(i);
        (0..4).all(|c| {
            p.get(c)
                .zip(start.get(c))
                .is_some_and(|(a, b)| a.abs_diff(*b) <= tolerance)
        })
    };
    // Scanline fill: each stack entry is a pixel to grow a run from.
    let mut stack = vec![(x as usize, y as usize)];
    while let Some((sx, sy)) = stack.pop() {
        let row = sy * w;
        if mask.get(row + sx) != Some(&0) || !close(row + sx) {
            continue;
        }
        let mut l = sx;
        while l > 0 && mask.get(row + l - 1) == Some(&0) && close(row + l - 1) {
            l -= 1;
        }
        let mut r = sx;
        while r + 1 < w && mask.get(row + r + 1) == Some(&0) && close(row + r + 1) {
            r += 1;
        }
        for i in l..=r {
            if let Some(m) = mask.get_mut(row + i) {
                *m = 255;
            }
        }
        for ny in [sy.wrapping_sub(1), sy + 1] {
            if ny >= h {
                continue;
            }
            // One seed per run of fillable pixels in the next row.
            let nrow = ny * w;
            let mut i = l;
            while i <= r {
                if mask.get(nrow + i) == Some(&0) && close(nrow + i) {
                    stack.push((i, ny));
                    while i <= r && close(nrow + i) {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
        }
    }
    for _ in 0..grow.min(16) {
        mask = dilate(&mask, w, h);
    }
    mask
}

/// Widens a mask by one pixel in the four directions.
fn dilate(mask: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = mask.to_vec();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask.get(i) == Some(&255) {
                continue;
            }
            let near = (x > 0 && mask.get(i - 1) == Some(&255))
                || (x + 1 < w && mask.get(i + 1) == Some(&255))
                || (y > 0 && mask.get(i - w) == Some(&255))
                || (y + 1 < h && mask.get(i + w) == Some(&255));
            if near && let Some(o) = out.get_mut(i) {
                *o = 255;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white 20 x 10 image with a black ring around (2..8, 2..8).
    fn ring() -> Vec<u8> {
        let (w, h) = (20, 10);
        let mut img = vec![255u8; w * h * 4];
        for y in 2..=8 {
            for x in 2..=8 {
                if x == 2 || x == 8 || y == 2 || y == 8 {
                    let i = (y * w + x) * 4;
                    img[i..i + 3].copy_from_slice(&[0, 0, 0]);
                }
            }
        }
        img
    }

    #[test]
    fn fills_inside_a_closed_ring_only() {
        let m = flood_fill(20, 10, &ring(), 5, 5, 10, 0);
        let at = |x: usize, y: usize| m[y * 20 + x];
        assert_eq!(at(5, 5), 255);
        assert_eq!(at(3, 3), 255);
        assert_eq!(at(7, 7), 255);
        assert_eq!(at(2, 5), 0, "the ring itself stays");
        assert_eq!(at(0, 0), 0, "outside stays");
        assert_eq!(m.iter().filter(|&&v| v == 255).count(), 25);
    }

    #[test]
    fn fills_around_the_ring_from_outside() {
        let m = flood_fill(20, 10, &ring(), 0, 0, 10, 0);
        assert_eq!(m.iter().filter(|&&v| v == 255).count(), 200 - 49);
    }

    #[test]
    fn grow_tucks_under_the_line() {
        let m = flood_fill(20, 10, &ring(), 5, 5, 10, 1);
        assert_eq!(m[5 * 20 + 2], 255, "one pixel into the ring");
        assert_eq!(m[5 * 20 + 1], 0);
    }

    #[test]
    fn tolerance_and_bad_input() {
        let mut img = ring();
        // A light grey pixel inside joins the fill only with tolerance.
        let i = (5 * 20 + 5) * 4;
        img[i..i + 3].copy_from_slice(&[230, 230, 230]);
        let strict = flood_fill(20, 10, &img, 4, 4, 0, 0);
        assert_eq!(strict[5 * 20 + 5], 0);
        let loose = flood_fill(20, 10, &img, 4, 4, 40, 0);
        assert_eq!(loose[5 * 20 + 5], 255);
        assert!(
            flood_fill(20, 10, &img, 99, 0, 0, 0)
                .iter()
                .all(|&v| v == 0)
        );
        assert!(
            flood_fill(20, 10, &img[..10], 1, 1, 0, 0)
                .iter()
                .all(|&v| v == 0)
        );
    }

    #[test]
    fn large_open_area_is_quick_and_complete() {
        let (w, h) = (1500u32, 1200u32);
        let img = vec![200u8; (w * h * 4) as usize];
        let m = flood_fill(w, h, &img, 700, 600, 0, 0);
        assert!(m.iter().all(|&v| v == 255));
    }
}
