//! The `.mpaint` project file.
//!
//! A zip with:
//!
//! | Entry | Holds |
//! |---|---|
//! | `mimetype` | `application/x-mpaint`, stored first and uncompressed |
//! | `manifest.json` | file version, canvas size, background, layers (bottom first) |
//! | `tiles/<layer>/<x>_<y>.lz4` | one painted tile: 256 x 256 premultiplied RGBA8, LZ4 with its size in front |
//! | `strokes/<layer>.mpv` | a stroke layer's strokes (`mpaint_core::vector`) |
//! | `preview.png` | the flattened picture, at most 1024 px on its long side |
//! | `thumb.png` | the same at most 256 px, for galleries |
//!
//! Readers open every older version. A newer version is refused with
//! [`FormatError::TooNew`] rather than read wrongly.

use std::io::{Read, Seek, Write};

use mpaint_core::{BlendMode, Color, TileCoord};
use serde::{Deserialize, Serialize};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

use crate::document::GroupData;
use crate::{
    Document, FormatError, LayerData, MAX_APP_NOTES, MAX_LAYERS, MAX_STROKE_BYTES, TILE_BYTES,
    encode_png, flatten, invalid, thumbnail,
};

/// The project file version this crate writes.
pub const PROJECT_VERSION: u32 = 1;

const MIMETYPE: &str = "application/x-mpaint";
const MAX_MANIFEST: u64 = 4 << 20;

#[derive(Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    #[serde(default)]
    generator: String,
    width: u32,
    height: u32,
    /// Straight RGBA, 0..1.
    background: [f32; 4],
    layers: Vec<ManifestLayer>,
    /// Added in MPaint 0.2; older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<ManifestGroup>,
    /// The app's own notes (JSON text). Added in MPaint 0.3.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    app_notes: String,
}

#[derive(Serialize, Deserialize)]
struct ManifestGroup {
    id: u32,
    name: String,
    visible: bool,
    opacity: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    collapsed: bool,
}

#[derive(Serialize, Deserialize)]
struct ManifestLayer {
    name: String,
    opacity: f32,
    visible: bool,
    /// A [`BlendMode::key`]. Unknown names read as normal.
    blend: String,
    /// Added in MPaint 0.1; older files read as false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    clipped: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    alpha_locked: bool,
    /// Added in MPaint 0.2; older files read as false and 0.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    mask: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    group: u32,
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn stored() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
}

fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
}

/// Writes `doc` as a project file. Empty tiles are left out.
pub fn save_project<W: Write + Seek>(doc: &Document, out: W) -> Result<(), FormatError> {
    let mut doc = doc.clone();
    doc.validate()?;
    let mut zip = ZipWriter::new(out);
    zip.start_file("mimetype", stored())?;
    zip.write_all(MIMETYPE.as_bytes())?;

    let bg = doc.background;
    let manifest = Manifest {
        format: "mpaint".into(),
        version: PROJECT_VERSION,
        generator: concat!("MPaint ", env!("CARGO_PKG_VERSION")).into(),
        width: doc.width,
        height: doc.height,
        background: [bg.r, bg.g, bg.b, bg.a],
        layers: doc
            .layers
            .iter()
            .map(|l| ManifestLayer {
                name: l.name.clone(),
                opacity: l.opacity,
                visible: l.visible,
                blend: l.blend.key().into(),
                clipped: l.clipped,
                alpha_locked: l.alpha_locked,
                mask: l.mask,
                group: l.group,
            })
            .collect(),
        groups: doc
            .groups
            .iter()
            .map(|g| ManifestGroup {
                id: g.id,
                name: g.name.clone(),
                visible: g.visible,
                opacity: g.opacity,
                collapsed: g.collapsed,
            })
            .collect(),
        app_notes: if doc.app_notes.len() <= MAX_APP_NOTES {
            doc.app_notes.clone()
        } else {
            String::new()
        },
    };
    zip.start_file("manifest.json", deflated())?;
    serde_json::to_writer_pretty(&mut zip, &manifest).map_err(|e| invalid(e.to_string()))?;

    for (i, layer) in doc.layers.iter().enumerate() {
        for (tc, tile) in &layer.tiles {
            zip.start_file(format!("tiles/{i}/{}_{}.lz4", tc.x, tc.y), stored())?;
            zip.write_all(&lz4_flex::compress_prepend_size(tile))?;
        }
        if let Some(strokes) = &layer.strokes {
            zip.start_file(format!("strokes/{i}.mpv"), deflated())?;
            zip.write_all(strokes)?;
        }
    }

    let flat = flatten(&doc, false);
    for (name, max) in [("preview.png", 1024), ("thumb.png", 256)] {
        let (w, h, px) = thumbnail(doc.width, doc.height, &flat, max);
        zip.start_file(name, stored())?;
        zip.write_all(&encode_png(w, h, &px)?)?;
    }
    zip.finish()?;
    Ok(())
}

fn read_entry<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, FormatError> {
    let entry = zip
        .by_name(name)
        .map_err(|_| invalid(format!("{name} is missing")))?;
    if entry.size() > limit {
        return Err(invalid(format!("{name} is too large")));
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(invalid(format!("{name} is too large")));
    }
    Ok(buf)
}

/// Parses `tiles/<layer>/<x>_<y>.lz4`.
fn tile_name(name: &str) -> Option<(usize, TileCoord)> {
    let rest = name.strip_prefix("tiles/")?.strip_suffix(".lz4")?;
    let (layer, xy) = rest.split_once('/')?;
    let (x, y) = xy.split_once('_')?;
    Some((
        layer.parse().ok()?,
        TileCoord::new(x.parse().ok()?, y.parse().ok()?),
    ))
}

/// Reads a project file.
pub fn load_project<R: Read + Seek>(input: R) -> Result<Document, FormatError> {
    let mut zip = ZipArchive::new(input)?;
    let mime = read_entry(&mut zip, "mimetype", 64)?;
    if mime != MIMETYPE.as_bytes() {
        return Err(invalid("not an MPaint project"));
    }
    let manifest: Manifest =
        serde_json::from_slice(&read_entry(&mut zip, "manifest.json", MAX_MANIFEST)?)
            .map_err(|e| invalid(format!("manifest: {e}")))?;
    if manifest.format != "mpaint" {
        return Err(invalid("not an MPaint project"));
    }
    if manifest.version > PROJECT_VERSION {
        return Err(FormatError::TooNew(manifest.version));
    }
    if manifest.layers.len() > MAX_LAYERS {
        return Err(invalid(format!("more than {MAX_LAYERS} layers")));
    }
    let [r, g, b, a] = manifest.background;
    let mut doc = Document {
        width: manifest.width,
        height: manifest.height,
        background: Color::rgba(r, g, b, a),
        layers: manifest
            .layers
            .iter()
            .map(|l| LayerData {
                name: l.name.chars().take(256).collect(),
                opacity: l.opacity,
                visible: l.visible,
                blend: BlendMode::from_key(&l.blend).unwrap_or_default(),
                clipped: l.clipped,
                alpha_locked: l.alpha_locked,
                mask: l.mask,
                group: l.group,
                tiles: Default::default(),
                strokes: None,
            })
            .collect(),
        groups: manifest
            .groups
            .iter()
            .map(|g| GroupData {
                id: g.id,
                name: g.name.clone(),
                visible: g.visible,
                opacity: g.opacity,
                collapsed: g.collapsed,
            })
            .collect(),
        app_notes: if manifest.app_notes.len() <= MAX_APP_NOTES {
            manifest.app_notes
        } else {
            String::new()
        },
    };
    // Check the size before reading any tiles.
    doc.validate()?;

    let names: Vec<String> = zip
        .file_names()
        .map(|n| n.map(|n| n.into_owned()))
        .collect::<Result<_, _>>()?;
    let max_tiles = {
        let (gw, gh) = doc.grid();
        u64::from(gw) * u64::from(gh)
    };
    for name in names {
        if let Some(li) = name
            .strip_prefix("strokes/")
            .and_then(|r| r.strip_suffix(".mpv"))
            .and_then(|r| r.parse::<usize>().ok())
        {
            let data = read_entry(&mut zip, &name, MAX_STROKE_BYTES as u64)?;
            let Some(layer) = doc.layers.get_mut(li) else {
                return Err(invalid(format!("{name} has no layer")));
            };
            layer.strokes = Some(data);
            continue;
        }
        let Some((li, tc)) = tile_name(&name) else {
            continue;
        };
        if !doc.on_canvas(tc) {
            return Err(invalid(format!("tile {name} is off the canvas")));
        }
        let Some(layer) = doc.layers.get_mut(li) else {
            return Err(invalid(format!("tile {name} has no layer")));
        };
        if layer.tiles.len() as u64 >= max_tiles {
            return Err(invalid("too many tiles"));
        }
        // LZ4 can't grow data by more than a small fraction.
        let data = read_entry(
            &mut zip,
            &name,
            TILE_BYTES as u64 + TILE_BYTES as u64 / 64 + 64,
        )?;
        let declared = data
            .get(..4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes);
        if declared != Some(TILE_BYTES as u32) {
            return Err(invalid(format!("tile {name} has the wrong size")));
        }
        let tile = lz4_flex::decompress_size_prepended(&data)
            .map_err(|e| invalid(format!("tile {name}: {e}")))?;
        if tile.len() != TILE_BYTES {
            return Err(invalid(format!("tile {name} has the wrong size")));
        }
        layer.tiles.insert(tc, tile);
    }
    doc.validate()?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_names_parse() {
        assert_eq!(
            tile_name("tiles/2/3_4.lz4"),
            Some((2, TileCoord::new(3, 4)))
        );
        assert_eq!(
            tile_name("tiles/2/-1_4.lz4"),
            Some((2, TileCoord::new(-1, 4)))
        );
        assert_eq!(tile_name("tiles/x/3_4.lz4"), None);
        assert_eq!(tile_name("preview.png"), None);
    }
}
