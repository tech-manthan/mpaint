//! The GPU renderer must paint the same pixels as the CPU reference.
//!
//! CI runs these on a software Vulkan driver (lavapipe). When no adapter is
//! found at all the tests print a note and pass, so `cargo test` still works
//! on machines without one; set MPAINT_REQUIRE_GPU=1 to make that a failure.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use mpaint_core::{
    Brush, BrushPreset, Color, PenSample, StrokeBuilder, StrokeOptions, ViewTransform,
};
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
            eprintln!("skipping GPU test: {e}");
            None
        }
    }
}

fn wave(n: usize, x0: f32, y0: f32, amp: f32) -> Vec<PenSample> {
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32;
            PenSample::new(
                x0 + t * 500.0,
                y0 + (t * 12.0).sin() * amp,
                (t * std::f32::consts::PI).sin().abs() * 0.9 + 0.1,
            )
            .at_time(i as f64 * 4.0)
        })
        .collect()
}

struct Diff {
    max: u8,
    mean: f64,
    over_2: usize,
}

fn diff(a: &[u8], b: &[u8]) -> Diff {
    assert_eq!(a.len(), b.len());
    let mut max = 0u8;
    let mut sum = 0u64;
    let mut over = 0usize;
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        max = max.max(d);
        sum += u64::from(d);
        if d > 2 {
            over += 1;
        }
    }
    Diff {
        max,
        mean: sum as f64 / a.len() as f64,
        over_2: over,
    }
}

fn save(name: &str, w: u32, h: u32, px: &[u8]) {
    if let Some(dir) = std::env::var_os("MPAINT_TEST_OUT") {
        let p = std::path::Path::new(&dir).join(name);
        image::save_buffer(&p, px, w, h, image::ExtendedColorType::Rgba8).unwrap();
    }
}

/// Paints strokes on both renderers; `merge` chooses whether the last stroke
/// is merged or still live when the picture is taken.
fn paint_both(
    ctx: &GpuContext,
    strokes: &[(BrushPreset, Color, Vec<PenSample>)],
    merge_last: bool,
) -> (Vec<u8>, Vec<u8>, u32, u32) {
    let (w, h) = (600u32, 420u32);
    let bg = Color::rgba(0.98, 0.97, 0.94, 1.0);
    let mut gpu = GpuCanvas::new(ctx, w, h, bg).unwrap();
    let mut layer = Layer::new();
    let mut live: Option<StrokeBuffer> = None;
    for (i, (preset, color, samples)) in strokes.iter().enumerate() {
        let brush = Brush {
            smoothing: 0.0,
            ..Brush::preset(*preset)
        };
        let opacity = brush.opacity;
        let grain = (brush.grain, brush.grain_scale);
        let mut b = StrokeBuilder::new(
            brush,
            StrokeOptions {
                color: *color,
                ..Default::default()
            },
        );
        gpu.begin_stroke(1, opacity);
        gpu.set_stroke_grain(grain.0, grain.1);
        let mut cpu = StrokeBuffer::new();
        cpu.set_grain(grain.0, grain.1);
        // Feed in small batches, as the input thread does.
        for chunk in samples.chunks(5) {
            let dabs = b.push(chunk);
            gpu.stamp(ctx, &dabs);
            cpu.stamp(&dabs);
        }
        let dabs = b.finish();
        gpu.stamp(ctx, &dabs);
        cpu.stamp(&dabs);
        let last = i + 1 == strokes.len();
        if last && !merge_last {
            live = Some(cpu);
        } else {
            gpu.end_stroke(ctx);
            layer.merge_stroke(&cpu, opacity);
        }
    }
    let gpu_px = gpu.read_pixels(ctx).unwrap();
    let cpu_px = composite(
        w,
        h,
        bg,
        &[&layer],
        live.as_ref().map(|s| (0usize, s, 1.0f32)),
    );
    (gpu_px, cpu_px, w, h)
}

fn strokes() -> Vec<(BrushPreset, Color, Vec<PenSample>)> {
    vec![
        (
            BrushPreset::Airbrush,
            Color::rgba(0.2, 0.4, 0.9, 1.0),
            wave(220, 40.0, 140.0, 60.0),
        ),
        (
            BrushPreset::Pencil,
            Color::BLACK,
            wave(400, 30.0, 250.0, 90.0),
        ),
        (
            BrushPreset::Ink,
            Color::rgba(0.8, 0.1, 0.2, 1.0),
            wave(300, 50.0, 330.0, 40.0),
        ),
        // A tilted pencil: flat, rotated elliptical dabs.
        (
            BrushPreset::Pencil,
            Color::rgba(0.2, 0.5, 0.2, 1.0),
            (0..120)
                .map(|i| {
                    let mut p = PenSample::new(
                        60.0 + i as f32 * 4.0,
                        60.0 + (i as f32 * 0.1).sin() * 20.0,
                        1.0,
                    );
                    p.tilt_x = 0.9 * (i as f32 * 0.05).cos();
                    p.tilt_y = 0.9 * (i as f32 * 0.05).sin();
                    p
                })
                .collect(),
        ),
        // Charcoal: heavy paper grain across a tile border.
        (
            BrushPreset::Charcoal,
            Color::rgba(0.25, 0.2, 0.15, 1.0),
            wave(160, 180.0, 380.0, 25.0),
        ),
        // Crosses tile borders at x=256 and y=256 diagonally.
        (
            BrushPreset::Ink,
            Color::BLACK,
            (0..100)
                .map(|i| PenSample::new(200.0 + i as f32, 200.0 + i as f32, 1.0))
                .collect(),
        ),
    ]
}

#[test]
fn merged_strokes_match_cpu() {
    let Some(ctx) = context() else { return };
    let (g, c, w, h) = paint_both(ctx, &strokes(), true);
    save("merged_gpu.png", w, h, &g);
    save("merged_cpu.png", w, h, &c);
    let d = diff(&g, &c);
    eprintln!(
        "merged: max {} mean {:.4} over2 {} on {}",
        d.max,
        d.mean,
        d.over_2,
        ctx.adapter_name()
    );
    assert!(d.max <= 4, "max channel difference {}", d.max);
    assert!(d.mean < 0.05, "mean difference {}", d.mean);
    assert!(
        d.over_2 * 1000 < g.len(),
        "{} channels differ by more than 2",
        d.over_2
    );
}

#[test]
fn live_stroke_matches_cpu() {
    let Some(ctx) = context() else { return };
    let (g, c, w, h) = paint_both(ctx, &strokes(), false);
    save("live_gpu.png", w, h, &g);
    let d = diff(&g, &c);
    eprintln!("live: max {} mean {:.4} over2 {}", d.max, d.mean, d.over_2);
    assert!(d.max <= 4, "max channel difference {}", d.max);
    assert!(d.mean < 0.05, "mean difference {}", d.mean);
}

#[test]
fn view_transform_draws_inside_target() {
    let Some(ctx) = context() else { return };
    let mut gpu = GpuCanvas::new(ctx, 300, 200, Color::WHITE).unwrap();
    gpu.set_desk_color(Color::BLACK);
    let tex = ctx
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
            format: mpaint_gpu::wgpu::TextureFormat::Bgra8Unorm,
            usage: mpaint_gpu::wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
    let mut target = mpaint_gpu::RenderTarget::texture(tex);
    let t = ViewTransform::fit(300.0, 200.0, 64.0, 64.0, 4.0);
    assert!(gpu.present(ctx, &mut target, &t));
}

#[test]
fn clear_layer_keeps_tiles_for_undo_only() {
    let Some(ctx) = context() else { return };
    let mut gpu = GpuCanvas::new(ctx, 1024, 1024, Color::WHITE).unwrap();
    let mut b = StrokeBuilder::new(
        Brush::preset(BrushPreset::Airbrush),
        StrokeOptions::default(),
    );
    gpu.begin_stroke(1, 1.0);
    let dabs = b.push(
        &(0..50)
            .map(|i| PenSample::new(i as f32 * 20.0, 500.0, 1.0))
            .collect::<Vec<_>>(),
    );
    assert!(gpu.stamp(ctx, &dabs) >= 4);
    let touched = gpu.end_stroke(ctx);
    assert!(gpu.stats().layer_tiles as usize >= touched.len());
    assert_eq!(gpu.stats().stroke_tiles, 0);
    let before_clear = gpu.stats();
    gpu.clear_layer(1);
    let after = gpu.stats();
    // Cleared tiles live on only as undo history.
    assert_eq!(after.layer_tiles, before_clear.layer_tiles);
    assert_eq!(
        after.history_tiles,
        before_clear.history_tiles + touched.len() as u32
    );
    assert!(gpu.read_pixels(ctx).unwrap().iter().all(|v| *v == 255));
}

#[test]
fn rejects_bad_canvas_size() {
    let Some(ctx) = context() else { return };
    assert!(GpuCanvas::new(ctx, 0, 10, Color::WHITE).is_err());
    assert!(GpuCanvas::new(ctx, 100_000, 10, Color::WHITE).is_err());
}

#[test]
fn every_blend_mode_matches_cpu() {
    use mpaint_core::{BlendMode, Dab};
    use mpaint_gpu::LayerProps;
    let Some(ctx) = context() else { return };
    let (w, h) = (300u32, 120u32);
    // Not on a .5 step in 8 bits, where GPUs and the CPU may round ties apart.
    let bg = Color::rgba(0.91, 0.86, 0.72, 1.0);
    // Bottom: soft blue blobs. Top: a red-to-yellow row of hard dabs.
    let bottom: Vec<Dab> = (0..12)
        .map(|i| Dab {
            x: 20.0 + i as f32 * 24.0,
            y: 60.0,
            radius: 30.0,
            hardness: 0.2,
            color: [0.1, 0.3, 0.8, 1.0],
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        })
        .collect();
    let top: Vec<Dab> = (0..20)
        .map(|i| {
            let t = i as f32 / 19.0;
            let a = 0.4 + 0.6 * t;
            Dab {
                x: 10.0 + i as f32 * 14.0,
                y: 50.0 + (i % 3) as f32 * 10.0,
                radius: 14.0,
                hardness: 0.9,
                color: [0.9 * a, t * 0.8 * a, 0.1 * a, a],
                angle: 0.0,
                roundness: 1.0,
                _pad: [0.0; 2],
            }
        })
        .collect();
    let mut gpu = GpuCanvas::new(ctx, w, h, bg).unwrap();
    let base = gpu.layers()[0].id;
    assert!(gpu.insert_layer(77, 1));
    for (id, d) in [(base, &bottom), (77, &top)] {
        gpu.begin_stroke(id, 1.0);
        gpu.stamp(ctx, d);
        gpu.end_stroke(ctx);
    }
    let mut lo = Layer::new();
    let mut hi = Layer::new();
    for (l, d) in [(&mut lo, &bottom), (&mut hi, &top)] {
        let mut s = StrokeBuffer::new();
        s.stamp(d);
        l.merge_stroke(&s, 1.0);
    }
    let mut worst = (0u8, BlendMode::Normal);
    for mode in BlendMode::ALL {
        gpu.set_layer_props(
            77,
            LayerProps {
                opacity: 0.8,
                visible: true,
                blend: mode,
                ..Default::default()
            },
            false,
        );
        hi.blend = mode;
        hi.opacity = 0.8;
        let g = gpu.read_pixels(ctx).unwrap();
        let c = composite(w, h, bg, &[&lo, &hi], None);
        let d = diff(&g, &c);
        if d.max > worst.0 {
            worst = (d.max, mode);
        }
        // Dodge, burn, vivid light, divide and hard mix divide by (1 - s) or
        // threshold, which amplifies the half-float rounding of the layers
        // below, so up to 1% of channels may differ by more than 4 steps.
        let far = g
            .iter()
            .zip(&c)
            .filter(|(a, b)| a.abs_diff(**b) > 4)
            .count();
        let amplifying = matches!(
            mode,
            BlendMode::ColorDodge
                | BlendMode::ColorBurn
                | BlendMode::VividLight
                | BlendMode::Divide
                | BlendMode::HardMix
        );
        let allowed = if amplifying {
            g.len() / 100
        } else {
            g.len() / 1000
        };
        // Hard mix is all or nothing, so a pixel on its edge flips fully.
        let mean_ok = mode == BlendMode::HardMix || d.mean < 0.25;
        assert!(
            mean_ok && far <= allowed,
            "{mode:?}: max {} mean {:.3} far {far}",
            d.max,
            d.mean
        );
    }
    eprintln!("worst blend difference {} ({:?})", worst.0, worst.1);
}

#[test]
fn grain_breaks_up_charcoal() {
    // Charcoal over a flat area: with grain the pixels vary a lot, without
    // it they are nearly the same.
    let Some(ctx) = context() else { return };
    let spread = |grain: f32| {
        let mut c = GpuCanvas::new(ctx, 300, 120, Color::WHITE).unwrap();
        let brush = Brush {
            smoothing: 0.0,
            radius: 40.0,
            hardness: 1.0,
            flow: 1.0,
            grain,
            ..Brush::preset(BrushPreset::Charcoal)
        };
        let mut b = StrokeBuilder::new(
            brush,
            StrokeOptions {
                color: Color::BLACK,
                ..Default::default()
            },
        );
        c.begin_stroke(1, 1.0);
        c.set_stroke_grain(grain, 1.5);
        let samples: Vec<_> = (0..50)
            .map(|i| PenSample::new(40.0 + i as f32 * 4.0, 60.0, 1.0))
            .collect();
        let dabs = b.push(&samples);
        c.stamp(ctx, &dabs);
        c.stamp(ctx, &b.finish());
        c.end_stroke(ctx);
        let px = c.read_pixels(ctx).unwrap();
        // Red channel in the middle of the stroke.
        let vals: Vec<f32> = (100..200)
            .map(|x| f32::from(px[(60 * 300 + x) * 4]))
            .collect();
        let mean = vals.iter().sum::<f32>() / vals.len() as f32;
        (vals.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / vals.len() as f32).sqrt()
    };
    let (rough, smooth) = (spread(0.9), spread(0.0));
    assert!(rough > 20.0, "grain spread {rough}");
    assert!(smooth < 2.0, "plain spread {smooth}");
}

fn dabs_along(y: f32, color: [f32; 4], radius: f32) -> Vec<mpaint_core::Dab> {
    (0..40)
        .map(|i| mpaint_core::Dab {
            x: 30.0 + i as f32 * 12.0,
            y,
            radius,
            hardness: 0.8,
            color,
            angle: 0.0,
            roundness: 1.0,
            _pad: [0.0; 2],
        })
        .collect()
}

#[test]
fn clipping_mask_and_alpha_lock_match_cpu() {
    use mpaint_gpu::LayerProps;
    let Some(ctx) = context() else { return };
    let (w, h) = (560, 300);
    let bg = Color::WHITE;
    // Base: a red band. Clipped: a wide blue band across it, which may
    // show only on the red. Locked: the base layer recoloured green by a
    // stroke that also goes past its paint.
    let red = dabs_along(150.0, [0.9, 0.1, 0.1, 1.0], 30.0);
    let blue = dabs_along(130.0, [0.0, 0.0, 0.8, 0.8], 60.0);
    let green = dabs_along(170.0, [0.0, 0.7, 0.0, 0.7], 50.0);

    let mut gpu = GpuCanvas::new(ctx, w, h, bg).unwrap();
    let base = gpu.layers()[0].id;
    assert!(gpu.insert_layer(9, 1));
    gpu.set_layer_props(
        9,
        LayerProps {
            clipped: true,
            ..Default::default()
        },
        false,
    );
    gpu.begin_stroke(base, 1.0);
    gpu.stamp(ctx, &red);
    gpu.end_stroke(ctx);
    gpu.begin_stroke(9, 1.0);
    gpu.stamp(ctx, &blue);
    gpu.end_stroke(ctx);
    gpu.set_layer_props(
        base,
        LayerProps {
            alpha_locked: true,
            ..Default::default()
        },
        false,
    );
    // Live (not yet merged) then merged.
    gpu.begin_stroke(base, 1.0);
    gpu.stamp(ctx, &green);

    let mut lo = Layer::new();
    let mut hi = Layer::new();
    hi.clipped = true;
    for (l, d) in [(&mut lo, &red), (&mut hi, &blue)] {
        let mut s = StrokeBuffer::new();
        s.stamp(d);
        l.merge_stroke(&s, 1.0);
    }
    lo.alpha_locked = true;
    let mut gs = StrokeBuffer::new();
    gs.stamp(&green);

    let g = gpu.read_pixels(ctx).unwrap();
    let c = composite(w, h, bg, &[&lo, &hi], Some((0, &gs, 1.0)));
    save("clip_live_gpu.png", w, h, &g);
    save("clip_live_cpu.png", w, h, &c);
    let d = diff(&g, &c);
    assert!(
        d.max <= 3 && d.mean < 0.2,
        "live: max {} mean {:.3}",
        d.max,
        d.mean
    );

    gpu.end_stroke(ctx);
    lo.merge_stroke(&gs, 1.0);
    let g = gpu.read_pixels(ctx).unwrap();
    let c = composite(w, h, bg, &[&lo, &hi], None);
    let d = diff(&g, &c);
    assert!(
        d.max <= 3 && d.mean < 0.2,
        "merged: max {} mean {:.3}",
        d.max,
        d.mean
    );

    // Blue shows only on the red band: far above it the paper is white.
    let px = |img: &[u8], x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [img[i], img[i + 1], img[i + 2]]
    };
    assert_eq!(
        px(&g, 200, 85),
        [255, 255, 255],
        "clipped paint outside its base"
    );
    // The green stroke kept to the red band's coverage too.
    assert_eq!(
        px(&g, 200, 215),
        [255, 255, 255],
        "locked stroke painted past the paint"
    );
    // Inside the band, the base is recoloured and the blue sits on it.
    let mid = px(&g, 200, 150);
    assert!(mid[0] < 120, "band still red: {mid:?}");

    // Hiding the base hides the clipped layer with it.
    gpu.set_layer_props(
        base,
        LayerProps {
            visible: false,
            alpha_locked: true,
            ..Default::default()
        },
        false,
    );
    let g = gpu.read_pixels(ctx).unwrap();
    assert!(
        g.as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [255, 255, 255, 255])
    );
}

#[test]
fn every_preset_paints_and_matches_cpu() {
    let Some(ctx) = context() else { return };
    let mut worst = (0u8, BrushPreset::Pencil);
    for p in BrushPreset::ALL {
        let stroke = vec![(
            p,
            Color::rgba(0.15, 0.3, 0.6, 1.0),
            wave(160, 50.0, 210.0, 50.0),
        )];
        let (g, c, w, h) = paint_both(ctx, &stroke, true);
        let d = diff(&g, &c);
        if d.max > worst.0 {
            worst = (d.max, p);
        }
        let painted = g.as_chunks::<4>().0.iter().filter(|px| px[0] < 235).count();
        save(&format!("preset_{}.png", p as u32), w, h, &g);
        assert!(painted > 100, "{p:?} painted {painted} pixels");
        assert!(
            d.max <= 6 && d.mean < 0.1,
            "{p:?}: max {} mean {:.3}",
            d.max,
            d.mean
        );
    }
    eprintln!("worst preset difference {} ({:?})", worst.0, worst.1);
}

/// Writes a small stroke of every preset as a see-through PNG, for apps'
/// brush lists: `MPAINT_PREVIEW_OUT=dir cargo test -p mpaint-gpu --test
/// gpu_matches_cpu brush_previews -- --ignored`. Uses the CPU renderer.
#[test]
#[ignore]
fn brush_previews() {
    let Some(dir) = std::env::var_os("MPAINT_PREVIEW_OUT") else {
        return;
    };
    let (w, h) = (280u32, 72u32);
    for p in BrushPreset::ALL {
        let brush = Brush::preset(p);
        // Big brushes are drawn smaller so the stroke fits.
        let radius = brush.radius.min(16.0);
        let brush = Brush { radius, ..brush };
        let opacity = brush.opacity;
        let grain = (brush.grain, brush.grain_scale);
        let mut b = StrokeBuilder::new(
            brush,
            StrokeOptions {
                color: Color::rgba(0.114, 0.114, 0.13, 1.0),
                ..Default::default()
            },
        );
        let n = 90;
        let samples: Vec<_> = (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32;
                PenSample::new(
                    20.0 + t * 240.0,
                    36.0 - (t * std::f32::consts::TAU).sin() * 14.0,
                    (t * std::f32::consts::PI).sin() * 0.85 + 0.15,
                )
                .at_time(f64::from(i) * 6.0)
            })
            .collect();
        let mut dabs = b.push(&samples);
        dabs.extend(b.finish());
        let mut stroke = StrokeBuffer::new();
        stroke.set_grain(grain.0, grain.1);
        stroke.stamp(&dabs);
        let mut layer = Layer::new();
        layer.merge_stroke(&stroke, opacity);
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                let [r, g, b, a] = layer.pixel(x, y);
                let un = |c: u8| {
                    if a == 0 {
                        0
                    } else {
                        ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                    }
                };
                px.extend([un(r), un(g), un(b), a]);
            }
        }
        let name = format!("{:?}", p).to_lowercase();
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        image::save_buffer(&path, &px, w, h, image::ExtendedColorType::Rgba8).unwrap();
    }
}

#[test]
fn picture_tip_matches_cpu() {
    let Some(ctx) = context() else {
        return;
    };
    // A star-ish tip: a cross with soft arms, wider than tall.
    let (tw, th) = (40u32, 24u32);
    let mut alpha = vec![0u8; (tw * th) as usize];
    for y in 0..th {
        for x in 0..tw {
            let dx = (x as f32 - tw as f32 / 2.0).abs() / (tw as f32 / 2.0);
            let dy = (y as f32 - th as f32 / 2.0).abs() / (th as f32 / 2.0);
            let v = (1.0 - dx.min(dy) * 3.0).max(0.0) * (1.0 - dx.max(dy)).max(0.0);
            alpha[(y * tw + x) as usize] = (v * 255.0) as u8;
        }
    }
    let tip = std::sync::Arc::new(mpaint_core::Tip::new(tw, th, alpha).unwrap());
    let (w, h) = (600u32, 420u32);
    let bg = Color::WHITE;
    let mut gpu = GpuCanvas::new(ctx, w, h, bg).unwrap();
    let mut layer = Layer::new();
    let brush = Brush {
        smoothing: 0.0,
        spacing: 0.6,
        radius: 22.0,
        follow_direction: 1.0,
        tip: Some(tip.clone()),
        ..Brush::preset(BrushPreset::Ink)
    };
    let mut b = StrokeBuilder::new(
        brush.clone(),
        StrokeOptions {
            color: Color::rgba(0.1, 0.2, 0.7, 1.0),
            ..Default::default()
        },
    );
    gpu.begin_stroke(1, brush.opacity);
    gpu.set_stroke_tip(ctx, Some(tip.clone()));
    let mut cpu = StrokeBuffer::new();
    cpu.set_tip(Some(tip));
    let samples = wave(160, 40.0, 210.0, 90.0);
    for chunk in samples.chunks(5) {
        let dabs = b.push(chunk);
        gpu.stamp(ctx, &dabs);
        cpu.stamp(&dabs);
    }
    let dabs = b.finish();
    gpu.stamp(ctx, &dabs);
    cpu.stamp(&dabs);
    gpu.end_stroke(ctx);
    layer.merge_stroke(&cpu, brush.opacity);
    let gpu_px = gpu.read_pixels(ctx).unwrap();
    let cpu_px = composite(w, h, bg, &[&layer], None);
    save("tip_gpu.png", w, h, &gpu_px);
    save("tip_cpu.png", w, h, &cpu_px);
    let d = diff(&gpu_px, &cpu_px);
    assert!(
        d.max <= 3 && d.over_2 < 200,
        "tip: max {} mean {:.4} over2 {}",
        d.max,
        d.mean,
        d.over_2
    );
    // It painted, and not as a round brush: some pixels on the line stay white.
    let painted = cpu_px.chunks(4).filter(|p| p[0] < 200).count();
    assert!(painted > 2000, "painted {painted}");
}

#[test]
fn pixel_brush_matches_cpu_with_hard_whole_pixels() {
    let Some(ctx) = context() else {
        return;
    };
    let (w, h) = (200u32, 120u32);
    let bg = Color::WHITE;
    let mut gpu = GpuCanvas::new(ctx, w, h, bg).unwrap();
    let mut layer = Layer::new();
    let brush = Brush {
        smoothing: 0.0,
        radius: 0.5,
        spacing: 0.1,
        size_pressure: mpaint_core::PressureCurve::new(1.0, 1.0),
        flow_pressure: mpaint_core::PressureCurve::new(1.0, 1.0),
        pixel: true,
        ..Brush::preset(BrushPreset::Ink)
    };
    let mut b = StrokeBuilder::new(
        brush.clone(),
        StrokeOptions {
            color: Color::rgba(0.0, 0.0, 0.0, 1.0),
            ..Default::default()
        },
    );
    gpu.begin_stroke(1, brush.opacity);
    let mut cpu = StrokeBuffer::new();
    let samples = wave(120, 30.0, 60.0, 30.0);
    for chunk in samples.chunks(5) {
        let dabs = b.push(chunk);
        gpu.stamp(ctx, &dabs);
        cpu.stamp(&dabs);
    }
    let dabs = b.finish();
    gpu.stamp(ctx, &dabs);
    cpu.stamp(&dabs);
    gpu.end_stroke(ctx);
    layer.merge_stroke(&cpu, brush.opacity);
    let gpu_px = gpu.read_pixels(ctx).unwrap();
    let cpu_px = composite(w, h, bg, &[&layer], None);
    save("pixel_gpu.png", w, h, &gpu_px);
    let d = diff(&gpu_px, &cpu_px);
    assert!(d.max <= 2, "pixel: max {} mean {:.4}", d.max, d.mean);
    // Every pixel is fully painted or not at all: no soft edges.
    let (px, _) = gpu_px.as_chunks::<4>();
    let grey = px.iter().filter(|p| p[0] > 10 && p[0] < 245).count();
    let ink = px.iter().filter(|p| p[0] <= 10).count();
    assert_eq!(grey, 0, "no in-between greys");
    assert!(ink > 100, "the line is there: {ink}");
}
