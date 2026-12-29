//! OpenRaster (`.ora`) read and write.
//!
//! OpenRaster is the open layered format Krita, MyPaint, GIMP (with a
//! plug-in) and Drawpile read and write. It is a zip with a `stack.xml`
//! listing layers top first, one PNG per layer, and a flattened
//! `mergedimage.png`.
//!
//! What maps across:
//! - layer name, opacity, visibility, position and blend mode;
//! - groups are read by folding their opacity and visibility into their
//!   layers (group blend modes are not kept);
//! - the background colour is written as a bottom layer marked
//!   `mpaint:background`, so other apps show it and MPaint reads it back as
//!   the background.

use std::io::{Cursor, Read, Seek, Write};

use mpaint_core::{BlendMode, Color, TILE_SIZE};
use quick_xml::{
    Reader,
    events::{BytesStart, Event},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::document::GroupData;
use crate::{
    Document, FormatError, LayerData, MAX_LAYERS, MAX_SIDE, document::put_image, encode_png,
    flatten, invalid, thumbnail,
};

const MIMETYPE: &str = "image/openraster";
const NS: &str = "urn:mpaint";
/// Largest compressed PNG we read for one layer.
const MAX_ENTRY: u64 = 1 << 30;

fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
}

/// The OpenRaster name for a blend mode. Modes OpenRaster has no name for
/// are written as `mpaint:<key>`; other apps show those as normal.
fn ora_op(mode: BlendMode) -> String {
    let svg = match mode {
        BlendMode::Normal => "src-over",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
        BlendMode::Add => "plus",
        other => return format!("mpaint:{}", other.key()),
    };
    format!("svg:{svg}")
}

fn mode_from_op(op: &str) -> BlendMode {
    if let Some(k) = op.strip_prefix("mpaint:") {
        return BlendMode::from_key(k).unwrap_or_default();
    }
    match op {
        "svg:multiply" => BlendMode::Multiply,
        "svg:screen" => BlendMode::Screen,
        "svg:overlay" => BlendMode::Overlay,
        "svg:darken" => BlendMode::Darken,
        "svg:lighten" => BlendMode::Lighten,
        "svg:color-dodge" => BlendMode::ColorDodge,
        "svg:color-burn" => BlendMode::ColorBurn,
        "svg:hard-light" => BlendMode::HardLight,
        "svg:soft-light" => BlendMode::SoftLight,
        "svg:difference" => BlendMode::Difference,
        "svg:exclusion" => BlendMode::Exclusion,
        "svg:hue" => BlendMode::Hue,
        "svg:saturation" => BlendMode::Saturation,
        "svg:color" => BlendMode::Color,
        "svg:luminosity" => BlendMode::Luminosity,
        "svg:plus" => BlendMode::Add,
        _ => BlendMode::Normal,
    }
}

fn esc(s: &str) -> String {
    quick_xml::escape::escape(s).into_owned()
}

/// Encodes a PNG straight from rows, so a full-canvas background never
/// needs a whole image in memory.
pub(crate) fn png_rows(
    w: u32,
    h: u32,
    mut row: impl FnMut(u32, &mut [u8]),
) -> Result<Vec<u8>, FormatError> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| FormatError::Image(e.to_string()))?;
        let mut stream = writer
            .stream_writer()
            .map_err(|e| FormatError::Image(e.to_string()))?;
        let mut buf = vec![0u8; w as usize * 4];
        for y in 0..h {
            row(y, &mut buf);
            stream.write_all(&buf)?;
        }
        stream
            .finish()
            .map_err(|e| FormatError::Image(e.to_string()))?;
    }
    Ok(out)
}

/// Writes `doc` as OpenRaster.
pub fn save_openraster<W: Write + Seek>(doc: &Document, out: W) -> Result<(), FormatError> {
    let mut doc = doc.clone();
    doc.validate()?;
    let mut zip = ZipWriter::new(out);
    zip.start_file("mimetype", stored())?;
    zip.write_all(MIMETYPE.as_bytes())?;

    let ts = TILE_SIZE;
    let mut entries = Vec::new();
    for (i, layer) in doc.layers.iter().enumerate() {
        let src = format!("data/layer{i}.png");
        // The PNG covers the painted tiles only, cut to the canvas.
        let (x0, y0, x1, y1) =
            layer
                .tiles
                .keys()
                .fold((u32::MAX, u32::MAX, 0, 0), |(x0, y0, x1, y1), tc| {
                    let (x, y) = (tc.x as u32 * ts, tc.y as u32 * ts);
                    (x0.min(x), y0.min(y), x1.max(x + ts), y1.max(y + ts))
                });
        let (x0, y0, x1, y1) = if layer.tiles.is_empty() {
            (0, 0, 1, 1)
        } else {
            (x0, y0, x1.min(doc.width), y1.min(doc.height))
        };
        let png = png_rows(x1 - x0, y1 - y0, |y, buf| {
            for (x, d) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let p = layer.pixel(x0 + x as u32, y0 + y);
                let a = p[3];
                let un = |c: u8| {
                    if a == 0 {
                        0
                    } else {
                        ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8
                    }
                };
                d.copy_from_slice(&[un(p[0]), un(p[1]), un(p[2]), a]);
            }
        })?;
        zip.start_file(&src, stored())?;
        zip.write_all(&png)?;
        // A mask is kept hidden, so other apps don't show it as paint.
        let (visible, mask) = if layer.mask {
            (
                false,
                if layer.visible {
                    r#" mpaint:mask="on""#
                } else {
                    r#" mpaint:mask="off""#
                },
            )
        } else {
            (layer.visible, "")
        };
        let entry = format!(
            r#"<layer name="{}" src="{src}" x="{x0}" y="{y0}" opacity="{:.4}" visibility="{}" composite-op="{}"{}{mask}/>"#,
            esc(&layer.name),
            layer.opacity,
            if visible { "visible" } else { "hidden" },
            ora_op(layer.blend),
            match (layer.clipped, layer.alpha_locked) {
                (false, false) => "",
                (true, false) => r#" mpaint:clipped="true""#,
                (false, true) => r#" mpaint:alpha-locked="true""#,
                (true, true) => r#" mpaint:clipped="true" mpaint:alpha-locked="true""#,
            },
        );
        entries.push((layer.group, entry));
    }

    let bg = doc.background;
    let bg8 = [bg.r, bg.g, bg.b, bg.a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let png = png_rows(doc.width, doc.height, |_, buf| {
        for d in buf.as_chunks_mut::<4>().0.iter_mut() {
            d.copy_from_slice(&bg8);
        }
    })?;
    zip.start_file("data/background.png", stored())?;
    zip.write_all(&png)?;
    // stack.xml lists the top layer first; each run of layers in a group
    // goes in a stack of its own, as OpenRaster keeps groups.
    let mut lines = Vec::new();
    let mut open: u32 = 0;
    for (group, entry) in entries.iter().rev() {
        let g = doc.groups.iter().find(|g| g.id == *group && *group != 0);
        let id = g.map_or(0, |g| g.id);
        if id != open {
            if open != 0 {
                lines.push("    </stack>".to_string());
            }
            if let Some(g) = g {
                lines.push(format!(
                    r#"    <stack name="{}" opacity="{:.4}" visibility="{}" mpaint:group="{}"{}>"#,
                    esc(&g.name),
                    g.opacity,
                    if g.visible { "visible" } else { "hidden" },
                    g.id,
                    if g.collapsed {
                        r#" mpaint:collapsed="true""#
                    } else {
                        ""
                    },
                ));
            }
            open = id;
        }
        lines.push(format!("    {}{entry}", if open != 0 { "  " } else { "" }));
    }
    if open != 0 {
        lines.push("    </stack>".to_string());
    }
    lines.push(
        r#"    <layer name="Background" src="data/background.png" x="0" y="0" opacity="1.0000" visibility="visible" composite-op="svg:src-over" mpaint:background="true"/>"#
            .to_string(),
    );
    let xml = format!(
        "<?xml version='1.0' encoding='UTF-8'?>\n<image version=\"0.0.5\" w=\"{}\" h=\"{}\" xmlns:mpaint=\"{NS}\">\n  <stack>\n{}\n  </stack>\n</image>\n",
        doc.width,
        doc.height,
        lines.join("\n")
    );
    zip.start_file(
        "stack.xml",
        SimpleFileOptions::default().last_modified_time(zip::DateTime::default()),
    )?;
    zip.write_all(xml.as_bytes())?;

    let flat = flatten(&doc, false);
    zip.start_file("mergedimage.png", stored())?;
    zip.write_all(&encode_png(doc.width, doc.height, &flat)?)?;
    let (w, h, px) = thumbnail(doc.width, doc.height, &flat, 256);
    zip.start_file("Thumbnails/thumbnail.png", stored())?;
    zip.write_all(&encode_png(w, h, &px)?)?;
    zip.finish()?;
    Ok(())
}

struct OraLayer {
    name: String,
    src: String,
    x: i64,
    y: i64,
    opacity: f32,
    visible: bool,
    op: String,
    background: bool,
    clipped: bool,
    alpha_locked: bool,
    /// A layer mask: on or off.
    mask: Option<bool>,
    group: u32,
}

fn attr(e: &BytesStart, key: &str) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        (a.key.as_ref() == key)
            .then(|| {
                a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    .ok()
                    .map(|v| v.into_owned())
            })
            .flatten()
    })
}

type Stack = (u32, u32, Vec<OraLayer>, Vec<GroupData>);

fn parse_stack(xml: &[u8]) -> Result<Stack, FormatError> {
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut size = None;
    // Opacity and visibility of each open stack, and the MPaint group it is.
    let mut groups: Vec<(f32, bool, u32)> = Vec::new();
    let mut kept: Vec<GroupData> = Vec::new();
    let mut layers = Vec::new();
    loop {
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| invalid(format!("stack.xml: {e}")))?;
        match ev {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(ev, Event::Empty(_));
                let (go, gv, gid) = groups.last().copied().unwrap_or((1.0, true, 0));
                let opacity = attr(e, "opacity")
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let visible = attr(e, "visibility").as_deref() != Some("hidden");
                match e.name().as_ref() {
                    "image" => {
                        let num = |k| {
                            attr(e, k)
                                .and_then(|v| v.trim().parse::<u32>().ok())
                                .ok_or_else(|| invalid(format!("stack.xml has no {k}")))
                        };
                        size = Some((num("w")?, num("h")?));
                    }
                    "stack" if !empty => {
                        // An MPaint group keeps its settings as a group; any
                        // other stack folds into its layers.
                        let id = attr(e, "mpaint:group")
                            .and_then(|v| v.trim().parse::<u32>().ok())
                            .filter(|&id| id > 0 && gid == 0);
                        match id {
                            Some(id) => {
                                if !kept.iter().any(|g| g.id == id) {
                                    kept.push(GroupData {
                                        id,
                                        name: attr(e, "name")
                                            .unwrap_or_default()
                                            .chars()
                                            .take(256)
                                            .collect(),
                                        visible,
                                        opacity,
                                        collapsed: attr(e, "mpaint:collapsed").as_deref()
                                            == Some("true"),
                                    });
                                }
                                groups.push((go, gv, id));
                            }
                            None => groups.push((go * opacity, gv && visible, gid)),
                        }
                    }
                    "layer" => {
                        if layers.len() >= MAX_LAYERS {
                            return Err(invalid(format!("more than {MAX_LAYERS} layers")));
                        }
                        let pos = |k| {
                            attr(e, k)
                                .and_then(|v| v.trim().parse::<f64>().ok())
                                .filter(|v| v.is_finite())
                                .map(|v| v.round().clamp(-1e9, 1e9) as i64)
                                .unwrap_or(0)
                        };
                        layers.push(OraLayer {
                            name: attr(e, "name")
                                .unwrap_or_default()
                                .chars()
                                .take(256)
                                .collect(),
                            src: attr(e, "src").unwrap_or_default(),
                            x: pos("x"),
                            y: pos("y"),
                            opacity: go * opacity,
                            visible: gv && visible,
                            op: attr(e, "composite-op").unwrap_or_default(),
                            background: attr(e, "mpaint:background").as_deref() == Some("true"),
                            clipped: attr(e, "mpaint:clipped").as_deref() == Some("true"),
                            alpha_locked: attr(e, "mpaint:alpha-locked").as_deref() == Some("true"),
                            mask: attr(e, "mpaint:mask").map(|v| v == "on"),
                            group: gid,
                        });
                    }
                    _ => {}
                }
            }
            Event::End(ref e) if e.name().as_ref() == "stack" => {
                groups.pop();
            }
            _ => {}
        }
        buf.clear();
    }
    let (w, h) = size.ok_or_else(|| invalid("stack.xml has no image"))?;
    Ok((w, h, layers, kept))
}

pub(crate) fn decode_png(data: &[u8]) -> Result<(u32, u32, Vec<u8>), FormatError> {
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(2 << 30);
    reader.limits(limits);
    let img = reader.decode()?.to_rgba8();
    Ok((img.width(), img.height(), img.into_raw()))
}

/// Reads an OpenRaster file.
pub fn load_openraster<R: Read + Seek>(input: R) -> Result<Document, FormatError> {
    let mut zip = ZipArchive::new(input)?;
    let read = |zip: &mut ZipArchive<R>, name: &str| -> Result<Vec<u8>, FormatError> {
        let entry = zip
            .by_name(name)
            .map_err(|_| invalid(format!("{name} is missing")))?;
        let mut buf = Vec::new();
        entry.take(MAX_ENTRY + 1).read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_ENTRY {
            return Err(invalid(format!("{name} is too large")));
        }
        Ok(buf)
    };
    if let Ok(mime) = read(&mut zip, "mimetype")
        && mime.trim_ascii() != MIMETYPE.as_bytes()
    {
        return Err(invalid("not an OpenRaster file"));
    }
    let (w, h, ora_layers, groups) = parse_stack(&read(&mut zip, "stack.xml")?)?;
    let mut doc = Document {
        width: w,
        height: h,
        background: Color::WHITE,
        layers: Vec::new(),
        groups,
        app_notes: String::new(),
    };
    doc.validate()?;
    // Bottom first.
    for ol in ora_layers.into_iter().rev() {
        let (iw, ih, rgba) = if ol.src.is_empty() {
            continue;
        } else {
            decode_png(&read(&mut zip, &ol.src)?)?
        };
        if ol.background {
            let [r, g, b, a] = rgba.as_chunks::<4>().0.first().copied().unwrap_or([255; 4]);
            doc.background = Color::from_rgba8(r, g, b, a);
            continue;
        }
        let mut layer = LayerData {
            name: if ol.name.is_empty() {
                format!("Layer {}", doc.layers.len() + 1)
            } else {
                ol.name
            },
            opacity: ol.opacity,
            visible: ol.mask.unwrap_or(ol.visible),
            blend: mode_from_op(&ol.op),
            clipped: ol.clipped,
            alpha_locked: ol.alpha_locked,
            mask: ol.mask.is_some(),
            group: ol.group,
            tiles: Default::default(),
            strokes: None,
        };
        put_image(&mut layer, w, h, &rgba, iw, ih, ol.x, ol.y)?;
        doc.layers.push(layer);
    }
    if doc.layers.is_empty() {
        doc.layers.push(LayerData::new("Layer 1"));
    }
    doc.validate()?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_names_round_trip() {
        for m in BlendMode::ALL {
            assert_eq!(mode_from_op(&ora_op(m)), m, "{m:?}");
        }
        assert_eq!(mode_from_op("krita:something-new"), BlendMode::Normal);
    }

    #[test]
    fn groups_fold_into_layers() {
        let xml = br#"<image w="10" h="5"><stack>
            <stack opacity="0.5" visibility="hidden"><layer src="a.png" opacity="0.5"/></stack>
            <layer src="b.png" name="B &amp; C"/>
        </stack></image>"#;
        let (w, h, l, _) = parse_stack(xml).unwrap();
        assert_eq!((w, h), (10, 5));
        assert_eq!(l.len(), 2);
        assert!((l[0].opacity - 0.25).abs() < 1e-6);
        assert!(!l[0].visible);
        assert!(l[1].visible);
        assert_eq!(l[1].name, "B & C");
    }

    #[test]
    fn mpaint_groups_and_masks_round_trip() {
        let mut doc = Document::new(300, 300, Color::WHITE);
        let mut a = LayerData::new("A");
        a.group = 7;
        put_image(
            &mut a,
            300,
            300,
            &[0, 0, 255, 255].repeat(100),
            10,
            10,
            0,
            0,
        )
        .unwrap();
        let mut m = LayerData::new("Mask");
        m.mask = true;
        m.group = 7;
        put_image(&mut m, 300, 300, &[0, 0, 0, 255].repeat(25), 5, 5, 0, 0).unwrap();
        let b = LayerData::new("B");
        doc.layers = vec![a, m, b];
        doc.groups = vec![GroupData {
            id: 7,
            name: "Sky & sea".into(),
            visible: false,
            opacity: 0.5,
            collapsed: true,
        }];
        let mut bytes = Cursor::new(Vec::new());
        save_openraster(&doc, &mut bytes).unwrap();
        let back = load_openraster(Cursor::new(bytes.into_inner())).unwrap();
        assert_eq!(back.groups, doc.groups);
        let names: Vec<_> = back
            .layers
            .iter()
            .map(|l| (l.name.as_str(), l.group, l.mask, l.visible))
            .collect();
        assert_eq!(
            names,
            vec![
                ("A", 7, false, true),
                ("Mask", 7, true, true),
                ("B", 0, false, true)
            ]
        );
    }
}
