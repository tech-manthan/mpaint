//! Brush tips from other apps and from pictures: Photoshop `.abr` sampled
//! brushes (versions 1, 2, 6 and 10), Procreate `.brush` and `.brushset`
//! files, and any PNG or JPEG.
//!
//! Only each brush's tip picture (and, for Procreate, its name and spacing)
//! comes across: the other apps' dynamics don't map onto MPaint's one for
//! one, so an imported brush starts from MPaint's own settings.

use std::io::{Cursor, Read};

use mpaint_core::Tip;

use crate::FormatError;

/// The largest tip side kept; bigger tips are scaled down to this.
pub const IMPORT_TIP_SIDE: u32 = 256;

/// Most brushes read from one file.
const MAX_BRUSHES: usize = 500;

/// A brush tip read from a file.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportedBrush {
    /// The brush's own name when the file has one, else empty.
    pub name: String,
    pub tip: Tip,
    /// Distance between dabs as a fraction of the size, when the file says.
    pub spacing: Option<f32>,
}

/// Reads every brush tip in `bytes`, whatever kind of file it is. Errors
/// when it is none of the kinds above or holds no tip.
pub fn import_brushes(bytes: &[u8]) -> Result<Vec<ImportedBrush>, FormatError> {
    let brushes = if bytes.starts_with(b"PK") {
        read_procreate(bytes)?
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) || bytes.starts_with(&[0xFF, 0xD8]) {
        vec![ImportedBrush {
            name: String::new(),
            tip: tip_from_picture(bytes)?,
            spacing: None,
        }]
    } else {
        read_abr(bytes)?
    };
    if brushes.is_empty() {
        return Err(FormatError::Invalid("no brush tips in the file".into()));
    }
    Ok(brushes)
}

/// A tip from a picture. Where the picture is see-through in places, its
/// alpha is the tip; otherwise dark parts are paint, so a black mark on
/// white paper becomes a brush. Empty borders are trimmed and big pictures
/// scaled down to [`IMPORT_TIP_SIDE`].
pub fn tip_from_picture(bytes: &[u8]) -> Result<Tip, FormatError> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let img = reader.decode()?.to_rgba8();
    let (w, h) = (img.width(), img.height());
    let px = img.as_raw();
    let has_alpha = px.as_chunks::<4>().0.iter().any(|p| p[3] < 250);
    let gray: Vec<u8> = px
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| {
            let (r, g, b, a) = (f32::from(r), f32::from(g), f32::from(b), f32::from(a));
            if has_alpha {
                a as u8
            } else {
                (255.0 - (0.2126 * r + 0.7152 * g + 0.0722 * b)).round() as u8
            }
        })
        .collect();
    tip_from_gray(w, h, gray).ok_or_else(|| FormatError::Invalid("the picture is empty".into()))
}

/// Trims empty borders and scales down to [`IMPORT_TIP_SIDE`].
fn tip_from_gray(w: u32, h: u32, gray: Vec<u8>) -> Option<Tip> {
    if w == 0 || h == 0 || gray.len() != (w * h) as usize {
        return None;
    }
    let at = |x: u32, y: u32| gray.get((y * w + x) as usize).copied().unwrap_or(0);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if at(x, y) > 8 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let scale = (cw.max(ch) as f32 / IMPORT_TIP_SIDE as f32).max(1.0);
    let (tw, th) = (
        ((cw as f32 / scale).round() as u32).max(1),
        ((ch as f32 / scale).round() as u32).max(1),
    );
    let mut out = vec![0u8; (tw * th) as usize];
    for ty in 0..th {
        for tx in 0..tw {
            // Average the source pixels this texel covers.
            let sx0 = x0 + (tx as f32 * scale) as u32;
            let sy0 = y0 + (ty as f32 * scale) as u32;
            let sx1 = (x0 + ((tx + 1) as f32 * scale).ceil() as u32)
                .min(x1)
                .max(sx0 + 1);
            let sy1 = (y0 + ((ty + 1) as f32 * scale).ceil() as u32)
                .min(y1)
                .max(sy0 + 1);
            let (mut sum, mut n) = (0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    sum += u32::from(at(sx, sy));
                    n += 1;
                }
            }
            if let Some(o) = out.get_mut((ty * tw + tx) as usize) {
                *o = (sum / n.max(1)) as u8;
            }
        }
    }
    Tip::new(tw, th, out)
}

// ------------------------------------------------------------ Photoshop ----

struct Be<'a> {
    b: &'a [u8],
    at: usize,
}

impl Be<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], FormatError> {
        let end = self.at.checked_add(n).ok_or_else(short)?;
        let s = self.b.get(self.at..end).ok_or_else(short)?;
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, FormatError> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }
    fn u16(&mut self) -> Result<u16, FormatError> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().map_err(|_| short())?,
        ))
    }
    fn u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().map_err(|_| short())?,
        ))
    }
    fn i32(&mut self) -> Result<i32, FormatError> {
        Ok(self.u32()? as i32)
    }
}

fn short() -> FormatError {
    FormatError::Invalid("the brush file is cut short".into())
}

/// Reads Photoshop `.abr` sampled brushes; computed (round) brushes are
/// skipped, since MPaint's own round brush covers them.
pub fn read_abr(bytes: &[u8]) -> Result<Vec<ImportedBrush>, FormatError> {
    let mut r = Be { b: bytes, at: 0 };
    let version = r.u16()?;
    let sub = r.u16()?;
    match version {
        1 | 2 => read_abr_v12(&mut r, version, sub),
        6 | 10 => read_abr_v6(&mut r, sub),
        _ => Err(FormatError::Invalid("not a Photoshop brush file".into())),
    }
}

fn read_abr_v12(r: &mut Be, version: u16, count: u16) -> Result<Vec<ImportedBrush>, FormatError> {
    let mut out = Vec::new();
    for _ in 0..count {
        if out.len() >= MAX_BRUSHES {
            break;
        }
        let kind = r.u16()?;
        let size = r.u32()? as usize;
        let start = r.at;
        let end = start.checked_add(size).ok_or_else(short)?;
        if kind == 2 {
            let _misc = r.u32()?;
            let spacing = r.u16()?;
            let mut name = String::new();
            if version == 2 {
                let len = r.u32()? as usize;
                let units: Vec<u16> = (0..len.min(256))
                    .map(|_| r.u16())
                    .collect::<Result<_, _>>()?;
                name = String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .to_string();
            }
            let _antialias = r.u8()?;
            r.take(8)?; // short bounds
            let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
            let depth = r.u16()?;
            let compressed = r.u8()?;
            if let Some(tip) = read_sample(r, top, left, bottom, right, depth, compressed)? {
                out.push(ImportedBrush {
                    name,
                    tip,
                    spacing: (spacing > 0).then(|| f32::from(spacing) / 100.0),
                });
            }
        }
        r.at = end;
    }
    Ok(out)
}

fn read_abr_v6(r: &mut Be, sub: u16) -> Result<Vec<ImportedBrush>, FormatError> {
    let mut out = Vec::new();
    while r.at + 12 <= r.b.len() {
        if r.take(4)? != b"8BIM" {
            break;
        }
        let tag = r.take(4)?.to_vec();
        let size = r.u32()? as usize;
        let end = r.at.checked_add(size).ok_or_else(short)?;
        if tag == b"samp" {
            while r.at + 4 <= end && out.len() < MAX_BRUSHES {
                let len = r.u32()? as usize;
                let brush_end = (r.at.checked_add(len).ok_or_else(short)? + 3) & !3;
                // The brush's id and header before its bounds.
                r.take(if sub == 1 { 47 } else { 301 })?;
                let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
                let depth = r.u16()?;
                let compressed = r.u8()?;
                if let Some(tip) = read_sample(r, top, left, bottom, right, depth, compressed)? {
                    out.push(ImportedBrush {
                        name: String::new(),
                        tip,
                        spacing: None,
                    });
                }
                r.at = brush_end;
            }
        }
        r.at = end;
    }
    Ok(out)
}

/// One sampled brush's pixels, raw or PackBits by row.
fn read_sample(
    r: &mut Be,
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
    depth: u16,
    compressed: u8,
) -> Result<Option<Tip>, FormatError> {
    let w = right.saturating_sub(left);
    let h = bottom.saturating_sub(top);
    if w <= 0 || h <= 0 || w > 8192 || h > 8192 || !(depth == 8 || depth == 16) {
        return Ok(None);
    }
    let (w, h) = (w as usize, h as usize);
    let bpp = usize::from(depth / 8);
    let row = w * bpp;
    let mut px = Vec::with_capacity(row * h);
    if compressed == 0 {
        px.extend_from_slice(r.take(row * h)?);
    } else {
        let counts: Vec<usize> = (0..h)
            .map(|_| r.u16().map(usize::from))
            .collect::<Result<_, _>>()?;
        for c in counts {
            let data = r.take(c)?;
            let mut line = unpack_bits(data, row);
            line.resize(row, 0);
            px.extend_from_slice(&line);
        }
    }
    let gray: Vec<u8> = if bpp == 2 {
        px.as_chunks::<2>().0.iter().map(|p| p[0]).collect()
    } else {
        px
    };
    Ok(tip_from_gray(w as u32, h as u32, gray))
}

fn unpack_bits(data: &[u8], max: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(max);
    let mut i = 0;
    while let Some(&byte) = data.get(i) {
        if out.len() >= max {
            break;
        }
        let n = byte as i8;
        i += 1;
        if n >= 0 {
            let k = n as usize + 1;
            let end = (i + k).min(data.len());
            out.extend_from_slice(data.get(i..end).unwrap_or_default());
            i = end;
        } else if n != -128 {
            let k = (1 - i32::from(n)) as usize;
            if let Some(&v) = data.get(i) {
                out.extend(std::iter::repeat_n(v, k));
            }
            i += 1;
        }
    }
    out.truncate(max);
    out
}

// ------------------------------------------------------------- Procreate ----

/// Reads a Procreate `.brush` (one brush) or `.brushset` (a folder per
/// brush) zip: each brush's `Shape.png` (white is paint) and, from its
/// `Brush.archive`, its name and spacing.
pub fn read_procreate(bytes: &[u8]) -> Result<Vec<ImportedBrush>, FormatError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| FormatError::Invalid(e.to_string()))?;
    let mut folders: Vec<String> = Vec::new();
    for i in 0..zip.len() {
        let Ok(f) = zip.by_index(i) else { continue };
        let Ok(name) = f.name() else { continue };
        let name = name.to_string();
        if name.ends_with("Shape.png") && !name.contains("__MACOSX") {
            folders.push(name.trim_end_matches("Shape.png").to_string());
        }
    }
    folders.sort();
    let mut read = |path: &str, max: u64| -> Option<Vec<u8>> {
        let f = zip.by_name(path).ok()?;
        if f.size() > max {
            return None;
        }
        let mut v = Vec::new();
        f.take(max).read_to_end(&mut v).ok()?;
        Some(v)
    };
    let mut out = Vec::new();
    for dir in folders.iter().take(MAX_BRUSHES) {
        let Some(png) = read(&format!("{dir}Shape.png"), 64 << 20) else {
            continue;
        };
        let Ok(tip) = procreate_shape(&png) else {
            continue;
        };
        let (name, spacing) = read(&format!("{dir}Brush.archive"), 8 << 20)
            .and_then(|a| bplist::keyed_root(&a))
            .map(|root| {
                (
                    root.string("name").unwrap_or_default(),
                    root.real("plotSpacing")
                        .filter(|s| s.is_finite() && *s > 0.0),
                )
            })
            .unwrap_or_default();
        out.push(ImportedBrush {
            name,
            tip,
            // Procreate's spacing is a fraction of the size, like MPaint's.
            spacing: spacing.map(|s| s.clamp(0.01, 2.0) as f32),
        });
    }
    Ok(out)
}

/// A Procreate shape: grey, white is paint, where see-through it is empty.
fn procreate_shape(png: &[u8]) -> Result<Tip, FormatError> {
    let img = image::load_from_memory(png)?.to_rgba8();
    let (w, h) = (img.width(), img.height());
    let gray = img
        .as_raw()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| {
            let l = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
            (l * f32::from(a) / 255.0).round() as u8
        })
        .collect();
    tip_from_gray(w, h, gray).ok_or_else(|| FormatError::Invalid("empty shape".into()))
}

/// Just enough of Apple's binary property lists to read an archived
/// object's name and numbers.
mod bplist {
    #[derive(Clone, Debug)]
    pub enum Value {
        Str(String),
        Real(f64),
        Int(i64),
        Uid(u64),
        Array(Vec<usize>),
        Dict(Vec<(usize, usize)>),
        Other,
    }

    pub struct Plist {
        objects: Vec<Value>,
        top: usize,
    }

    fn uint(b: &[u8]) -> u64 {
        b.iter().fold(0u64, |a, &x| (a << 8) | u64::from(x))
    }

    pub fn parse(b: &[u8]) -> Option<Plist> {
        if !b.starts_with(b"bplist00") || b.len() < 40 {
            return None;
        }
        let t = b.get(b.len() - 32..)?;
        let off_size = usize::from(*t.get(6)?);
        let ref_size = usize::from(*t.get(7)?);
        let n = usize::try_from(uint(t.get(8..16)?)).ok()?;
        let top = usize::try_from(uint(t.get(16..24)?)).ok()?;
        let table = usize::try_from(uint(t.get(24..32)?)).ok()?;
        if n > 1_000_000 || off_size == 0 || ref_size == 0 || off_size > 8 || ref_size > 8 {
            return None;
        }
        let mut objects = Vec::with_capacity(n);
        for i in 0..n {
            let at = table.checked_add(i * off_size)?;
            let off = usize::try_from(uint(b.get(at..at + off_size)?)).ok()?;
            objects.push(object(b, off, ref_size).unwrap_or(Value::Other));
        }
        Some(Plist { objects, top })
    }

    fn length(b: &[u8], at: usize, low: u8) -> Option<(usize, usize)> {
        if low != 0x0F {
            return Some((usize::from(low), at + 1));
        }
        let m = *b.get(at + 1)?;
        let size = 1usize << (m & 0x0F);
        let v = usize::try_from(uint(b.get(at + 2..at + 2 + size)?)).ok()?;
        Some((v, at + 2 + size))
    }

    fn object(b: &[u8], at: usize, rs: usize) -> Option<Value> {
        let m = *b.get(at)?;
        let (hi, low) = (m >> 4, m & 0x0F);
        Some(match hi {
            0x1 => {
                let size = 1usize << low;
                Value::Int(uint(b.get(at + 1..at + 1 + size)?) as i64)
            }
            0x2 => {
                let size = 1usize << low;
                let s = b.get(at + 1..at + 1 + size)?;
                match size {
                    4 => Value::Real(f64::from(f32::from_be_bytes(s.try_into().ok()?))),
                    8 => Value::Real(f64::from_be_bytes(s.try_into().ok()?)),
                    _ => Value::Other,
                }
            }
            0x5 => {
                let (n, s) = length(b, at, low)?;
                Value::Str(String::from_utf8_lossy(b.get(s..s + n)?).into_owned())
            }
            0x6 => {
                let (n, s) = length(b, at, low)?;
                let units: Vec<u16> = b
                    .get(s..s + n * 2)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| u16::from_be_bytes(c))
                    .collect();
                Value::Str(String::from_utf16_lossy(&units))
            }
            0x8 => Value::Uid(uint(b.get(at + 1..at + 2 + usize::from(low))?)),
            0xA => {
                let (n, s) = length(b, at, low)?;
                let refs = (0..n.min(100_000))
                    .map(|i| {
                        b.get(s + i * rs..s + (i + 1) * rs)
                            .and_then(|r| usize::try_from(uint(r)).ok())
                    })
                    .collect::<Option<Vec<_>>>()?;
                Value::Array(refs)
            }
            0xD => {
                let (n, s) = length(b, at, low)?;
                let n = n.min(100_000);
                let r = |i: usize| {
                    b.get(s + i * rs..s + (i + 1) * rs)
                        .and_then(|r| usize::try_from(uint(r)).ok())
                };
                let pairs = (0..n)
                    .map(|i| Some((r(i)?, r(n + i)?)))
                    .collect::<Option<Vec<_>>>()?;
                Value::Dict(pairs)
            }
            _ => Value::Other,
        })
    }

    impl Plist {
        fn get(&self, i: usize) -> Option<&Value> {
            self.objects.get(i)
        }
        fn key_of(&self, dict: usize, key: &str) -> Option<usize> {
            let Value::Dict(pairs) = self.get(dict)? else {
                return None;
            };
            pairs
                .iter()
                .find(|(k, _)| matches!(self.get(*k), Some(Value::Str(s)) if s == key))
                .map(|(_, v)| *v)
        }
    }

    /// The root object of an NSKeyedArchiver archive.
    pub struct Root {
        plist: Plist,
        archived: Vec<usize>,
        root: usize,
    }

    pub fn keyed_root(b: &[u8]) -> Option<Root> {
        let plist = parse(b)?;
        let objs = plist.key_of(plist.top, "$objects")?;
        let Some(Value::Array(archived)) = plist.get(objs).cloned() else {
            return None;
        };
        let top = plist.key_of(plist.top, "$top")?;
        let root_ref = plist.key_of(top, "root")?;
        let Some(Value::Uid(uid)) = plist.get(root_ref).cloned() else {
            return None;
        };
        let root = *archived.get(usize::try_from(uid).ok()?)?;
        Some(Root {
            plist,
            archived,
            root,
        })
    }

    impl Root {
        fn value(&self, key: &str) -> Option<Value> {
            let v = self.plist.key_of(self.root, key)?;
            match self.plist.get(v)?.clone() {
                Value::Uid(u) => {
                    let i = *self.archived.get(usize::try_from(u).ok()?)?;
                    self.plist.get(i).cloned()
                }
                other => Some(other),
            }
        }

        pub fn string(&self, key: &str) -> Option<String> {
            match self.value(key)? {
                Value::Str(s) if s != "$null" => Some(s.trim().chars().take(60).collect()),
                _ => None,
            }
        }

        pub fn real(&self, key: &str) -> Option<f64> {
            match self.value(key)? {
                Value::Real(v) => Some(v),
                Value::Int(v) => Some(v as f64),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Write;

    fn disc(n: u32) -> Vec<u8> {
        (0..n * n)
            .map(|i| {
                let (x, y) = (
                    (i % n) as f32 - n as f32 / 2.0,
                    (i / n) as f32 - n as f32 / 2.0,
                );
                if x.hypot(y) < n as f32 / 3.0 { 255 } else { 0 }
            })
            .collect()
    }

    fn pack(row: &[u8]) -> Vec<u8> {
        // Literal runs of up to 128 bytes.
        let mut out = Vec::new();
        for c in row.chunks(128) {
            out.push((c.len() - 1) as u8);
            out.extend_from_slice(c);
        }
        out
    }

    #[test]
    fn photoshop_v6_sampled_brush() {
        let n = 30u32;
        let px = disc(n);
        let mut brush = Vec::new();
        brush.extend_from_slice(&[0u8; 47]);
        for v in [0i32, 0, n as i32, n as i32] {
            brush.extend_from_slice(&v.to_be_bytes());
        }
        brush.extend_from_slice(&8u16.to_be_bytes());
        brush.push(1);
        let rows: Vec<Vec<u8>> = px.chunks(n as usize).map(pack).collect();
        for r in &rows {
            brush.extend_from_slice(&(r.len() as u16).to_be_bytes());
        }
        for r in &rows {
            brush.extend_from_slice(r);
        }
        while brush.len() % 4 != 0 {
            brush.push(0);
        }
        let mut samp = Vec::new();
        samp.extend_from_slice(&(brush.len() as u32).to_be_bytes());
        samp.extend_from_slice(&brush);
        let mut f = Vec::new();
        f.extend_from_slice(&6u16.to_be_bytes());
        f.extend_from_slice(&1u16.to_be_bytes());
        f.extend_from_slice(b"8BIMsamp");
        f.extend_from_slice(&(samp.len() as u32).to_be_bytes());
        f.extend_from_slice(&samp);
        let b = import_brushes(&f).unwrap();
        assert_eq!(b.len(), 1);
        let t = &b[0].tip;
        // Trimmed to the disc.
        assert!(t.width <= 21 && t.width >= 19, "{}", t.width);
        assert_eq!(
            t.alpha[(t.height / 2 * t.width + t.width / 2) as usize],
            255
        );
    }

    #[test]
    fn photoshop_v2_sampled_brush_with_name() {
        let n = 12u32;
        let px = disc(n);
        let mut body = Vec::new();
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&25u16.to_be_bytes());
        let name: Vec<u16> = "Leaf".encode_utf16().collect();
        body.extend_from_slice(&(name.len() as u32).to_be_bytes());
        for u in name {
            body.extend_from_slice(&u.to_be_bytes());
        }
        body.push(1);
        body.extend_from_slice(&[0; 8]);
        for v in [0i32, 0, n as i32, n as i32] {
            body.extend_from_slice(&v.to_be_bytes());
        }
        body.extend_from_slice(&8u16.to_be_bytes());
        body.push(0);
        body.extend_from_slice(&px);
        let mut f = Vec::new();
        f.extend_from_slice(&2u16.to_be_bytes());
        f.extend_from_slice(&1u16.to_be_bytes());
        f.extend_from_slice(&2u16.to_be_bytes());
        f.extend_from_slice(&(body.len() as u32).to_be_bytes());
        f.extend_from_slice(&body);
        let b = read_abr(&f).unwrap();
        assert_eq!(b[0].name, "Leaf");
        assert_eq!(b[0].spacing, Some(0.25));
    }

    #[test]
    fn procreate_brushset_and_pictures() {
        let mut shape = image::GrayImage::new(40, 40);
        for (x, y, p) in shape.enumerate_pixels_mut() {
            p.0 = [if (x as i32 - 20).abs() < 6 && (y as i32 - 20).abs() < 14 {
                255
            } else {
                0
            }];
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageLuma8(shape)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        for dir in ["A1/", "B2/"] {
            zip.start_file(format!("{dir}Shape.png"), opts).unwrap();
            zip.write_all(&png).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let b = import_brushes(&bytes).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!((b[0].tip.width, b[0].tip.height), (11, 27));
        // A black mark on white: dark is paint.
        let mut img = image::RgbaImage::from_pixel(30, 30, image::Rgba([255, 255, 255, 255]));
        img.put_pixel(15, 15, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(16, 15, image::Rgba([0, 0, 0, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let t = import_brushes(&png).unwrap().remove(0).tip;
        assert_eq!((t.width, t.height), (2, 1));
        assert_eq!(t.alpha, vec![255, 255]);
        assert!(import_brushes(b"hello").is_err());
    }

    #[test]
    fn keyed_archive_name() {
        // A hand-made archive: {"$objects": ["$null", {"name": UID(2)}, "Ink"],
        //  "$top": {"root": UID(1)}}
        let mut objs: Vec<Vec<u8>> = Vec::new();
        let s = |t: &str| {
            let mut v = vec![0x50 | t.len() as u8];
            v.extend_from_slice(t.as_bytes());
            v
        };
        objs.push(vec![0xD2, 1, 2, 3, 4]); // 0 top dict: $objects, $top -> 3, 4
        objs.push(s("$objects")); // 1
        objs.push(s("$top")); // 2
        objs.push(vec![0xA3, 5, 6, 9]); // 3 array: $null, root dict, "Ink"
        objs.push(vec![0xD1, 7, 8]); // 4 $top dict: root -> UID 1
        objs.push(s("$null")); // 5
        objs.push(vec![0xD1, 10, 11]); // 6 root dict: name -> UID 2
        objs.push(s("root")); // 7
        objs.push(vec![0x80, 1]); // 8 UID 1
        objs.push(s("Ink")); // 9
        objs.push(s("name")); // 10
        objs.push(vec![0x80, 2]); // 11 UID 2
        let mut b = b"bplist00".to_vec();
        let mut offsets = Vec::new();
        for o in &objs {
            offsets.push(b.len() as u8);
            b.extend_from_slice(o);
        }
        let table = b.len();
        b.extend_from_slice(&offsets);
        let mut trailer = vec![0u8; 6];
        trailer.push(1);
        trailer.push(1);
        trailer.extend_from_slice(&(objs.len() as u64).to_be_bytes());
        trailer.extend_from_slice(&0u64.to_be_bytes());
        trailer.extend_from_slice(&(table as u64).to_be_bytes());
        b.extend_from_slice(&trailer);
        let root = bplist::keyed_root(&b).unwrap();
        assert_eq!(root.string("name").as_deref(), Some("Ink"));
    }
}
