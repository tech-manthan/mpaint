//! Save, load and compare; and damaged files must fail cleanly.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::io::{Cursor, Write};

use mpaint_core::{BlendMode, Color, TILE_SIZE, TileCoord};
use mpaint_format::{
    Document, FormatError, LayerData, TILE_BYTES, encode_jpeg, encode_png, flatten,
    load_openraster, load_project, save_openraster, save_project,
};
use zip::write::SimpleFileOptions;

/// A tile with a soft diagonal ramp in `rgb`, premultiplied.
fn ramp_tile(rgb: [u8; 3], seed: u32) -> Vec<u8> {
    let mut t = vec![0u8; TILE_BYTES];
    for y in 0..TILE_SIZE {
        for x in 0..TILE_SIZE {
            let a = ((x + y + seed) % 256) as u16;
            let i = ((y * TILE_SIZE + x) * 4) as usize;
            let pm = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
            t[i..i + 4].copy_from_slice(&[pm(rgb[0]), pm(rgb[1]), pm(rgb[2]), a as u8]);
        }
    }
    t
}

fn sample() -> Document {
    let mut doc = Document::new(700, 300, Color::rgba(0.9, 0.85, 0.8, 1.0));
    doc.layers[0].name = "Sketch".into();
    doc.layers[0]
        .tiles
        .insert(TileCoord::new(0, 0), ramp_tile([200, 30, 30], 0));
    doc.layers[0]
        .tiles
        .insert(TileCoord::new(2, 1), ramp_tile([10, 10, 240], 7));
    let mut ink = LayerData::new("Ink <&> \"quotes\"");
    ink.opacity = 0.5;
    ink.blend = BlendMode::Multiply;
    ink.clipped = true;
    ink.alpha_locked = true;
    ink.tiles
        .insert(TileCoord::new(1, 0), ramp_tile([20, 200, 20], 3));
    doc.layers.push(ink);
    let mut hidden = LayerData::new("Hidden");
    hidden.visible = false;
    hidden.blend = BlendMode::VividLight;
    hidden
        .tiles
        .insert(TileCoord::new(0, 1), ramp_tile([255, 255, 0], 9));
    doc.layers.push(hidden);
    doc
}

fn save(doc: &Document) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    save_project(doc, &mut out).unwrap();
    out.into_inner()
}

#[test]
fn project_round_trips_exactly() {
    let doc = sample();
    let loaded = load_project(Cursor::new(save(&doc))).unwrap();
    assert_eq!(loaded, doc);
}

#[test]
fn empty_tiles_are_left_out() {
    let mut doc = sample();
    doc.layers[0]
        .tiles
        .insert(TileCoord::new(1, 1), vec![0; TILE_BYTES]);
    let loaded = load_project(Cursor::new(save(&doc))).unwrap();
    assert!(!loaded.layers[0].tiles.contains_key(&TileCoord::new(1, 1)));
    assert_eq!(loaded.layers[0].tiles.len(), 2);
}

#[test]
fn openraster_round_trips_within_rounding() {
    let doc = sample();
    let mut out = Cursor::new(Vec::new());
    save_openraster(&doc, &mut out).unwrap();
    let loaded = load_openraster(Cursor::new(out.into_inner())).unwrap();
    assert_eq!(loaded.width, doc.width);
    assert_eq!(loaded.height, doc.height);
    assert_eq!(
        loaded.layers.len(),
        doc.layers.len(),
        "background is not a layer"
    );
    let bg = loaded.background;
    assert!((bg.r - 0.9).abs() < 0.01 && (bg.b - 0.8).abs() < 0.01);
    for (a, b) in loaded.layers.iter().zip(&doc.layers) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.visible, b.visible);
        assert_eq!(a.blend, b.blend);
        assert_eq!((a.clipped, a.alpha_locked), (b.clipped, b.alpha_locked));
        assert!((a.opacity - b.opacity).abs() < 1e-3);
        // Premultiplied to straight and back loses a little at low alpha.
        for y in (0..doc.height).step_by(7) {
            for x in (0..doc.width).step_by(5) {
                let (p, q) = (a.pixel(x, y), b.pixel(x, y));
                for c in 0..4 {
                    assert!(
                        p[c].abs_diff(q[c]) <= 1,
                        "{} at {x},{y}: {p:?} vs {q:?}",
                        a.name
                    );
                }
            }
        }
    }
}

#[test]
fn openraster_from_other_apps_reads_offsets_and_groups() {
    // A layer at a negative offset, inside a half-opacity group, the way
    // Krita and MyPaint write them.
    let mut img = image::RgbaImage::new(20, 10);
    for p in img.pixels_mut() {
        *p = image::Rgba([255, 0, 0, 255]);
    }
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    zip.start_file("mimetype", opts).unwrap();
    zip.write_all(b"image/openraster").unwrap();
    zip.start_file("stack.xml", opts).unwrap();
    zip.write_all(
        br#"<?xml version="1.0"?><image w="16" h="16"><stack>
        <stack name="Group" opacity="0.5"><layer name="Red" src="data/red.png" x="-10" y="4" composite-op="svg:screen"/></stack>
        </stack></image>"#,
    )
    .unwrap();
    zip.start_file("data/red.png", opts).unwrap();
    zip.write_all(png.get_ref()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();

    let doc = load_openraster(Cursor::new(bytes)).unwrap();
    assert_eq!((doc.width, doc.height), (16, 16));
    assert_eq!(doc.layers.len(), 1);
    let l = &doc.layers[0];
    assert_eq!(l.name, "Red");
    assert_eq!(l.blend, BlendMode::Screen);
    assert!((l.opacity - 0.5).abs() < 1e-6);
    assert_eq!(l.pixel(0, 4), [255, 0, 0, 255]);
    assert_eq!(l.pixel(9, 13), [255, 0, 0, 255]);
    assert_eq!(l.pixel(10, 4), [0; 4], "the image is 20 wide from x = -10");
    assert_eq!(l.pixel(0, 3), [0; 4]);
    assert_eq!(l.pixel(0, 14), [0; 4]);
}

#[test]
fn flatten_composites_like_the_reference() {
    let mut doc = Document::new(2, 1, Color::WHITE);
    // 50% red over white = pink.
    let mut t = vec![0u8; TILE_BYTES];
    t[0..4].copy_from_slice(&[128, 0, 0, 128]);
    t[4..8].copy_from_slice(&[0, 0, 0, 255]);
    doc.layers[0].tiles.insert(TileCoord::new(0, 0), t);
    let px = flatten(&doc, false);
    assert_eq!(&px[0..4], &[255, 127, 127, 255]);
    assert_eq!(&px[4..8], &[0, 0, 0, 255]);
    let see_through = flatten(&doc, true);
    assert_eq!(&see_through[0..4], &[255, 0, 0, 128]);
    doc.layers[0].visible = false;
    assert_eq!(&flatten(&doc, false)[0..4], &[255, 255, 255, 255]);
}

#[test]
fn png_and_jpeg_encode() {
    let doc = sample();
    let px = flatten(&doc, false);
    let png = encode_png(doc.width, doc.height, &px).unwrap();
    let back = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(back.as_raw(), &px);
    let jpg = encode_jpeg(doc.width, doc.height, &px, 90).unwrap();
    let back = image::load_from_memory(&jpg).unwrap();
    assert_eq!((back.width(), back.height()), (doc.width, doc.height));
}

#[test]
fn from_image_premultiplies() {
    let rgba = [255, 255, 255, 128, 10, 20, 30, 255];
    let doc = Document::from_image(2, 1, &rgba, Color::WHITE).unwrap();
    assert_eq!(doc.layers[0].pixel(0, 0), [128, 128, 128, 128]);
    assert_eq!(doc.layers[0].pixel(1, 0), [10, 20, 30, 255]);
}

// Damaged files: every one must give an error, never a panic or a huge
// allocation.

fn rezip(bytes: &[u8], change: impl Fn(&str, Vec<u8>) -> Option<Vec<u8>>) -> Vec<u8> {
    let mut src = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut f = src.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut data).unwrap();
        if let Some(d) = change(&name, data) {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(&d).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

fn manifest_edit(bytes: &[u8], f: impl Fn(&mut serde_json::Value)) -> Vec<u8> {
    rezip(bytes, |name, data| {
        if name == "manifest.json" {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            f(&mut v);
            Some(serde_json::to_vec(&v).unwrap())
        } else {
            Some(data)
        }
    })
}

fn load_err(bytes: Vec<u8>) -> FormatError {
    load_project(Cursor::new(bytes)).unwrap_err()
}

#[test]
fn damaged_projects_fail_cleanly() {
    let good = save(&sample());
    // Not a zip, or cut short.
    load_err(b"hello".to_vec());
    load_err(good[..good.len() / 2].to_vec());
    // Newer file version.
    assert!(matches!(
        load_err(manifest_edit(&good, |v| v["version"] = 99.into())),
        FormatError::TooNew(99)
    ));
    // Huge or zero canvas.
    load_err(manifest_edit(&good, |v| v["width"] = 1_000_000.into()));
    load_err(manifest_edit(&good, |v| v["height"] = 0.into()));
    // Fewer layers than the tiles name.
    load_err(manifest_edit(&good, |v| {
        v["layers"].as_array_mut().unwrap().truncate(1)
    }));
    // Wrong mimetype.
    load_err(rezip(&good, |n, d| {
        Some(if n == "mimetype" {
            b"image/png".to_vec()
        } else {
            d
        })
    }));
    // A tile off the canvas.
    let off = {
        let mut zipped = rezip(&good, |_, d| Some(d));
        let mut z = zip::ZipWriter::new_append(Cursor::new(&mut zipped)).unwrap();
        z.start_file("tiles/0/50_50.lz4", SimpleFileOptions::default())
            .unwrap();
        z.write_all(&lz4_flex::compress_prepend_size(&vec![1u8; TILE_BYTES]))
            .unwrap();
        z.finish().unwrap();
        zipped
    };
    load_err(off);
    // A tile that claims to be 4 GB once decompressed.
    let mut bomb = u32::MAX.to_le_bytes().to_vec();
    bomb.extend_from_slice(&[0; 32]);
    load_err(rezip(&good, |n, d| {
        Some(if n == "tiles/0/0_0.lz4" {
            bomb.clone()
        } else {
            d
        })
    }));
    // A tile of the wrong size.
    load_err(rezip(&good, |n, d| {
        Some(if n == "tiles/0/0_0.lz4" {
            lz4_flex::compress_prepend_size(&[1, 2, 3])
        } else {
            d
        })
    }));
    // Garbage manifest.
    load_err(rezip(&good, |n, d| {
        Some(if n == "manifest.json" {
            b"{".to_vec()
        } else {
            d
        })
    }));
}

#[test]
fn missing_tiles_just_read_as_empty() {
    let good = save(&sample());
    let doc = load_project(Cursor::new(rezip(&good, |n, d| {
        (n != "tiles/0/0_0.lz4").then_some(d)
    })))
    .unwrap();
    assert_eq!(doc.layers[0].tiles.len(), 1);
}

#[test]
fn damaged_openraster_fails_cleanly() {
    let mut out = Cursor::new(Vec::new());
    save_openraster(&sample(), &mut out).unwrap();
    let good = out.into_inner();
    let ora_err = |b: Vec<u8>| load_openraster(Cursor::new(b)).unwrap_err();
    ora_err(b"nope".to_vec());
    ora_err(rezip(&good, |n, d| (n != "stack.xml").then_some(d)));
    ora_err(rezip(&good, |n, d| (n != "data/layer0.png").then_some(d)));
    ora_err(rezip(&good, |n, d| {
        Some(if n == "stack.xml" {
            br#"<image w="99999" h="10"><stack/></image>"#.to_vec()
        } else {
            d
        })
    }));
    ora_err(rezip(&good, |n, d| {
        Some(if n == "data/layer0.png" {
            b"not a png".to_vec()
        } else {
            d
        })
    }));
    ora_err(rezip(&good, |n, d| {
        Some(if n == "stack.xml" {
            b"<image w='1' h='1'><stack><layer".to_vec()
        } else {
            d
        })
    }));
}

#[test]
fn clipped_layers_show_only_on_their_base() {
    let mut doc = Document::new(256, 256, Color::WHITE);
    // Base: the left half painted.
    let mut half = vec![0u8; TILE_BYTES];
    for y in 0..TILE_SIZE {
        for x in 0..TILE_SIZE / 2 {
            let i = ((y * TILE_SIZE + x) * 4) as usize;
            half[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
    }
    doc.layers[0].tiles.insert(TileCoord::new(0, 0), half);
    let mut top = LayerData::new("Clip");
    top.clipped = true;
    let mut blue = vec![0u8; TILE_BYTES];
    for p in blue.as_chunks_mut::<4>().0 {
        p.copy_from_slice(&[0, 0, 255, 255]);
    }
    top.tiles.insert(TileCoord::new(0, 0), blue);
    doc.layers.push(top);
    let px = |img: &[u8], x: u32| {
        let i = ((10 * 256 + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2], img[i + 3]]
    };
    let img = flatten(&doc, false);
    assert_eq!(px(&img, 20), [0, 0, 255, 255]);
    assert_eq!(px(&img, 200), [255, 255, 255, 255]);
    // Hidden base: nothing of the clipped layer shows.
    doc.layers[0].visible = false;
    let img = flatten(&doc, false);
    assert_eq!(px(&img, 20), [255, 255, 255, 255]);
}
