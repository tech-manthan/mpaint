//! Flattening layers into one picture, and encoding it.

use std::io::Cursor;

use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder, codecs::png::PngEncoder};
use mpaint_core::{TILE_SIZE, TileCoord, blend};

use crate::document::LayerData;
use crate::{Document, FormatError};

fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Composites every visible layer, bottom to top, into one straight-alpha
/// RGBA8 image of the canvas size. With `transparent`, the background colour
/// is left out, so unpainted areas stay see-through.
///
/// Uses the same maths as the CPU reference renderer, so it matches what
/// the GPU shows to within rounding.
pub fn flatten(doc: &Document, transparent: bool) -> Vec<u8> {
    let (w, h) = (doc.width as usize, doc.height as usize);
    let mut out = vec![0u8; w * h * 4];
    let bg = if transparent {
        [0.0; 4]
    } else {
        doc.background.sanitized().premultiplied()
    };
    let (gw, gh) = doc.grid();
    let ts = TILE_SIZE as usize;
    let mut acc = vec![[0f32; 4]; ts * ts];
    // Adjustment layers' look-up tables.
    let tables: Vec<Option<Vec<u8>>> = doc
        .layers
        .iter()
        .map(|l| {
            l.strokes
                .as_deref()
                .and_then(mpaint_core::adjust::decode)
                .and_then(|f| mpaint_core::adjust::lut(&f))
        })
        .collect();
    for ty in 0..gh {
        for tx in 0..gw {
            let tc = TileCoord::new(tx as i32, ty as i32);
            acc.fill(bg);
            // The layer clipped layers are clipped to, if it is shown.
            let mut base: Option<&LayerData> = None;
            for (li, layer) in doc.layers.iter().enumerate() {
                if layer.mask {
                    continue;
                }
                let (visible, opacity) = match doc.groups.iter().find(|g| g.id == layer.group) {
                    Some(g) if layer.group != 0 => {
                        (layer.visible && g.visible, layer.opacity * g.opacity)
                    }
                    _ => (layer.visible, layer.opacity),
                };
                if !layer.clipped {
                    base = visible.then_some(layer);
                }
                if !visible || opacity <= 0.0 {
                    continue;
                }
                // Its layer mask's tile here, when the mask is on.
                let hide = doc
                    .layers
                    .get(li + 1)
                    .filter(|m| m.mask && m.visible)
                    .and_then(|m| m.tiles.get(&tc));
                // An adjustment layer changes everything below it.
                if let Some(Some(table)) = tables.get(li) {
                    for (i, a) in acc.iter_mut().enumerate() {
                        let k = hide.map_or(1.0, |m| {
                            1.0 - f32::from(m.get(i * 4 + 3).copied().unwrap_or(0)) / 255.0
                        });
                        *a = mpaint_core::adjust::adjust_premultiplied(table, *a, opacity * k);
                    }
                    continue;
                }
                // A layer with no tile here changes nothing.
                let Some(tile) = layer.tiles.get(&tc) else {
                    continue;
                };
                // A clipping mask shows only where its base has paint.
                let mask = if layer.clipped {
                    match base.map(|b| b.tiles.get(&tc)) {
                        Some(Some(t)) => Some(t),
                        _ => continue,
                    }
                } else {
                    None
                };
                for (i, (a, px)) in acc.iter_mut().zip(tile.as_chunks::<4>().0).enumerate() {
                    if px[3] == 0 {
                        continue;
                    }
                    let mut src = px.map(|v| f32::from(v) / 255.0);
                    if let Some(m) = mask {
                        let k = f32::from(m.get(i * 4 + 3).copied().unwrap_or(0)) / 255.0;
                        src = src.map(|v| v * k);
                    }
                    if let Some(m) = hide {
                        let k = 1.0 - f32::from(m.get(i * 4 + 3).copied().unwrap_or(0)) / 255.0;
                        src = src.map(|v| v * k);
                    }
                    *a = blend::composite(layer.blend, *a, src, opacity);
                }
            }
            let x0 = tx as usize * ts;
            let y0 = ty as usize * ts;
            for row in 0..ts.min(h - y0) {
                let cols = ts.min(w - x0);
                let o = ((y0 + row) * w + x0) * 4;
                let Some(dst) = out.get_mut(o..o + cols * 4) else {
                    continue;
                };
                let src = acc.get(row * ts..row * ts + cols).unwrap_or(&[]);
                for (d, p) in dst.as_chunks_mut::<4>().0.iter_mut().zip(src) {
                    let a = p[3];
                    if a <= 0.0 {
                        d.fill(0);
                        continue;
                    }
                    d.copy_from_slice(&[
                        to_u8(p[0] / a),
                        to_u8(p[1] / a),
                        to_u8(p[2] / a),
                        to_u8(a),
                    ]);
                }
            }
        }
    }
    out
}

/// Encodes straight-alpha RGBA8 as PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, FormatError> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out).write_image(rgba, width, height, ExtendedColorType::Rgba8)?;
    Ok(out)
}

/// Encodes straight-alpha RGBA8 as JPEG at `quality` (1 to 100). JPEG has
/// no transparency, so see-through pixels are laid over white.
pub fn encode_jpeg(
    width: u32,
    height: u32,
    rgba: &[u8],
    quality: u8,
) -> Result<Vec<u8>, FormatError> {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u16::from(p[3]);
            let over = |c: u8| ((u16::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
            [over(p[0]), over(p[1]), over(p[2])]
        })
        .collect();
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)).write_image(
        &rgb,
        width,
        height,
        ExtendedColorType::Rgb8,
    )?;
    Ok(out.into_inner())
}

/// Shrinks straight RGBA8 to fit inside `max` x `max`, keeping its shape.
/// Returns the new size and pixels; images already small enough are copied.
pub fn thumbnail(width: u32, height: u32, rgba: &[u8], max: u32) -> (u32, u32, Vec<u8>) {
    let scale = (max as f32 / width.max(height) as f32).min(1.0);
    let tw = ((width as f32 * scale).round() as u32).max(1);
    let th = ((height as f32 * scale).round() as u32).max(1);
    match image::RgbaImage::from_raw(width, height, rgba.to_vec()) {
        Some(img) if (tw, th) != (width, height) => {
            let small = image::imageops::thumbnail(&img, tw, th);
            (tw, th, small.into_raw())
        }
        Some(img) => (width, height, img.into_raw()),
        None => (1, 1, vec![0; 4]),
    }
}
