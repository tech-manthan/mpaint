//! Adjustment layers: a colour change (curves, hue, levels, a gradient map
//! and the like) applied to everything below the layer when the picture is
//! put together, so it can be changed or removed later without touching any
//! paint.
//!
//! An adjustment is kept as the layer's data (see `encode`), and shown
//! through a look-up table of [`LUT_SIZE`]³ colours that both the GPU
//! compositor and the CPU flattener read the same way ([`apply_lut`]).

use crate::{Color, Edit, Filter};

/// Grid points along each colour axis of an adjustment's look-up table.
pub const LUT_SIZE: u32 = 17;

const MAGIC: &[u8; 4] = b"MPA1";

/// Whether `filter` changes each pixel on its own colour alone, so it can
/// be an adjustment layer.
pub fn is_adjustment(filter: &Filter) -> bool {
    matches!(
        filter,
        Filter::HueSaturation { .. }
            | Filter::BrightnessContrast { .. }
            | Filter::Levels { .. }
            | Filter::Curves { .. }
            | Filter::ColorBalance { .. }
            | Filter::GradientMap { .. }
            | Filter::Invert
            | Filter::Posterize { .. }
    )
}

/// The layer data that keeps `filter`, or `None` when it can't be an
/// adjustment.
pub fn encode(filter: &Filter) -> Option<Vec<u8>> {
    let (kind, rest): (u8, Vec<f32>) = match filter {
        Filter::HueSaturation {
            hue,
            saturation,
            lightness,
        } => (1, vec![*hue, *saturation, *lightness]),
        Filter::BrightnessContrast {
            brightness,
            contrast,
        } => (2, vec![*brightness, *contrast]),
        Filter::Levels {
            black,
            white,
            gamma,
        } => (3, vec![*black, *white, *gamma]),
        Filter::Curves { points } => (4, points.iter().take(64).flatten().copied().collect()),
        Filter::ColorBalance {
            shadows,
            midtones,
            highlights,
        } => (
            5,
            shadows
                .iter()
                .chain(midtones)
                .chain(highlights)
                .copied()
                .collect(),
        ),
        Filter::GradientMap { from, to } => (
            6,
            vec![from.r, from.g, from.b, from.a, to.r, to.g, to.b, to.a],
        ),
        Filter::Invert => (7, Vec::new()),
        Filter::Posterize { levels } => (8, vec![*levels]),
        _ => return None,
    };
    if !rest.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut out = MAGIC.to_vec();
    out.push(kind);
    out.push(u8::try_from(rest.len()).ok()?);
    for v in rest {
        out.extend_from_slice(&v.to_le_bytes());
    }
    Some(out)
}

/// The adjustment kept in layer data, or `None` when the data is something
/// else (such as a stroke layer's strokes).
pub fn decode(data: &[u8]) -> Option<Filter> {
    let rest = data.strip_prefix(MAGIC)?;
    let (&kind, rest) = rest.split_first()?;
    let (&n, rest) = rest.split_first()?;
    let vals: Vec<f32> = rest
        .as_chunks::<4>()
        .0
        .iter()
        .take(usize::from(n))
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    if vals.len() != usize::from(n) || !vals.iter().all(|v| v.is_finite()) {
        return None;
    }
    let v = |i: usize| vals.get(i).copied().unwrap_or(0.0);
    let three = |o: usize| [v(o), v(o + 1), v(o + 2)];
    Some(match kind {
        1 => Filter::HueSaturation {
            hue: v(0),
            saturation: v(1),
            lightness: v(2),
        },
        2 => Filter::BrightnessContrast {
            brightness: v(0),
            contrast: v(1),
        },
        3 => Filter::Levels {
            black: v(0),
            white: v(1),
            gamma: v(2),
        },
        4 => Filter::Curves {
            points: vals.as_chunks::<2>().0.to_vec(),
        },
        5 => Filter::ColorBalance {
            shadows: three(0),
            midtones: three(3),
            highlights: three(6),
        },
        6 => Filter::GradientMap {
            from: Color::rgba(v(0), v(1), v(2), v(3)),
            to: Color::rgba(v(4), v(5), v(6), v(7)),
        },
        7 => Filter::Invert,
        8 => Filter::Posterize { levels: v(0) },
        _ => return None,
    })
}

/// An adjustment as a kind number and its values, the way the C API and
/// [`encode`] give it: 1 hue, saturation, lightness; 2 brightness,
/// contrast; 3 levels black, white, gamma; 4 curve points as x, y pairs; 5
/// colour balance shadows, midtones, highlights (r, g, b each); 6 gradient
/// map from and to colours (r, g, b, a each); 7 invert; 8 posterize levels.
pub fn to_parts(filter: &Filter) -> Option<(u8, Vec<f32>)> {
    let data = encode(filter)?;
    let kind = *data.get(4)?;
    let vals = data
        .get(6..)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    Some((kind, vals))
}

/// The adjustment from a kind number and values (see [`to_parts`]).
pub fn from_parts(kind: u8, values: &[f32]) -> Option<Filter> {
    let mut data = MAGIC.to_vec();
    data.push(kind);
    data.push(u8::try_from(values.len()).ok()?);
    for v in values {
        data.extend_from_slice(&v.to_le_bytes());
    }
    decode(&data)
}

/// The look-up table for `filter`: [`LUT_SIZE`]³ RGBA8 colours, the entry
/// for grid point (r, g, b) at `(r + g * n) + b * n * n`, as a texture
/// `n * n` wide and `n` tall. `None` when it can't be an adjustment.
pub fn lut(filter: &Filter) -> Option<Vec<u8>> {
    if !is_adjustment(filter) {
        return None;
    }
    let n = LUT_SIZE;
    let step = 255.0 / (n - 1) as f32;
    let mut img = Vec::with_capacity((n * n * n * 4) as usize);
    for b in 0..n {
        for g in 0..n {
            for r in 0..n {
                for c in [r, g, b] {
                    img.push((c as f32 * step).round() as u8);
                }
                img.push(255);
            }
        }
    }
    Edit::Filter(filter.clone())
        .apply(n * n, n, &mut img)
        .then_some(img)
}

/// `rgb` (straight colour, 0 to 1) through a table from [`lut`], blended
/// between the eight grid points around it. The GPU compositor's
/// `lut_sample` matches it.
pub fn apply_lut(table: &[u8], rgb: [f32; 3]) -> [f32; 3] {
    let n = LUT_SIZE as usize;
    let at = |r: usize, g: usize, b: usize| -> [f32; 3] {
        let i = ((r + g * n) + b * n * n) * 4;
        match table
            .get(i..i + 3)
            .and_then(|p| <[u8; 3]>::try_from(p).ok())
        {
            Some(p) => p.map(|v| f32::from(v) / 255.0),
            None => [0.0; 3],
        }
    };
    let [pr, pg, pb] = rgb.map(|v| v.clamp(0.0, 1.0) * (n - 1) as f32);
    let cell = |p: f32| (p.floor() as usize).min(n - 2);
    let (r0, g0, b0) = (cell(pr), cell(pg), cell(pb));
    let (fr, fg, fb) = (pr - r0 as f32, pg - g0 as f32, pb - b0 as f32);
    let lerp = |[a0, a1, a2]: [f32; 3], [b0, b1, b2]: [f32; 3], t: f32| {
        [a0 + (b0 - a0) * t, a1 + (b1 - a1) * t, a2 + (b2 - a2) * t]
    };
    let c00 = lerp(at(r0, g0, b0), at(r0 + 1, g0, b0), fr);
    let c10 = lerp(at(r0, g0 + 1, b0), at(r0 + 1, g0 + 1, b0), fr);
    let c01 = lerp(at(r0, g0, b0 + 1), at(r0 + 1, g0, b0 + 1), fr);
    let c11 = lerp(at(r0, g0 + 1, b0 + 1), at(r0 + 1, g0 + 1, b0 + 1), fr);
    lerp(lerp(c00, c10, fg), lerp(c01, c11, fg), fb)
}

/// Applies an adjustment table to a premultiplied pixel, by `amount` (the
/// layer's opacity, less any mask). Alpha stays.
pub fn adjust_premultiplied(table: &[u8], px: [f32; 4], amount: f32) -> [f32; 4] {
    let [r, g, b, a] = px;
    if a <= 0.0 || amount <= 0.0 {
        return px;
    }
    let [mr, mg, mb] = apply_lut(table, [r / a, g / a, b / a]);
    let k = amount.clamp(0.0, 1.0);
    [
        r + (mr * a - r) * k,
        g + (mg * a - g) * k,
        b + (mb * a - b) * k,
        a,
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn encode_round_trips_and_rejects_other_data() {
        for f in [
            Filter::HueSaturation {
                hue: 30.0,
                saturation: 0.2,
                lightness: -0.1,
            },
            Filter::Curves {
                points: vec![[0.0, 0.1], [0.5, 0.7], [1.0, 1.0]],
            },
            Filter::GradientMap {
                from: Color::rgba(0.1, 0.0, 0.3, 1.0),
                to: Color::rgba(1.0, 0.9, 0.5, 1.0),
            },
            Filter::Invert,
        ] {
            assert_eq!(decode(&encode(&f).unwrap()), Some(f));
        }
        assert_eq!(encode(&Filter::Blur { radius: 3.0 }), None);
        assert_eq!(decode(b"MPV1...."), None);
    }

    #[test]
    fn lut_matches_the_filter() {
        let f = Filter::HueSaturation {
            hue: 120.0,
            saturation: 0.0,
            lightness: 0.0,
        };
        let t = lut(&f).unwrap();
        // Red turns green.
        let g = apply_lut(&t, [1.0, 0.0, 0.0]);
        assert!(g[1] > 0.95 && g[0] < 0.05, "{g:?}");
        let inv = lut(&Filter::Invert).unwrap();
        let c = apply_lut(&inv, [0.3, 0.6, 0.9]);
        for (a, b) in c.iter().zip([0.7, 0.4, 0.1]) {
            assert!((a - b).abs() < 0.01);
        }
        let half = adjust_premultiplied(&inv, [0.5, 0.0, 0.0, 0.5], 0.5);
        assert!((half[0] - 0.25).abs() < 0.01 && (half[1] - 0.25).abs() < 0.01);
    }
}
