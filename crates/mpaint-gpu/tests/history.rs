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

/// One device for the whole test binary: lavapipe on CI has crashed when
/// many tests opened devices at once.
fn context() -> Option<&'static GpuContext> {
    static CTX: std::sync::OnceLock<Result<GpuContext, String>> = std::sync::OnceLock::new();
    match CTX.get_or_init(|| GpuContext::new(&GpuOptions::default()).map_err(|e| e.to_string())) {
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
    c.begin_stroke(1, 1.0);
    c.stamp(ctx, d);
    c.end_stroke(ctx);
}

#[test]
fn undo_and_redo_restore_exact_pixels() {
    let Some(ctx) = context() else { return };
    let mut c = GpuCanvas::new(ctx, 600, 300, Color::WHITE).unwrap();
    let blank = c.read_pixels(ctx).unwrap();
    paint(ctx, &mut c, &dabs(BrushPreset::Ink, 100.0, Color::BLACK));
    let one = c.read_pixels(ctx).unwrap();
    paint(
        ctx,
        &mut c,
        &dabs(
            BrushPreset::Airbrush,
            150.0,
            Color::rgba(0.9, 0.2, 0.1, 1.0),
        ),
    );
    let two = c.read_pixels(ctx).unwrap();
    assert_ne!(one, two);
    assert!(c.undo());
    assert_eq!(c.read_pixels(ctx).unwrap(), one);
    assert!(c.redo());
    assert_eq!(c.read_pixels(ctx).unwrap(), two);
    assert!(c.undo() && c.undo());
    assert_eq!(c.read_pixels(ctx).unwrap(), blank);
    assert!(!c.undo(), "nothing left to undo");
    assert_eq!(c.stats().redo_steps, 2);
    // A new stroke drops the redo steps.
    paint(ctx, &mut c, &dabs(BrushPreset::Pencil, 200.0, Color::BLACK));
    assert_eq!(c.stats().redo_steps, 0);
    assert!(!c.redo());
}

#[test]
fn eraser_matches_cpu_and_undoes() {
    let Some(ctx) = context() else { return };
    let (w, h) = (600, 300);
    let mut g = GpuCanvas::new(ctx, w, h, Color::WHITE).unwrap();
    let paint_dabs = dabs(
        BrushPreset::Airbrush,
        120.0,
        Color::rgba(0.1, 0.3, 0.9, 1.0),
    );
    paint(ctx, &mut g, &paint_dabs);
    let painted = g.read_pixels(ctx).unwrap();
    let erase_dabs: Vec<Dab> = (0..60)
        .map(|i| Dab {
            x: 300.0,
            y: 10.0 + i as f32 * 5.0,
            radius: 18.0,
            hardness: 0.6,
            color: [0.0, 0.0, 0.0, 0.7],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        })
        .collect();
    g.begin_erase(1);
    for chunk in erase_dabs.chunks(7) {
        g.stamp(ctx, chunk);
    }
    g.end_stroke(ctx);
    let erased = g.read_pixels(ctx).unwrap();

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
    assert_eq!(g.read_pixels(ctx).unwrap(), painted);
}

#[test]
fn cancelled_erase_puts_paint_back() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(ctx, 300, 300, Color::WHITE).unwrap();
    paint(ctx, &mut g, &dabs(BrushPreset::Ink, 150.0, Color::BLACK));
    let painted = g.read_pixels(ctx).unwrap();
    let steps = g.stats().undo_steps;
    g.begin_erase(1);
    g.stamp(
        ctx,
        &[Dab {
            x: 150.0,
            y: 150.0,
            radius: 60.0,
            hardness: 1.0,
            color: [0.0, 0.0, 0.0, 1.0],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        }],
    );
    assert_ne!(g.read_pixels(ctx).unwrap(), painted);
    g.cancel_stroke();
    assert_eq!(g.read_pixels(ctx).unwrap(), painted);
    assert_eq!(g.stats().undo_steps, steps);
}

#[test]
fn clear_is_undoable() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(ctx, 400, 300, Color::WHITE).unwrap();
    let blank = g.read_pixels(ctx).unwrap();
    paint(ctx, &mut g, &dabs(BrushPreset::Ink, 150.0, Color::BLACK));
    let painted = g.read_pixels(ctx).unwrap();
    g.clear_layer(1);
    assert_eq!(g.read_pixels(ctx).unwrap(), blank);
    assert!(g.undo());
    assert_eq!(g.read_pixels(ctx).unwrap(), painted);
}

#[test]
fn history_limit_frees_tiles() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(ctx, 1024, 512, Color::WHITE).unwrap();
    g.set_history_limit(2);
    for i in 0..6 {
        paint(
            ctx,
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

#[test]
fn layer_add_move_remove_and_props_undo() {
    use mpaint_core::BlendMode;
    use mpaint_gpu::LayerProps;
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(ctx, 400, 300, Color::WHITE).unwrap();
    let base = g.layers()[0].id;
    paint(ctx, &mut g, &dabs(BrushPreset::Ink, 100.0, Color::BLACK));
    let one_layer = g.read_pixels(ctx).unwrap();

    assert!(g.insert_layer(10, 1));
    assert!(!g.insert_layer(10, 1), "ids are unique");
    g.begin_stroke(10, 1.0);
    g.stamp(
        ctx,
        &dabs(
            BrushPreset::Airbrush,
            120.0,
            Color::rgba(0.9, 0.1, 0.1, 1.0),
        ),
    );
    g.end_stroke(ctx);
    let red_on_top = g.read_pixels(ctx).unwrap();
    assert_eq!(
        g.layers().iter().map(|l| l.id).collect::<Vec<_>>(),
        vec![base, 10]
    );

    // Move the red layer under the black one: the picture changes.
    assert!(g.move_layer(10, 0));
    assert_eq!(g.layers()[0].id, 10);
    let red_below = g.read_pixels(ctx).unwrap();
    assert_ne!(red_below, red_on_top);

    // Hide it: only black is left.
    assert!(g.set_layer_props(
        10,
        LayerProps {
            visible: false,
            ..LayerProps::default()
        },
        true
    ));
    assert_eq!(g.read_pixels(ctx).unwrap(), one_layer);

    // Remove, then undo everything step by step.
    assert!(g.remove_layer(10));
    assert_eq!(g.layer_count(), 1);
    assert!(!g.remove_layer(base), "the last layer stays");
    assert!(g.undo()); // remove
    assert_eq!(g.layer_count(), 2);
    assert!(g.undo()); // hide
    assert_eq!(g.read_pixels(ctx).unwrap(), red_below);
    assert!(g.undo()); // move
    assert_eq!(g.read_pixels(ctx).unwrap(), red_on_top);
    assert!(g.undo()); // red stroke
    assert!(g.undo()); // add layer
    assert_eq!(g.layer_count(), 1);
    assert_eq!(g.read_pixels(ctx).unwrap(), one_layer);
    // And all the way forward again.
    for _ in 0..5 {
        assert!(g.redo());
    }
    assert_eq!(g.layer_count(), 1);
    assert_eq!(g.read_pixels(ctx).unwrap(), one_layer);
    let _ = BlendMode::Multiply;
}

#[test]
fn removed_layer_tiles_count_as_history() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(ctx, 512, 512, Color::WHITE).unwrap();
    assert!(g.insert_layer(5, 1));
    g.begin_stroke(5, 1.0);
    g.stamp(ctx, &dabs(BrushPreset::Airbrush, 200.0, Color::BLACK));
    g.end_stroke(ctx);
    let before = g.stats().history_tiles;
    let tiles = g.layers()[1].tiles;
    assert!(g.remove_layer(5));
    assert_eq!(g.stats().history_tiles, before + tiles);
}

/// Undo, erase and extra layers must only rebuild the tiles they touch, never
/// the whole canvas (the emulator test saw slow frames on those paths).
#[test]
fn small_changes_recomposite_only_their_tiles() {
    let Some(ctx) = context() else { return };
    let mut g = GpuCanvas::new(ctx, 4096, 4096, Color::WHITE).unwrap();
    let view = ctx
        .device
        .create_texture(&mpaint_gpu::wgpu::TextureDescriptor {
            label: None,
            size: mpaint_gpu::wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: mpaint_gpu::wgpu::TextureDimension::D2,
            format: mpaint_gpu::wgpu::TextureFormat::Rgba8Unorm,
            usage: mpaint_gpu::wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
    let mut target = mpaint_gpu::RenderTarget::texture(view);
    let t = mpaint_core::ViewTransform::fit(4096.0, 4096.0, 64.0, 64.0, 0.0);
    let small = |y: f32| -> Vec<Dab> {
        (0..20)
            .map(|i| Dab {
                x: 100.0 + i as f32 * 5.0,
                y,
                radius: 8.0,
                hardness: 1.0,
                color: [0.0, 0.0, 0.0, 1.0],
                angle: 0.0,
                roundness: 1.0,
                _pad: [0.0; 2],
            })
            .collect()
    };
    // A big background of painted tiles on the first layer.
    g.begin_stroke(1, 1.0);
    let big: Vec<Dab> = (0..200)
        .map(|i| Dab {
            x: (i % 20) as f32 * 200.0 + 100.0,
            y: (i / 20) as f32 * 400.0 + 100.0,
            radius: 150.0,
            hardness: 0.5,
            color: [0.3, 0.3, 0.9, 1.0],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        })
        .collect();
    g.stamp(ctx, &big);
    g.end_stroke(ctx);
    g.present(ctx, &mut target, &t);
    assert!(g.stats().composited_tiles > 50);

    let check = |g: &mut GpuCanvas, target: &mut mpaint_gpu::RenderTarget, what: &str| {
        g.present(ctx, target, &t);
        let s = g.stats();
        assert!(
            s.composited_tiles <= 2,
            "{what} rebuilt {} tiles",
            s.composited_tiles
        );
    };
    g.begin_stroke(1, 1.0);
    g.stamp(ctx, &small(100.0));
    check(&mut g, &mut target, "a stroke");
    g.end_stroke(ctx);
    check(&mut g, &mut target, "ending a stroke");
    g.undo();
    check(&mut g, &mut target, "undo");
    g.redo();
    check(&mut g, &mut target, "redo");
    g.begin_erase(1);
    g.stamp(ctx, &small(100.0));
    check(&mut g, &mut target, "erasing");
    g.end_stroke(ctx);
    check(&mut g, &mut target, "ending an erase");
    assert!(g.insert_layer(9, 1));
    g.present(ctx, &mut target, &t);
    assert_eq!(
        g.stats().composited_tiles,
        0,
        "an empty new layer changes nothing"
    );
    g.begin_stroke(9, 1.0);
    g.stamp(ctx, &small(100.0));
    check(&mut g, &mut target, "a stroke on a second layer");
    g.present(ctx, &mut target, &t);
    assert_eq!(
        g.stats().composited_tiles,
        0,
        "an idle frame rebuilds nothing"
    );
}

#[test]
fn layers_read_back_and_load_into_a_new_canvas() {
    use mpaint_core::BlendMode;
    use mpaint_gpu::LayerProps;
    let Some(ctx) = context() else { return };
    let mut c = GpuCanvas::new(ctx, 700, 400, Color::WHITE).unwrap();
    paint(ctx, &mut c, &dabs(BrushPreset::Ink, 100.0, Color::BLACK));
    let top = c.add_layer();
    c.begin_stroke(top, 0.8);
    c.stamp(
        ctx,
        &dabs(
            BrushPreset::Airbrush,
            300.0,
            Color::rgba(0.1, 0.3, 0.9, 1.0),
        ),
    );
    c.end_stroke(ctx);
    let props = LayerProps {
        opacity: 0.6,
        visible: true,
        blend: BlendMode::Multiply,
        ..Default::default()
    };
    c.set_layer_props(top, props, true);
    let picture = c.read_pixels(ctx).unwrap();
    let layers = c.read_layers(ctx).unwrap();
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[1].props, props);
    assert!(layers.iter().all(|l| !l.tiles.is_empty()));
    assert!(
        layers
            .iter()
            .flat_map(|l| &l.tiles)
            .all(|(_, t)| t.len() == mpaint_gpu::TILE_BYTES)
    );

    let mut d = GpuCanvas::new(ctx, 700, 400, Color::WHITE).unwrap();
    paint(ctx, &mut d, &dabs(BrushPreset::Pencil, 50.0, Color::BLACK));
    let ids = d.load_layers(ctx, layers.clone()).unwrap();
    assert_eq!(ids.len(), 2);
    assert!(!d.undo(), "opening a file starts a fresh history");
    assert_eq!(d.read_pixels(ctx).unwrap(), picture);
    let again = d.read_layers(ctx).unwrap();
    for (a, b) in again.iter().zip(&layers) {
        assert_eq!(a.props, b.props);
        assert_eq!(a.tiles, b.tiles);
    }
    // Loading nothing leaves one empty layer.
    d.load_layers(ctx, Vec::new()).unwrap();
    assert_eq!(d.layer_count(), 1);
    assert_eq!(d.stats().layer_tiles, 0);
}

#[test]
fn smudge_matches_cpu_and_undoes() {
    let Some(ctx) = context() else { return };
    let (w, h) = (600, 300);
    let mut g = GpuCanvas::new(ctx, w, h, Color::WHITE).unwrap();
    let mut layer = Layer::new();
    // Three bands of colour, the last across the tile border at y = 256.
    for (y, c) in [
        (80.0, Color::rgba(0.9, 0.2, 0.1, 1.0)),
        (150.0, Color::rgba(0.1, 0.3, 0.9, 1.0)),
        (240.0, Color::rgba(0.1, 0.7, 0.2, 1.0)),
    ] {
        let d = dabs(BrushPreset::Ink, y, c);
        paint(ctx, &mut g, &d);
        let mut s = StrokeBuffer::new();
        s.stamp(&d);
        layer.merge_stroke(&s, 1.0);
    }
    let painted = g.read_pixels(ctx).unwrap();
    // A smudge stroke down across the bands, and one starting off the paint
    // and off the canvas edge.
    let line = |x: f32, y0: f32, n: usize, step: f32| -> Vec<Dab> {
        (0..n)
            .map(|i| Dab {
                x: x + (i as f32 * 0.3).sin() * 3.0,
                y: y0 + i as f32 * step,
                radius: 22.0,
                hardness: 0.5,
                color: [0.0, 0.0, 0.0, 0.8],
                angle: 0.3,
                roundness: 0.7,
                _pad: [0.0; 2],
            })
            .collect()
    };
    let strokes = [line(300.0, 30.0, 70, 3.5), line(590.0, 280.0, 40, -4.2)];
    for st in &strokes {
        g.begin_smudge(1);
        for chunk in st.chunks(9) {
            g.stamp(ctx, chunk);
        }
        g.end_stroke(ctx);
        let mut prev = None;
        layer.smudge(st, w, h, &mut prev);
    }
    let smudged = g.read_pixels(ctx).unwrap();
    let cpu = composite(w, h, Color::WHITE, &[&layer], None);
    let changed = smudged.iter().zip(&painted).filter(|(a, b)| a != b).count();
    assert!(
        changed > 20_000,
        "smudge moved paint ({changed} channels changed)"
    );
    let mut worst = 0u8;
    let mut over = 0usize;
    for (a, b) in smudged.iter().zip(&cpu) {
        let d = a.abs_diff(*b);
        worst = worst.max(d);
        over += usize::from(d > 2);
    }
    eprintln!("smudge: {changed} channels changed, worst {worst}, {over} over 2");
    assert!(worst <= 6, "GPU and CPU smudge differ by {worst}");
    assert!(
        over * 2000 < smudged.len(),
        "{over} channels differ by more than 2"
    );
    // Both strokes undo back to the painting exactly.
    assert!(g.undo() && g.undo());
    assert!(
        g.read_pixels(ctx).unwrap() == painted,
        "undo restores every pixel"
    );
    assert!(g.redo() && g.redo());
    assert!(
        g.read_pixels(ctx).unwrap() == smudged,
        "redo gives the smudge back"
    );
}

#[test]
fn bucket_fill_stays_inside_lines_and_undoes() {
    let Some(ctx) = context() else { return };
    let (w, h) = (400, 300);
    let mut g = GpuCanvas::new(ctx, w, h, Color::WHITE).unwrap();
    // A closed ring of ink around (200, 150).
    let ring: Vec<Dab> = (0..400)
        .map(|i| {
            let t = i as f32 / 400.0 * std::f32::consts::TAU;
            Dab {
                x: 200.0 + 80.0 * t.cos(),
                y: 150.0 + 80.0 * t.sin(),
                radius: 3.0,
                hardness: 0.8,
                color: [0.0, 0.0, 0.0, 1.0],
                angle: 0.0,
                roundness: 1.0,
                _pad: [0.0; 2],
            }
        })
        .collect();
    paint(ctx, &mut g, &ring);
    let lined = g.read_pixels(ctx).unwrap();
    let red = Color::rgba(0.9, 0.1, 0.1, 1.0);
    assert!(g.fill(ctx, 1, 200.0, 150.0, red, 32, false, 0).unwrap());
    let filled = g.read_pixels(ctx).unwrap();
    let at = |px: &[u8], x: usize, y: usize| -> [u8; 4] {
        let i = (y * w as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(&filled, 200, 150)[..3], [230, 26, 26]);
    assert_eq!(at(&filled, 150, 150)[..3], [230, 26, 26]);
    assert_eq!(
        at(&filled, 10, 10),
        [255, 255, 255, 255],
        "outside the ring stays white"
    );
    assert_eq!(at(&filled, 395, 295), [255, 255, 255, 255]);
    // Just inside the line the fill tucks under the soft edge: no white gap.
    for deg in (0..360).step_by(15) {
        let t = (deg as f32).to_radians();
        let (x, y) = (200.0 + 76.0 * t.cos(), 150.0 + 76.0 * t.sin());
        let p = at(&filled, x as usize, y as usize);
        assert!(
            p[1] < 200,
            "white gap inside the line at {deg} degrees: {p:?}"
        );
    }
    assert!(g.undo());
    assert!(
        g.read_pixels(ctx).unwrap() == lined,
        "undo removes the fill exactly"
    );
    // Filling everything shown, from outside, on a new empty layer.
    let top = g.add_layer();
    assert!(
        g.fill(ctx, top, 5.0, 5.0, Color::BLACK, 32, true, 0)
            .unwrap()
    );
    let outside = g.read_pixels(ctx).unwrap();
    assert_eq!(at(&outside, 5, 5)[..3], [0, 0, 0]);
    assert_eq!(
        at(&outside, 200, 150),
        [255, 255, 255, 255],
        "inside the ring untouched"
    );
    assert!(
        !g.fill(ctx, top, -1.0, 5.0, Color::BLACK, 32, true, 0)
            .unwrap()
    );
}

#[test]
fn transform_matches_cpu_previews_and_undoes() {
    use mpaint_core::ViewTransform;
    let Some(ctx) = context() else { return };
    let (w, h) = (500, 350);
    let mut g = GpuCanvas::new(ctx, w, h, Color::WHITE).unwrap();
    let d = dabs(BrushPreset::Ink, 120.0, Color::rgba(0.1, 0.3, 0.8, 1.0));
    paint(ctx, &mut g, &d);
    let mut layer = Layer::new();
    let mut s = StrokeBuffer::new();
    s.stamp(&d);
    layer.merge_stroke(&s, 1.0);
    let before = g.read_pixels(ctx).unwrap();

    // Turn 20 degrees about (250, 175), shrink to 70% and move right.
    let m = {
        let r = ViewTransform::new(0.7, 20f32.to_radians(), 0.0, 0.0);
        let c = r.apply(mpaint_core::Point::new(250.0, 175.0));
        ViewTransform {
            tx: 250.0 - c.x + 60.0,
            ty: 175.0 - c.y + 30.0,
            ..r
        }
    };
    assert!(g.begin_transform(ctx, 1));
    assert!(g.is_transforming());
    g.set_transform(m);
    let preview = g.read_pixels(ctx).unwrap();
    assert!(preview != before, "the preview shows the layer moved");
    assert!(g.end_transform(ctx, true));
    let applied = g.read_pixels(ctx).unwrap();
    let worst = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
    assert!(
        worst(&preview, &applied) <= 1,
        "preview and result agree: {}",
        worst(&preview, &applied)
    );
    let cpu = composite(
        w,
        h,
        Color::WHITE,
        &[&layer.transformed(&m.inverse().unwrap(), w, h)],
        None,
    );
    let diff = worst(&applied, &cpu);
    eprintln!("transform: worst {diff}");
    assert!(diff <= 2, "GPU and CPU transforms differ by {diff}");
    assert!(g.undo());
    assert!(
        g.read_pixels(ctx).unwrap() == before,
        "undo puts the layer back exactly"
    );
    assert!(g.redo());
    assert!(g.read_pixels(ctx).unwrap() == applied);
    // Cancelling changes nothing and adds no undo step.
    let steps = g.stats().undo_steps;
    assert!(g.begin_transform(ctx, 1));
    g.set_transform(ViewTransform::new(2.0, 0.0, -100.0, 0.0));
    assert!(!g.end_transform(ctx, false));
    assert!(g.read_pixels(ctx).unwrap() == applied);
    assert_eq!(g.stats().undo_steps, steps);
    assert!(!g.begin_transform(ctx, 999), "no such layer");
}

#[test]
fn selection_limits_paint_erase_smudge_fill_and_clear() {
    use mpaint_core::selection::Selection;
    use std::sync::Arc;
    let Some(ctx) = context() else { return };
    let (w, h) = (600, 300);
    let mut g = GpuCanvas::new(ctx, w, h, Color::WHITE).unwrap();
    let mut layer = Layer::new();
    // A slanted lasso across the tile border at x = 256, soft at its edges.
    let sel = Arc::new(Selection::lasso(
        w,
        h,
        &[[120.0, 40.0], [430.0, 70.5], [470.0, 250.0], [90.0, 230.25]],
    ));
    assert!(g.set_selection(ctx, Some(sel.clone())));
    let mut stroke = StrokeBuffer::new();
    stroke.set_selection(Some(sel.clone()));
    // Paint across the whole canvas: only the inside takes it.
    for (y, c) in [
        (80.0, Color::rgba(0.9, 0.2, 0.1, 1.0)),
        (180.0, Color::rgba(0.1, 0.3, 0.9, 0.8)),
    ] {
        let d = dabs(BrushPreset::Ink, y, c);
        paint(ctx, &mut g, &d);
        stroke.clear();
        stroke.stamp(&d);
        layer.merge_stroke(&stroke, 1.0);
    }
    // Erase and smudge across the edge too.
    let line = |y: f32| -> Vec<Dab> {
        (0..90)
            .map(|i| Dab {
                x: 40.0 + i as f32 * 6.0,
                y: y + (i as f32 * 0.4).sin() * 8.0,
                radius: 18.0,
                hardness: 0.6,
                color: [0.0, 0.0, 0.0, 0.7],
                angle: 0.0,
                roundness: 1.0,
                _pad: [0.0; 2],
            })
            .collect()
    };
    let erase = line(120.0);
    g.begin_erase(1);
    g.stamp(ctx, &erase);
    g.end_stroke(ctx);
    layer.erase_in(&erase, Some(&sel));
    let smear = line(200.0);
    g.begin_smudge(1);
    for chunk in smear.chunks(7) {
        g.stamp(ctx, chunk);
    }
    g.end_stroke(ctx);
    let mut prev = None;
    layer.smudge_in(&smear, w, h, &mut prev, Some(&sel));
    let gpu = g.read_pixels(ctx).unwrap();
    let cpu = composite(w, h, Color::WHITE, &[&layer], None);
    let mut worst = 0u8;
    for (a, b) in gpu.iter().zip(&cpu) {
        worst = worst.max(a.abs_diff(*b));
    }
    eprintln!("selection: worst {worst}");
    assert!(
        worst <= 6,
        "GPU and CPU differ by {worst} under a selection"
    );
    // Nothing outside the lasso changed.
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            if sel.at(x, y) == 0 {
                let i = (y as usize * w as usize + x as usize) * 4;
                assert!(
                    gpu[i..i + 4] == [255, 255, 255, 255],
                    "paint outside the selection at {x},{y}"
                );
            }
        }
    }
    // A fill from inside covers only the selected white.
    let painted = gpu;
    let green = Color::rgba(0.1, 0.8, 0.2, 1.0);
    assert!(g.fill(ctx, 1, 300.0, 230.0, green, 32, true, 0).unwrap());
    let filled = g.read_pixels(ctx).unwrap();
    let at = |px: &[u8], x: usize, y: usize| -> [u8; 4] {
        let i = (y * w as usize + x) * 4;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    assert_eq!(at(&filled, 300, 225)[..3], [26, 204, 51]);
    assert_eq!(at(&filled, 300, 280), [255, 255, 255, 255]);
    assert_eq!(at(&filled, 20, 20), [255, 255, 255, 255]);
    assert!(g.undo());
    assert!(
        g.read_pixels(ctx).unwrap() == painted,
        "undo removes the fill"
    );
    // Clearing the selection empties the inside.
    assert!(g.clear_selected(ctx, 1).unwrap());
    let cleared = g.read_pixels(ctx).unwrap();
    for y in (0..h as i64).step_by(7) {
        for x in (0..w as i64).step_by(7) {
            let i = (y as usize * w as usize + x as usize) * 4;
            if sel.at(x, y) == 255 {
                assert!(cleared[i..i + 4] == [255, 255, 255, 255], "{x},{y} cleared");
            }
        }
    }
    assert!(g.undo());
    assert!(g.read_pixels(ctx).unwrap() == painted, "undo puts it back");
    // Dropping the selection lets paint everywhere again.
    assert!(g.set_selection(ctx, None));
    paint(ctx, &mut g, &dabs(BrushPreset::Ink, 280.0, Color::BLACK));
    let free = g.read_pixels(ctx).unwrap();
    let outside_painted = (250..300)
        .flat_map(|y| (0..w as usize).map(move |x| (x, y)))
        .any(|(x, y)| sel.at(x as i64, y as i64) == 0 && at(&free, x, y)[0] < 100);
    assert!(
        outside_painted,
        "paint reaches outside once the selection is gone"
    );
    // A selection of the wrong size is refused.
    assert!(!g.set_selection(ctx, Some(Arc::new(Selection::all(10, 10)))));
    assert!(g.selection().is_none());
}

#[test]
fn moving_a_selection_lifts_only_it_and_undoes() {
    use mpaint_core::ViewTransform;
    use mpaint_core::selection::Selection;
    use std::sync::Arc;
    let Some(ctx) = context() else { return };
    let (w, h) = (500, 350);
    let mut g = GpuCanvas::new(ctx, w, h, Color::WHITE).unwrap();
    let mut layer = Layer::new();
    for (y, c) in [
        (100.0, Color::rgba(0.1, 0.3, 0.8, 1.0)),
        (230.0, Color::rgba(0.8, 0.2, 0.1, 0.9)),
    ] {
        let d = dabs(BrushPreset::Ink, y, c);
        paint(ctx, &mut g, &d);
        let mut s = StrokeBuffer::new();
        s.stamp(&d);
        layer.merge_stroke(&s, 1.0);
    }
    let before = g.read_pixels(ctx).unwrap();
    // The left part of both lines, soft-edged, across the tile border.
    let sel = Arc::new(Selection::lasso(
        w,
        h,
        &[[0.0, 40.0], [270.5, 60.0], [250.0, 300.0], [0.0, 290.0]],
    ));
    assert!(g.set_selection(ctx, Some(sel.clone())));
    let m = ViewTransform {
        tx: 140.0,
        ty: 25.0,
        ..ViewTransform::new(0.9, 0.2, 0.0, 0.0)
    };
    assert!(g.begin_transform(ctx, 1));
    g.set_transform(m);
    let preview = g.read_pixels(ctx).unwrap();
    assert!(g.end_transform(ctx, true));
    let applied = g.read_pixels(ctx).unwrap();
    let worst = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
    assert!(
        worst(&preview, &applied) <= 1,
        "preview {}",
        worst(&preview, &applied)
    );
    let (mut kept, lifted) = layer.split(&sel);
    kept.put_over(&lifted.transformed(&m.inverse().unwrap(), w, h));
    let cpu = composite(w, h, Color::WHITE, &[&kept], None);
    let diff = worst(&applied, &cpu);
    eprintln!("lifted move: worst {diff}");
    assert!(diff <= 2, "GPU and CPU differ by {diff}");
    // The right ends of the lines stayed where they were.
    let at = |px: &[u8], x: usize, y: usize| px[(y * w as usize + x) * 4];
    let right_end = (60..300).find(|y| at(&before, 470, *y) < 128).unwrap();
    assert_eq!(at(&applied, 470, right_end), at(&before, 470, right_end));
    // The selection moved with the paint.
    let moved = g.selection().unwrap();
    assert_eq!(moved.at(20, 150), 0);
    assert_eq!(moved.at(200, 200), 255);
    assert!(g.undo());
    assert!(
        g.read_pixels(ctx).unwrap() == before,
        "undo puts it all back"
    );
    assert!(g.redo());
    assert!(g.read_pixels(ctx).unwrap() == applied);
    // Cancelling a lift changes nothing.
    assert!(g.begin_transform(ctx, 1));
    g.set_transform(ViewTransform::new(1.0, 0.0, 50.0, 0.0));
    assert!(!g.end_transform(ctx, false));
    assert!(g.read_pixels(ctx).unwrap() == applied);
    let used = g.stats();
    eprintln!("tiles after cancel: {used:?}");
}

#[test]
fn preview_shows_and_comes_off_without_a_trace() {
    let Some(ctx) = context() else { return };
    let all = dabs(
        BrushPreset::Airbrush,
        120.0,
        Color::rgba(0.2, 0.3, 0.9, 1.0),
    );
    let (real, guess) = all.split_at(all.len() / 2);

    let mut c = GpuCanvas::new(ctx, 600, 300, Color::WHITE).unwrap();
    c.begin_stroke(1, 0.6);
    c.stamp(ctx, real);
    let before = c.read_pixels(ctx).unwrap();
    assert!(c.stamp_preview(ctx, guess) > 0);
    assert!(c.has_preview());
    assert_ne!(c.read_pixels(ctx).unwrap(), before, "preview shows");
    // A second preview replaces the first rather than adding to it.
    c.stamp_preview(ctx, guess);
    c.clear_preview(ctx);
    assert!(!c.has_preview());
    assert_eq!(c.read_pixels(ctx).unwrap(), before, "preview comes off");
    // Ending the stroke with a preview still shown merges only real dabs.
    c.stamp_preview(ctx, guess);
    c.end_stroke(ctx);
    let mut p2 = GpuCanvas::new(ctx, 600, 300, Color::WHITE).unwrap();
    p2.begin_stroke(1, 0.6);
    p2.stamp(ctx, real);
    p2.end_stroke(ctx);
    assert_eq!(c.read_pixels(ctx).unwrap(), p2.read_pixels(ctx).unwrap());
    assert!(c.undo());
    // Erasing and smudging get no preview.
    c.begin_erase(1);
    assert_eq!(c.stamp_preview(ctx, guess), 0);
    c.cancel_stroke();
}

#[test]
fn memory_budget_drops_old_undo_steps() {
    let Some(ctx) = context() else { return };
    let mut c = GpuCanvas::new(ctx, 1024, 1024, Color::WHITE).unwrap();
    c.set_memory_budget(16 << 20);
    // Each stroke covers the whole canvas, so each undo step keeps every tile.
    let fill: Vec<Dab> = (0..16)
        .flat_map(|ty| {
            (0..16).map(move |tx| Dab {
                x: tx as f32 * 64.0 + 32.0,
                y: ty as f32 * 64.0 + 32.0,
                radius: 60.0,
                hardness: 0.8,
                color: [0.0, 0.0, 0.0, 0.2],
                angle: 0.0,
                roundness: 1.0,
                _pad: [0.0; 2],
            })
        })
        .collect();
    for _ in 0..10 {
        paint(ctx, &mut c, &fill);
    }
    let steps = c.stats().undo_steps;
    assert!((1..10).contains(&steps), "kept {steps} undo steps");
    let (used, budget) = c.memory_used();
    assert_eq!(budget, 16 << 20);
    assert!(
        used <= budget + (16 * 256 * 256 * 4),
        "{used} over {budget}"
    );
    // Undo still works for what is kept, and the drawing is untouched.
    let now = c.read_pixels(ctx).unwrap();
    assert!(c.undo());
    assert!(c.read_pixels(ctx).unwrap() != now, "undo changed nothing");
}
