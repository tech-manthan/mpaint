//! A short tour of the engine, kept in sync with the README and
//! docs/GUIDE.md: paint, use layers, symmetry and guides, then save.
//!
//! `cargo run -p mpaint --example tour -- out_dir` (needs a GPU, or a
//! software one such as lavapipe).

use mpaint::{
    BlendMode, Brush, BrushPreset, CanvasSpec, Color, Engine, EngineConfig, GuideKind, Guides,
    LayerProps, PenSample, Point, Symmetry, SymmetryKind,
};

fn wave(y: f32) -> Vec<PenSample> {
    (0..=40)
        .map(|i| {
            let x = 200.0 + i as f32 * 40.0;
            PenSample::new(x, y + (i as f32 * 0.4).sin() * 60.0, 0.3 + i as f32 / 60.0)
        })
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let out = std::path::Path::new(&out);
    std::fs::create_dir_all(out)?;

    let engine = Engine::new(EngineConfig::default())?;
    let canvas = engine.new_canvas(CanvasSpec::new(2048, 2048).background(Color::WHITE))?;
    let base = canvas.layers().first().map(|l| l.id).ok_or("no layer")?;

    // A pencil stroke on the first layer.
    canvas.set_brush(Brush::preset(BrushPreset::Pencil));
    canvas.set_color(Color::rgba(0.12, 0.12, 0.14, 1.0));
    canvas.begin_stroke(base);
    canvas.push_samples(wave(500.0));
    canvas.end_stroke();

    // A second layer, multiplied, painted with four-way symmetry.
    let paint = canvas.add_layer(1);
    let props = LayerProps {
        blend: BlendMode::Multiply,
        ..LayerProps::default()
    };
    canvas.set_layer_props(paint, props, true);
    canvas.set_symmetry(Symmetry::new(
        SymmetryKind::Quadrant,
        Point::new(1024.0, 1024.0),
    ));
    canvas.set_brush(Brush::preset(BrushPreset::Watercolour));
    canvas.set_color(Color::rgba(0.2, 0.45, 0.8, 1.0));
    canvas.begin_stroke(paint);
    canvas.push_samples(wave(800.0));
    canvas.end_stroke();
    canvas.set_symmetry(Symmetry::new(SymmetryKind::Off, Point::new(0.0, 0.0)));

    // A straight ink line that snaps to a 64 px grid.
    canvas.set_guides(Guides {
        kind: GuideKind::Grid { size: 64.0 },
        assist: true,
    });
    canvas.set_brush(Brush::preset(BrushPreset::Ink));
    canvas.set_color(Color::rgba(0.0, 0.0, 0.0, 1.0));
    canvas.begin_stroke(base);
    canvas.push_samples(
        (0..30)
            .map(|i| PenSample::new(300.0 + i as f32 * 30.0, 1500.0 + (i % 3) as f32, 0.8))
            .collect(),
    );
    canvas.end_stroke();

    canvas.undo();
    canvas.redo();

    canvas.save(out.join("tour.mpaint"))?;
    canvas.save(out.join("tour.ora"))?;
    canvas.save(out.join("tour.psd"))?;
    canvas.save(out.join("tour.png"))?;
    println!(
        "Saved tour.mpaint, .ora, .psd and .png in {}",
        out.display()
    );
    Ok(())
}
