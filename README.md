# MPaint

An open-source painting engine: GPU brushes and tiled layers for drawing apps
on phones, tablets and computers, with a Flutter package.

> MPaint is a separate project from MyPaint and is not affiliated with it.

**Status: early.** The first test build works on Linux with a software GPU.
It has not yet been run on a real phone or tablet. The API will change.

## What it does

- Pressure-sensitive round brushes with smoothing (pencil, ink, airbrush).
- Layers stored as 256 by 256 tiles that exist only where you painted, so big
  canvases fit in phone memory.
- Painting on the GPU through [wgpu](https://wgpu.rs): Metal on Apple, Vulkan
  or OpenGL ES on Android, DirectX 12 or Vulkan on desktops.
- A CPU renderer that paints the same pixels, used to test the GPU one.
- A Flutter widget that shows the canvas with no per-frame copy: an Android
  `Surface` from Flutter's `SurfaceProducer`, an `IOSurface` on iOS.

## Crates

| Crate | Holds |
|---|---|
| `mpaint-core` | Pen samples, smoothing, brush model, dabs, tiles, view transform. No GPU. |
| `mpaint-cpu` | Tiled CPU renderer, the reference for tests. |
| `mpaint-gpu` | wgpu renderer: tile pool, stroke buffer, compositing, display. |
| `mpaint` | The engine: `Engine`, `Canvas` and its render thread. |
| `mpaint-ffi` | The C API (`include/mpaint.h`) used by Flutter and other languages. |

The Flutter package is in `flutter/mpaint`, with a demo app in
`flutter/mpaint/example`.

## Rust

```rust
use mpaint::{Engine, EngineConfig, CanvasSpec, Brush, BrushPreset, Color, PenSample};

let engine = Engine::new(EngineConfig::default())?;
let canvas = engine.new_canvas(CanvasSpec::new(2048, 2048).background(Color::WHITE))?;
canvas.set_brush(Brush::preset(BrushPreset::Ink));
canvas.begin_stroke(0);
canvas.push_samples(vec![PenSample::new(10.0, 10.0, 0.5), PenSample::new(200.0, 80.0, 1.0)]);
canvas.end_stroke();
let rgba = canvas.snapshot()?;
```

## Flutter

```dart
final engine = MPaintEngine.init();
final canvas = engine.newCanvas(width: 2048, height: 2048);
canvas.setBrushPreset(BrushPreset.ink);

// In your widget tree:
MPaintCanvasView(canvas: canvas)
```

Build the native library first: `tool/build_android.sh` (needs the Android NDK
and `cargo install cargo-ndk`) or `tool/build_ios.sh` (on a Mac with Xcode).

## Tests

```sh
cargo test --workspace
```

GPU tests compare every GPU result with the CPU renderer. Without a GPU they
are skipped; CI runs them on lavapipe (software Vulkan).

## Licence

MIT OR Apache-2.0, at your option. See `NOTICE` for credits.
