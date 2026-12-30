//! SVG and PDF with sharp lines: stroke layers become filled outlines that
//! stay crisp at any size, other layers go in as pictures.
//!
//! What stays a picture: painted layers, stroke layers with eraser strokes
//! or tile-mode strokes, clipped layers and layers under a layer mask.
//! Adjustment layers are left out. Brush texture, softness and picture tips
//! become solid outlines in the sharp parts.

use std::fmt::Write as _;
use std::io::Write as _;

use mpaint_core::{BlendMode, Point, TILE_SIZE, TileCoord, vector::VectorStroke};

use crate::document::LayerData;
use crate::{Document, FormatError};

/// One filled outline: closed polygons filled with the non-zero rule.
#[derive(Clone, Debug)]
struct Shape {
    polys: Vec<Vec<Point>>,
    rgb: [u8; 3],
    alpha: f32,
}

#[derive(Clone, Debug)]
enum Content {
    Sharp(Vec<Shape>),
    /// Straight RGBA covering `x, y, w, h` of the canvas.
    Picture {
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        rgba: Vec<u8>,
    },
}

#[derive(Clone, Debug)]
struct Item {
    name: String,
    opacity: f32,
    blend: BlendMode,
    content: Content,
}

/// The radius of a stroke at a pen pressure.
fn radius_at(s: &VectorStroke, pressure: f32) -> f32 {
    (s.brush.radius * s.brush.size_pressure.eval(pressure)).max(0.3)
}

/// The stroke's line and every symmetric copy, as points with radii.
fn copies(s: &VectorStroke) -> Vec<Vec<(Point, f32)>> {
    let dabs: Vec<mpaint_core::Dab> = s
        .samples
        .iter()
        .map(|p| mpaint_core::Dab {
            x: p.x,
            y: p.y,
            radius: radius_at(s, p.pressure),
            hardness: 1.0,
            color: [0.0; 4],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        })
        .collect();
    let n = s.symmetry.copies().max(1);
    let all = s.symmetry.apply(&dabs);
    (0..n)
        .map(|k| {
            all.iter()
                .skip(k)
                .step_by(n)
                .map(|d| (Point::new(d.x, d.y), d.radius))
                .collect()
        })
        .collect()
}

fn circle(c: Point, r: f32) -> Vec<Point> {
    let n = ((r * 1.5) as usize).clamp(12, 48);
    (0..n)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / n as f32;
            Point::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

/// A variable-width outline round a line of points with radii.
fn outline(line: &[(Point, f32)]) -> Vec<Point> {
    // Drop points too close to the last kept one.
    let mut pts: Vec<(Point, f32)> = Vec::with_capacity(line.len());
    for &(p, r) in line {
        match pts.last() {
            Some(&(q, qr)) if p.distance(q) < (0.15 * r.min(qr)).max(0.6) => {}
            _ => pts.push((p, r)),
        }
    }
    if let (Some(&last), Some(&(kept, _))) = (line.last(), pts.last())
        && last.0.distance(kept) > 0.01
        && pts.len() > 1
    {
        pts.push(last);
    }
    let (Some(&(first, fr)), Some(&(end, er))) = (pts.first(), pts.last()) else {
        return Vec::new();
    };
    if pts.len() < 2 {
        return circle(first, fr);
    }
    // The way the line goes at each point, and its left-hand normal.
    let dir = |i: usize| -> (f32, f32) {
        let a = pts.get(i.saturating_sub(1)).map_or(first, |p| p.0);
        let b = pts.get((i + 1).min(pts.len() - 1)).map_or(end, |p| p.0);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len = dx.hypot(dy).max(1e-6);
        (dx / len, dy / len)
    };
    let mut left = Vec::with_capacity(pts.len());
    let mut right = Vec::with_capacity(pts.len());
    for (i, &(p, r)) in pts.iter().enumerate() {
        let (dx, dy) = dir(i);
        left.push(Point::new(p.x + dy * r, p.y - dx * r));
        right.push(Point::new(p.x - dy * r, p.y + dx * r));
    }
    let cap = |c: Point, r: f32, from: (f32, f32)| -> Vec<Point> {
        // Half a circle starting at angle `from`, turning clockwise in
        // screen space (y down) by pi.
        let start = from.1.atan2(from.0);
        let n = ((r * 0.8) as usize).clamp(6, 24);
        (1..n)
            .map(|i| {
                let a = start + i as f32 * std::f32::consts::PI / n as f32;
                Point::new(c.x + r * a.cos(), c.y + r * a.sin())
            })
            .collect()
    };
    let (ex, ey) = dir(pts.len() - 1);
    let (sx, sy) = dir(0);
    let mut poly = left;
    poly.extend(cap(end, er, (ey, -ex)));
    poly.extend(right.into_iter().rev());
    poly.extend(cap(first, fr, (-sy, sx)));
    poly
}

fn stroke_shape(s: &VectorStroke) -> Shape {
    let c = s.color.sanitized();
    let rgb = [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Shape {
        polys: copies(s)
            .iter()
            .map(|l| outline(l))
            .filter(|p| p.len() > 2)
            .collect(),
        rgb,
        alpha: (s.brush.opacity * c.a).clamp(0.0, 1.0),
    }
}

/// The layer's pixels as straight RGBA over the box its paint covers, with
/// its clipping base and layer mask applied. `None` when it has no paint.
fn layer_picture(doc: &Document, li: usize) -> Option<Content> {
    let layer = doc.layers.get(li)?;
    let ts = TILE_SIZE as usize;
    let (cw, ch) = (doc.width as usize, doc.height as usize);
    // The paint's box, in whole tiles.
    let mut tiles: Vec<(&TileCoord, &Vec<u8>)> = layer
        .tiles
        .iter()
        .filter(|(_, t)| t.as_chunks::<4>().0.iter().any(|p| p[3] != 0))
        .collect();
    tiles.retain(|(c, _)| {
        c.x >= 0 && c.y >= 0 && (c.x as usize) * ts < cw && (c.y as usize) * ts < ch
    });
    if tiles.is_empty() {
        return None;
    }
    let base = if layer.clipped {
        doc.layers
            .get(..li)
            .unwrap_or(&[])
            .iter()
            .rev()
            .find(|l| !l.clipped && !l.mask)
    } else {
        None
    };
    let hide = doc.layers.get(li + 1).filter(|m| m.mask && m.visible);
    let x0 = tiles.iter().map(|(c, _)| c.x as usize).min()? * ts;
    let y0 = tiles.iter().map(|(c, _)| c.y as usize).min()? * ts;
    let x1 = ((tiles.iter().map(|(c, _)| c.x as usize).max()? + 1) * ts).min(cw);
    let y1 = ((tiles.iter().map(|(c, _)| c.y as usize).max()? + 1) * ts).min(ch);
    let (w, h) = (x1 - x0, y1 - y0);
    let mut rgba = vec![0u8; w * h * 4];
    let alpha_of = |l: &LayerData, c: &TileCoord, i: usize| -> f32 {
        l.tiles
            .get(c)
            .and_then(|t| t.get(i * 4 + 3))
            .map_or(0.0, |v| f32::from(*v) / 255.0)
    };
    for (c, tile) in &tiles {
        let (tx, ty) = (c.x as usize * ts, c.y as usize * ts);
        for (i, px) in tile.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (tx + i % ts, ty + i / ts);
            if x >= x1 || y >= y1 || px[3] == 0 {
                continue;
            }
            let mut k = 1.0;
            if let Some(b) = base {
                k *= alpha_of(b, c, i);
            } else if layer.clipped {
                k = 0.0;
            }
            if let Some(m) = hide {
                k *= 1.0 - alpha_of(m, c, i);
            }
            let a = f32::from(px[3]) / 255.0;
            let o = ((y - y0) * w + (x - x0)) * 4;
            if let Some(d) = rgba.get_mut(o..o + 4) {
                for (dv, sv) in d.iter_mut().zip(px.iter().take(3)) {
                    *dv = ((f32::from(*sv) / 255.0 / a).clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                if let Some(da) = d.get_mut(3) {
                    *da = (a * k * 255.0).round() as u8;
                }
            }
        }
    }
    Some(Content::Picture {
        x: x0 as u32,
        y: y0 as u32,
        w: w as u32,
        h: h as u32,
        rgba,
    })
}

/// What goes in the file, bottom to top.
fn plan(doc: &Document) -> Vec<Item> {
    let mut items = Vec::new();
    for (li, layer) in doc.layers.iter().enumerate() {
        if layer.mask {
            continue;
        }
        let (visible, opacity) = match doc.groups.iter().find(|g| g.id == layer.group) {
            Some(g) if layer.group != 0 => (layer.visible && g.visible, layer.opacity * g.opacity),
            _ => (layer.visible, layer.opacity),
        };
        if !visible || opacity <= 0.0 {
            continue;
        }
        let data = layer.strokes.as_deref();
        if data.and_then(mpaint_core::adjust::decode).is_some() {
            continue;
        }
        let masked = doc.layers.get(li + 1).is_some_and(|m| m.mask && m.visible);
        let strokes = data.and_then(mpaint_core::vector::decode);
        let content = match strokes {
            Some(s) if !layer.clipped && !masked && !s.iter().any(|v| v.erase || v.wrap) => {
                Some(Content::Sharp(
                    s.iter()
                        .map(stroke_shape)
                        .filter(|sh| !sh.polys.is_empty())
                        .collect(),
                ))
            }
            _ => layer_picture(doc, li),
        };
        if let Some(content) = content {
            items.push(Item {
                name: layer.name.clone(),
                opacity,
                blend: layer.blend,
                content,
            });
        }
    }
    items
}

fn blend_name(b: BlendMode) -> &'static str {
    match b {
        BlendMode::Normal => "Normal",
        BlendMode::Multiply => "Multiply",
        BlendMode::Screen => "Screen",
        BlendMode::Overlay => "Overlay",
        BlendMode::Darken => "Darken",
        BlendMode::Lighten => "Lighten",
        BlendMode::ColorDodge => "ColorDodge",
        BlendMode::ColorBurn => "ColorBurn",
        BlendMode::HardLight => "HardLight",
        BlendMode::SoftLight => "SoftLight",
        BlendMode::Difference => "Difference",
        BlendMode::Exclusion => "Exclusion",
        BlendMode::Hue => "Hue",
        BlendMode::Saturation => "Saturation",
        BlendMode::Color => "Color",
        BlendMode::Luminosity => "Luminosity",
        // Closest of the modes SVG and PDF know.
        BlendMode::Add | BlendMode::LinearDodge | BlendMode::LighterColor => "Screen",
        BlendMode::Subtract | BlendMode::LinearBurn | BlendMode::DarkerColor => "Multiply",
        BlendMode::Divide => "ColorDodge",
        BlendMode::LinearLight
        | BlendMode::VividLight
        | BlendMode::PinLight
        | BlendMode::HardMix => "HardLight",
    }
}

fn css_blend(b: BlendMode) -> String {
    let n = blend_name(b);
    let mut out = String::new();
    for (i, ch) in n.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push('-');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

fn xml_escape(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, FormatError> {
    crate::encode_png(w, h, rgba)
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let (chunks, rest) = bytes.as_chunks::<3>();
    let enc = |v: u32, n: usize, out: &mut String| {
        for i in 0..4 {
            if i <= n {
                let idx = (v >> (18 - 6 * i)) & 63;
                out.push(T.get(idx as usize).copied().map_or('A', char::from));
            } else {
                out.push('=');
            }
        }
    };
    for c in chunks {
        enc(
            u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]),
            3,
            &mut out,
        );
    }
    match rest {
        [a] => enc(u32::from(*a) << 16, 1, &mut out),
        [a, b] => enc(u32::from(*a) << 16 | u32::from(*b) << 8, 2, &mut out),
        _ => {}
    }
    out
}

fn path_data(polys: &[Vec<Point>]) -> String {
    let mut d = String::new();
    for p in polys {
        for (i, q) in p.iter().enumerate() {
            let _ = write!(d, "{}{:.1} {:.1}", if i == 0 { "M" } else { "L" }, q.x, q.y);
        }
        d.push('Z');
    }
    d
}

/// An SVG of the drawing at its pixel size. Stroke layers become sharp
/// outlines; other layers go in as PNG pictures. Each layer is a group
/// named after it, so it shows as a layer in Inkscape and Illustrator.
pub fn encode_svg(doc: &Document, transparent: bool) -> Result<Vec<u8>, FormatError> {
    let (w, h) = (doc.width, doc.height);
    let mut s = String::new();
    let _ = writeln!(
        s,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" \
         xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
         xmlns:inkscape=\"http://www.inkscape.org/namespaces/inkscape\" \
         width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n<!-- Made with MPaint -->"
    );
    if !transparent {
        let c = doc.background.sanitized();
        let [r, g, b] = [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let _ = writeln!(
            s,
            "<rect width=\"{w}\" height=\"{h}\" fill=\"#{r:02x}{g:02x}{b:02x}\" fill-opacity=\"{:.3}\"/>",
            c.a.clamp(0.0, 1.0)
        );
    }
    for (i, item) in plan(doc).iter().enumerate() {
        let mut attrs = format!(
            "id=\"layer{}\" inkscape:groupmode=\"layer\" inkscape:label=\"{}\"",
            i + 1,
            xml_escape(&item.name)
        );
        if item.opacity < 0.999 {
            let _ = write!(attrs, " opacity=\"{:.3}\"", item.opacity);
        }
        if item.blend != BlendMode::Normal {
            let _ = write!(attrs, " style=\"mix-blend-mode:{}\"", css_blend(item.blend));
        }
        let _ = writeln!(s, "<g {attrs}>");
        match &item.content {
            Content::Sharp(shapes) => {
                for sh in shapes {
                    let [r, g, b] = sh.rgb;
                    let op = if sh.alpha < 0.999 {
                        format!(" fill-opacity=\"{:.3}\"", sh.alpha)
                    } else {
                        String::new()
                    };
                    let _ = writeln!(
                        s,
                        "<path fill=\"#{r:02x}{g:02x}{b:02x}\"{op} d=\"{}\"/>",
                        path_data(&sh.polys)
                    );
                }
            }
            Content::Picture { x, y, w, h, rgba } => {
                let _ = writeln!(
                    s,
                    "<image x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" xlink:href=\"data:image/png;base64,{}\"/>",
                    base64(&png(*w, *h, rgba)?)
                );
            }
        }
        s.push_str("</g>\n");
    }
    s.push_str("</svg>\n");
    Ok(s.into_bytes())
}

fn zlib(bytes: &[u8]) -> Result<Vec<u8>, FormatError> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes)?;
    Ok(z.finish()?)
}

/// A PDF of the drawing, one page sized at `dpi` dots per inch, with
/// stroke layers as sharp outlines and other layers as pictures.
pub fn encode_vector_pdf(
    doc: &Document,
    transparent: bool,
    dpi: u32,
) -> Result<Vec<u8>, FormatError> {
    let (pw, ph) = (doc.width as f32, doc.height as f32);
    let scale = 72.0 / dpi.clamp(36, 1200) as f32;
    let mut objects: Vec<Vec<u8>> = vec![Vec::new(), Vec::new(), Vec::new()];
    // 1 catalog, 2 pages, 3 page; then layers, pictures and states.
    let add = |objects: &mut Vec<Vec<u8>>, body: Vec<u8>| -> usize {
        objects.push(body);
        objects.len()
    };
    let stream = |dict: &str, data: &[u8]| -> Vec<u8> {
        let mut b = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        b.extend_from_slice(data);
        b.extend_from_slice(b"\nendstream");
        b
    };
    let mut page = String::new();
    let mut page_gs: Vec<(String, usize)> = Vec::new();
    let mut page_xo: Vec<(String, usize)> = Vec::new();
    let _ = writeln!(page, "{scale:.6} 0 0 {:.6} 0 {:.4} cm", -scale, ph * scale);
    if !transparent {
        let c = doc.background.sanitized();
        let _ = writeln!(
            page,
            "{:.4} {:.4} {:.4} rg 0 0 {pw} {ph} re f",
            c.r, c.g, c.b
        );
    }
    for (i, item) in plan(doc).iter().enumerate() {
        let mut form = String::new();
        let mut form_gs: Vec<(String, usize)> = Vec::new();
        let mut form_xo: Vec<(String, usize)> = Vec::new();
        match &item.content {
            Content::Sharp(shapes) => {
                for sh in shapes {
                    if sh.alpha < 0.999 {
                        let key = format!("/a{}", (sh.alpha * 1000.0).round() as u32);
                        if !form_gs.iter().any(|(k, _)| *k == key) {
                            let id = add(
                                &mut objects,
                                format!("<< /Type /ExtGState /ca {:.3} >>", sh.alpha).into_bytes(),
                            );
                            form_gs.push((key.clone(), id));
                        }
                        let _ = write!(form, "q {key} gs ");
                    }
                    let [r, g, b] = sh.rgb.map(|v| f32::from(v) / 255.0);
                    let _ = write!(form, "{r:.4} {g:.4} {b:.4} rg ");
                    for p in &sh.polys {
                        for (j, q) in p.iter().enumerate() {
                            let _ = write!(
                                form,
                                "{:.1} {:.1} {} ",
                                q.x,
                                q.y,
                                if j == 0 { "m" } else { "l" }
                            );
                        }
                        form.push_str("h ");
                    }
                    form.push_str("f\n");
                    if sh.alpha < 0.999 {
                        form.push_str("Q\n");
                    }
                }
            }
            Content::Picture { x, y, w, h, rgba } => {
                let (px, _) = rgba.as_chunks::<4>();
                let rgb: Vec<u8> = px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
                let alpha: Vec<u8> = px.iter().map(|p| p[3]).collect();
                let smask = add(
                    &mut objects,
                    stream(
                        &format!(
                            "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray \
                             /BitsPerComponent 8 /Filter /FlateDecode"
                        ),
                        &zlib(&alpha)?,
                    ),
                );
                let img = add(
                    &mut objects,
                    stream(
                        &format!(
                            "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB \
                             /BitsPerComponent 8 /SMask {smask} 0 R /Filter /FlateDecode"
                        ),
                        &zlib(&rgb)?,
                    ),
                );
                form_xo.push(("/Im0".into(), img));
                let _ = writeln!(
                    form,
                    "q {w} 0 0 {} {x} {} cm /Im0 Do Q",
                    -(*h as i64),
                    y + h
                );
            }
        }
        let res = |gs: &[(String, usize)], xo: &[(String, usize)]| -> String {
            let mut r = String::from("<< ");
            if !gs.is_empty() {
                r.push_str("/ExtGState << ");
                for (k, id) in gs {
                    let _ = write!(r, "{k} {id} 0 R ");
                }
                r.push_str(">> ");
            }
            if !xo.is_empty() {
                r.push_str("/XObject << ");
                for (k, id) in xo {
                    let _ = write!(r, "{k} {id} 0 R ");
                }
                r.push_str(">> ");
            }
            r.push_str(">>");
            r
        };
        let form_id = add(
            &mut objects,
            stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 {pw} {ph}] /Group << /S /Transparency /CS /DeviceRGB >> \
                     /Resources {} /Filter /FlateDecode",
                    res(&form_gs, &form_xo)
                ),
                &zlib(form.as_bytes())?,
            ),
        );
        let name = format!("/L{i}");
        page_xo.push((name.clone(), form_id));
        if item.opacity < 0.999 || item.blend != BlendMode::Normal {
            let gs = add(
                &mut objects,
                format!(
                    "<< /Type /ExtGState /ca {:.3} /CA {:.3} /BM /{} >>",
                    item.opacity,
                    item.opacity,
                    blend_name(item.blend)
                )
                .into_bytes(),
            );
            let key = format!("/G{i}");
            page_gs.push((key.clone(), gs));
            let _ = writeln!(page, "q {key} gs {name} Do Q");
        } else {
            let _ = writeln!(page, "{name} Do");
        }
    }
    let mut res = String::from("<< ");
    if !page_gs.is_empty() {
        res.push_str("/ExtGState << ");
        for (k, id) in &page_gs {
            let _ = write!(res, "{k} {id} 0 R ");
        }
        res.push_str(">> ");
    }
    if !page_xo.is_empty() {
        res.push_str("/XObject << ");
        for (k, id) in &page_xo {
            let _ = write!(res, "{k} {id} 0 R ");
        }
        res.push_str(">> ");
    }
    res.push_str(">>");
    let contents = add(
        &mut objects,
        stream("/Filter /FlateDecode", &zlib(page.as_bytes())?),
    );
    if let Some(o) = objects.get_mut(0) {
        *o = b"<< /Type /Catalog /Pages 2 0 R >>".to_vec();
    }
    if let Some(o) = objects.get_mut(1) {
        *o = b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec();
    }
    if let Some(o) = objects.get_mut(2) {
        *o = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Contents {contents} 0 R /Resources {res} \
             /Group << /S /Transparency /CS /DeviceRGB >> >>",
            pw * scale,
            ph * scale
        )
        .into_bytes();
    }
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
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
            "trailer\n<< /Size {} /Root 1 0 R /Info << /Producer (MPaint) >> >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpaint_core::{Brush, BrushPreset, Color, PenSample, Symmetry};

    fn stroke_doc() -> Document {
        let mut doc = Document::new(200, 100, Color::WHITE);
        let samples = (0..20)
            .map(|i| PenSample::new(20.0 + i as f32 * 8.0, 50.0, 1.0).at_time(i as f64 * 8.0))
            .collect();
        let s = VectorStroke {
            brush: Brush {
                radius: 6.0,
                ..Brush::preset(BrushPreset::Ink)
            },
            color: Color::rgba(0.8, 0.1, 0.1, 1.0),
            erase: false,
            symmetry: Symmetry::default(),
            wrap: false,
            samples,
        };
        let mut lines = LayerData::new("Lines & ink");
        lines.strokes = Some(mpaint_core::vector::encode(&[s]));
        let mut paint = LayerData::new("Paint");
        let mut tile = vec![0u8; (TILE_SIZE * TILE_SIZE * 4) as usize];
        for px in tile
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .take(TILE_SIZE as usize * 4)
        {
            *px = [0, 0, 128, 128];
        }
        paint.tiles.insert(TileCoord::new(0, 0), tile);
        paint.opacity = 0.5;
        paint.blend = BlendMode::Multiply;
        doc.layers = vec![paint, lines];
        doc
    }

    #[test]
    fn strokes_become_outlines_and_paint_a_picture_in_svg() {
        let svg = String::from_utf8(encode_svg(&stroke_doc(), false).expect("svg")).expect("utf8");
        assert!(svg.contains("inkscape:label=\"Lines &amp; ink\""));
        assert!(svg.contains("<path fill=\"#cc1a1a\""), "{svg}");
        assert!(svg.contains("data:image/png;base64,iVBOR"));
        assert!(svg.contains("mix-blend-mode:multiply"));
        assert!(svg.contains("opacity=\"0.500\""));
        // The outline wraps the line: it reaches about the radius above
        // and below it.
        let d = svg
            .split(" d=\"")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .expect("path");
        let ys: Vec<f32> = d
            .split(['M', 'L', 'Z'])
            .filter_map(|p| p.split_whitespace().nth(1).and_then(|v| v.parse().ok()))
            .collect();
        let (lo, hi) = ys
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
        assert!(
            lo < 46.0 && lo > 40.0 && hi > 54.0 && hi < 60.0,
            "{lo} {hi}"
        );
    }

    #[test]
    fn pdf_has_sharp_paths_and_a_picture() {
        let pdf = encode_vector_pdf(&stroke_doc(), true, 300).expect("pdf");
        assert!(pdf.starts_with(b"%PDF-1.4"));
        assert!(pdf.windows(9).any(|w| w == b"/Multiply"));
        assert!(pdf.windows(6).any(|w| w == b"/SMask"));
        // The page content is compressed; the layer forms hold the paths.
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /Form"));
        assert!(text.ends_with("%%EOF\n"));
    }

    #[test]
    fn base64_matches_the_usual_encoding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
