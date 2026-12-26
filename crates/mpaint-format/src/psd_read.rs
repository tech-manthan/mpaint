//! Photoshop (`.psd` and `.psb`) reading, so drawings made in Photoshop,
//! Procreate, Krita, Affinity or Photopea open with their layers.
//!
//! What is read, following Adobe's published file format:
//! - RGB and greyscale pictures, 8 or 16 bits a channel (16-bit is cut to
//!   8), version 1 (`.psd`) and version 2 (`.psb`);
//! - each pixel layer with its name, opacity, visibility, blend mode,
//!   clipping and transparency lock, packed raw, with PackBits or with ZIP;
//! - layer masks, applied to the layer's pixels (MPaint keeps no separate
//!   mask yet);
//! - the flattened picture when the file has no layers.
//!
//! Groups open as their layers, in order, without the group; adjustment,
//! text and smart object layers open as the pixels Photoshop stored for
//! them, if any. A bottom layer named "Paper" that MPaint wrote becomes the
//! paper colour again.

use std::io::Read;

use mpaint_core::{BlendMode, Color};

use crate::document::{LayerData, put_image};
use crate::{Document, FormatError, MAX_LAYERS, MAX_SIDE, invalid};

/// The biggest file read, to stay clear of running out of memory.
const MAX_FILE_BYTES: u64 = 2 << 30;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn left(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| invalid("PSD length out of range"))?;
        let out = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| invalid("PSD file ends too early"))?;
        self.pos = end;
        Ok(out)
    }

    fn skip(&mut self, n: usize) -> Result<(), FormatError> {
        self.take(n).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8, FormatError> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn u16(&mut self) -> Result<u16, FormatError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([
            b.first().copied().unwrap_or(0),
            b.get(1).copied().unwrap_or(0),
        ]))
    }

    fn u32(&mut self) -> Result<u32, FormatError> {
        let b = self.take(4)?;
        let mut a = [0u8; 4];
        a.copy_from_slice(b);
        Ok(u32::from_be_bytes(a))
    }

    fn i32(&mut self) -> Result<i32, FormatError> {
        Ok(self.u32()? as i32)
    }

    fn u64(&mut self) -> Result<u64, FormatError> {
        let b = self.take(8)?;
        let mut a = [0u8; 8];
        a.copy_from_slice(b);
        Ok(u64::from_be_bytes(a))
    }

    /// A length: 4 bytes, or 8 in a PSB where `long` is true.
    fn len(&mut self, long: bool) -> Result<usize, FormatError> {
        let v = if long {
            self.u64()?
        } else {
            u64::from(self.u32()?)
        };
        usize::try_from(v).map_err(|_| invalid("PSD length out of range"))
    }

    /// A sub-reader over the next `n` bytes.
    fn section(&mut self, n: usize) -> Result<Reader<'a>, FormatError> {
        Ok(Reader::new(self.take(n)?))
    }
}

fn blend_from_key(key: &[u8]) -> BlendMode {
    match key {
        b"mul " => BlendMode::Multiply,
        b"scrn" => BlendMode::Screen,
        b"over" => BlendMode::Overlay,
        b"dark" => BlendMode::Darken,
        b"lite" => BlendMode::Lighten,
        b"div " => BlendMode::ColorDodge,
        b"idiv" => BlendMode::ColorBurn,
        b"hLit" => BlendMode::HardLight,
        b"sLit" => BlendMode::SoftLight,
        b"diff" => BlendMode::Difference,
        b"smud" => BlendMode::Exclusion,
        b"hue " => BlendMode::Hue,
        b"sat " => BlendMode::Saturation,
        b"colr" => BlendMode::Color,
        b"lum " => BlendMode::Luminosity,
        b"lddg" => BlendMode::LinearDodge,
        b"fsub" => BlendMode::Subtract,
        b"fdiv" => BlendMode::Divide,
        b"lbrn" => BlendMode::LinearBurn,
        b"lLit" => BlendMode::LinearLight,
        b"vLit" => BlendMode::VividLight,
        b"pLit" => BlendMode::PinLight,
        b"hMix" => BlendMode::HardMix,
        b"dkCl" => BlendMode::DarkerColor,
        b"lgCl" => BlendMode::LighterColor,
        _ => BlendMode::Normal,
    }
}

/// Undoes PackBits for one row of `want` bytes.
fn unpack_row(mut src: &[u8], want: usize, out: &mut Vec<u8>) {
    let start = out.len();
    while out.len() - start < want {
        let Some((&n, rest)) = src.split_first() else {
            break;
        };
        src = rest;
        let n = n as i8;
        if n >= 0 {
            let k = (n as usize + 1).min(src.len());
            out.extend_from_slice(src.get(..k).unwrap_or(&[]));
            src = src.get(k..).unwrap_or(&[]);
        } else if n != -128 {
            let Some((&b, rest)) = src.split_first() else {
                break;
            };
            src = rest;
            out.extend(std::iter::repeat_n(b, (1 - n as isize) as usize));
        }
    }
    out.truncate(start + want);
    out.resize(start + want, 0);
}

/// One channel's pixels, `w` x `h`, cut to 8 bits. `data` starts with the
/// compression code. `None` when the packing is one MPaint can't read.
fn read_channel(
    data: &[u8],
    w: usize,
    h: usize,
    depth: u16,
    long: bool,
) -> Result<Option<Vec<u8>>, FormatError> {
    let mut r = Reader::new(data);
    let compression = r.u16()?;
    read_plane(&mut r, compression, w, h, depth, long, None)
}

/// Reads a plane of `w` x `h` samples packed as `compression`. For PackBits,
/// `counts` may hold the row lengths already read (the flattened picture
/// lists every channel's rows up front).
fn read_plane(
    r: &mut Reader<'_>,
    compression: u16,
    w: usize,
    h: usize,
    depth: u16,
    long: bool,
    counts: Option<&[usize]>,
) -> Result<Option<Vec<u8>>, FormatError> {
    let bps = usize::from(depth / 8).max(1);
    let row_bytes = w
        .checked_mul(bps)
        .ok_or_else(|| invalid("PSD layer too wide"))?;
    let total = row_bytes
        .checked_mul(h)
        .filter(|&n| n <= (MAX_SIDE as usize).pow(2) * 2)
        .ok_or_else(|| invalid("PSD layer too big"))?;
    let raw = match compression {
        0 => r.take(total)?.to_vec(),
        1 => {
            if depth != 8 {
                return Ok(None);
            }
            let own;
            let counts = match counts {
                Some(c) => c,
                None => {
                    if r.left() < h * if long { 4 } else { 2 } {
                        return Err(invalid("PSD row lengths missing"));
                    }
                    let mut v = Vec::with_capacity(h);
                    for _ in 0..h {
                        v.push(if long {
                            r.u32()? as usize
                        } else {
                            usize::from(r.u16()?)
                        });
                    }
                    own = v;
                    &own
                }
            };
            let mut out = Vec::with_capacity(total);
            for &n in counts {
                unpack_row(r.take(n)?, row_bytes, &mut out);
            }
            out
        }
        2 | 3 => {
            let mut z = flate2::read::ZlibDecoder::new(r.take(r.left())?);
            let mut out = Vec::with_capacity(total);
            (&mut z)
                .take(total as u64)
                .read_to_end(&mut out)
                .map_err(|_| invalid("PSD ZIP data is damaged"))?;
            out.resize(total, 0);
            if compression == 3 {
                // Each sample is stored as the difference from the one before.
                for row in out.chunks_exact_mut(row_bytes) {
                    if bps == 2 {
                        let mut prev = 0u16;
                        for s in row.as_chunks_mut::<2>().0 {
                            let v = u16::from_be_bytes(*s).wrapping_add(prev);
                            *s = v.to_be_bytes();
                            prev = v;
                        }
                    } else {
                        let mut prev = 0u8;
                        for s in row.iter_mut() {
                            *s = s.wrapping_add(prev);
                            prev = *s;
                        }
                    }
                }
            }
            out
        }
        _ => return Ok(None),
    };
    Ok(Some(if bps == 2 {
        raw.as_chunks::<2>().0.iter().map(|s| s[0]).collect()
    } else {
        raw
    }))
}

/// A layer mask: its rectangle, the value outside it, and whether it is off.
type Mask = ((i32, i32, i32, i32), u8, bool);

struct Record {
    name: String,
    rect: (i32, i32, i32, i32),
    channels: Vec<(i16, usize)>,
    blend: BlendMode,
    opacity: u8,
    clipped: bool,
    flags: u8,
    mask: Option<Mask>,
    /// 1 or 2 opens a group, 3 closes one; 0 is a pixel layer.
    section: u32,
}

fn read_record(r: &mut Reader<'_>, long: bool) -> Result<Record, FormatError> {
    let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let count = r.u16()?;
    if count > 56 {
        return Err(invalid("PSD layer has too many channels"));
    }
    let mut channels = Vec::new();
    for _ in 0..count {
        let id = r.u16()? as i16;
        channels.push((id, r.len(long)?));
    }
    if r.take(4)? != b"8BIM" {
        return Err(invalid("PSD layer record is damaged"));
    }
    let blend = blend_from_key(r.take(4)?);
    let opacity = r.u8()?;
    let clipped = r.u8()? != 0;
    let flags = r.u8()?;
    r.skip(1)?;
    let extra_len = r.u32()? as usize;
    let mut extra = r.section(extra_len)?;
    // The layer mask.
    let mask_len = extra.u32()? as usize;
    let mut m = extra.section(mask_len)?;
    let mask = if mask_len >= 18 {
        let rect = (m.i32()?, m.i32()?, m.i32()?, m.i32()?);
        let default = m.u8()?;
        let mflags = m.u8()?;
        Some((rect, default, mflags & 0x02 != 0))
    } else {
        None
    };
    let ranges = extra.u32()? as usize;
    extra.skip(ranges)?;
    let name_len = usize::from(extra.u8()?);
    let mut name: String = extra
        .take(name_len)?
        .iter()
        .map(|&b| char::from(b))
        .collect();
    // The name is padded to a multiple of four with its length byte.
    extra.skip((4 - (name_len + 1) % 4) % 4)?;
    let mut section = 0;
    while extra.left() >= 12 {
        let sig = extra.take(4)?;
        if sig != b"8BIM" && sig != b"8B64" {
            break;
        }
        let key: [u8; 4] = extra.take(4)?.try_into().unwrap_or([0; 4]);
        let wide = long
            && matches!(
                &key,
                b"LMsk"
                    | b"Lr16"
                    | b"Lr32"
                    | b"Layr"
                    | b"Mt16"
                    | b"Mt32"
                    | b"Mtrn"
                    | b"Alph"
                    | b"FMsk"
                    | b"lnk2"
                    | b"FEid"
                    | b"FXid"
                    | b"PxSD"
            );
        let n = extra.len(wide)?;
        let mut body = extra.section(n.min(extra.left()))?;
        match &key {
            b"luni" if n >= 4 => {
                let chars = body.u32()? as usize;
                if chars * 2 <= body.left() {
                    let units: Vec<u16> = (0..chars).filter_map(|_| body.u16().ok()).collect();
                    let s = String::from_utf16_lossy(&units);
                    let s = s.trim_end_matches('\0');
                    if !s.is_empty() {
                        name = s.to_string();
                    }
                }
            }
            b"lsct" | b"lsdk" if n >= 4 => section = body.u32()?,
            _ => {}
        }
    }
    Ok(Record {
        name,
        rect: (top, left, bottom, right),
        channels,
        blend,
        opacity,
        clipped,
        flags,
        mask,
        section,
    })
}

/// Reads a Photoshop file into a document.
pub fn load_psd<R: Read>(r: R) -> Result<Document, FormatError> {
    let mut buf = Vec::new();
    r.take(MAX_FILE_BYTES).read_to_end(&mut buf)?;
    let mut r = Reader::new(&buf);
    if r.take(4)? != b"8BPS" {
        return Err(invalid("not a Photoshop file"));
    }
    let version = r.u16()?;
    if version != 1 && version != 2 {
        return Err(invalid("unknown Photoshop file version"));
    }
    let long = version == 2;
    r.skip(6)?;
    let channels = r.u16()?;
    let (height, width) = (r.u32()?, r.u32()?);
    let depth = r.u16()?;
    let mode = r.u16()?;
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(invalid("PSD picture size is not supported"));
    }
    if depth != 8 && depth != 16 {
        return Err(invalid("only 8 and 16-bit Photoshop files can be opened"));
    }
    let grey = match mode {
        3 => false,
        1 => true,
        _ => {
            return Err(invalid(
                "only RGB and greyscale Photoshop files can be opened",
            ));
        }
    };
    let skip = r.u32()? as usize;
    r.skip(skip)?; // colour mode data
    let skip = r.u32()? as usize;
    r.skip(skip)?; // image resources
    let lm_len = r.len(long)?;
    let mut lm = r.section(lm_len)?;
    let mut doc = Document::new(width, height, Color::WHITE);
    doc.layers.clear();

    if lm.left() >= 4 {
        let info_len = lm.len(long)?;
        let mut info = lm.section(info_len.min(lm.left()))?;
        if info.left() >= 2 {
            let count = (info.u16()? as i16).unsigned_abs() as usize;
            if count > MAX_LAYERS * 4 {
                return Err(invalid("too many layers"));
            }
            let mut records = Vec::with_capacity(count);
            for _ in 0..count {
                records.push(read_record(&mut info, long)?);
            }
            for rec in &records {
                let mut planes: Vec<(i16, Option<Vec<u8>>)> = Vec::new();
                let (t, l, b, rt) = rec.rect;
                let lw = usize::try_from(i64::from(rt) - i64::from(l)).unwrap_or(0);
                let lh = usize::try_from(i64::from(b) - i64::from(t)).unwrap_or(0);
                for &(id, len) in &rec.channels {
                    let data = info.take(len)?;
                    let (cw, ch) = match (id, rec.mask) {
                        (-2, Some(((mt, ml, mb, mr), _, _))) => (
                            usize::try_from(i64::from(mr) - i64::from(ml)).unwrap_or(0),
                            usize::try_from(i64::from(mb) - i64::from(mt)).unwrap_or(0),
                        ),
                        _ => (lw, lh),
                    };
                    if cw == 0 || ch == 0 || data.len() < 2 || !(-2..=3).contains(&id) {
                        continue;
                    }
                    planes.push((id, read_channel(data, cw, ch, depth, long)?));
                }
                // Group markers aren't layers; an empty layer still opens.
                if rec.section != 0 {
                    continue;
                }
                if doc.layers.len() >= MAX_LAYERS {
                    break;
                }
                doc.layers
                    .push(build(rec, &planes, lw, lh, grey, width, height)?);
            }
        }
    }

    if doc.layers.is_empty() {
        // No layers: the flattened picture, planar.
        let compression = r.u16()?;
        let (w, h) = (width as usize, height as usize);
        let n = usize::from(channels).clamp(1, 56);
        let counts: Option<Vec<usize>> = if compression == 1 {
            let mut v = Vec::with_capacity(n * h);
            for _ in 0..n * h {
                v.push(if long {
                    r.u32()? as usize
                } else {
                    usize::from(r.u16()?)
                });
            }
            Some(v)
        } else {
            None
        };
        let wanted = if grey { 1 } else { 3 } + usize::from(n > if grey { 1 } else { 3 });
        let mut planes = Vec::new();
        for i in 0..n.min(wanted) {
            let rows = counts.as_ref().and_then(|c| c.get(i * h..(i + 1) * h));
            let p = read_plane(&mut r, compression, w, h, depth, long, rows)?
                .ok_or_else(|| invalid("PSD picture packing is not supported"))?;
            planes.push(p);
        }
        let mut rgba = vec![255u8; w * h * 4];
        for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let g = |k: usize| planes.get(k).and_then(|p| p.get(i)).copied().unwrap_or(255);
            *px = if grey {
                [g(0), g(0), g(0), g(1)]
            } else {
                [g(0), g(1), g(2), g(3)]
            };
        }
        let mut layer = LayerData::new("Picture");
        put_image(&mut layer, width, height, &rgba, width, height, 0, 0)?;
        doc.layers.push(layer);
    } else {
        paper_from_bottom(&mut doc);
    }
    doc.validate()?;
    Ok(doc)
}

/// Builds a layer from its planes, with its mask applied.
fn build(
    rec: &Record,
    planes: &[(i16, Option<Vec<u8>>)],
    lw: usize,
    lh: usize,
    grey: bool,
    width: u32,
    height: u32,
) -> Result<LayerData, FormatError> {
    let get = |id: i16| {
        planes
            .iter()
            .find(|(i, _)| *i == id)
            .and_then(|(_, p)| p.as_ref())
    };
    let (r, g, b) = if grey {
        (get(0), get(0), get(0))
    } else {
        (get(0), get(1), get(2))
    };
    let alpha = get(-1);
    let mask = get(-2);
    let mut rgba = vec![0u8; lw * lh * 4];
    let (t, l, _, _) = rec.rect;
    for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let at = |p: Option<&Vec<u8>>, d: u8| p.and_then(|p| p.get(i)).copied().unwrap_or(d);
        let mut a = at(alpha, 255);
        if let (Some(m), Some(((mt, ml, mb, mr), default, off))) = (mask, rec.mask)
            && !off
        {
            let (x, y) = (l + (i % lw) as i32, t + (i / lw) as i32);
            let k = if x >= ml && x < mr && y >= mt && y < mb {
                let mi = (y - mt) as usize * (mr - ml) as usize + (x - ml) as usize;
                m.get(mi).copied().unwrap_or(default)
            } else {
                default
            };
            a = ((u16::from(a) * u16::from(k) + 127) / 255) as u8;
        }
        *px = [at(r, 0), at(g, 0), at(b, 0), a];
    }
    let mut layer = LayerData::new(if rec.name.is_empty() {
        "Layer".to_string()
    } else {
        rec.name.clone()
    });
    layer.opacity = f32::from(rec.opacity) / 255.0;
    layer.visible = rec.flags & 0x02 == 0;
    layer.alpha_locked = rec.flags & 0x01 != 0;
    layer.blend = rec.blend;
    layer.clipped = rec.clipped;
    if lw > 0 && lh > 0 {
        put_image(
            &mut layer,
            width,
            height,
            &rgba,
            lw as u32,
            lh as u32,
            i64::from(l),
            i64::from(t),
        )?;
    }
    Ok(layer)
}

/// MPaint writes its paper as an opaque bottom layer named "Paper"; it goes
/// back to being the paper colour.
fn paper_from_bottom(doc: &mut Document) {
    let Some(first) = doc.layers.first() else {
        return;
    };
    if first.name != "Paper"
        || doc.layers.len() < 2
        || !first.visible
        || first.blend != BlendMode::Normal
    {
        return;
    }
    let p = first.pixel(0, 0);
    let (w, h) = (doc.width, doc.height);
    let same = (0..h).step_by(((h / 64).max(1)) as usize).all(|y| {
        (0..w)
            .step_by(((w / 64).max(1)) as usize)
            .all(|x| first.pixel(x, y) == p)
    });
    if p[3] != 255 || !same {
        return;
    }
    doc.background = Color::from_rgba8(p[0], p[1], p[2], 255);
    doc.layers.remove(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save_psd;
    use std::io::Write;

    #[test]
    fn reads_back_what_mpaint_writes() {
        let mut doc = Document::new(300, 200, Color::from_rgba8(250, 240, 220, 255));
        doc.layers.clear();
        let mut a = LayerData::new("Ink");
        put_image(
            &mut a,
            300,
            200,
            &[10, 20, 30, 255].repeat(50 * 40),
            50,
            40,
            100,
            60,
        )
        .unwrap();
        a.opacity = 0.5;
        a.blend = BlendMode::Multiply;
        let mut b = LayerData::new("नमस्ते");
        put_image(
            &mut b,
            300,
            200,
            &[200, 0, 0, 128].repeat(20 * 20),
            20,
            20,
            270,
            180,
        )
        .unwrap();
        b.visible = false;
        b.clipped = true;
        doc.layers = vec![a, b];
        let mut bytes = Vec::new();
        save_psd(&doc, &mut bytes).unwrap();

        let back = load_psd(&bytes[..]).unwrap();
        assert_eq!((back.width, back.height), (300, 200));
        assert_eq!(back.background.to_argb32(), 0xFFFA_F0DC, "paper colour");
        assert_eq!(back.layers.len(), 2);
        let (a, b) = (&back.layers[0], &back.layers[1]);
        assert_eq!(a.name, "Ink");
        assert!((a.opacity - 0.5).abs() < 0.01);
        assert_eq!(a.blend, BlendMode::Multiply);
        assert_eq!(a.pixel(120, 80), [10, 20, 30, 255]);
        assert_eq!(a.pixel(10, 10), [0, 0, 0, 0]);
        assert_eq!(b.name, "नमस्ते", "Unicode name");
        assert!(!b.visible && b.clipped);
        let p = b.pixel(275, 185);
        assert_eq!(p[3], 128);
        assert!(p[0].abs_diff(100) <= 1, "premultiplied red: {p:?}");
    }

    fn header(w: u32, h: u32, channels: u16, depth: u16, mode: u16) -> Vec<u8> {
        let mut v = b"8BPS".to_vec();
        v.extend_from_slice(&1u16.to_be_bytes());
        v.extend_from_slice(&[0; 6]);
        v.extend_from_slice(&channels.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&depth.to_be_bytes());
        v.extend_from_slice(&mode.to_be_bytes());
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&0u32.to_be_bytes());
        v
    }

    #[test]
    fn a_file_without_layers_opens_as_one_picture() {
        // 2 x 2, 16-bit RGB, raw.
        let mut v = header(2, 2, 3, 16, 3);
        v.extend_from_slice(&0u32.to_be_bytes()); // no layers
        v.extend_from_slice(&0u16.to_be_bytes()); // raw
        for c in [0xFF00u16, 0x8000, 0x0000] {
            for _ in 0..4 {
                v.extend_from_slice(&c.to_be_bytes());
            }
        }
        let doc = load_psd(&v[..]).unwrap();
        assert_eq!(doc.layers.len(), 1);
        assert_eq!(doc.layers[0].pixel(1, 1), [255, 128, 0, 255]);
    }

    #[test]
    fn masks_cut_layers_and_zip_packing_reads() {
        // One 4 x 1 greyscale layer with a mask hiding its right half, ZIP
        // with prediction for grey, PackBits for the mask.
        let mut v = header(4, 1, 1, 8, 1);
        let mut info = Vec::new();
        info.extend_from_slice(&1i16.to_be_bytes());
        for x in [0i32, 0, 1, 4] {
            info.extend_from_slice(&x.to_be_bytes());
        }
        // Grey: ZIP with prediction of 10, 20, 30, 40.
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&[10, 10, 10, 10]).unwrap();
        let grey = z.finish().unwrap();
        let mut grey_ch = 3u16.to_be_bytes().to_vec();
        grey_ch.extend_from_slice(&grey);
        // Mask over x 0..4: 255, 255, 0, 0 as PackBits runs.
        let mut mask_ch = 1u16.to_be_bytes().to_vec();
        mask_ch.extend_from_slice(&4u16.to_be_bytes());
        mask_ch.extend_from_slice(&[0xFF, 255, 0xFF, 0]);
        info.extend_from_slice(&2u16.to_be_bytes());
        info.extend_from_slice(&0i16.to_be_bytes());
        info.extend_from_slice(&(grey_ch.len() as u32).to_be_bytes());
        info.extend_from_slice(&(-2i16).to_be_bytes());
        info.extend_from_slice(&(mask_ch.len() as u32).to_be_bytes());
        info.extend_from_slice(b"8BIMnorm");
        info.extend_from_slice(&[255, 0, 0x08, 0]);
        let mut extra = Vec::new();
        extra.extend_from_slice(&20u32.to_be_bytes());
        for x in [0i32, 0, 1, 4] {
            extra.extend_from_slice(&x.to_be_bytes());
        }
        extra.extend_from_slice(&[0, 0, 0, 0]);
        extra.extend_from_slice(&0u32.to_be_bytes());
        extra.extend_from_slice(&[3, b'A', b'b', b'c']);
        info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        info.extend_from_slice(&extra);
        info.extend_from_slice(&grey_ch);
        info.extend_from_slice(&mask_ch);
        v.extend_from_slice(&((info.len() + 4) as u32).to_be_bytes());
        v.extend_from_slice(&(info.len() as u32).to_be_bytes());
        v.extend_from_slice(&info);
        let doc = load_psd(&v[..]).unwrap();
        let l = &doc.layers[0];
        assert_eq!(l.name, "Abc");
        assert_eq!(l.pixel(1, 0), [20, 20, 20, 255]);
        assert_eq!(l.pixel(3, 0)[3], 0, "masked away");
    }

    #[test]
    fn damaged_or_unsupported_files_are_errors() {
        assert!(load_psd(&b"nope"[..]).is_err());
        assert!(load_psd(&header(10, 10, 4, 8, 4)[..]).is_err(), "CMYK");
        assert!(load_psd(&header(10, 10, 3, 32, 3)[..]).is_err(), "32-bit");
        assert!(load_psd(&header(0, 10, 3, 8, 3)[..]).is_err());
        let mut v = header(4, 4, 3, 8, 3);
        v.extend_from_slice(&100u32.to_be_bytes());
        assert!(load_psd(&v[..]).is_err(), "cut short");
    }
}
