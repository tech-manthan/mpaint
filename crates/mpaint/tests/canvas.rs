#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use mpaint::wgpu;
use mpaint::{
    Brush, BrushPreset, CanvasSpec, Color, Engine, EngineConfig, LayerProps, PenSample, Target,
    ViewTransform,
};

/// One GPU device for the whole test binary (see mpaint-gpu's tests).
fn engine() -> Option<Engine> {
    static ENGINE: std::sync::OnceLock<Result<Engine, String>> = std::sync::OnceLock::new();
    match ENGINE.get_or_init(|| Engine::new(EngineConfig::default()).map_err(|e| e.to_string())) {
        Ok(e) => Some(e.clone()),
        Err(e) => {
            assert!(
                std::env::var_os("MPAINT_REQUIRE_GPU").is_none(),
                "no GPU: {e}"
            );
            eprintln!("skipping: {e}");
            None
        }
    }
}

#[test]
fn stroke_through_the_queue_paints() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(256, 128).background(Color::WHITE))
        .unwrap();
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.set_color(Color::BLACK);
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..50)
            .map(|i| PenSample::new(20.0 + i as f32 * 4.0, 64.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let px = canvas.snapshot().unwrap();
    let at = |x: usize, y: usize| px[(y * 256 + x) * 4];
    assert!(at(100, 64) < 30, "stroke centre is dark");
    assert_eq!(at(100, 10), 255, "far from the stroke stays white");
}

#[test]
fn frames_reach_texture_ring_and_callback() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(512, 512)).unwrap();
    let frames = Arc::new(AtomicU32::new(0));
    let last = Arc::new(AtomicU32::new(99));
    let (f, l) = (Arc::clone(&frames), Arc::clone(&last));
    canvas.on_frame(Some(Box::new(move |i| {
        f.fetch_add(1, Ordering::SeqCst);
        l.store(i, Ordering::SeqCst);
    })));
    let make = || {
        engine
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 200,
                    height: 300,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
    };
    canvas.attach(Target::Textures(vec![make(), make(), make()]));
    canvas.set_view(ViewTransform::fit(512.0, 512.0, 200.0, 300.0, 8.0));
    canvas.begin_stroke(1);
    for i in 0..5 {
        canvas.push_samples(vec![PenSample::new(10.0 + i as f32 * 30.0, 100.0, 0.7)]);
        // Wait for each frame, as a real display would. A snapshot answers
        // before the frame is drawn, so also wait for the callback.
        let _ = canvas.snapshot();
        let want = i + 1;
        for _ in 0..200 {
            if frames.load(Ordering::SeqCst) >= want {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    canvas.end_stroke();
    canvas.detach();
    assert!(frames.load(Ordering::SeqCst) >= 3);
    assert!(last.load(Ordering::SeqCst) < 3);
    let stats = canvas.stats();
    assert!(stats.frames >= 3);
    assert!(stats.input_to_frame_ms >= 0.0);
}

#[test]
fn bad_input_never_panics() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(64, 64)).unwrap();
    canvas.set_brush(Brush {
        radius: f32::NAN,
        spacing: -1.0,
        ..Brush::default()
    });
    canvas.set_color(Color::rgba(f32::INFINITY, -2.0, f32::NAN, 9.0));
    canvas.begin_stroke(57); // no such layer
    canvas.push_samples(vec![PenSample::new(f32::NAN, 1.0, 1.0)]);
    canvas.end_stroke();
    canvas.begin_stroke(1);
    canvas.push_samples(vec![
        PenSample::new(-1e9, 1e9, 1.0),
        PenSample::new(1e9, -1e9, 1.0),
    ]);
    canvas.end_stroke();
    canvas.set_view(ViewTransform::new(0.0, 0.0, 0.0, 0.0));
    assert!(canvas.snapshot().is_ok());
}

#[test]
fn bad_canvas_size_is_an_error() {
    let Some(engine) = engine() else { return };
    assert!(engine.new_canvas(CanvasSpec::new(0, 0)).is_err());
}

#[test]
fn undo_redo_and_erase_through_the_queue() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(200, 100)).unwrap();
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    let line = |y: f32| {
        (0..40)
            .map(|i| PenSample::new(10.0 + i as f32 * 4.5, y, 1.0))
            .collect::<Vec<_>>()
    };
    canvas.begin_stroke(1);
    canvas.push_samples(line(50.0));
    canvas.end_stroke();
    let painted = canvas.snapshot().unwrap();
    canvas.begin_erase(1);
    canvas.push_samples(line(50.0));
    canvas.end_stroke();
    let erased = canvas.snapshot().unwrap();
    assert!(erased[(50 * 200 + 100) * 4] > 240, "erased back to white");
    canvas.undo();
    assert_eq!(canvas.snapshot().unwrap(), painted);
    canvas.redo();
    assert_eq!(canvas.snapshot().unwrap(), erased);
    let st = canvas.stats();
    assert_eq!((st.undo_steps, st.redo_steps), (2, 0));
}

#[test]
fn layers_through_the_queue() {
    use mpaint::LayerProps;
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(64, 64)).unwrap();
    let base = canvas.layers()[0].id;
    let top = canvas.add_layer(1);
    assert_ne!(top, base);
    canvas.set_layer_props(
        top,
        LayerProps {
            opacity: 0.5,
            ..LayerProps::default()
        },
        true,
    );
    let _ = canvas.snapshot(); // wait for the queue
    let layers = canvas.layers();
    assert_eq!(
        layers.iter().map(|l| l.id).collect::<Vec<_>>(),
        vec![base, top]
    );
    assert_eq!(layers[1].props.opacity, 0.5);
    let rev = canvas.stats().layers_revision;
    canvas.move_layer(top, 0);
    canvas.remove_layer(base);
    let _ = canvas.snapshot();
    assert_eq!(
        canvas.layers().iter().map(|l| l.id).collect::<Vec<_>>(),
        vec![top]
    );
    assert!(canvas.stats().layers_revision > rev);
    canvas.undo();
    canvas.undo();
    let _ = canvas.snapshot();
    assert_eq!(
        canvas.layers().iter().map(|l| l.id).collect::<Vec<_>>(),
        vec![base, top]
    );
}

fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("mpaint-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn painted_canvas(engine: &Engine) -> mpaint::Canvas {
    let canvas = engine
        .new_canvas(CanvasSpec::new(600, 300).background(Color::rgba(0.95, 0.9, 0.8, 1.0)))
        .unwrap();
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.set_color(Color::rgba(0.7, 0.1, 0.1, 1.0));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..80)
            .map(|i| {
                PenSample::new(
                    20.0 + i as f32 * 7.0,
                    150.0 + (i as f32 * 0.2).sin() * 60.0,
                    0.9,
                )
            })
            .collect(),
    );
    canvas.end_stroke();
    let top = canvas.add_layer(1);
    canvas.set_layer_name(top, "Ink & colour");
    canvas.set_layer_props(
        top,
        mpaint::LayerProps {
            opacity: 0.7,
            visible: true,
            blend: mpaint::BlendMode::Multiply,
            ..Default::default()
        },
        false,
    );
    canvas.set_brush(Brush::preset(BrushPreset::Airbrush));
    canvas.set_color(Color::rgba(0.1, 0.4, 0.9, 1.0));
    canvas.begin_stroke(top);
    canvas.push_samples(
        (0..40)
            .map(|i| PenSample::new(300.0, 20.0 + i as f32 * 6.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    canvas
}

#[test]
fn app_notes_are_kept_with_the_drawing() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(64, 64)).unwrap();
    assert_eq!(canvas.app_notes(), "");
    let notes = r#"{"comps":[{"name":"Sketch only","layers":[true,false]}],"note":"नमस्ते"}"#;
    canvas.set_app_notes(notes);
    assert_eq!(canvas.app_notes(), notes);
    let path = temp_dir("notes").join("notes.mpaint");
    canvas.save(&path).unwrap();
    let opened = engine.open(&path).unwrap();
    assert_eq!(opened.app_notes(), notes);
    // Too long to keep: dropped, not cut.
    canvas.set_app_notes(&"x".repeat(mpaint::format::MAX_APP_NOTES + 1));
    assert_eq!(canvas.app_notes(), "");
}

#[test]
fn save_and_open_every_file_type() {
    let Some(engine) = engine() else { return };
    let canvas = painted_canvas(&engine);
    let picture = canvas.snapshot().unwrap();
    let dir = temp_dir("files");

    // The project file gives back the same pixels, names and history-free canvas.
    let project = dir.join("drawing.mpaint");
    canvas.save(&project).unwrap();
    assert!(!dir.join("drawing.mpaint.partial").exists());
    let opened = engine.open(&project).unwrap();
    assert_eq!(opened.size(), (600, 300));
    assert!(
        opened.snapshot().unwrap() == picture,
        "project reopens pixel for pixel"
    );
    let layers = opened.layers();
    assert_eq!(layers.len(), 2);
    assert_eq!(opened.layer_name(layers[1].id), "Ink & colour");
    assert_eq!(layers[1].props.blend, mpaint::BlendMode::Multiply);
    assert_eq!(opened.stats().undo_steps, 0);
    // New layers after opening get fresh ids.
    let new = opened.add_layer(2);
    assert!(layers.iter().all(|l| l.id != new));

    // OpenRaster: same within a level of rounding.
    let ora = dir.join("drawing.ora");
    canvas.save(&ora).unwrap();
    let from_ora = engine.open(&ora).unwrap().snapshot().unwrap();
    let worst = max_diff(&from_ora, &picture);
    assert!(worst <= 2, "ORA differs by {worst}");

    // PNG and JPEG open as one layer.
    for name in ["flat.png", "flat.jpg"] {
        let p = dir.join(name);
        canvas.save(&p).unwrap();
        let c = engine.open(&p).unwrap();
        assert_eq!(c.size(), (600, 300));
        assert_eq!(c.layers().len(), 1);
    }
    let png = image::open(dir.join("flat.png")).unwrap().to_rgba8();
    let worst = max_diff(png.as_raw(), &picture);
    assert!(worst <= 2, "PNG export differs from the screen by {worst}");
    canvas.save_with(dir.join("clear.png"), true).unwrap();
    let clear = image::open(dir.join("clear.png")).unwrap().to_rgba8();
    assert_eq!(clear.get_pixel(5, 5)[3], 0, "unpainted area is see-through");

    // Photoshop files open again with their layers and the same picture.
    canvas.save(dir.join("drawing.psd")).unwrap();
    let psd = std::fs::read(dir.join("drawing.psd")).unwrap();
    assert_eq!(&psd[..4], b"8BPS");
    let back = engine.open(dir.join("drawing.psd")).unwrap();
    assert_eq!(back.size(), canvas.size());
    assert_eq!(back.layers().len(), canvas.layers().len());
    let worst = max_diff(&back.snapshot().unwrap(), &picture);
    assert!(worst <= 3, "PSD round trip differs by {worst}");

    // TIFF and PDF save the flattened picture for print, but don't open.
    canvas.save(dir.join("print.tif")).unwrap();
    canvas.save(dir.join("print.pdf")).unwrap();
    assert_eq!(
        &std::fs::read(dir.join("print.tif")).unwrap()[..4],
        b"II*\0"
    );
    assert!(
        std::fs::read(dir.join("print.pdf"))
            .unwrap()
            .starts_with(b"%PDF")
    );
    assert!(matches!(
        engine.open(dir.join("print.tif")),
        Err(mpaint::Error::UnknownFileType(_))
    ));
    if let Ok(keep) = std::env::var("MPAINT_KEEP_EXPORTS") {
        for f in ["print.tif", "print.pdf"] {
            std::fs::copy(dir.join(f), std::path::Path::new(&keep).join(f)).unwrap();
        }
    }

    // Bad names and files fail cleanly.
    assert!(matches!(
        canvas.save(dir.join("drawing.webp")),
        Err(mpaint::Error::UnknownFileType(_))
    ));
    std::fs::write(dir.join("broken.mpaint"), b"not a zip").unwrap();
    assert!(engine.open(dir.join("broken.mpaint")).is_err());
    assert!(engine.open(dir.join("missing.ora")).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn smudge_through_the_queue_moves_paint_and_undoes() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(300, 200)).unwrap();
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..40)
            .map(|i| PenSample::new(40.0 + i as f32 * 5.0, 60.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let painted = canvas.snapshot().unwrap();
    canvas.set_brush(Brush {
        radius: 16.0,
        flow: 0.9,
        ..Brush::preset(BrushPreset::Airbrush)
    });
    canvas.begin_smudge(1);
    canvas.push_samples(
        (0..30)
            .map(|i| PenSample::new(140.0, 40.0 + i as f32 * 4.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let smudged = canvas.snapshot().unwrap();
    assert!(smudged != painted, "smudge changed the picture");
    // Paint moved below the line, where it was white.
    let at = |px: &[u8], x: usize, y: usize| px[(y * 300 + x) * 4];
    assert_eq!(at(&painted, 140, 90), 255);
    assert!(at(&smudged, 140, 90) < 250, "paint was dragged down");
    canvas.undo();
    assert!(canvas.snapshot().unwrap() == painted);
}

#[test]
fn clone_copies_paint_from_the_source_and_undoes() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(300, 200)).unwrap();
    canvas.set_brush(Brush {
        radius: 12.0,
        hardness: 1.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::rgba(1.0, 0.0, 0.0, 1.0));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..20)
            .map(|i| PenSample::new(40.0 + i as f32 * 2.0, 50.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let painted = canvas.snapshot().unwrap();
    let at = |px: &[u8], x: usize, y: usize| {
        let i = (y * 300 + x) * 4;
        [px[i], px[i + 1], px[i + 2]]
    };
    assert_eq!(at(&painted, 60, 150), [255, 255, 255]);
    canvas.set_brush(Brush {
        radius: 20.0,
        hardness: 1.0,
        flow: 1.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    // Paint at y=150 copies from 100 px above.
    canvas.begin_clone(1, [0.0, 100.0]);
    canvas.push_samples(
        (0..20)
            .map(|i| PenSample::new(40.0 + i as f32 * 2.0, 150.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let cloned = canvas.snapshot().unwrap();
    let c = at(&cloned, 60, 150);
    assert!(c[0] > 200 && c[1] < 80, "red was copied down: {c:?}");
    assert_eq!(
        at(&cloned, 60, 50),
        at(&painted, 60, 50),
        "the source stays"
    );
    canvas.undo();
    assert!(canvas.snapshot().unwrap() == painted);
}

#[test]
fn wrap_around_brings_paint_in_at_the_far_edge() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(200, 200)).unwrap();
    canvas.set_wrap(true);
    canvas.set_brush(Brush {
        radius: 15.0,
        hardness: 1.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..10)
            .map(|i| PenSample::new(190.0 + i as f32, 100.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let px = canvas.snapshot().unwrap();
    let at = |x: usize, y: usize| px[(y * 200 + x) * 4];
    assert!(at(195, 100) < 60, "painted at the right edge");
    assert!(at(3, 100) < 60, "and it came back in on the left");
    canvas.set_wrap(false);
}

#[test]
fn eyedropper_picks_what_is_shown() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(400, 300).background(Color::rgba(0.2, 0.4, 0.6, 1.0)))
        .unwrap();
    canvas.set_brush(Brush {
        radius: 20.0,
        hardness: 1.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::rgba(1.0, 0.0, 0.0, 1.0));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..30)
            .map(|i| PenSample::new(50.0 + i as f32 * 10.0, 280.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let red = canvas.pick_color(200.0, 280.0).unwrap().unwrap();
    assert!(red.r > 0.97 && red.g < 0.03 && red.b < 0.03, "{red:?}");
    let bg = canvas.pick_color(10.0, 10.0).unwrap().unwrap();
    assert!(
        (bg.r - 0.2).abs() < 0.01 && (bg.b - 0.6).abs() < 0.01,
        "{bg:?}"
    );
    assert!(canvas.pick_color(-1.0, 5.0).unwrap().is_none());
    assert!(canvas.pick_color(400.0, 5.0).unwrap().is_none());
    // A half-transparent layer on top mixes in.
    let top = canvas.add_layer(1);
    canvas.set_layer_props(
        top,
        mpaint::LayerProps {
            opacity: 0.5,
            visible: true,
            blend: mpaint::BlendMode::Normal,
            ..Default::default()
        },
        false,
    );
    canvas.set_color(Color::WHITE);
    canvas.begin_stroke(top);
    canvas.push_samples(
        (0..30)
            .map(|i| PenSample::new(50.0 + i as f32 * 10.0, 280.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let pink = canvas.pick_color(200.0, 280.0).unwrap().unwrap();
    assert!((pink.g - 0.5).abs() < 0.02 && pink.r > 0.97, "{pink:?}");
}

#[test]
fn layer_transform_through_the_queue() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(300, 200)).unwrap();
    canvas.set_brush(Brush {
        radius: 10.0,
        hardness: 1.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..20)
            .map(|i| PenSample::new(40.0 + i as f32 * 2.0, 50.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let at = |px: &[u8], x: usize, y: usize| px[(y * 300 + x) * 4];
    let before = canvas.snapshot().unwrap();
    assert!(at(&before, 50, 50) < 30);

    // Move it 100 px right, then cancel with undo: nothing changes.
    canvas.begin_transform(1);
    canvas.set_transform(ViewTransform::new(1.0, 0.0, 100.0, 0.0));
    let preview = canvas.snapshot().unwrap();
    assert!(at(&preview, 150, 50) < 30 && at(&preview, 50, 50) == 255);
    let picked = canvas.pick_color(150.0, 50.0).unwrap().unwrap();
    assert!(
        picked.r < 0.1,
        "the eyedropper sees the moved layer: {picked:?}"
    );
    canvas.undo();
    assert!(canvas.snapshot().unwrap() == before);
    let steps = canvas.stats().undo_steps;

    // Move it again; a new stroke applies the move first.
    canvas.begin_transform(1);
    canvas.set_transform(ViewTransform::new(1.0, 0.0, 100.0, 0.0));
    canvas.begin_stroke(1);
    canvas.push_samples(vec![PenSample::new(250.0, 150.0, 1.0)]);
    canvas.end_stroke();
    let after = canvas.snapshot().unwrap();
    assert!(at(&after, 150, 50) < 30 && at(&after, 50, 50) == 255);
    assert_eq!(
        canvas.stats().undo_steps,
        steps + 2,
        "the move and the stroke"
    );
    canvas.undo();
    canvas.undo();
    assert!(canvas.snapshot().unwrap() == before);
}

#[test]
fn selection_through_the_queue() {
    use mpaint::SelectMode;
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(300, 200)).unwrap();
    canvas.set_brush(Brush {
        radius: 8.0,
        hardness: 1.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    let line = |y: f32| -> Vec<PenSample> {
        (0..60)
            .map(|i| PenSample::new(10.0 + i as f32 * 5.0, y, 1.0))
            .collect()
    };
    let at = |px: &[u8], x: usize, y: usize| px[(y * 300 + x) * 4];
    // Select the left half, take a strip away, then paint across.
    let left = [[0.0, 0.0], [150.0, 0.0], [150.0, 200.0], [0.0, 200.0]];
    canvas.select_lasso(&left, SelectMode::Replace);
    canvas.select_lasso(
        &[[0.0, 90.0], [300.0, 90.0], [300.0, 110.0], [0.0, 110.0]],
        SelectMode::Subtract,
    );
    canvas.begin_stroke(1);
    canvas.push_samples(line(50.0));
    canvas.end_stroke();
    canvas.begin_stroke(1);
    canvas.push_samples(line(100.0));
    canvas.end_stroke();
    let px = canvas.snapshot().unwrap();
    assert!(at(&px, 100, 50) < 30, "inside takes paint");
    assert_eq!(at(&px, 200, 50), 255, "outside stays white");
    assert_eq!(at(&px, 100, 100), 255, "the strip taken away stays white");
    let sel = canvas.selection().unwrap();
    assert_eq!(sel.at(10, 10), 255);
    assert_eq!(sel.at(10, 100), 0);
    // Invert, then clear what is selected: only the right side would go,
    // and it is empty, so the left line stays.
    canvas.invert_selection();
    canvas.clear_selected(1);
    assert!(at(&canvas.snapshot().unwrap(), 100, 50) < 30);
    // Select the left again and move it: the line moves, the selection too.
    canvas.select_lasso(&left, SelectMode::Replace);
    canvas.begin_transform(1);
    canvas.set_transform(ViewTransform::new(1.0, 0.0, 0.0, 60.0));
    canvas.end_transform(true);
    let moved = canvas.snapshot().unwrap();
    assert_eq!(at(&moved, 100, 50), 255);
    assert!(at(&moved, 100, 110) < 30);
    assert_eq!(canvas.selection().unwrap().at(10, 10), 0);
    assert_eq!(canvas.selection().unwrap().at(10, 70), 255);
    // Deselect: paint goes anywhere again.
    canvas.deselect();
    canvas.begin_stroke(1);
    canvas.push_samples(line(180.0));
    canvas.end_stroke();
    assert!(at(&canvas.snapshot().unwrap(), 250, 180) < 30);
    assert!(canvas.selection().is_none());
    // An empty lasso drops the selection rather than blocking all paint.
    canvas.select_lasso(&[[1.0, 1.0], [2.0, 2.0]], SelectMode::Replace);
    canvas.select_all();
    canvas.invert_selection();
    let _ = canvas.snapshot().unwrap();
    assert!(canvas.selection().is_none());
}

#[test]
fn duplicate_layer_copies_pixels_and_undoes() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(300, 200)).unwrap();
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..40)
            .map(|i| PenSample::new(20.0 + i as f32 * 6.0, 100.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let before = canvas.snapshot().unwrap();
    canvas.set_layer_props(
        1,
        LayerProps {
            opacity: 0.5,
            ..LayerProps::default()
        },
        true,
    );
    let copy = canvas.duplicate_layer(1);
    canvas.set_layer_props(
        1,
        LayerProps {
            visible: false,
            ..LayerProps::default()
        },
        true,
    );
    let shown = canvas.snapshot().unwrap();
    let layers = canvas.layers();
    assert_eq!(layers.last().unwrap().id, copy, "the copy is on top");
    assert!((layers.last().unwrap().props.opacity - 0.5).abs() < 1e-6);
    assert_eq!(canvas.layer_name(copy), "Layer 1 copy");
    // Only the half-opacity copy shows: lighter than the original line.
    let at = |px: &[u8]| px[(100 * 300 + 120) * 4];
    assert!(at(&shown) > at(&before) && at(&shown) < 255);
    canvas.undo();
    canvas.undo();
    canvas.undo();
    assert!(canvas.snapshot().unwrap() == before);
    assert_eq!(canvas.layers().len(), 1);
}

#[test]
fn prediction_never_ends_up_in_the_drawing() {
    let Some(engine) = engine() else { return };
    let draw = |predict_ms: f32| {
        let canvas = engine
            .new_canvas(CanvasSpec::new(512, 256).background(Color::WHITE))
            .unwrap();
        let target = engine
            .gpu()
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 256,
                    height: 128,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
        canvas.attach(Target::Textures(vec![target]));
        canvas.set_view(ViewTransform::fit(512.0, 256.0, 256.0, 128.0, 0.0));
        canvas.set_prediction(predict_ms);
        canvas.set_brush(Brush {
            smoothing: 0.4,
            ..Brush::preset(BrushPreset::Airbrush)
        });
        canvas.set_color(Color::rgba(0.1, 0.4, 0.8, 1.0));
        canvas.begin_stroke(1);
        for i in 0..30 {
            // A fast line that stops short of the right edge, one frame per
            // sample, so a guess is drawn after each.
            canvas.push_samples(vec![
                PenSample::new(20.0 + i as f32 * 10.0, 128.0, 0.8).at_time(i as f64 * 4.0),
            ]);
            let _ = canvas.snapshot();
        }
        let mid = canvas.snapshot().unwrap();
        canvas.end_stroke();
        let end = canvas.snapshot().unwrap();
        canvas.detach();
        (mid, end)
    };
    let (mid_off, end_off) = draw(0.0);
    let (mid_on, end_on) = draw(mpaint::DEFAULT_PREDICTION_MS);
    assert_eq!(mid_on, mid_off, "a guess is never read back");
    assert_eq!(end_on, end_off, "the finished stroke is the same");
    let at = |px: &[u8], x: usize| px[(128 * 512 + x) * 4];
    assert!(at(&end_on, 300) < 250, "the line is there");
    assert_eq!(at(&end_on, 400), 255, "no paint past the pen");
}

#[test]
fn quickshape_straightens_lines_and_rounds_circles() {
    let Some(engine) = engine() else { return };
    let new = || {
        let c = engine
            .new_canvas(CanvasSpec::new(400, 300).background(Color::WHITE))
            .unwrap();
        c.set_brush(Brush {
            smoothing: 0.0,
            radius: 3.0,
            ..Brush::preset(BrushPreset::Ink)
        });
        c.set_color(Color::BLACK);
        c
    };
    let at = |px: &[u8], x: usize, y: usize| px[(y * 400 + x) * 4];

    // A wavy line, snapped, becomes straight along y = 100.
    let c = new();
    c.begin_stroke(1);
    c.push_samples(
        (0..=60)
            .map(|i| {
                let x = 50.0 + i as f32 * 5.0;
                PenSample::new(x, 100.0 + if i % 10 < 5 { 4.0 } else { -4.0 }, 1.0)
            })
            .collect(),
    );
    assert_eq!(c.snap_shape(), 1, "a line");
    // The pen moves on a little; the line's end follows it.
    c.push_samples(vec![PenSample::new(370.0, 100.0, 1.0)]);
    c.end_stroke();
    let px = c.snapshot().unwrap();
    assert!(at(&px, 200, 100) < 60, "on the line");
    assert!(at(&px, 365, 100) < 60, "the end followed the pen");
    assert!(at(&px, 200, 106) > 200, "the wave is gone");

    // A rough circle becomes round.
    let c = new();
    c.begin_stroke(1);
    c.push_samples(
        (0..=100)
            .map(|i| {
                let t = i as f32 / 100.0 * std::f32::consts::TAU;
                let r = 80.0 + if i % 7 < 3 { 5.0 } else { -3.0 };
                PenSample::new(200.0 + r * t.cos(), 150.0 + r * t.sin(), 1.0)
            })
            .collect(),
    );
    assert_eq!(c.snap_shape(), 2, "an ellipse");
    c.end_stroke();
    let px = c.snapshot().unwrap();
    let dark = (0..72)
        .filter(|i| {
            let t = *i as f32 / 72.0 * std::f32::consts::TAU;
            let (x, y) = (200.0 + 81.0 * t.cos(), 150.0 + 81.0 * t.sin());
            (-2..=2).any(|d| {
                at(
                    &px,
                    (x + d as f32 * t.cos()) as usize,
                    (y + d as f32 * t.sin()) as usize,
                ) < 80
            })
        })
        .count();
    assert!(
        dark >= 70,
        "only {dark} of 72 points on the circle are inked"
    );
    assert_eq!(at(&px, 200, 150), 255, "the middle stays clear");

    // A scribble stays as drawn, and undo takes a snapped stroke in one step.
    let c = new();
    c.begin_stroke(1);
    c.push_samples(
        (0..40)
            .map(|i| {
                PenSample::new(
                    20.0 + i as f32 * 8.0,
                    if i % 2 == 0 { 20.0 } else { 60.0 },
                    1.0,
                )
            })
            .collect(),
    );
    assert_eq!(c.snap_shape(), 0);
    c.end_stroke();
    let scribble = c.snapshot().unwrap();
    assert!(at(&scribble, 20, 20) < 128);
    c.undo();
    assert!(c.snapshot().unwrap().iter().all(|v| *v == 255));
}

#[test]
fn symmetry_repeats_strokes() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(400, 300).background(Color::WHITE))
        .unwrap();
    canvas.set_brush(Brush {
        smoothing: 0.0,
        radius: 4.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::BLACK);
    canvas.set_symmetry(mpaint::Symmetry::new(
        mpaint::SymmetryKind::Quadrant,
        mpaint::Point::new(200.0, 150.0),
    ));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..20)
            .map(|i| PenSample::new(40.0 + i as f32 * 4.0, 40.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let px = canvas.snapshot().unwrap();
    let at = |x: usize, y: usize| px[(y * 400 + x) * 4];
    for (x, y) in [(60, 40), (340, 40), (60, 260), (340, 260)] {
        assert!(at(x, y) < 60, "copy at {x},{y} is {}", at(x, y));
    }
    assert_eq!(at(200, 150), 255);
    // One undo step takes all four copies.
    canvas.undo();
    assert!(canvas.snapshot().unwrap().iter().all(|v| *v == 255));
    // Turned off, a stroke is drawn once.
    canvas.set_symmetry(mpaint::Symmetry::default());
    canvas.begin_stroke(1);
    canvas.push_samples(vec![
        PenSample::new(60.0, 40.0, 1.0),
        PenSample::new(70.0, 40.0, 1.0),
    ]);
    canvas.end_stroke();
    let px = canvas.snapshot().unwrap();
    assert!(px[(40 * 400 + 65) * 4] < 60 && px[(260 * 400 + 335) * 4] == 255);
}

#[test]
fn timelapse_records_a_frame_per_change() {
    let Some(engine) = engine() else { return };
    let dir = temp_dir("timelapse");
    let canvas = engine
        .new_canvas(CanvasSpec::new(600, 300).background(Color::WHITE))
        .unwrap();
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.set_color(Color::BLACK);
    // A new folder starts with the picture as it is.
    assert_eq!(canvas.start_timelapse(&dir, 200).unwrap(), 0);
    for row in 0..3 {
        canvas.begin_stroke(1);
        canvas.push_samples(
            (0..40)
                .map(|i| PenSample::new(40.0 + i as f32 * 12.0, 60.0 + row as f32 * 80.0, 1.0))
                .collect(),
        );
        // Mid-stroke changes take no frame.
        canvas.snapshot().unwrap();
        canvas.end_stroke();
    }
    canvas.undo();
    assert_eq!(canvas.stop_timelapse().unwrap(), 5);
    let frames = mpaint::timelapse_frames(&dir).unwrap();
    assert_eq!(frames.len(), 5);
    // Scaled to 200 px wide; the fourth frame has all three lines, the
    // last (after undo) two.
    let dark = |i: usize| {
        let img = image::open(&frames[i]).unwrap().to_luma8();
        assert_eq!(img.dimensions(), (200, 100));
        (0..100u32)
            .filter(|y| img.get_pixel(100, *y)[0] < 128)
            .count()
    };
    assert_eq!(dark(0), 0);
    assert!(
        dark(3) > dark(4) && dark(4) > dark(1),
        "{} {} {}",
        dark(1),
        dark(3),
        dark(4)
    );
    // Recording again carries on after the frames there.
    assert_eq!(canvas.start_timelapse(&dir, 200).unwrap(), 5);
    canvas.redo();
    assert_eq!(canvas.stop_timelapse().unwrap(), 6);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn guide_assist_straightens_strokes() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(400, 200).background(Color::WHITE))
        .unwrap();
    canvas.set_brush(Brush {
        radius: 2.0,
        smoothing: 0.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::BLACK);
    canvas.set_guides(mpaint::Guides::new(
        mpaint::GuideKind::Grid { size: 40.0 },
        true,
    ));
    canvas.begin_stroke(1);
    // A wobbly, slightly rising line: with assist it lands flat on y = 100.
    canvas.push_samples(
        (0..60)
            .map(|i| {
                let t = i as f32;
                PenSample::new(50.0 + t * 5.0, 100.0 - t * 0.3 + (t * 0.8).sin() * 6.0, 1.0)
            })
            .collect(),
    );
    canvas.end_stroke();
    let px = canvas.snapshot().unwrap();
    let at = |x: usize, y: usize| px[(y * 400 + x) * 4];
    for x in [80, 200, 320] {
        assert!(at(x, 100) < 60, "on the line at x {x}");
        assert_eq!(at(x, 90), 255, "nothing above at x {x}");
        assert_eq!(at(x, 110), 255, "nothing below at x {x}");
    }
}

#[test]
fn pixel_target_gives_frames_in_memory() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(200, 100).background(Color::WHITE))
        .unwrap();
    let frames = Arc::new(AtomicU32::new(0));
    let f = Arc::clone(&frames);
    canvas.on_frame(Some(Box::new(move |i| {
        assert_eq!(i, 0);
        f.fetch_add(1, Ordering::SeqCst);
    })));
    canvas.set_desk_color(Color::rgba(0.2, 0.2, 0.2, 1.0));
    canvas.attach(Target::Pixels {
        width: 300,
        height: 200,
    });
    // Canvas in the middle at 1x: 50 px of desk on the left and right.
    canvas.set_view(ViewTransform::new(1.0, 0.0, 50.0, 50.0));
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.set_color(Color::BLACK);
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..30)
            .map(|i| PenSample::new(20.0 + i as f32 * 5.0, 50.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    canvas.snapshot().unwrap();
    for _ in 0..100 {
        if frames.load(Ordering::SeqCst) > 0 && canvas.pixels_size() == (300, 200) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut buf = vec![0u8; 300 * 200 * 4];
    assert_eq!(canvas.copy_pixels(&mut buf), Some((300, 200)));
    let at = |x: usize, y: usize| &buf[(y * 300 + x) * 4..(y * 300 + x) * 4 + 4];
    assert!(at(10, 100)[0] < 70, "desk on the left: {:?}", at(10, 100));
    assert_eq!(at(60, 60)[0], 255, "white paper");
    assert!(at(150, 100)[0] < 40, "the stroke: {:?}", at(150, 100));
    assert_eq!(
        canvas.copy_pixels(&mut [0u8; 4]),
        None,
        "too small a buffer"
    );
    canvas.detach();
}

#[test]
fn filters_gradients_and_pictures_edit_layers_and_undo() {
    use mpaint::{Edit, Filter, Gradient, GradientKind, Picture, Point};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(300, 300).background(Color::WHITE))
        .unwrap();
    // A red picture in the middle of layer 1.
    canvas.edit(
        1,
        Edit::Picture(Picture {
            x: 100,
            y: 100,
            width: 100,
            height: 100,
            rgba: [255, 0, 0, 255].repeat(100 * 100),
        }),
    );
    let px = canvas.snapshot().unwrap();
    let at = |px: &[u8], x: usize, y: usize| px[(y * 300 + x) * 4..(y * 300 + x) * 4 + 3].to_vec();
    assert_eq!(at(&px, 150, 150), vec![255, 0, 0]);
    assert_eq!(at(&px, 50, 50), vec![255, 255, 255]);

    // Invert only the left half through a selection.
    canvas.select_lasso(
        &[[0.0, 0.0], [150.0, 0.0], [150.0, 300.0], [0.0, 300.0]],
        mpaint::SelectMode::Replace,
    );
    canvas.apply_filter(1, Filter::Invert);
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 120, 150), vec![0, 255, 255]);
    assert_eq!(at(&px, 180, 150), vec![255, 0, 0]);
    canvas.deselect();

    // A blur spreads the square's edge out.
    canvas.apply_filter(1, Filter::Blur { radius: 4.0 });
    let px = canvas.snapshot().unwrap();
    assert!(at(&px, 96, 150)[0] < 250, "blur reaches outside the square");

    // Undo takes back the blur, then the invert.
    canvas.undo();
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 96, 150), vec![255, 255, 255]);
    canvas.undo();
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 120, 150), vec![255, 0, 0]);

    // An alpha-locked layer takes a gradient only where it has paint.
    canvas.set_layer_props(
        1,
        LayerProps {
            alpha_locked: true,
            ..LayerProps::default()
        },
        true,
    );
    canvas.edit(
        1,
        Edit::Gradient(Gradient {
            kind: GradientKind::Linear,
            from: Point::new(100.0, 0.0),
            to: Point::new(200.0, 0.0),
            start: Color::BLACK,
            end: Color::rgba(0.0, 0.0, 1.0, 1.0),
        }),
    );
    let px = canvas.snapshot().unwrap();
    assert_eq!(
        at(&px, 50, 50),
        vec![255, 255, 255],
        "no paint, no gradient"
    );
    let right = at(&px, 195, 150);
    assert!(right[2] > 200 && right[0] < 30, "{right:?}");
}

#[test]
fn magic_wand_and_feather_select_by_colour() {
    use mpaint::{Edit, Picture};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(200, 200).background(Color::WHITE))
        .unwrap();
    canvas.edit(
        1,
        Edit::Picture(Picture {
            x: 50,
            y: 50,
            width: 60,
            height: 60,
            rgba: [0, 0, 255, 255].repeat(60 * 60),
        }),
    );
    canvas.select_wand(1, 80.0, 80.0, 10, true, mpaint::SelectMode::Replace);
    canvas.snapshot().unwrap(); // waits for the queue
    let b = canvas.selection().expect("wand selects").bounds().unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (50, 50, 110, 110));
    canvas.feather_selection(4.0);
    canvas.snapshot().unwrap();
    let sel = canvas.selection().unwrap();
    assert_eq!(sel.at(80, 80), 255);
    assert!(sel.at(48, 80) > 0 && sel.at(48, 80) < 255);
    // Adding the white area around it selects everything.
    canvas.select_wand(1, 5.0, 5.0, 10, true, mpaint::SelectMode::Add);
    canvas.snapshot().unwrap();
    assert_eq!(canvas.selection().unwrap().at(5, 5), 255);
    // A tap outside the canvas changes nothing.
    canvas.select_wand(1, -5.0, 5.0, 10, true, mpaint::SelectMode::Replace);
    canvas.snapshot().unwrap();
    assert!(canvas.selection().is_some());
}

#[test]
fn animation_frames_show_alone_with_onion_skins_and_export() {
    use mpaint::{Edit, FrameShow, Picture};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(256, 128).background(Color::WHITE))
        .unwrap();
    // Three frames: a black square moving right.
    let mut ids = vec![1];
    ids.push(canvas.add_layer(1));
    ids.push(canvas.add_layer(2));
    for (i, id) in ids.iter().enumerate() {
        canvas.edit(
            *id,
            Edit::Picture(Picture {
                x: 20 + i as i32 * 80,
                y: 40,
                width: 40,
                height: 40,
                rgba: [0, 0, 0, 255].repeat(40 * 40),
            }),
        );
    }
    let at = |px: &[u8], x: usize, y: usize| px[(y * 256 + x) * 4..(y * 256 + x) * 4 + 3].to_vec();
    // All three show normally.
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 40, 60), vec![0, 0, 0]);
    assert_eq!(at(&px, 200, 60), vec![0, 0, 0]);
    // Frame 2 alone, with frame 1 as a red onion skin.
    canvas.set_frames(Some(&[
        (
            ids[0],
            FrameShow {
                opacity: 0.3,
                tint: [1.0, 0.0, 0.0, 1.0],
            },
        ),
        (
            ids[1],
            FrameShow {
                opacity: 1.0,
                tint: [0.0; 4],
            },
        ),
    ]));
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 120, 60), vec![0, 0, 0], "current frame");
    assert_eq!(at(&px, 200, 60), vec![255, 255, 255], "later frame hidden");
    let onion = at(&px, 40, 60);
    assert!(
        onion[0] > 240 && onion[1] < 200 && onion[1] > 150,
        "pale red: {onion:?}"
    );
    // The layers themselves are unchanged: off again shows everything.
    canvas.set_frames(None);
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 200, 60), vec![0, 0, 0]);

    let dir = temp_dir("anim");
    let gif = dir.join("walk.gif");
    let written = canvas.export_animation(&gif, &ids, &[], 6.0, 128).unwrap();
    assert_eq!(written, vec![gif.clone()]);
    assert_eq!(&std::fs::read(&gif).unwrap()[..6], b"GIF89a");
    let frames = canvas
        .export_animation(dir.join("frames"), &ids, &[], 6.0, 128)
        .unwrap();
    assert_eq!(frames.len(), 3);
    assert!(
        canvas
            .export_animation(&gif, &[999], &[], 6.0, 128)
            .is_err()
    );
}

#[test]
fn liquify_previews_then_keeps_one_undo_step_or_cancels() {
    use mpaint::{Edit, LiquifyMode, LiquifyMove, Picture};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(300, 300).background(Color::WHITE))
        .unwrap();
    canvas.edit(
        1,
        Edit::Picture(Picture {
            x: 120,
            y: 120,
            width: 60,
            height: 60,
            rgba: [0, 0, 255, 255].repeat(60 * 60),
        }),
    );
    let at = |px: &[u8], x: usize, y: usize| px[(y * 300 + x) * 4..(y * 300 + x) * 4 + 3].to_vec();
    let push = |x: f32| LiquifyMove {
        x,
        y: 150.0,
        dx: 6.0,
        dy: 0.0,
        radius: 50.0,
        strength: 1.0,
        mode: LiquifyMode::Push,
    };
    assert!(!canvas.liquify_begin(99), "no such layer");
    assert!(canvas.liquify_begin(1));
    for i in 0..6 {
        canvas.liquify(push(170.0 + i as f32 * 6.0));
    }
    // The preview shows straight away: blue pushed past the square's edge.
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 190, 150), vec![0, 0, 255], "previewed");
    canvas.liquify_end(true);
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 190, 150), vec![0, 0, 255], "kept");
    // One undo takes the whole warp back.
    canvas.undo();
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 190, 150), vec![255, 255, 255], "undone");
    assert_eq!(at(&px, 150, 150), vec![0, 0, 255]);

    // A cancelled liquify leaves the layer as it was, with nothing to undo.
    assert!(canvas.liquify_begin(1));
    canvas.liquify(LiquifyMove {
        mode: LiquifyMode::Expand,
        ..push(150.0)
    });
    canvas.liquify_end(false);
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 190, 150), vec![255, 255, 255], "cancelled");
    canvas.undo();
    let px = canvas.snapshot().unwrap();
    assert_eq!(
        at(&px, 150, 150),
        vec![255, 255, 255],
        "undo reached the picture, not a liquify"
    );
}

#[test]
fn layer_masks_and_groups_show_save_and_export() {
    use mpaint::{Edit, GroupData, Picture};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(300, 300).background(Color::WHITE))
        .unwrap();
    let at = |px: &[u8], x: usize, y: usize| px[(y * 300 + x) * 4..(y * 300 + x) * 4 + 3].to_vec();
    let square = |x: i32, rgba: [u8; 4]| {
        Edit::Picture(Picture {
            x,
            y: 100,
            width: 100,
            height: 100,
            rgba: rgba.repeat(100 * 100),
        })
    };
    // A blue square on layer 1, and a mask above it hiding its left half.
    canvas.edit(1, square(100, [0, 0, 255, 255]));
    let mask = canvas.add_layer(1);
    canvas.set_layer_props(
        mask,
        LayerProps {
            mask: true,
            ..LayerProps::default()
        },
        true,
    );
    canvas.edit(
        mask,
        Edit::Picture(Picture {
            x: 100,
            y: 100,
            width: 50,
            height: 100,
            rgba: [0, 0, 0, 255].repeat(50 * 100),
        }),
    );
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 120, 150), vec![255, 255, 255], "hidden by the mask");
    assert_eq!(at(&px, 180, 150), vec![0, 0, 255], "the rest shows");
    // The mask itself never shows as paint.
    assert_eq!(at(&px, 50, 50), vec![255, 255, 255]);

    // Turning the mask off shows everything again.
    canvas.set_layer_props(
        mask,
        LayerProps {
            mask: true,
            visible: false,
            ..LayerProps::default()
        },
        true,
    );
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 120, 150), vec![0, 0, 255], "mask off");
    canvas.undo();

    // A red square in a group; hiding the group hides it, its opacity fades it.
    let red = canvas.add_layer(2);
    canvas.edit(red, square(0, [255, 0, 0, 255]));
    canvas.set_layer_props(
        red,
        LayerProps {
            group: 3,
            ..LayerProps::default()
        },
        true,
    );
    let mut g = GroupData::new(3, "Sky");
    g.visible = false;
    canvas.set_groups(vec![g.clone()]);
    let px = canvas.snapshot().unwrap();
    assert_eq!(at(&px, 50, 150), vec![255, 255, 255], "group hidden");
    g.visible = true;
    g.opacity = 0.5;
    canvas.set_groups(vec![g.clone()]);
    let px = canvas.snapshot().unwrap();
    let faded = at(&px, 50, 150);
    assert!(
        faded[0] == 255 && (120..=135).contains(&faded[1]),
        "half see-through: {faded:?}"
    );
    assert_eq!(canvas.groups(), vec![g.clone()]);

    // Saved and opened again: same picture, groups and mask kept. The PNG
    // export applies them too.
    let dir = temp_dir("masks");
    canvas.save(dir.join("m.mpaint")).unwrap();
    canvas.save(dir.join("m.ora")).unwrap();
    canvas.save(dir.join("m.png")).unwrap();
    for name in ["m.mpaint", "m.ora"] {
        let back = engine.open(dir.join(name)).unwrap();
        assert_eq!(back.groups(), vec![g.clone()], "{name}");
        assert!(back.layers().iter().any(|l| l.props.mask), "{name}");
        let b = back.snapshot().unwrap();
        assert!(max_diff(&b, &px) <= 2, "{name}");
    }
    let png = image::open(dir.join("m.png")).unwrap().to_rgba8();
    assert!(max_diff(png.as_raw(), &px) <= 2, "PNG");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stroke_layers_keep_strokes_that_can_be_edited() {
    use mpaint::{Point, VectorEdit};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(256, 256).background(Color::WHITE))
        .unwrap();
    let layer = canvas.add_layer(1);
    assert!(canvas.set_stroke_layer(layer, true));
    assert!(canvas.is_stroke_layer(layer));
    canvas.set_brush(Brush {
        radius: 4.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    let line = |y: f32| -> Vec<PenSample> {
        (0..40)
            .map(|i| PenSample::new(20.0 + i as f32 * 5.0, y, 1.0))
            .collect()
    };
    canvas.set_color(Color::BLACK);
    canvas.begin_stroke(layer);
    canvas.push_samples(line(60.0));
    canvas.end_stroke();
    canvas.set_color(Color::rgba(1.0, 0.0, 0.0, 1.0));
    canvas.begin_stroke(layer);
    canvas.push_samples(line(160.0));
    canvas.end_stroke();
    let strokes = canvas.strokes(layer);
    assert_eq!(strokes.len(), 2);
    let px = |c: &mpaint::Canvas, x: usize, y: usize| {
        let p = c.snapshot().unwrap();
        [
            p[(y * 256 + x) * 4],
            p[(y * 256 + x) * 4 + 1],
            p[(y * 256 + x) * 4 + 2],
        ]
    };
    assert!(px(&canvas, 100, 60)[0] < 40);
    assert!(px(&canvas, 100, 160)[0] > 200 && px(&canvas, 100, 160)[1] < 40);
    let steps = canvas.stats().undo_steps;

    // Recolour the first one, then move it down; each is one undo step.
    canvas.edit_strokes(
        layer,
        VectorEdit::Recolor {
            ids: vec![0],
            color: Color::rgba(0.0, 0.0, 1.0, 1.0),
        },
    );
    canvas.edit_strokes(
        layer,
        VectorEdit::Transform {
            ids: vec![0],
            m: ViewTransform {
                tx: 0.0,
                ty: 40.0,
                ..ViewTransform::IDENTITY
            },
            size: true,
        },
    );
    canvas.sync();
    assert_eq!(canvas.stats().undo_steps, steps + 2);
    assert_eq!(px(&canvas, 100, 60), [255, 255, 255], "moved away");
    let blue = px(&canvas, 100, 100);
    assert!(blue[2] > 200 && blue[0] < 40, "{blue:?}");
    assert!(
        px(&canvas, 100, 160)[0] > 200,
        "the other stroke is unchanged"
    );

    // Undo brings back both the pixels and the strokes.
    canvas.undo();
    canvas.undo();
    assert!(px(&canvas, 100, 60)[0] < 40);
    assert_eq!(canvas.strokes(layer)[0].color, Color::BLACK);
    canvas.redo();
    assert_eq!(canvas.strokes(layer)[0].color.b, 1.0);

    // Reshape pulls the middle of the red line up; delete takes it away.
    canvas.edit_strokes(
        layer,
        VectorEdit::Reshape {
            id: 1,
            from: Point::new(120.0, 160.0),
            to: Point::new(120.0, 200.0),
            reach: 40.0,
        },
    );
    canvas.sync();
    assert!(px(&canvas, 120, 200)[0] > 200);
    canvas.edit_strokes(layer, VectorEdit::Delete(vec![1]));
    canvas.sync();
    assert_eq!(px(&canvas, 120, 200), [255, 255, 255]);
    assert_eq!(canvas.strokes(layer).len(), 1);

    // A whole-layer move on a stroke layer moves the strokes.
    canvas.begin_transform(layer);
    canvas.set_transform(ViewTransform::new(2.0, 0.0, -100.0, -100.0));
    canvas.end_transform(true);
    let moved = canvas.strokes(layer);
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].brush.radius, 8.0);

    // Saved and opened again, the strokes are still there.
    let dir = std::env::temp_dir().join(format!("mpaint-vec-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v.mpaint");
    canvas.save(&path).unwrap();
    let reopened = engine.open(&path).unwrap();
    let l = reopened.layers().into_iter().find(|l| l.has_data).unwrap();
    assert_eq!(reopened.strokes(l.id).len(), 1);
    std::fs::remove_dir_all(&dir).ok();

    // A fill makes it a plain layer again (in the same undo step).
    canvas.fill(layer, 5.0, 5.0, 10, false);
    canvas.sync();
    assert!(!canvas.is_stroke_layer(layer));
    canvas.undo();
    canvas.sync();
    assert!(canvas.is_stroke_layer(layer));
    // Smudge can't be used on a stroke layer.
    canvas.begin_smudge(layer);
    canvas.push_samples(line(30.0));
    canvas.end_stroke();
    assert_eq!(canvas.strokes(layer).len(), 1);
}

#[test]
fn wet_paint_spreads_dries_and_is_one_undo_step() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(300, 200).background(Color::WHITE))
        .unwrap();
    canvas.set_brush(Brush {
        radius: 14.0,
        ..Brush::preset(BrushPreset::Watercolour)
    });
    canvas.set_color(Color::rgba(0.1, 0.2, 0.8, 1.0));
    let steps = canvas.stats().undo_steps;
    canvas.begin_wet(1, 0.9);
    canvas.push_samples(
        (0..40)
            .map(|i| PenSample::new(40.0 + i as f32 * 5.0, 100.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    canvas.sync();
    let px = |c: &mpaint::Canvas, x: usize, y: usize| {
        let p = c.snapshot().unwrap();
        [
            p[(y * 300 + x) * 4],
            p[(y * 300 + x) * 4 + 1],
            p[(y * 300 + x) * 4 + 2],
        ]
    };
    // Shows while still wet, with no undo step yet.
    std::thread::sleep(std::time::Duration::from_millis(200));
    let wet = px(&canvas, 140, 100);
    assert!(wet[2] > wet[0] && wet[0] < 250, "{wet:?}");
    assert_eq!(canvas.stats().undo_steps, steps);
    // Dries within a few seconds and becomes one step.
    let start = std::time::Instant::now();
    while canvas.stats().undo_steps == steps && start.elapsed().as_secs() < 15 {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(canvas.stats().undo_steps, steps + 1, "dried and kept");
    let dry = px(&canvas, 140, 100);
    assert!(dry[2] > dry[0] && dry[0] < 250, "{dry:?}");
    canvas.undo();
    assert_eq!(px(&canvas, 140, 100), [255, 255, 255]);
    // Anything else done while it is wet dries it at once.
    canvas.begin_wet(1, 0.9);
    canvas.push_samples(
        (0..10)
            .map(|i| PenSample::new(40.0 + i as f32 * 5.0, 50.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    canvas.begin_stroke(1);
    canvas.push_samples(vec![PenSample::new(10.0, 10.0, 1.0)]);
    canvas.end_stroke();
    canvas.sync();
    assert!(canvas.stats().undo_steps >= steps + 2);
}

#[test]
fn adjustment_layers_change_what_is_below_and_can_be_undone() {
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(300, 200).background(Color::WHITE))
        .unwrap();
    canvas.set_brush(Brush {
        radius: 30.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::rgba(1.0, 0.0, 0.0, 1.0));
    canvas.begin_stroke(1);
    canvas.push_samples(
        (0..20)
            .map(|i| PenSample::new(40.0 + i as f32 * 8.0, 100.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let px = |c: &mpaint::Canvas, x: usize, y: usize| {
        let p = c.snapshot().unwrap();
        [
            p[(y * 300 + x) * 4],
            p[(y * 300 + x) * 4 + 1],
            p[(y * 300 + x) * 4 + 2],
        ]
    };
    let hue = mpaint::Filter::HueSaturation {
        hue: 120.0,
        saturation: 0.0,
        lightness: 0.0,
    };
    let adj = canvas.add_adjustment_layer(1, hue.clone());
    canvas.sync();
    let g = px(&canvas, 100, 100);
    assert!(g[1] > 200 && g[0] < 60, "red turned green: {g:?}");
    // The paint itself is untouched, and the layer reports its change.
    assert_eq!(canvas.adjustment(adj), Some(hue));
    let info = canvas.layers().into_iter().find(|l| l.id == adj).unwrap();
    assert!(info.adjust && !info.has_data && info.tiles == 0);
    // Saved pictures show it too.
    let dir = std::env::temp_dir().join(format!("mp-adj-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("a.png");
    canvas.save(&png).unwrap();
    let img = image::open(&png).unwrap().to_rgba8();
    let p = img.get_pixel(100, 100).0;
    assert!(p[1] > 200 && p[0] < 60, "saved: {p:?}");
    // Paint is refused on it; a new change shows at once; half opacity mixes.
    canvas.set_adjustment(adj, Some(mpaint::Filter::Invert), true);
    canvas.sync();
    let inv = px(&canvas, 100, 100);
    assert!(
        inv[0] < 30 && inv[1] > 220 && inv[2] > 220,
        "inverted red: {inv:?}"
    );
    // Undo brings the hue change back; hiding the layer shows the paint.
    canvas.undo();
    canvas.sync();
    assert!(px(&canvas, 100, 100)[1] > 200);
    let mut props = canvas
        .layers()
        .into_iter()
        .find(|l| l.id == adj)
        .unwrap()
        .props;
    props.visible = false;
    canvas.set_layer_props(adj, props, true);
    canvas.sync();
    let red = px(&canvas, 100, 100);
    assert!(red[0] > 200 && red[1] < 60, "{red:?}");
    // The project file keeps it.
    let file = dir.join("a.mpaint");
    canvas.save(&file).unwrap();
    let back = engine.open(&file).unwrap();
    assert!(back.layers().iter().any(|l| l.adjust));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stroke_layers_export_as_sharp_svg_and_pdf() {
    use mpaint::{Point, Symmetry, SymmetryKind};
    let Some(engine) = engine() else { return };
    let canvas = engine
        .new_canvas(CanvasSpec::new(300, 200).background(Color::WHITE))
        .unwrap();
    // A painted layer below and a stroke layer on top.
    let paint = canvas.layers()[0].id;
    canvas.set_brush(Brush {
        radius: 30.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::rgba(0.2, 0.5, 0.9, 1.0));
    canvas.begin_stroke(paint);
    canvas.push_samples(
        (0..30)
            .map(|i| PenSample::new(40.0 + i as f32 * 4.0, 140.0, 1.0))
            .collect(),
    );
    canvas.end_stroke();
    let lines = canvas.add_layer(1);
    assert!(canvas.set_stroke_layer(lines, true));
    canvas.set_brush(Brush {
        radius: 5.0,
        ..Brush::preset(BrushPreset::Ink)
    });
    canvas.set_color(Color::rgba(0.1, 0.1, 0.1, 1.0));
    canvas.set_symmetry(Symmetry::new(
        SymmetryKind::Vertical,
        Point::new(150.0, 100.0),
    ));
    canvas.begin_stroke(lines);
    canvas.push_samples(
        (0..60)
            .map(|i| {
                let t = i as f32 / 59.0;
                PenSample::new(
                    30.0 + t * 100.0,
                    40.0 + (t * 6.0).sin() * 25.0,
                    0.2 + 0.8 * t,
                )
            })
            .collect(),
    );
    canvas.end_stroke();
    canvas.sync();
    let dir = std::env::temp_dir().join(format!("mpaint-vector-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let svg = dir.join("drawing.svg");
    let pdf = dir.join("drawing.pdf");
    canvas.export_vector(&svg, false).unwrap();
    canvas.export_vector(&pdf, false).unwrap();
    let text = std::fs::read_to_string(&svg).unwrap();
    // Two outlines for the line and its mirror, and the paint as a picture.
    assert_eq!(text.matches("<path ").count(), 1);
    let d = text
        .split(" d=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .unwrap();
    assert_eq!(d.matches('Z').count(), 2, "line and mirrored copy");
    assert!(text.contains("data:image/png;base64,"));
    let bytes = std::fs::read(&pdf).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    assert!(canvas.export_vector(dir.join("x.png"), false).is_err());
    if let Ok(keep) = std::env::var("MPAINT_KEEP_VECTOR") {
        std::fs::copy(&svg, format!("{keep}/drawing.svg")).unwrap();
        std::fs::copy(&pdf, format!("{keep}/drawing.pdf")).unwrap();
        let px = canvas.snapshot().unwrap();
        image::save_buffer(
            format!("{keep}/drawing.png"),
            &px,
            300,
            200,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    std::fs::remove_dir_all(&dir).ok();
}
