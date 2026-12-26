//! Photoshop (`.psd`) export, so a drawing opens with its layers in
//! Photoshop, Affinity, Procreate, Krita, GIMP, Photopea and most other
//! painting apps.
//!
//! What is written, following Adobe's published file format:
//! - an 8-bit RGB image, version 1 (so at most 30 000 pixels a side; MPaint
//!   canvases are smaller);
//! - one layer per MPaint layer, cut to its painted area, with its name
//!   (also as Unicode), opacity, visibility and blend mode, plus the paper
//!   colour as a locked-looking bottom layer named "Paper";
//! - every channel packed with PackBits, as Photoshop itself does;
//! - the flattened picture, which apps that don't read layers show.
//!
//! Blend modes Photoshop lacks (MPaint's Add, Subtract, Divide) map to the
//! nearest it has. Reading is in `psd_read`.

use std::io::Write;

use mpaint_core::{BlendMode, TILE_SIZE};

use crate::document::LayerData;
use crate::{Document, FormatError, flatten, invalid};

/// The largest side a version 1 PSD may have.
const PSD_MAX_SIDE: u32 = 30_000;

/// Photoshop's four-letter code for a blend mode.
fn blend_key(m: BlendMode) -> &'static [u8; 4] {
    match m {
        BlendMode::Normal => b"norm",
        BlendMode::Multiply => b"mul ",
        BlendMode::Screen => b"scrn",
        BlendMode::Overlay => b"over",
        BlendMode::Darken => b"dark",
        BlendMode::Lighten => b"lite",
        BlendMode::ColorDodge => b"div ",
        BlendMode::ColorBurn => b"idiv",
        BlendMode::HardLight => b"hLit",
        BlendMode::SoftLight => b"sLit",
        BlendMode::Difference => b"diff",
        BlendMode::Exclusion => b"smud",
        BlendMode::Hue => b"hue ",
        BlendMode::Saturation => b"sat ",
        BlendMode::Color => b"colr",
        BlendMode::Luminosity => b"lum ",
        BlendMode::Add | BlendMode::LinearDodge => b"lddg",
        BlendMode::Subtract => b"fsub",
        BlendMode::Divide => b"fdiv",
        BlendMode::LinearBurn => b"lbrn",
        BlendMode::LinearLight => b"lLit",
        BlendMode::VividLight => b"vLit",
        BlendMode::PinLight => b"pLit",
        BlendMode::HardMix => b"hMix",
        BlendMode::DarkerColor => b"dkCl",
        BlendMode::LighterColor => b"lgCl",
    }
}

/// PackBits, the run-length packing PSD uses: runs of one byte, and stretches
/// of different bytes, each at most 128 long.
pub(crate) fn packbits(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        // A run of the same byte?
        let b = row.get(i).copied().unwrap_or(0);
        let mut run = 1;
        while run < 128 && row.get(i + run) == Some(&b) {
            run += 1;
        }
        if run >= 2 {
            out.push((1i16 - run as i16) as u8);
            out.push(b);
            i += run;
            continue;
        }
        // Literal bytes until the next run of three or the limit.
        let start = i;
        let mut n = 0;
        while n < 128 && i < row.len() {
            let v = row.get(i);
            if v.is_some() && v == row.get(i + 1) && v == row.get(i + 2) {
                break;
            }
            i += 1;
            n += 1;
        }
        out.push((n - 1) as u8);
        out.extend_from_slice(row.get(start..i).unwrap_or_default());
    }
}

/// One channel's rows, packed: the row byte counts, then the rows.
fn pack_channel(
    width: u32,
    height: u32,
    mut row: impl FnMut(u32, &mut Vec<u8>),
) -> (Vec<u16>, Vec<u8>) {
    let mut counts = Vec::with_capacity(height as usize);
    let mut data = Vec::new();
    let mut buf = Vec::with_capacity(width as usize);
    for y in 0..height {
        buf.clear();
        row(y, &mut buf);
        let before = data.len();
        packbits(&buf, &mut data);
        counts.push((data.len() - before) as u16);
    }
    (counts, data)
}

/// Straight colour from premultiplied.
fn unpremultiply(p: [u8; 4]) -> [u8; 4] {
    let a = p[3];
    if a == 0 {
        return [0; 4];
    }
    let un = |c: u8| ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8;
    [un(p[0]), un(p[1]), un(p[2]), a]
}

struct PsdLayer {
    name: String,
    rect: (u32, u32, u32, u32),
    opacity: u8,
    visible: bool,
    blend: &'static [u8; 4],
    clipped: bool,
    alpha_locked: bool,
    /// Alpha, red, green, blue, each packed.
    channels: Vec<(i16, Vec<u16>, Vec<u8>)>,
}

fn layer_rect(layer: &LayerData, doc: &Document) -> Option<(u32, u32, u32, u32)> {
    let ts = TILE_SIZE;
    let r = layer.tiles.keys().filter(|tc| doc.on_canvas(**tc)).fold(
        None,
        |acc: Option<(u32, u32, u32, u32)>, tc| {
            let (x, y) = (tc.x as u32 * ts, tc.y as u32 * ts);
            let (x1, y1) = ((x + ts).min(doc.width), (y + ts).min(doc.height));
            Some(match acc {
                None => (x, y, x1, y1),
                Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x1), d.max(y1)),
            })
        },
    )?;
    (r.2 > r.0 && r.3 > r.1).then_some(r)
}

fn build_layer(
    name: &str,
    rect: Option<(u32, u32, u32, u32)>,
    opacity: f32,
    visible: bool,
    blend: BlendMode,
    px: impl Fn(u32, u32) -> [u8; 4],
) -> PsdLayer {
    let mut channels = Vec::new();
    if let Some((x0, y0, x1, y1)) = rect {
        for (id, c) in [(-1i16, 3usize), (0, 0), (1, 1), (2, 2)] {
            let (counts, data) = pack_channel(x1 - x0, y1 - y0, |y, buf| {
                for x in x0..x1 {
                    buf.push(px(x, y0 + y).get(c).copied().unwrap_or(0));
                }
            });
            channels.push((id, counts, data));
        }
    } else {
        for id in [-1i16, 0, 1, 2] {
            channels.push((id, Vec::new(), Vec::new()));
        }
    }
    PsdLayer {
        name: name.to_string(),
        rect: rect.unwrap_or((0, 0, 0, 0)),
        opacity: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
        visible,
        blend: blend_key(blend),
        clipped: false,
        alpha_locked: false,
        channels,
    }
}

/// A Pascal string, padded so its length byte and text fill a multiple of
/// four bytes. Photoshop keeps 255 bytes at most; the full name goes in the
/// Unicode block.
fn pascal_name(name: &str) -> Vec<u8> {
    let mut bytes: Vec<u8> = name
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() {
                c as u8
            } else {
                b'?'
            }
        })
        .take(255)
        .collect();
    let mut out = vec![bytes.len() as u8];
    out.append(&mut bytes);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

fn unicode_name(name: &str) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut body = Vec::with_capacity(4 + units.len() * 2);
    body.extend_from_slice(&(units.len() as u32).to_be_bytes());
    for u in units {
        body.extend_from_slice(&u.to_be_bytes());
    }
    if body.len() % 2 != 0 {
        body.push(0);
    }
    let mut out = Vec::with_capacity(12 + body.len());
    out.extend_from_slice(b"8BIMluni");
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// Writes `doc` as a Photoshop file.
pub fn save_psd<W: Write>(doc: &Document, mut out: W) -> Result<(), FormatError> {
    // Masks are applied to their layers, and groups' visibility and
    // opacity to theirs.
    let mut doc = doc.with_masks_applied();
    doc.validate()?;
    for l in &mut doc.layers {
        if let Some(g) = doc.groups.iter().find(|g| g.id == l.group && l.group != 0) {
            l.visible &= g.visible;
            l.opacity *= g.opacity;
        }
    }
    if doc.width > PSD_MAX_SIDE || doc.height > PSD_MAX_SIDE {
        return Err(invalid("too big for a PSD file"));
    }
    let (w, h) = (doc.width, doc.height);

    // The paper first, then the layers, bottom first as PSD lists them.
    let bg = doc.background.sanitized();
    let paper = [bg.r, bg.g, bg.b, 1.0].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let mut layers = vec![build_layer(
        "Paper",
        Some((0, 0, w, h)),
        1.0,
        true,
        BlendMode::Normal,
        |_, _| paper,
    )];
    for l in &doc.layers {
        let mut p = build_layer(
            &l.name,
            layer_rect(l, &doc),
            l.opacity,
            l.visible,
            l.blend,
            |x, y| unpremultiply(l.pixel(x, y)),
        );
        p.clipped = l.clipped;
        p.alpha_locked = l.alpha_locked;
        layers.push(p);
    }

    // Layer records and their channel data.
    let mut info = Vec::new();
    info.extend_from_slice(&(layers.len() as i16).to_be_bytes());
    for l in &layers {
        let (x0, y0, x1, y1) = l.rect;
        for v in [y0, x0, y1, x1] {
            info.extend_from_slice(&(v as i32).to_be_bytes());
        }
        info.extend_from_slice(&(l.channels.len() as u16).to_be_bytes());
        for (id, counts, data) in &l.channels {
            let len = if counts.is_empty() {
                2
            } else {
                2 + counts.len() * 2 + data.len()
            };
            info.extend_from_slice(&id.to_be_bytes());
            info.extend_from_slice(&(len as u32).to_be_bytes());
        }
        info.extend_from_slice(b"8BIM");
        info.extend_from_slice(l.blend);
        info.push(l.opacity);
        info.push(u8::from(l.clipped)); // 0: base, 1: clipped to the layer below
        // Bit 0 protects transparency, bit 1 hides the layer, bit 3 says
        // bit 4 is meaningful.
        info.push(0x08 | u8::from(l.alpha_locked) | if l.visible { 0 } else { 0x02 });
        info.push(0);
        let mut extra = Vec::new();
        extra.extend_from_slice(&0u32.to_be_bytes()); // no layer mask
        extra.extend_from_slice(&0u32.to_be_bytes()); // no blending ranges
        extra.extend_from_slice(&pascal_name(&l.name));
        extra.extend_from_slice(&unicode_name(&l.name));
        info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        info.extend_from_slice(&extra);
    }
    for l in &layers {
        for (_, counts, data) in &l.channels {
            if counts.is_empty() {
                info.extend_from_slice(&0u16.to_be_bytes()); // raw, no rows
                continue;
            }
            info.extend_from_slice(&1u16.to_be_bytes()); // PackBits
            for c in counts {
                info.extend_from_slice(&c.to_be_bytes());
            }
            info.extend_from_slice(data);
        }
    }
    if info.len() % 2 != 0 {
        info.push(0);
    }

    // Header.
    out.write_all(b"8BPS")?;
    out.write_all(&1u16.to_be_bytes())?;
    out.write_all(&[0; 6])?;
    out.write_all(&3u16.to_be_bytes())?; // R, G, B: the flattened picture is opaque
    out.write_all(&h.to_be_bytes())?;
    out.write_all(&w.to_be_bytes())?;
    out.write_all(&8u16.to_be_bytes())?;
    out.write_all(&3u16.to_be_bytes())?; // RGB
    out.write_all(&0u32.to_be_bytes())?; // colour mode data
    out.write_all(&0u32.to_be_bytes())?; // image resources
    // Layer and mask information.
    out.write_all(&((4 + info.len() + 4) as u32).to_be_bytes())?;
    out.write_all(&(info.len() as u32).to_be_bytes())?;
    out.write_all(&info)?;
    out.write_all(&0u32.to_be_bytes())?; // global layer mask
    // The flattened picture, planar, each channel packed.
    let flat = flatten(&doc, false);
    let packed: Vec<(Vec<u16>, Vec<u8>)> = (0..3)
        .map(|c| {
            pack_channel(w, h, |y, buf| {
                let row = (y * w * 4) as usize;
                for x in 0..w as usize {
                    buf.push(flat.get(row + x * 4 + c).copied().unwrap_or(0));
                }
            })
        })
        .collect();
    out.write_all(&1u16.to_be_bytes())?;
    for (counts, _) in &packed {
        for c in counts {
            out.write_all(&c.to_be_bytes())?;
        }
    }
    for (_, data) in &packed {
        out.write_all(data)?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpaint_core::{Color, TileCoord};

    fn unpack(mut data: &[u8], len: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while out.len() < len {
            let n = data[0] as i8;
            data = &data[1..];
            if n >= 0 {
                let k = n as usize + 1;
                out.extend_from_slice(&data[..k]);
                data = &data[k..];
            } else if n != -128 {
                out.extend(std::iter::repeat_n(data[0], (1 - n as isize) as usize));
                data = &data[1..];
            }
        }
        out
    }

    #[test]
    fn packbits_round_trips() {
        let rows: [Vec<u8>; 5] = [
            vec![],
            vec![7],
            vec![1, 2, 3, 4, 5],
            vec![9; 300],
            (0..1000)
                .map(|i| if i % 50 < 20 { 4 } else { (i * 7) as u8 })
                .collect(),
        ];
        for r in rows {
            let mut p = Vec::new();
            packbits(&r, &mut p);
            assert_eq!(unpack(&p, r.len()), r);
            assert!(p.len() <= r.len() + r.len() / 128 + 1);
        }
    }

    /// Reads back what a PSD reader would see, to check the layout.
    struct Read<'a>(&'a [u8]);
    impl Read<'_> {
        fn take(&mut self, n: usize) -> &[u8] {
            let (a, b) = self.0.split_at(n);
            self.0 = b;
            a
        }
        fn u16(&mut self) -> u16 {
            u16::from_be_bytes(self.take(2).try_into().unwrap())
        }
        fn u32(&mut self) -> u32 {
            u32::from_be_bytes(self.take(4).try_into().unwrap())
        }
    }

    #[test]
    fn writes_layers_names_and_merged_picture() {
        let mut doc = Document::new(300, 200, Color::WHITE);
        let mut l = LayerData::new("Inks ✏️");
        l.opacity = 0.5;
        l.blend = BlendMode::Multiply;
        // One tile at (1, 0) of solid half-transparent red.
        let mut tile = vec![0u8; crate::TILE_BYTES];
        for p in tile.as_chunks_mut::<4>().0 {
            p.copy_from_slice(&[128, 0, 0, 128]);
        }
        l.tiles.insert(TileCoord::new(1, 0), tile);
        let mut hidden = LayerData::new("Empty");
        hidden.visible = false;
        hidden.clipped = true;
        hidden.alpha_locked = true;
        doc.layers = vec![l, hidden];
        let mut out = Vec::new();
        save_psd(&doc, &mut out).unwrap();

        let mut r = Read(&out);
        assert_eq!(r.take(4), b"8BPS");
        assert_eq!(r.u16(), 1);
        r.take(6);
        assert_eq!(r.u16(), 3);
        assert_eq!((r.u32(), r.u32()), (200, 300));
        assert_eq!((r.u16(), r.u16()), (8, 3));
        assert_eq!(r.u32(), 0);
        assert_eq!(r.u32(), 0);
        let section = r.u32() as usize;
        let mut s = Read(r.take(section));
        let info_len = s.u32() as usize;
        let mut info = Read(s.take(info_len));
        assert_eq!(info.u16(), 3, "paper and two layers");
        let mut names = Vec::new();
        let mut rects = Vec::new();
        let mut lens = Vec::new();
        for _ in 0..3 {
            let rect: Vec<u32> = (0..4).map(|_| info.u32()).collect();
            rects.push(rect);
            assert_eq!(info.u16(), 4);
            let mut l = Vec::new();
            for _ in 0..4 {
                info.u16();
                l.push(info.u32() as usize);
            }
            lens.push(l);
            assert_eq!(info.take(4), b"8BIM");
            let key = info.take(4).to_vec();
            let opacity = info.take(1)[0];
            let clipping = info.take(1)[0];
            let flags = info.take(1)[0];
            info.take(1);
            let extra = info.u32() as usize;
            let mut e = Read(info.take(extra));
            e.u32();
            e.u32();
            let n = e.take(1)[0] as usize;
            let short = String::from_utf8(e.take(n).to_vec()).unwrap();
            names.push((short, key, opacity, flags, clipping));
        }
        assert_eq!(names[0].0, "Paper");
        assert_eq!(names[1].0, "Inks ??", "non-ASCII is in the Unicode block");
        assert_eq!(&names[1].1, b"mul ");
        assert_eq!(names[1].2, 128);
        assert_eq!(names[2].3 & 0x02, 0x02, "hidden");
        assert_eq!(names[2].3 & 0x01, 0x01, "transparency protected");
        assert_eq!(names[2].4, 1, "clipped");
        assert_eq!((names[1].3 & 0x01, names[1].4), (0, 0));
        // The inks layer covers just its painted tile, cut to the canvas.
        assert_eq!(rects[1], vec![0, 256, 200, 300]);
        assert_eq!(rects[2], vec![0, 0, 0, 0]);
        // Its red channel unpacks to straight full red.
        for l in &lens[0] {
            info.take(*l);
        }
        let alpha_len = lens[1][0];
        info.take(alpha_len);
        let red = info.take(lens[1][1]);
        let mut rr = Read(red);
        assert_eq!(rr.u16(), 1);
        let counts: Vec<usize> = (0..200).map(|_| rr.u16() as usize).collect();
        let first = unpack(rr.take(counts[0]), 44);
        assert_eq!(first, vec![255; 44]);
        // The merged picture follows the global mask block.
        s.u32();
        assert_eq!(r.u16(), 1);
        let counts: Vec<usize> = (0..600).map(|_| r.u16() as usize).collect();
        let red_row0 = unpack(r.take(counts[0]), 300);
        // White paper on the left; red multiplied at half opacity on the right.
        assert_eq!(red_row0[0], 255);
        assert_eq!(red_row0[299], 255);
        let total: usize = counts.iter().sum();
        let _ = r.take(total - counts[0]);
        assert!(r.0.is_empty(), "nothing left over");
    }
}
