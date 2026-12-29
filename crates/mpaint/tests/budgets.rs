//! Speed and memory budgets. Each check prints what it measured, and fails
//! when the engine uses more than its budget, so a change that makes
//! drawing slower or hungrier is caught before it ships.
//!
//! Memory budgets are exact counts and hold everywhere. Time budgets are set
//! for GitHub's machines drawing on the software renderer (lavapipe), many
//! times slower than a phone's GPU, and are only checked in release builds
//! (`cargo test --release --test budgets`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use mpaint::{
    Brush, BrushPreset, Canvas, CanvasSpec, Color, Engine, EngineConfig, PenSample, Target,
    ViewTransform,
};
use std::time::{Duration, Instant};

const MB: u64 = 1 << 20;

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

/// A wavy stroke of `n` samples across the canvas, 4 ms apart.
fn stroke(canvas: &Canvas, layer: u64, n: usize, y: f32) {
    let (w, _) = canvas.size();
    canvas.begin_stroke(layer);
    let samples = (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            let mut s = PenSample::new(
                40.0 + t * (w as f32 - 80.0),
                y + (t * 20.0).sin() * 30.0,
                0.4 + 0.6 * t,
            );
            s.time_ms = i as f64 * 4.0;
            s
        })
        .collect::<Vec<_>>();
    for chunk in samples.chunks(8) {
        canvas.push_samples(chunk.to_vec());
    }
    canvas.end_stroke();
}

fn brush(preset: BrushPreset, radius: f32) -> Brush {
    Brush {
        radius,
        ..Brush::preset(preset)
    }
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn report(name: &str, value: f64, unit: &str, budget: f64) {
    eprintln!("budget  {name:<34} {value:>10.1} {unit:<3} (budget {budget} {unit})");
}

#[test]
fn empty_layers_cost_almost_nothing() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(4096, 4096)).unwrap();
    for i in 0..30 {
        canvas.add_layer(i + 1);
    }
    canvas.sync();
    let s = canvas.stats();
    report(
        "30 empty layers, 4096 px: layer memory",
        s.memory_bytes as f64 / MB as f64,
        "MB",
        1.0,
    );
    assert!(
        s.memory_bytes < MB,
        "empty layers hold {} bytes",
        s.memory_bytes
    );
    assert_eq!(s.layer_tiles, 0, "no tiles until painted");
}

#[test]
fn a_stroke_only_touches_tiles_under_it() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(4096, 4096)).unwrap();
    canvas.set_brush(brush(BrushPreset::Ink, 12.0));
    canvas.set_color(Color::BLACK);
    stroke(&canvas, 1, 400, 2048.0);
    canvas.sync();
    let s = canvas.stats();
    // 256 px tiles: a band about two tiles high across 16 columns.
    report(
        "stroke across 4096 px: tiles",
        f64::from(s.layer_tiles),
        "",
        48.0,
    );
    assert!(s.layer_tiles <= 48, "{} tiles", s.layer_tiles);
    report(
        "stroke across 4096 px: memory",
        s.memory_bytes as f64 / MB as f64,
        "MB",
        32.0,
    );
    assert!(s.memory_bytes <= 32 * MB, "{} bytes", s.memory_bytes);
}

#[test]
fn undo_history_stays_inside_the_memory_budget() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(2048, 2048)).unwrap();
    canvas.set_memory_budget(256 * MB);
    canvas.set_brush(brush(BrushPreset::Ink, 30.0));
    for i in 0..60 {
        stroke(&canvas, 1, 120, 100.0 + (i % 30) as f32 * 60.0);
    }
    canvas.sync();
    let s = canvas.stats();
    report(
        "60 big strokes: memory",
        s.memory_bytes as f64 / MB as f64,
        "MB",
        256.0,
    );
    assert!(s.memory_bytes <= 256 * MB, "{} bytes", s.memory_bytes);
    assert!(s.undo_steps >= 10, "still {} undo steps", s.undo_steps);
}

#[test]
fn strokes_and_frames_are_fast_enough() {
    let Some(engine) = engine() else { return };
    let canvas = engine.new_canvas(CanvasSpec::new(2048, 2048)).unwrap();
    for i in 0..4 {
        canvas.add_layer(i + 1);
    }
    // A tablet-sized window showing the whole drawing.
    canvas.attach(Target::Pixels {
        width: 1280,
        height: 800,
    });
    canvas.set_view(ViewTransform::new(0.39, 0.0, 240.0, 0.0));
    canvas.set_brush(brush(BrushPreset::Pencil, 8.0));
    // Warm up: first use builds pipelines.
    stroke(&canvas, 1, 50, 300.0);
    canvas.sync();
    let mut times = Vec::new();
    for i in 0..12 {
        let t = Instant::now();
        stroke(&canvas, 1, 200, 200.0 + i as f32 * 120.0);
        canvas.sync();
        times.push(t.elapsed());
    }
    let stroke_ms = median(times).as_secs_f64() * 1000.0;
    let mut undo = Vec::new();
    for _ in 0..6 {
        let t = Instant::now();
        canvas.undo();
        canvas.sync();
        undo.push(t.elapsed());
    }
    let undo_ms = median(undo).as_secs_f64() * 1000.0;
    let s = canvas.stats();
    report(
        "200-sample stroke, painted and synced",
        stroke_ms,
        "ms",
        400.0,
    );
    report("undo one stroke", undo_ms, "ms", 200.0);
    report(
        "frame time (engine's own average)",
        f64::from(s.frame_ms),
        "ms",
        200.0,
    );
    if cfg!(debug_assertions) {
        eprintln!("budget  (time budgets are checked in release builds only)");
        return;
    }
    assert!(stroke_ms <= 400.0, "stroke took {stroke_ms:.1} ms");
    assert!(undo_ms <= 200.0, "undo took {undo_ms:.1} ms");
    assert!(s.frame_ms <= 150.0, "frames take {} ms", s.frame_ms);
}
