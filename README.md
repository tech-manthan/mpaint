# MPaint

An open-source painting engine: GPU brushes and tiled layers for drawing apps
on phones, tablets and computers, written in Rust, with a Flutter package.

> MPaint is a separate project from MyPaint and is not affiliated with it.

**Status: early (0.1 in progress).** It builds for Android, iOS, macOS,
Windows and Linux, and its tests pass on software GPUs. It has only been run
on the Android emulator and on Linux with a software GPU, not yet on a real
phone, tablet or graphics card. The API will change.

[MPaint Studio](https://github.com/tech-manthan/mpaint-studio) is a full
drawing app built on it.

## What it does

- **Brushes:** 40 presets in five groups (sketching, inking, painting,
  airbrush, texture), or your own: size, hardness, flow, spacing, pressure
  curves, angle, roundness, tilt, paper grain, scatter, jitter and turning
  with the stroke. Smoothing, stroke prediction, eraser and smudge.
- **Wet paint:** watercolour that keeps moving after the stroke, spreads,
  mixes with the paint under it and dries with darker edges.
- **Stroke layers:** a layer that keeps each stroke, so lines can be picked,
  moved, bent, recoloured, resized, smoothed or deleted later, at full
  brush quality.
- **Layers:** up to the memory you allow, each stored as 256 by 256 tiles
  that exist only where you painted. Opacity, 27 blend modes, hide, move,
  duplicate, clipping masks and alpha lock.
- **Tools:** fill (it can close small gaps in line art), colour picker,
  lasso, magic wand and colour range selection (add, subtract), move,
  turn, scale and flip a layer or a selection, liquify, mesh warp and
  puppet pins, pixel brushes with a sharp pixel view for pixel art,
  unlimited undo within a memory limit.
- **Drawing aids:** symmetry (mirror, four-way, radial, kaleidoscope),
  QuickShape (hold at the end of a stroke to make a line, ellipse or box),
  and guides (grid, isometric, one- and two-point perspective) that strokes
  can snap to.
- **Files:** the `.mpaint` project file, OpenRaster `.ora` and Photoshop
  `.psd` with layers, PNG and JPEG, each layer as its own PNG, animation as
  GIF, APNG or MP4 with sound. A timelapse recorder writes frames as
  you draw; the Flutter package turns them into a video on Android, iOS and
  macOS.
- **Live edits:** an edit listener hears every stroke, fill, new layer,
  undo and redo as it happens, to send to another device (two people on
  one drawing) or record.
- **GPU:** [wgpu](https://wgpu.rs) on Metal, Vulkan, DirectX 12 or OpenGL ES
  3.0, so older Android phones work too. A CPU renderer paints the same
  pixels and is used to check the GPU one.

See [docs/GUIDE.md](docs/GUIDE.md) for every feature with examples.

## Crates

| Crate | Holds |
|---|---|
| `mpaint-core` | Pen samples, smoothing, brushes, dabs, tiles, selection, symmetry, guides, shapes. No GPU. |
| `mpaint-cpu` | Tiled CPU renderer, the reference for tests. |
| `mpaint-gpu` | wgpu renderer: tile pool, stroke buffer, compositing, display. |
| `mpaint-format` | Files: `.mpaint`, OpenRaster, Photoshop, PNG and JPEG. No GPU. |
| `mpaint` | The engine: `Engine`, `Canvas`, its render thread and the timelapse recorder. |
| `mpaint-ffi` | The C API (`include/mpaint.h`) used by Flutter and other languages. |

The Flutter package is in `flutter/mpaint`, with a demo app in
`flutter/mpaint/example`.

## Rust

```rust
use mpaint::{Engine, EngineConfig, CanvasSpec, Brush, BrushPreset, Color, PenSample};

let engine = Engine::new(EngineConfig::default())?;
let canvas = engine.new_canvas(CanvasSpec::new(2048, 2048).background(Color::WHITE))?;
let layer = canvas.layers()[0].id;

canvas.set_brush(Brush::preset(BrushPreset::Ink));
canvas.begin_stroke(layer);
canvas.push_samples(vec![PenSample::new(10.0, 10.0, 0.5), PenSample::new(200.0, 80.0, 1.0)]);
canvas.end_stroke();

// The type comes from the extension.
canvas.save("drawing.mpaint")?;   // layers, names, blend modes, flags
canvas.save("drawing.psd")?;      // layers for Photoshop and Krita
canvas.save("drawing.png")?;      // flattened
let again = engine.open("drawing.mpaint")?;
```

`cargo run -p mpaint --example tour -- out` runs a longer example: layers,
blend modes, symmetry, guides, undo and saving in every format.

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

On Android and Apple platforms the engine draws straight into the texture
Flutter shows, with no copy. On Windows and Linux it draws into memory and
Flutter copies each frame.

Build the native library first:

| Platform | Script | Needs |
|---|---|---|
| Android | `tool/build_android.sh` | Android NDK, `cargo install cargo-ndk` |
| iOS | `tool/build_ios.sh` | a Mac with Xcode |
| macOS | `tool/build_macos.sh` | a Mac with Xcode |
| Linux | `tool/build_linux.sh` | GTK 3 development files |
| Windows | `tool/build_windows.sh` | Visual Studio C++ tools, Git Bash |

## Tests

```sh
cargo test --workspace
```

GPU tests compare every GPU result with the CPU renderer. Without a GPU they
are skipped; CI runs them on lavapipe (software Vulkan) and again on OpenGL
ES. The Flutter package has its own tests (`flutter test` in
`flutter/mpaint`, with `MPAINT_FFI_LIB` pointing at a built library).

## Licence

MIT OR Apache-2.0, at your option. See `NOTICE` for credits.
