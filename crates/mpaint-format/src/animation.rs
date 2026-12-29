//! Animations: each frame is one layer, shown alone over the background.
//! They are saved as a looping GIF, or as numbered JPEGs that a platform
//! video encoder turns into an MP4.

use std::io::Write;
use std::path::{Path, PathBuf};

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, ExtendedColorType, Frame, ImageEncoder, RgbaImage, codecs::jpeg::JpegEncoder};

use crate::{Document, FormatError, flatten};

/// One frame as straight RGBA8.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Each layer in `frames` (indexes into `doc.layers`, in play order) shown
/// alone over the background, hidden or not, at most `max_side` pixels on
/// the longer side. Layers in `always` (a background or foreground) show
/// in every frame, in their place among the layers.
pub fn animation_frames(
    doc: &Document,
    frames: &[usize],
    always: &[usize],
    max_side: u32,
) -> Vec<AnimationFrame> {
    let (w, h) = (doc.width, doc.height);
    let scale = (max_side.max(16) as f32 / w.max(h) as f32).min(1.0);
    let (ow, oh) = (
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    );
    frames
        .iter()
        .filter(|i| **i < doc.layers.len())
        .map(|&f| {
            let layers = doc
                .layers
                .iter()
                .enumerate()
                .filter(|(i, l)| {
                    // A frame keeps its layer mask.
                    *i == f || always.contains(i) || (l.mask && i.checked_sub(1) == Some(f))
                })
                .map(|(_, l)| {
                    let mut l = l.clone();
                    l.visible = true;
                    l
                })
                .collect();
            let one = Document {
                width: w,
                height: h,
                background: doc.background,
                layers,
                groups: Vec::new(),
                app_notes: String::new(),
            };
            let rgba = flatten(&one, false);
            let rgba = if scale < 1.0 {
                RgbaImage::from_raw(w, h, rgba)
                    .map(|img| {
                        image::imageops::resize(&img, ow, oh, image::imageops::FilterType::Triangle)
                            .into_raw()
                    })
                    .unwrap_or_default()
            } else {
                rgba
            };
            let (fw, fh) = if scale < 1.0 { (ow, oh) } else { (w, h) };
            AnimationFrame {
                width: fw,
                height: fh,
                rgba,
            }
        })
        .filter(|f| f.rgba.len() == f.width as usize * f.height as usize * 4)
        .collect()
}

/// A looping GIF of `frames` at `fps` frames a second (0.5 to 50).
pub fn encode_gif(frames: &[AnimationFrame], fps: f32) -> Result<Vec<u8>, FormatError> {
    if frames.is_empty() {
        return Err(FormatError::Invalid("no frames".into()));
    }
    let fps = if fps.is_finite() {
        fps.clamp(0.5, 50.0)
    } else {
        12.0
    };
    let delay = Delay::from_numer_denom_ms(1000, (fps.round() as u32).max(1));
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 10);
        enc.set_repeat(Repeat::Infinite)
            .map_err(|e| FormatError::Image(e.to_string()))?;
        for f in frames {
            let img = RgbaImage::from_raw(f.width, f.height, f.rgba.clone())
                .ok_or_else(|| FormatError::Invalid("frame size".into()))?;
            enc.encode_frame(Frame::from_parts(img, 0, 0, delay))
                .map_err(|e| FormatError::Image(e.to_string()))?;
        }
    }
    Ok(out)
}

/// Writes `frames` into `dir` as `frame_000000.jpg` and on, replacing any
/// frames there, and returns their paths in order.
pub fn write_jpeg_frames(
    dir: &Path,
    frames: &[AnimationFrame],
) -> Result<Vec<PathBuf>, FormatError> {
    std::fs::create_dir_all(dir)?;
    for entry in std::fs::read_dir(dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("frame_") && name.ends_with(".jpg") {
            std::fs::remove_file(entry.path())?;
        }
    }
    let mut paths = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        let rgb: Vec<u8> = f
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 90)
            .write_image(&rgb, f.width, f.height, ExtendedColorType::Rgb8)
            .map_err(|e| FormatError::Image(e.to_string()))?;
        let path = dir.join(format!("frame_{i:06}.jpg"));
        std::fs::File::create(&path)?.write_all(&jpeg)?;
        paths.push(path);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LayerData;
    use mpaint_core::{Color, TileCoord};

    fn doc_with_frames(n: usize) -> Document {
        let mut doc = Document {
            width: 300,
            height: 200,
            background: Color::WHITE,
            layers: Vec::new(),
            groups: Vec::new(),
            app_notes: String::new(),
        };
        for i in 0..n {
            let mut l = LayerData::new(format!("Frame {i}"));
            // A black square in a different tile for each frame.
            let mut tile = vec![0u8; crate::TILE_BYTES];
            for p in tile.chunks_mut(4).take(256 * 40) {
                p.copy_from_slice(&[0, 0, 0, 255]);
            }
            l.tiles.insert(TileCoord::new(i as i32 % 2, 0), tile);
            l.visible = i == 0;
            doc.layers.push(l);
        }
        doc
    }

    #[test]
    fn each_frame_shows_its_own_layer() {
        let doc = doc_with_frames(3);
        let frames = animation_frames(&doc, &[0, 1, 2], &[], 4096);
        assert_eq!(frames.len(), 3);
        let at = |f: &AnimationFrame, x: u32, y: u32| f.rgba[((y * f.width + x) * 4) as usize];
        assert_eq!(at(&frames[0], 10, 10), 0, "frame 0 paints the left tile");
        assert_eq!(at(&frames[0], 266, 10), 255);
        assert_eq!(
            at(&frames[1], 266, 10),
            0,
            "frame 1 is hidden but still shown"
        );
        assert_eq!(at(&frames[1], 10, 10), 255);
        // An always-shown layer appears in every frame.
        let both = animation_frames(&doc, &[1], &[0], 4096);
        assert_eq!(at(&both[0], 10, 10), 0);
        // Smaller output keeps the shape.
        let small = animation_frames(&doc, &[0], &[], 150);
        assert_eq!((small[0].width, small[0].height), (150, 100));
        // Bad indexes are skipped.
        assert_eq!(animation_frames(&doc, &[7], &[], 100).len(), 0);
    }

    #[test]
    fn gif_and_jpegs() {
        let doc = doc_with_frames(2);
        let frames = animation_frames(&doc, &[0, 1], &[], 120);
        let gif = encode_gif(&frames, 8.0).unwrap();
        assert_eq!(&gif[..6], b"GIF89a");
        // Two image descriptors, one per frame.
        assert!(gif.iter().filter(|b| **b == 0x2C).count() >= 2);
        assert!(encode_gif(&[], 8.0).is_err());
        let dir = std::env::temp_dir().join(format!("mpaint-anim-{}", std::process::id()));
        let paths = write_jpeg_frames(&dir, &frames).unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths[1].ends_with("frame_000001.jpg"));
        assert_eq!(write_jpeg_frames(&dir, &frames[..1]).unwrap().len(), 1);
        assert!(!dir.join("frame_000001.jpg").exists(), "old frames go");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
