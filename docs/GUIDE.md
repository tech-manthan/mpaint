# MPaint guide

Every feature of the engine, with the Rust call and the Flutter call. The
Rust API is in the `mpaint` crate; the Flutter API is in `package:mpaint`.
The C API (`crates/mpaint-ffi/include/mpaint.h`) mirrors the Rust one and
has a comment on each function.

## Engine and canvas

One `Engine` owns the GPU. Each `Canvas` has its own render thread, so calls
return at once and painting never blocks your UI.

| | Rust | Flutter |
|---|---|---|
| Start | `Engine::new(EngineConfig::default())` | `MPaintEngine.init()` |
| New canvas | `engine.new_canvas(CanvasSpec::new(w, h).background(c))` | `engine.newCanvas(width:, height:, background:)` |
| Open a file | `engine.open(path)` | `await engine.openCanvas(path)` |
| Show it | `canvas.attach(Target::…)` | `MPaintCanvasView(canvas: canvas)` |
| Read pixels | `canvas.snapshot()` (RGBA8) | `canvas.snapshot()` |
| Stats | `canvas.stats()` | `canvas.stats` (frame time, tiles, memory, undo steps) |

`EngineConfig` picks the GPU backend. On phones with no Vulkan, MPaint falls
back to OpenGL ES 3.0. `canvas.set_memory_budget(bytes)` caps memory for
tiles and undo; old undo steps are dropped first.

## Strokes

A stroke is `begin_stroke(layer)`, any number of `push_samples`, then
`end_stroke` (or `cancel_stroke` to throw it away). A `PenSample` holds the
position in canvas pixels, pressure from 0 to 1, tilt, and time.

- `begin_erase(layer)` and `begin_smudge(layer)` start eraser and smudge
  strokes with the same brush tip. In Flutter: `beginStroke(erase: true)` or
  `beginStroke(smudge: true)`.
- `begin_clone(layer, offset)` copies from the same layer at `offset` pixels
  away (a clone stamp). In Flutter: `beginStroke(cloneFrom: source)`.
- `set_wrap(true)` turns on tile mode: a stroke that leaves one edge comes
  back at the other, and the canvas shows the tile repeated round itself,
  so seamless patterns line up. In Flutter: `canvas.wrap = true`.
- `MPaintCanvasView(panOnly: true)` makes one finger move the drawing
  instead of painting; `penResponse` reshapes pressure with a curve
  (`PenResponse.soft`, `.firm` or your own).
- Smoothing comes from the brush. `set_prediction(ms)` draws a short guess of
  where the pen is going, so the line keeps up with a fast pen; the guess is
  replaced by the real points.
- `MPaintCanvasView` turns touches, a stylus and a mouse into samples. One
  pointer paints; two fingers move, zoom and turn. Once a stylus is seen,
  fingers stop painting (palm rejection).

## Brushes

`Brush::preset(BrushPreset::Pencil)` gives one of 40 presets, grouped by
`BrushCategory` (sketching, inking, painting, airbrush, texture). In Flutter,
`canvas.setBrushPreset(BrushPreset.pencil)` or `canvas.setBrush(settings)`.

Every field can be changed:

| Field | What it does |
|---|---|
| `radius`, `hardness`, `flow`, `opacity`, `spacing` | Size, edge softness, paint per dab, stroke opacity, dab spacing (fraction of size). |
| `size_pressure`, `flow_pressure` | Pressure curves: the minimum at no pressure and a gamma. |
| `smoothing` | How much the line is steadied. |
| `angle`, `roundness`, `tilt_shape`, `follow_direction` | Tip shape; tilt flattens it; it can turn with the stroke. |
| `grain`, `grain_scale` | Paper texture showing through. |
| `scatter`, `count` | Dabs thrown around the line, and how many each step. |
| `size_jitter`, `flow_jitter`, `angle_jitter`, `lightness_jitter` | Randomness per dab. |

Presets are listed once in `tool/gen_presets.py`, which writes both the Rust
and the Dart tables.

## Colour, fill and picking

- `canvas.set_color(Color::rgba(r, g, b, a))`; Flutter: `canvas.color = …`.
- `canvas.fill(layer, x, y, tolerance, all_layers)` flood-fills from a point,
  looking at one layer or the whole picture. It respects the selection and
  alpha lock.
- `canvas.pick_color(x, y)` returns the colour under a point.
- `canvas.set_fill_gap(pixels)` makes fills treat gaps in lines up to that
  wide as closed, so colour doesn't leak out of a shape whose outline
  doesn't quite meet. The fill still reaches right up to the real lines.
  0 is an ordinary fill. Flutter: `canvas.fillGap = 6`.

## Wet paint

`canvas.begin_wet(layer, wetness)` makes the next stroke real wet paint:
water and pigment spread, mix with the paint under them and settle into
the paper grain, keep moving for a moment after the stroke, then dry with
darker edges. The whole stroke, drying included, is one undo step. Any
other change dries it at once. Flutter: `canvas.beginStroke(wet: 0.8)`;
`MPaintCanvasView(wet: …)` does it for every stroke.

## Stroke layers

`canvas.set_stroke_layer(layer, true)` turns a layer into one that keeps its
strokes. `canvas.strokes(layer)` lists them, `stroke_at` and
`strokes_in_lasso` find them, and `edit_strokes(layer, VectorEdit::…)`
deletes, moves, turns, scales, recolours, resizes, changes opacity, bends
(`Reshape`), smooths, reorders or duplicates them. Each edit redraws the
layer with the real brush and is one undo step. The strokes are saved in
`.mpaint` files. A pixel edit (fill, filter, smudge) turns the layer back
into a plain one, after the app has asked. Flutter: `setStrokeLayer`,
`strokeOutlines`, `strokeAt`, `strokesInLasso`, `editStrokes`.

## Adjustments, filters and gradients

```rust
canvas.apply_filter(layer, Filter::HueSaturation { hue: 30.0, saturation: 0.2, lightness: 0.0 });
canvas.edit(layer, Edit::Gradient(Gradient { kind: GradientKind::Radial, from, to, start, end }));
canvas.edit(layer, Edit::Picture(Picture { x, y, width, height, rgba }));
```

Filters: `HueSaturation`, `BrightnessContrast`, `Levels`, `Curves`,
`ColorBalance`, `GradientMap`, `Invert`, `Blur`, `MotionBlur`, `Sharpen`
and `Noise`; effects `Pixelate`, `Halftone`, `Glitch`, `Bloom`, `Posterize`
and `Pattern` (stripes, dots, checks, grid, crosshatch); paint looks
`WetEdges` (watercolour: thin in the middle, darker at the edges) and
`ThickPaint` (impasto light and shadow from the paint's own shape). Each runs on the CPU over the whole layer, stays inside the
selection, keeps an alpha-locked layer's shape and is one undo step. A
gradient is linear, radial or sweep; a picture is straight RGBA8 laid over
the layer. In Flutter: `canvas.applyFilter(MPaintFilter.blur(4))`,
`canvas.fillGradient(from, to, start, end)`, `canvas.pasteRgba(bytes, w, h)`.

## Layers

| | Rust | Flutter |
|---|---|---|
| List | `canvas.layers()` | `canvas.layers` |
| Add, duplicate, remove | `add_layer(index)`, `duplicate_layer(id)`, `remove_layer(id)` | `addLayer()`, `duplicateLayer(id)`, `removeLayer(id)` |
| Order | `move_layer(id, index)` | `moveLayer(id, index)` |
| Opacity, blend, visible | `set_layer_props(id, props, record)` | `setLayerProps(…)` |
| Clipping mask, alpha lock | `LayerProps { clipped, alpha_locked, .. }` | `setLayerFlags(id, clipped:, alphaLocked:)` |
| Name | `set_layer_name(id, name)` | `renameLayer(id, name)` |
| Clear | `clear_layer(id)` | `clearLayer(id)` |

There are 27 blend modes, the same as Photoshop's. A clipped layer shows only
where the nearest unclipped layer below it has paint. An alpha-locked layer
keeps its see-through parts see-through.

Layers are stored in 256 by 256 tiles. Empty tiles take no memory, so a big
canvas with a few strokes is small.

## Selection and moving

- `select_lasso(points, SelectMode::Replace | Add | Subtract)`,
  `select_wand(layer, x, y, tolerance, all_layers, mode)` (magic wand),
  `select_color_range(layer, x, y, tolerance, all_layers, mode)` (the
  tapped colour everywhere, soft-edged),
  `select_all()`, `invert_selection()`, `deselect()`, `selection()`.
- `feather_selection(radius)` softens the edge.
- While something is selected, strokes, fill and clear stay inside it.
- `begin_transform(layer)`, then `set_transform(view)` as the user drags,
  then `end_transform(apply)`. It moves, turns, scales or flips the layer,
  or just the selection when there is one.

## Undo

Every stroke, fill, layer change and transform can be undone:
`canvas.undo()`, `canvas.redo()`. `set_history_limit(steps)` caps the number
of steps; the memory budget also limits them.

## Symmetry

```rust
canvas.set_symmetry(Symmetry::new(SymmetryKind::Radial(6), Point::new(1024.0, 1024.0)));
```

Kinds: `Vertical`, `Horizontal`, `Quadrant`, `Radial(n)` and
`Kaleidoscope(n)` (radial with mirroring). In Flutter, `canvas.symmetry =
MPaintSymmetry(…)`; `MPaintCanvasView` draws the axes.

## QuickShape

Hold the pen still at the end of a stroke and call `canvas.snap_shape()`:
the stroke is redrawn as a straight line, an ellipse or a box, whichever is
closest. `MPaintCanvasView` does this for you after a short hold.

## Guides

```rust
canvas.set_guides(Guides { kind: GuideKind::TwoPoint { left, right }, assist: true });
```

Kinds: `Grid { size }`, `Isometric { size }`, `OnePoint { vp }`,
`TwoPoint { left, right }`, `ThreePoint`, `Ruler` and
`Ellipse { center, major, minor }` (strokes snap onto the ellipse, or onto
a smaller or larger one with the same shape). With `assist`, after the pen has moved a short
way the stroke follows the nearest guide direction. In Flutter,
`canvas.guides = MPaintGuides(…)`; `MPaintCanvasView` draws the lines.

## Files

`canvas.save(path)` picks the format from the extension:

| Extension | Keeps |
|---|---|
| `.mpaint` | Everything: layers, names, blend modes, clipping, alpha lock, background, and the app's own notes (`set_app_notes`, up to 1 MB, for things like layer comps). |
| `.ora` | OpenRaster: layers, names, blend modes. Opens in Krita and MyPaint. |
| `.psd` | Photoshop: layers, names, blend modes, clipping, alpha lock. |
| `.png`, `.jpg` | The flattened picture. `save_with(path, transparent)` leaves out the background in a PNG. |

`canvas.export_layers("layers.zip")` writes every layer as its own
full-size, see-through PNG, named by its place and name, for game engines
and motion tools. Flutter: `await canvas.exportLayers(path)`.

`engine.open` reads `.mpaint` and `.ora`. In Flutter, `await canvas.save`
and `await engine.openCanvas` run on a background isolate.

## Animation

Each frame is a layer. `canvas.set_frames(Some(&[(id, FrameShow { opacity, tint })]))`
shows only those layers, so an app can show one frame with its neighbours
as tinted onion skins and play frames by changing which is shown. The
layers themselves don't change; `set_frames(None)` shows them as before.
`canvas.export_animation("walk.gif", &frames, &always, fps, max_side)`
saves a looping GIF; a folder path gets `frame_000000.jpg` and on, which
`MPaintTimelapse.encodeVideo` turns into an MP4 on phones and Macs.
`.png` gives an animated PNG, `.zip` numbered PNGs and `.pdf` a flipbook.

Sound: `MPaintSound.play(path)` and `stop()` play a sound with the frames on
Android, iOS and macOS, `MPaintSound.info(path)` gives its length and a wave
to draw, and `encodeVideo(audio: path, audioStart: offset)` puts it into
the MP4.

## Timelapse

```rust
let frames = canvas.start_timelapse("drawing.timelapse", 1080)?;
// … draw …
canvas.stop_timelapse()?;
```

The recorder writes a JPEG each time the picture changes, on its own thread,
and skips a frame rather than slowing drawing down. Starting again in the
same folder carries on from the last frame. In Flutter,
`MPaintTimelapse.encodeVideo` turns the frames into an MP4 on Android, iOS
and macOS.

## Mirrored view

`MPaintCanvasViewState.flipView()` shows the drawing mirrored left to right
and back; `flipped` says which. Only the screen changes, so strokes still
land where the pen is, and fitting the view keeps the mirror. Artists use
it to see mistakes the eye has got used to.

## Print colour

```rust
use mpaint::format::icc::{PrintProof, PrinterProfile};
let proof = PrintProof::new(PrinterProfile::built_in()); // or PrinterProfile::parse(&icc_bytes)?
let look = proof.proof(&rgba);              // printed look, colours outside print, share
let inks = proof.cmyk_of([200, 40, 40]);    // C, M, Y, K in 0..1
let tiff = proof.cmyk_tiff(&rgba, w, h, 300)?; // CMYK TIFF with the profile inside
```

The built-in profile is a small coated-paper press profile released as CC0.
Conversions use the relative colorimetric intent with black point
compensation.

## SVG and PDF with sharp lines

`canvas.export_vector("drawing.svg", false)` (or `.pdf`) writes stroke layers
as filled outlines that follow the pen's pressure and symmetry, so they stay
sharp at any size. Painted layers, stroke layers with eraser or tile-mode
strokes, clipped layers and layers under a mask go in as pictures; adjustment
layers are left out; brush texture becomes solid.

## Warps and pixel art

```rust
canvas.liquify_begin(layer);
canvas.liquify_warp(Warp::Pins { from: vec![[20.0, 20.0], [80.0, 80.0]], to: vec![[40.0, 20.0], [80.0, 80.0]] });
canvas.liquify_end(true); // one undo step
```

`Warp::Mesh` takes a box and a grid of points (`cols` by `rows`, left to
right then down) where the grid's points have been dragged to. Puppet pins
keep the distance between the paint near each pin, so a pin you don't move
holds its part in place.

`brush.pixel = true` turns any brush into a pixel brush: each dab is a solid
square of whole pixels (a radius of 0.5 is one pixel) with no soft edge, and
`canvas.set_pixel_view(true)` shows the drawing with sharp pixels instead of
smoothing them when zoomed in.

## Drawing together

In Flutter, `canvas.editListener = MyListener()` (a subclass of
`MPaintEditListener`) hears every stroke with its samples, fills, new layers,
undo and redo as they happen. Send them to another device and replay them
there with `beginStroke`, `pushSamples` and `endStroke`, and two people can
draw on one drawing; MPaint Studio does this over the local network.

## Platforms

| Platform | How the canvas reaches the screen |
|---|---|
| Android 8+ | A `Surface` from Flutter's `SurfaceProducer`; no copy. |
| iOS 15+, macOS 11+ | An `IOSurface` shared with Flutter; no copy. |
| Windows, Linux | Each frame is drawn into memory and Flutter copies it. |

Build the native library with the script for your platform in `tool/`.

## Speed and memory budgets

`cargo test --release -p mpaint --test budgets -- --nocapture` prints what
the engine uses and fails when it goes over budget:

| Check | Budget |
| --- | --- |
| 30 empty layers on a 4096 px drawing | under 1 MB, no tiles |
| One stroke across a 4096 px drawing | at most 48 tiles, 32 MB |
| 60 big strokes with a 256 MB memory budget | stays under 256 MB, keeps undo |
| A 200-sample stroke, painted and shown | 400 ms on lavapipe |
| Undo one stroke | 200 ms on lavapipe |
| One frame in a 1280 x 800 window | 150 ms on lavapipe |
| Release `libmpaint_ffi` | 14 MB |
| MPaint Studio start to first frame | 5 s on Linux CI, 8 s on Windows CI |

The time budgets are for GitHub's machines drawing with software renderers,
which are many times slower than a phone's GPU; they are there to catch a
change that makes things much slower, not to describe real speed.
