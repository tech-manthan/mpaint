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
    Brush, BrushPreset, CanvasSpec, Color, Engine, EngineConfig, PenSample, Target, ViewTransform,
};

fn engine() -> Option<Engine> {
    match Engine::new(EngineConfig::default()) {
        Ok(e) => Some(e),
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
        // Wait for each frame, as a real display would.
        let _ = canvas.snapshot();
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
