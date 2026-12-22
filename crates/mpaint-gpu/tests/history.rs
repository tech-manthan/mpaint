//! Undo, redo, the eraser and clearing, checked pixel for pixel.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use mpaint_core::{Brush, BrushPreset, Color, Dab, PenSample, StrokeBuilder, StrokeOptions};
use mpaint_cpu::{Layer, StrokeBuffer, composite};
use mpaint_gpu::{GpuCanvas, GpuContext, GpuOptions};

fn context() -> Option<GpuContext> {
    match GpuContext::new(&GpuOptions::default()) {
        Ok(c) => Some(c),
        Err(e) => {
            assert!(
                std::env::var_os("MPAINT_REQUIRE_GPU").is_none(),
                "no GPU: {e}"
            );
            None
        }
    }
}

fn dabs(preset: BrushPreset, y: f32, color: Color) -> Vec<Dab> {
    let mut b = StrokeBuilder::new(
        Brush {
            smoothing: 0.0,
            ..Brush::preset(preset)
        },
        StrokeOptions {
            color,
            ..Default::default()
        },
    );
    let samples: Vec<_> = (0..80)
        .map(|i| {
            PenSample::new(
                20.0 + i as f32 * 6.0,
                y + (i as f32 * 0.2).sin() * 30.0,
                0.9,
            )
        })
        .collect();
    let mut d = b.push(&samples);
    d.extend(b.finish());
    d
}

fn paint(ctx: &GpuContext, c: &mut GpuCanvas, d: &[Dab]) {
    c.begin_stroke(0, 1.0);
    c.stamp(ctx, d);
    c.end_stroke(ctx);
}

#[test]
fn undo_and_redo_restore_exact_pixels() {
    let Some(ctx) = context() else { return };
    let mut c = GpuCanvas::new(&ctx, 600, 300, Color::WHITE).unwrap();
    let blank = c.read_pixels(&ctx).unwrap();
    paint(&ctx, &mut c, &dabs(BrushPreset::Ink, 100.0, Color::BLACK));
    let one = c.read_pixels(&ctx).unwrap();
    paint(
        &ctx,
        &mut c,
        &dabs(
            BrushPreset::Airbrush,
            150.0,
            Color::rgba(0.9, 0.2, 0.1, 1.0),
        ),
    );
    let two = c.read_pixels(&ctx).unwrap();
    assert_ne!(one, two);
    assert!(c.undo());
    assert_eq!(c.read_pixels(&ctx).unwrap(), one);
    assert!(c.redo());
    assert_eq!(c.read_pixels(&ctx).unwrap(), two);
    assert!(c.undo() && c.undo());
    assert_eq!(c.read_pixels(&ctx).unwrap(), blank);
    assert!(!c.undo(), "nothing left to undo");
    assert_eq!(c.stats().redo_steps, 2);
    // A new stroke drops the redo steps.
    paint(
        &ctx,
        &mut c,
        &dabs(BrushPreset::Pencil, 200.0, Color::BLACK),
    );
    assert_eq!(c.stats().redo_steps, 0);
    assert!(!c.redo());
}

#[test]
fn eraser_matches_cpu_and_undoes() {
    let Some(ctx) = context() else { return };
    let (w, h) = (600, 300);
    let mut g = GpuCanvas::new(&ctx, w, h, Color::WHITE).unwrap();
    let paint_dabs = dabs(
        BrushPreset::Airbrush,
        120.0,
        Color::rgba(0.1, 0.3, 0.9, 1.0),
    );
    paint(&ctx, &mut g, &paint_dabs);
    let painted = g.read_pixels(&ctx).unwrap();
    let erase_dabs: Vec<Dab> = (0..60)
        .map(|i| Dab {
            x: 300.0,
            y: 10.0 + i as f32 * 5.0,
            radius: 18.0,
            hardness: 0.6,
            color: [0.0, 0.0, 0.0, 0.7],
        })
        .collect();
    g.begin_erase(0);
    for chunk in erase_dabs.chunks(7) {
        g.stamp(&ctx, chunk);
    }
    g.end_stroke(&ctx);
    let erased = g.read_pixels(&ctx).unwrap();

    let mut layer = Layer::new();
    let mut s = StrokeBuffer::new();
    s.stamp(&paint_dabs);
    layer.merge_stroke(&s, 1.0);
    layer.erase(&erase_dabs);
    let cpu = composite(w, h, Color::WHITE, &[&layer], None);
    let max = erased
        .iter()
        .zip(&cpu)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(max <= 3, "eraser differs from CPU by {max}");
    assert_ne!(erased, painted);

    assert!(g.undo());
    assert_eq!(g.read_pixels(&ctx).unwrap(), painted);
}

#[test]
fn cancelled_erase_puts_paint_back() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(&ctx, 300, 300, Color::WHITE).unwrap();
    paint(&ctx, &mut g, &dabs(BrushPreset::Ink, 150.0, Color::BLACK));
    let painted = g.read_pixels(&ctx).unwrap();
    let steps = g.stats().undo_steps;
    g.begin_erase(0);
    g.stamp(
        &ctx,
        &[Dab {
            x: 150.0,
            y: 150.0,
            radius: 60.0,
            hardness: 1.0,
            color: [0.0, 0.0, 0.0, 1.0],
        }],
    );
    assert_ne!(g.read_pixels(&ctx).unwrap(), painted);
    g.cancel_stroke();
    assert_eq!(g.read_pixels(&ctx).unwrap(), painted);
    assert_eq!(g.stats().undo_steps, steps);
}

#[test]
fn clear_is_undoable() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(&ctx, 400, 300, Color::WHITE).unwrap();
    let blank = g.read_pixels(&ctx).unwrap();
    paint(&ctx, &mut g, &dabs(BrushPreset::Ink, 150.0, Color::BLACK));
    let painted = g.read_pixels(&ctx).unwrap();
    g.clear_layer(0);
    assert_eq!(g.read_pixels(&ctx).unwrap(), blank);
    assert!(g.undo());
    assert_eq!(g.read_pixels(&ctx).unwrap(), painted);
}

#[test]
fn history_limit_frees_tiles() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(&ctx, 1024, 512, Color::WHITE).unwrap();
    g.set_history_limit(2);
    for i in 0..6 {
        paint(
            &ctx,
            &mut g,
            &dabs(BrushPreset::Airbrush, 100.0 + i as f32 * 40.0, Color::BLACK),
        );
    }
    let st = g.stats();
    assert_eq!(st.undo_steps, 2);
    // Layer tiles plus at most two steps of history.
    assert!(st.layer_tiles <= 8 + st.history_tiles, "{st:?}");
    assert!(g.undo() && g.undo() && !g.undo());
}
