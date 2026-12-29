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

/// Like [`flood_fill`], but gaps in the lines up to `gap` pixels wide are
/// treated as closed, so a fill doesn't run out of a shape whose outline
/// doesn't quite meet. The fill still reaches right up to the lines.
pub fn flood_fill_closing(
    width: u32,
    height: u32,
    rgba: &[u8],
    (x, y): (u32, u32),
    tolerance: u8,
    grow: u32,
    gap: u32,
) -> Vec<u8> {
    let gap = gap.min(32);
    let (w, h) = (width as usize, height as usize);
    if gap == 0 || x as usize >= w || y as usize >= h || rgba.len() < w * h * 4 {
        return flood_fill(width, height, rgba, x, y, tolerance, grow);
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
    // The lines, made thicker so gaps up to `gap` wide close up.
    let lines: Vec<u8> = (0..w * h).map(|i| if close(i) { 0 } else { 255 }).collect();
    let mut walls = lines.clone();
    for _ in 0..gap.div_ceil(2) {
        walls = dilate_round(&walls, w, h);
    }
    let si = y as usize * w + x as usize;
    if walls.get(si) == Some(&255) {
        // Started right by a line: an ordinary fill.
        return flood_fill(width, height, rgba, x, y, tolerance, grow);
    }
    // Fill the open area between the thick walls...
    let mut open = vec![0u8; w * h * 4];
    for (i, v) in walls.iter().enumerate() {
        let c = if *v == 0 { [255u8; 4] } else { [0, 0, 0, 255] };
        if let Some(d) = open.get_mut(i * 4..i * 4 + 4) {
            d.copy_from_slice(&c);
        }
    }
    let mut mask = flood_fill(width, height, &open, x, y, 0, 0);
    // ...then grow it back up to the real lines, as far as the walls took.
    for _ in 0..gap.div_ceil(2) + 1 {
        let grown = dilate_round(&mask, w, h);
        for ((m, g), l) in mask.iter_mut().zip(grown).zip(&lines) {
            if *l == 0 {
                *m = g;
            }
        }
    }
    for _ in 0..grow.min(16) {
        mask = dilate(&mask, w, h);
    }
    mask
}

/// Widens a mask by one pixel in all eight directions.
fn dilate_round(mask: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = mask.to_vec();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if mask.get(i) == Some(&255) {
                continue;
            }
            let mut near = false;
            for (dx, dy) in [
                (-1i64, -1i64),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx >= 0
                    && ny >= 0
                    && (nx as usize) < w
                    && (ny as usize) < h
                    && mask.get(ny as usize * w + nx as usize) == Some(&255)
                {
                    near = true;
                    break;
                }
            }
            if near && let Some(o) = out.get_mut(i) {
                *o = 255;
            }
        }
    }
    out
}

/// Every pixel anywhere in the image within `tolerance` of the colour at
/// (`x`, `y`), not only those joined to it: 255 inside, fading to 0 just
/// past the tolerance so the edge is soft.
pub fn color_range(width: u32, height: u32, rgba: &[u8], x: u32, y: u32, tolerance: u8) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut mask = vec![0u8; w * h];
    if x as usize >= w || y as usize >= h || rgba.len() < w * h * 4 {
        return mask;
    }
    let i0 = (y as usize * w + x as usize) * 4;
    let Some(start) = rgba.get(i0..i0 + 4) else {
        return mask;
    };
    let tol = f32::from(tolerance).max(1.0);
    let soft = (tol * 0.5).max(4.0);
    for (i, m) in mask.iter_mut().enumerate() {
        let Some(p) = rgba.get(i * 4..i * 4 + 4) else {
            continue;
        };
        let d = p
            .iter()
            .zip(start)
            .map(|(a, b)| f32::from(a.abs_diff(*b)))
            .fold(0.0, f32::max);
        *m = if d <= tol {
            255
        } else {
            ((1.0 - (d - tol) / soft).clamp(0.0, 1.0) * 255.0) as u8
        };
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

    #[test]
    fn closing_gaps_keeps_the_fill_inside() {
        // A ring with a 2 px gap in its right side.
        let (w, h) = (40, 30);
        let mut img = vec![255u8; w * h * 4];
        for y in 5..=25 {
            for x in 5..=25 {
                let edge = x == 5 || x == 25 || y == 5 || y == 25;
                let gap = x == 25 && (14..=15).contains(&y);
                if edge && !gap {
                    let i = (y * w + x) * 4;
                    img[i..i + 3].copy_from_slice(&[0, 0, 0]);
                }
            }
        }
        let leaky = flood_fill(w as u32, h as u32, &img, 15, 15, 10, 0);
        assert_eq!(leaky[2 * w + 2], 255, "an ordinary fill runs out");
        let closed = flood_fill_closing(w as u32, h as u32, &img, (15, 15), 10, 0, 4);
        assert_eq!(closed[2 * w + 2], 0, "closing the gap keeps it in");
        assert_eq!(closed[15 * w + 15], 255);
        // It still reaches the lines.
        assert_eq!(closed[6 * w + 6], 255);
        assert_eq!(closed[15 * w + 24], 255);
        // Far outside stays empty even beyond the gap.
        assert_eq!(closed[15 * w + 30], 0);
    }

    #[test]
    fn color_range_picks_matching_colour_everywhere() {
        let (w, h) = (10, 1);
        let mut img = vec![255u8; w * h * 4];
        for x in [1, 5, 8] {
            img[x * 4..x * 4 + 3].copy_from_slice(&[200, 10, 10]);
        }
        img[3 * 4..3 * 4 + 3].copy_from_slice(&[190, 20, 10]);
        let m = color_range(w as u32, h as u32, &img, 1, 0, 12);
        assert_eq!(m[1], 255);
        assert_eq!(m[5], 255);
        assert_eq!(m[8], 255);
        assert_eq!(m[3], 255, "close enough");
        assert_eq!(m[0], 0);
        assert_eq!(color_range(4, 1, &img, 9, 0, 0), vec![0; 4]);
    }
}
