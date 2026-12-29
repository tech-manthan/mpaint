//! More ways out: TIFF and PDF for print, APNG and numbered PNGs in a zip
//! for animations. All written by hand from straight RGBA8, with no new
//! dependencies.

use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::{AnimationFrame, Document, FormatError};

fn zlib(data: &[u8]) -> Result<Vec<u8>, FormatError> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::new(6));
    z.write_all(data)?;
    Ok(z.finish()?)
}

/// Straight RGBA laid over white, as RGB.
fn over_white(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u16::from(p[3]);
            let over = |c: u8| ((u16::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
            [over(p[0]), over(p[1]), over(p[2])]
        })
        .collect()
}

fn check(width: u32, height: u32, rgba: &[u8]) -> Result<(), FormatError> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return Err(FormatError::Invalid("picture size".into()));
    }
    Ok(())
}

/// A TIFF of straight-alpha RGBA8 (deflate packing, `dpi` dots per inch),
/// which print shops, Photoshop, GIMP and Affinity open.
pub fn encode_tiff(width: u32, height: u32, rgba: &[u8], dpi: u32) -> Result<Vec<u8>, FormatError> {
    check(width, height, rgba)?;
    let data = zlib(rgba)?;
    // Header, then the pixels, then the tag directory and its values.
    let mut out = Vec::with_capacity(data.len() + 512);
    out.extend_from_slice(b"II*\0");
    let data_at = 8u32;
    let dir_at = data_at + data.len() as u32 + (data.len() as u32 & 1);
    out.extend_from_slice(&dir_at.to_le_bytes());
    out.extend_from_slice(&data);
    if data.len() & 1 == 1 {
        out.push(0);
    }
    const TAGS: u16 = 15;
    let extra = dir_at + 2 + u32::from(TAGS) * 12 + 4;
    let bits_at = extra;
    let res_at = extra + 8;
    let short = 3u16;
    let long = 4u16;
    let rational = 5u16;
    let tag = |out: &mut Vec<u8>, id: u16, kind: u16, count: u32, value: u32| {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    };
    out.extend_from_slice(&TAGS.to_le_bytes());
    tag(&mut out, 256, long, 1, width);
    tag(&mut out, 257, long, 1, height);
    tag(&mut out, 258, short, 4, bits_at);
    tag(&mut out, 259, short, 1, 8); // Deflate.
    tag(&mut out, 262, short, 1, 2); // RGB.
    tag(&mut out, 273, long, 1, data_at);
    tag(&mut out, 274, short, 1, 1); // Top left.
    tag(&mut out, 277, short, 1, 4);
    tag(&mut out, 278, long, 1, height);
    tag(&mut out, 279, long, 1, data.len() as u32);
    tag(&mut out, 282, rational, 1, res_at);
    tag(&mut out, 283, rational, 1, res_at);
    tag(&mut out, 284, short, 1, 1); // Chunky.
    tag(&mut out, 296, short, 1, 2); // Inches.
    tag(&mut out, 338, short, 1, 2); // Unassociated alpha.
    out.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..4 {
        out.extend_from_slice(&8u16.to_le_bytes());
    }
    out.extend_from_slice(&dpi.max(1).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    Ok(out)
}

/// A PDF with one page per picture, each laid over white and sized at
/// `dpi` dots per inch: a drawing to print, or an animation or comic as
/// pages.
pub fn encode_pdf(pages: &[AnimationFrame], dpi: u32) -> Result<Vec<u8>, FormatError> {
    if pages.is_empty() {
        return Err(FormatError::Invalid("no pages".into()));
    }
    let dpi = dpi.clamp(36, 1200) as f32;
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    // Objects: 1 catalog, 2 page tree, then per page: page, contents, image.
    let n = pages.len();
    let page_id = |i: usize| 3 + i * 3;
    let obj = |out: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    obj(&mut out, &mut offsets, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", page_id(i))).collect();
    obj(
        &mut out,
        &mut offsets,
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")).as_bytes(),
    );
    for (i, p) in pages.iter().enumerate() {
        check(p.width, p.height, &p.rgba)?;
        let (w, h) = (p.width as f32 * 72.0 / dpi, p.height as f32 * 72.0 / dpi);
        let id = page_id(i);
        obj(
            &mut out,
            &mut offsets,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Contents {} 0 R \
                 /Resources << /XObject << /Im0 {} 0 R >> >> >>",
                id + 1,
                id + 2
            )
            .as_bytes(),
        );
        let draw = format!("q {w:.2} 0 0 {h:.2} 0 0 cm /Im0 Do Q");
        obj(
            &mut out,
            &mut offsets,
            format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).as_bytes(),
        );
        let data = zlib(&over_white(&p.rgba))?;
        let mut body = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB \
             /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
            p.width,
            p.height,
            data.len()
        )
        .into_bytes();
        body.extend_from_slice(&data);
        body.extend_from_slice(b"\nendstream");
        obj(&mut out, &mut offsets, &body);
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
    );
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
}

/// A looping animated PNG of `frames` at `fps` (0.5 to 50): like a GIF, but
/// with full colour and soft edges.
pub fn encode_apng(frames: &[AnimationFrame], fps: f32) -> Result<Vec<u8>, FormatError> {
    let first = frames
        .first()
        .ok_or_else(|| FormatError::Invalid("no frames".into()))?;
    let (w, h) = (first.width, first.height);
    let fps = if fps.is_finite() {
        fps.clamp(0.5, 50.0)
    } else {
        12.0
    };
    let err = |e: png::EncodingError| FormatError::Image(e.to_string());
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_animated(frames.len() as u32, 0).map_err(err)?;
        // Delay as a fraction of a second: 100 / (fps * 100).
        enc.set_frame_delay(100, (fps * 100.0).round().clamp(1.0, 65535.0) as u16)
            .map_err(err)?;
        let mut writer = enc.write_header().map_err(err)?;
        for f in frames {
            if f.width != w || f.height != h {
                return Err(FormatError::Invalid("frames differ in size".into()));
            }
            check(f.width, f.height, &f.rgba)?;
            writer.write_image_data(&f.rgba).map_err(err)?;
        }
        writer.finish().map_err(err)?;
    }
    Ok(out)
}

/// The frames as `frame_0001.png` and on, in a zip, for video and game
/// tools that take a numbered sequence.
pub fn encode_png_frames_zip(frames: &[AnimationFrame]) -> Result<Vec<u8>, FormatError> {
    if frames.is_empty() {
        return Err(FormatError::Invalid("no frames".into()));
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (i, f) in frames.iter().enumerate() {
        zip.start_file(format!("frame_{:04}.png", i + 1), opts)
            .map_err(|e| FormatError::Invalid(e.to_string()))?;
        zip.write_all(&crate::encode_png(f.width, f.height, &f.rgba)?)?;
    }
    Ok(zip
        .finish()
        .map_err(|e| FormatError::Invalid(e.to_string()))?
        .into_inner())
}

/// Every layer of `doc` as its own full-size, see-through PNG in a zip,
/// bottom layer first, named by its place and name (`01 Sketch.png`), for
/// game engines, motion and web tools. Layer opacity is applied; blend
/// modes, masks and clipping are not, since each layer stands alone.
pub fn encode_layers_zip(doc: &Document) -> Result<Vec<u8>, FormatError> {
    if doc.layers.is_empty() {
        return Err(FormatError::Invalid("no layers".into()));
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut used = std::collections::HashSet::new();
    for (i, layer) in doc.layers.iter().enumerate() {
        let clean: String = layer
            .name
            .chars()
            .map(|c| {
                if c.is_control() || "\\/:*?\"<>|".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .take(60)
            .collect();
        let clean = clean.trim();
        let mut name = format!(
            "{:02} {}{}.png",
            i + 1,
            if clean.is_empty() { "Layer" } else { clean },
            if layer.visible { "" } else { " (hidden)" }
        );
        while !used.insert(name.to_lowercase()) {
            name = format!("{} (2).png", name.trim_end_matches(".png"));
        }
        let op = layer.opacity.clamp(0.0, 1.0);
        let png = crate::ora::png_rows(doc.width, doc.height, |y, buf| {
            for (x, d) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let p = layer.pixel(x as u32, y);
                let a = p[3];
                let un = |c: u8| {
                    if a == 0 {
                        0
                    } else {
                        ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                    }
                };
                let out_a = (f32::from(a) * op).round() as u8;
                d.copy_from_slice(&[un(p[0]), un(p[1]), un(p[2]), out_a]);
            }
        })?;
        zip.start_file(name, opts)
            .map_err(|e| FormatError::Invalid(e.to_string()))?;
        zip.write_all(&png)?;
    }
    Ok(zip
        .finish()
        .map_err(|e| FormatError::Invalid(e.to_string()))?
        .into_inner())
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn set_pixel(l: &mut crate::LayerData, x: u32, y: u32, p: [u8; 4]) {
        use mpaint_core::{TILE_SIZE, TileCoord};
        let t = l
            .tiles
            .entry(TileCoord::new(
                (x / TILE_SIZE) as i32,
                (y / TILE_SIZE) as i32,
            ))
            .or_insert_with(|| vec![0; crate::TILE_BYTES]);
        let i = (((y % TILE_SIZE) * TILE_SIZE + x % TILE_SIZE) * 4) as usize;
        t[i..i + 4].copy_from_slice(&p);
    }

    #[test]
    fn layers_zip_has_one_named_png_per_layer() {
        use crate::LayerData;
        use mpaint_core::Color;
        let mut doc = Document::new(40, 20, Color::WHITE);
        let mut a = LayerData::new("Sketch");
        set_pixel(&mut a, 3, 4, [100, 0, 0, 200]);
        let mut b = LayerData::new("In/k");
        b.opacity = 0.5;
        b.visible = false;
        set_pixel(&mut b, 5, 6, [0, 0, 255, 255]);
        doc.layers = vec![a, b];
        let bytes = encode_layers_zip(&doc).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = (0..z.len())
            .map(|i| z.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        assert_eq!(names, ["01 Sketch.png", "02 In_k (hidden).png"]);
        let mut png = Vec::new();
        std::io::Read::read_to_end(&mut z.by_index(1).unwrap(), &mut png).unwrap();
        let (w, h, px) = crate::ora::decode_png(&png).unwrap();
        assert_eq!((w, h), (40, 20));
        let i = ((6 * 40 + 5) * 4) as usize;
        assert_eq!(&px[i..i + 4], &[0, 0, 255, 128]);
    }

    fn frame(w: u32, h: u32, c: [u8; 4]) -> AnimationFrame {
        AnimationFrame {
            width: w,
            height: h,
            rgba: (0..w * h).flat_map(|_| c).collect(),
        }
    }

    #[test]
    fn tiff_holds_the_pixels() {
        let f = frame(5, 3, [200, 10, 20, 128]);
        let t = encode_tiff(f.width, f.height, &f.rgba, 300).unwrap();
        assert_eq!(&t[..4], b"II*\0");
        // The pixels are the deflate stream right after the header.
        let dir = u32::from_le_bytes(t[4..8].try_into().unwrap()) as usize;
        let mut d = flate2::read::ZlibDecoder::new(&t[8..dir]);
        let mut px = Vec::new();
        std::io::Read::read_to_end(&mut d, &mut px).unwrap();
        assert_eq!(px, f.rgba);
        assert_eq!(u16::from_le_bytes([t[dir], t[dir + 1]]), 15);
        assert!(encode_tiff(2, 2, &[0; 3], 72).is_err());
    }

    #[test]
    fn pdf_has_a_page_per_picture() {
        let pages = [
            frame(30, 20, [255, 0, 0, 255]),
            frame(30, 20, [0, 0, 255, 255]),
        ];
        let pdf = encode_pdf(&pages, 300).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.contains("/Count 2"));
        assert_eq!(text.matches("/Type /Page ").count(), 2);
        assert!(
            text.contains("/MediaBox [0 0 7.20 4.80]"),
            "30 px at 300 dpi is 7.2 pt"
        );
        assert!(text.trim_end().ends_with("%%EOF"));
        assert!(encode_pdf(&[], 300).is_err());
    }

    #[test]
    fn apng_and_png_zip() {
        let frames = [frame(8, 8, [255, 0, 0, 255]), frame(8, 8, [0, 255, 0, 128])];
        let apng = encode_apng(&frames, 12.0).unwrap();
        assert_eq!(&apng[1..4], b"PNG");
        let s = String::from_utf8_lossy(&apng);
        assert!(s.contains("acTL") && s.contains("fdAT"), "animated");
        let zip = encode_png_frames_zip(&frames).unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        assert_eq!(z.len(), 2);
        assert_eq!(z.by_index(1).unwrap().name().unwrap(), "frame_0002.png");
        assert!(encode_apng(&[frame(8, 8, [0; 4]), frame(4, 4, [0; 4])], 8.0).is_err());
    }
}
