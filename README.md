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
| `mpaint-format` | Files: the `.mpaint` project, OpenRaster `.ora`, PNG and JPEG export. No GPU. |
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
let layer = canvas.layers()[0].id;
canvas.begin_stroke(layer);
canvas.push_samples(vec![PenSample::new(10.0, 10.0, 0.5), PenSample::new(200.0, 80.0, 1.0)]);
canvas.end_stroke();
let rgba = canvas.snapshot()?;

// Files: the type comes from the extension.
canvas.save("drawing.mpaint")?;   // layers, names, blend modes
canvas.save("drawing.ora")?;      // OpenRaster, opens in Krita and MyPaint
canvas.save("drawing.png")?;      // flattened
let again = engine.open("drawing.mpaint")?;
```

### The project file

A `.mpaint` file is a zip anyone can read: `manifest.json` (version, size,
background, layers), one LZ4-compressed tile per painted 256 x 256 square in
`tiles/<layer>/<x>_<y>.lz4` (premultiplied RGBA8), and `preview.png` and
`thumb.png`. Saves go to a temporary file first, so a crash never leaves half
a file. Readers check every size and count before trusting it.

## Flutter

```dart
final engine = MPaintEngine.init();
final canvas = engine.newCanvas(width: 2048, height: 2048);
canvas.setBrushPreset(BrushPreset.ink);

// In your widget tree:
MPaintCanvasView(canvas: canvas)

// Files are written and read on a background isolate.
await canvas.save('${dir.path}/drawing.mpaint');
final opened = await engine.openCanvas('${dir.path}/drawing.mpaint');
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
