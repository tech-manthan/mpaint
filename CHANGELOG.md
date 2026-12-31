# Changelog

MPaint follows semantic versioning. Until 1.0, minor versions may change the
API; every change is listed here.

## Unreleased

- mpaint-core: pen samples, pulled-string smoothing, round brush with pressure
  curves, evenly spaced dabs, 256 px tiles, view transform, blend mode numbers.
- mpaint-cpu: tiled CPU reference renderer.
- mpaint-gpu: wgpu renderer with tiled layers, a half-float stroke buffer and a
  display pass with zoom and rotation; tested against the CPU renderer.
- mpaint: engine, canvas and render thread with a command queue.
- mpaint-ffi: C API, Android Surface and iOS IOSurface targets.
- mpaint-format: `.mpaint` project file (zip of LZ4 tiles and a JSON
  manifest), OpenRaster read and write, PNG and JPEG export, with checks
  against damaged files.
- mpaint: `Canvas::save`, `Engine::open`, `Canvas::document`, layer names.
- mpaint-ffi: C API version 6 adds open, save, canvas size and layer names.
- Paper grain: a tiling grain texture made from fixed integer maths
  (`mpaint_core::grain`), applied per stroke on the GPU and CPU alike.
  Brushes gain `grain` and `grain_scale`; the pencil shows a little grain and
  the new Charcoal preset a lot. C API version 7 adds both to `set_brush`.
- The CPU eraser now uses the tip shape too, as the GPU one does.
- Smudge: `Canvas::begin_smudge` drags the paint under the brush along the
  stroke, dab by dab, reading from a copy of the area so no shader reads its
  own target. Undoable; matches the CPU reference. C API version 8 adds
  `mpaint_canvas_begin_smudge`; Flutter adds `beginStroke(smudge: true)` and
  `MPaintCanvasView.smudge`.
- Eyedropper: `Canvas::pick_color` reads the colour shown at a point from
  the cached composite. C API version 9 adds `mpaint_canvas_pick_color`;
  Flutter adds `MPaintCanvas.pickColor` and `MPaintCanvasView.onPick`.
- Bucket fill: `mpaint_core::fill::flood_fill` (scanline, tolerance, grows
  under soft line edges) and `Canvas::fill` on one layer or everything
  shown. Undoable. C API version 10 adds `mpaint_canvas_fill`; Flutter adds
  `MPaintCanvas.fill` and `MPaintCanvasView.onTapCanvas`.
- Layer transform: move, turn and resize a layer with a live preview drawn
  from a full-canvas copy, applied on the GPU with bilinear sampling as one
  undo step (matches the CPU reference). Other edits apply it first; undo
  cancels it. C API version 11 adds begin, set and end transform; Flutter
  adds `beginTransform`, `layerTransform`, `endTransform` and
  `MPaintCanvasView.transformLayer` (drag to move, pinch to turn and resize).
- Selection: `mpaint_core::selection::Selection`, a soft-edged mask from a
  lasso (even-odd, four lines per pixel), with add, subtract, invert and
  select all. Painting, erasing, smudging and filling stay inside it on the
  GPU and CPU alike, `Canvas::clear_selected` empties it, and a transform
  lifts only what is selected, puts it down over the rest as one undo step
  and moves the selection with it. C API version 12 adds select lasso,
  select, selection bounds and clear selected; Flutter adds `selectLasso`,
  `selectAll`, `invertSelection`, `deselect`, `selectionBounds`,
  `clearSelected`, and `MPaintCanvasView.onLasso` and `selectionOutlines`.
- Duplicate layer: `Canvas::duplicate_layer` copies a layer's tiles,
  properties and name just above it, as one undo step. C API version 13
  adds `mpaint_canvas_duplicate_layer`; Flutter adds `duplicateLayer`.
- Paper colour: `Canvas::background` and `Canvas::set_background` read and
  change the paper colour; C API adds `mpaint_canvas_background` and
  `mpaint_canvas_set_background`; Flutter adds `MPaintCanvas.background`.
- Flutter `MPaintCanvasView`: `onHoldPick` and `onHoldPickEnd` when a finger
  or pen holds still for 450 ms (the stroke is dropped), `onFourFingerTap`,
  and `layerTransform` / `setLayerTransform` for move mode.
- `Brush.copyWith` takes angle, roundness and tilt shape.
- Stroke prediction: while painting, each frame also shows a short guess of
  where the pen is going (the smoothing caught up to the last sample, then
  the pen's recent speed carried about 12 ms ahead, at most 48 screen
  pixels), which the next samples replace. It never reaches the layer.
  `mpaint_core::Predictor`, `StrokeBuilder::preview`,
  `GpuCanvas::stamp_preview` and `clear_preview`, `Canvas::set_prediction`;
  C API version 14 adds `mpaint_canvas_set_prediction`; Flutter adds
  `MPaintCanvas.predictionMs`. Flutter sample times now count from the
  stroke start, so a 32-bit float keeps them exact.
- Flutter `MPaintCanvasView` on computers: scroll moves the canvas, Ctrl or
  Command with scroll zooms at the pointer, trackpad pinch and turn work,
  the middle mouse button drags the canvas, and `panWithMouse` (for holding
  Space) makes the main button drag it too. New `zoomBy`, `rotateBy` and
  `panBy`, and `ViewTransform.about`.
- macOS: the Flutter plugin now runs on Macs, drawing into IOSurface pixel
  buffers as on iOS; `tool/build_macos.sh` builds a universal
  `mpaint_ffi.xcframework`. The Mobile builds workflow can build MPaint
  Studio for macOS.
- Photoshop export: `mpaint_format::save_psd` writes an 8-bit RGB `.psd`
  with every layer (cut to its painted area, with its name in Unicode,
  opacity, visibility and blend mode), the paper as a bottom layer and the
  flattened picture, all PackBits-packed. Saving to a `.psd` name through
  `Canvas::save`, the C API or Flutter writes one; opening a PSD is not
  supported. Checked with the psd-tools reader.
- Older GPUs: when the first choice of graphics API can't open a device,
  the engine tries OpenGL ES alone. `WGPU_BACKEND` picks one for testing.
  CI now also runs the GPU tests on software OpenGL ES 3.0.
- Memory budget: `Canvas::set_memory_budget` (C API version 15:
  `mpaint_canvas_set_memory_budget`, `mpaint_canvas_memory`; Flutter:
  `memoryBudget`, `memory`) caps the bytes of layers and undo history; the
  oldest undo steps go first, and `CanvasStats::memory_tight` says when
  only a few are left.
- QuickShape: `mpaint_core::shape::fit` tells a hand-drawn line, ellipse
  (or circle) or box from free drawing; `Canvas::snap_shape` redraws the
  stroke in progress as that shape with the same brush, and a snapped line
  keeps following the pen. C API version 16 adds `mpaint_canvas_snap_shape`;
  Flutter adds `MPaintCanvas.snapShape` and `MPaintCanvasView.onShapeSnapped`,
  which snaps when the pen rests half a second before lifting.
- Symmetry: `mpaint_core::Symmetry` repeats every dab mirrored left-right,
  top-bottom, four ways, turned round a centre (radial, 2 to 64 copies) or
  turned and mirrored (kaleidoscope). `Canvas::set_symmetry` applies it to
  painting and erasing (not smudge), with one undo step per stroke. C API
  version 17 adds `mpaint_canvas_set_symmetry`; Flutter adds
  `MPaintSymmetry`, `MPaintCanvas.symmetry` and guide lines in
  `MPaintCanvasView`.
- Smudge draws each dab only inside its own area of each tile (a scissor
  rect), not the whole tile. Flutter's `BrushSettings.copyWith` takes
  `spacing`.
- Flutter package `mpaint`: canvas widget with pen pressure, palm rejection and
  two-finger move, zoom and rotate; demo app.
- Clipping masks and alpha lock: `LayerProps::clipped` shows a layer only
  through the paint of the nearest unclipped layer below (hidden with it),
  and `LayerProps::alpha_locked` makes strokes and fills change only paint
  that is already there (erasing still erases; smudge ignores the lock). The
  GPU compositor reads the clip base's tile alongside the layer, and an
  alpha-locked stroke merges with a source-atop blend; both match the CPU
  reference. Saved in `.mpaint`, OpenRaster (`mpaint:clipped`,
  `mpaint:alpha-locked`) and Photoshop (clipping byte and the transparency
  protected flag); flattened images and PNG/JPEG export honour clipping. C API
  version 18 adds `mpaint_canvas_set_layer_flags` and two fields to
  `MpLayer`; opacity and blend changes keep the flags. Flutter adds
  `MPaintLayer.clipped`, `alphaLocked` and `setLayerFlags`. A live stroke on
  the base layer reveals clipped paint once it is finished, not while drawn.
- Brush dynamics and 24 presets: `Brush` gains `scatter`, `count`,
  `size_jitter`, `flow_jitter`, `angle_jitter`, `follow_direction` and
  `lightness_jitter`. The randomness comes from a fixed seed per stroke, so
  the same samples always give the same dabs (and undo, replays and the CPU
  reference agree). Presets in five groups (`BrushCategory`): pencils,
  pens, marker, calligraphy nib, round and flat brushes, gouache,
  watercolour, oil, airbrushes, spray paint, chalk, pastel, crayon,
  stipple, splatter and grass; every one is tested against the CPU
  renderer. The Rust and Dart tables are written from one list by
  `tool/gen_presets.py`. C API version 19 adds `MpBrush`,
  `mpaint_canvas_set_brush_values`, `mpaint_brush_preset_count` and
  `mpaint_brush_preset`; Flutter's `setBrush` sends every value, and
  `MPaintEngine.enginePreset` reads the engine's own table.
- Timelapse: `Canvas::start_timelapse(dir, max_side)` writes a JPEG of the
  canvas after each finished change (stroke, fill, undo, layer change...),
  never mid-stroke, as `frame_000000.jpg` and on, after the frames already
  in the folder, on a writer thread that skips a frame rather than make
  drawing wait. `stop_timelapse` finishes the queue; `timelapse_frames`
  lists a folder. `GpuCanvas::read_pixels_scaled` draws a small copy on
  the GPU. C API version 20 adds `mpaint_canvas_start_timelapse`,
  `mpaint_canvas_stop_timelapse` and `MpStats.timelapse_frames`. Flutter
  adds `startTimelapse`, `stopTimelapse`, `MPaintCanvas.timelapseFrames`
  and `MPaintTimelapse.encodeVideo`, which makes an H.264 MP4 with the
  system's encoder on Android (MediaCodec) and iOS/macOS (AVAssetWriter);
  `pickFrames` thins a long timelapse to a set length. The video encoders
  are built in CI but have not run on a device yet.
- Drawing guides and assist: `Guides` with `GuideKind` grid, isometric,
  one-point or two-point perspective. With `assist`, `Assist` holds a
  stroke's first samples until the pen has moved 14 px, picks the guide
  direction closest to that motion (grid lines, 30/90/150 degrees, or the
  line to a vanishing point) and moves every sample onto that line through
  the start. `Canvas::set_guides`; C API version 21 adds
  `mpaint_canvas_set_guides`. Flutter adds `MPaintGuides` (with `lines()`
  for drawing them), `canvas.guides` and `MPaintCanvasView.guides`.
- Linux desktop: `Target::Pixels` draws each frame into memory
  (`GpuCanvas::render_pixels`, desk colour included) for platforms that
  show a pixel buffer; `Canvas::copy_pixels` hands out the latest frame. C
  API version 22 adds `mpaint_canvas_attach_pixels` and
  `mpaint_canvas_copy_pixels`. The Flutter plugin gains a Linux part (a
  GTK pixel-buffer texture, engine functions looked up in
  `libmpaint_ffi.so`), and `tool/build_linux.sh` builds the engine for it.
  MPaint Studio was built and drawn in on Linux under Xvfb with the
  software Vulkan driver; a Linux job in Mobile builds runs when the Linux
  code changes.
- Adjustments, filters, gradients and pictures (`mpaint_core::filter`):
  hue and saturation, brightness and contrast, levels, curves, colour
  balance, gradient map, invert, blur, motion blur, sharpen and noise;
  linear, radial and sweep gradient fills; pasting a picture. They run on
  the CPU over the layer through `GpuCanvas::edit_layer`, which keeps the
  change inside the selection, respects alpha lock and makes one undo step.
  `Canvas::edit`, `apply_filter`, `select_wand` (magic wand) and
  `feather_selection` (soft edges, `Selection::feather`). C API 23 adds
  `mpaint_canvas_apply_filter`, `_fill_gradient`, `_paste_rgba`,
  `_select_wand` and `_feather_selection`; Dart: `applyFilter`
  (`MPaintFilter`), `fillGradient`, `pasteRgba`, `selectWand`,
  `featherSelection`.
- Animation: `Canvas::set_frames` shows only some layers (frames), each
  with an opacity and an onion-skin tint, without changing them (a display
  view in `GpuCanvas::set_frames` and the composite shader).
  `Canvas::export_animation` saves frames as a looping GIF or as numbered
  JPEGs for a video encoder (`mpaint_format::animation_frames`,
  `encode_gif`, `write_jpeg_frames`; the `image` crate's GIF encoder). C API:
  `mpaint_canvas_set_frames`, `mpaint_canvas_export_animation`; Dart:
  `setFrames` (`MPaintFrameShow`), `exportAnimation`.
- Selection outlines: `Selection::outlines` traces the edges of any
  selection (marching squares, thinned) for marching ants;
  `Canvas::sync` waits for queued work. C API: `mpaint_canvas_selection_outline`;
  Dart: `selectionOutlines()`. `MPaintCanvasView.onDragLine` reports a
  dragged line (for gradients) and draws it while dragging.
- Docs: the README now covers every feature and platform, `docs/GUIDE.md`
  walks through each part of the API in Rust and Flutter, and
  `examples/tour.rs` in the `mpaint` crate paints, uses layers, symmetry and
  guides, and saves in every format.
- Sixteen more brush presets, 40 in all: mechanical pencil, graphite
  stick, coloured pencil, sketch liner, dip pen, ballpoint, felt tip, wash,
  dry brush, acrylic, palette knife, fine airbrush, Conté crayon, sponge,
  leaves and sparkle. Ids 24 to 39; the earlier ids are unchanged.
- Windows desktop: the Flutter plugin gains a Windows part (a pixel-buffer
  texture fed by `mpaint_canvas_copy_pixels`, engine functions looked up in
  `mpaint_ffi.dll`), and `tool/build_windows.sh` builds the engine for it. A
  Windows job in Mobile builds compiles MPaint Studio when the Windows code
  changes; it has not been run on a Windows computer.
- Liquify: `mpaint_core::Liquify` warps a layer through a displacement
  field (push, twirl both ways, pinch, swell, restore), redrawing only near
  the brush. `Canvas::liquify_begin`, `liquify` and `liquify_end` show it live
  and keep it as one undo step or put the layer back. Flutter adds
  `MPaintCanvasView.onCanvasDrag` and a tool ring (`ringRadius`).
- Guides: three-point perspective and a ruler (strokes started near it run
  along it, others parallel to it). `MPaintCanvasView.onGuidesChanged` lets
  people drag vanishing points and the ruler. C API version 24 adds
  `mpaint_canvas_set_guide_points` and the liquify calls.
- Photoshop files open: `load_psd` reads `.psd` and `.psb` (RGB or grey,
  8 or 16 bits) with layer names, opacity, visibility, blend modes,
  clipping, transparency lock and layer masks (applied to the pixels);
  PackBits and ZIP packing. Groups open as their layers. `Engine::open`
  and Flutter's `openCanvas` take them.
- Layer masks: a layer with `LayerProps::mask` hides the layer right below
  it where it has paint (erasing brings it back); shown as a red overlay
  while painted on. Hiding the mask turns it off.
- Layer groups: `LayerProps::group` and `Canvas::set_groups` (`GroupData`:
  name, visibility, opacity, folded). Groups pass blending through. Both
  are kept in `.mpaint` and `.ora` (as OpenRaster stacks); PSD and PNG
  exports apply them. C API version 25 adds `mask` and `group` to
  `MpLayer`, `mpaint_canvas_set_layer_mask_group` and the group calls;
  Flutter adds `MPaintGroup`, `groups`, `setGroups` and
  `setLayerMaskAndGroup`.
- Effect filters: `Filter::Pixelate`, `Halftone`, `Glitch`, `Bloom` and
  `Posterize`, and `Filter::Pattern` (stripes, dots, checks, grid lines or
  crosshatch in one colour, laid over the layer). C API version 26 adds
  filter kinds 11 to 16; Flutter adds the matching `MPaintFilter`
  factories and `MPaintPattern`.
- Speed, memory and size budgets: `crates/mpaint/tests/budgets.rs` checks
  that empty layers hold no memory, a stroke touches only the tiles under
  it, undo history stays inside the memory budget, and (in release builds)
  strokes, undo and frames stay fast. CI also caps the release
  `libmpaint_ffi` at 14 MB, and the Linux and Windows app checks fail when
  MPaint Studio takes too long to start (`tool/linux_smoke.sh`,
  `tool/windows_smoke.ps1`).
- Brushes: `hue_jitter` and `saturation_jitter` (each dab's colour turns or
  gets stronger or greyer at random), `speed_size` and `speed_flow` (a fast
  stroke thins and lightens the line, as with a real brush), and brushes up
  to 3000 px. Some presets use them (ink and brush pens thin with speed,
  watercolour and leaves vary in colour). C API version 27 adds the four
  values at the end of `MpBrush`; Flutter adds them to `BrushSettings`,
  with `toJson` and `fromJson` to save and share brushes.
- More ways out: `Canvas::save` writes `.tif` (deflate, 300 dpi, with
  transparency) and `.pdf` (one page at 300 dpi) for print;
  `Canvas::export_animation` writes `.png`/`.apng` (looping animated PNG),
  `.zip` (numbered PNG frames) and `.pdf` (one frame per page). In
  `mpaint-format`: `encode_tiff`, `encode_pdf`, `encode_apng` and
  `encode_png_frames_zip`, with no new dependencies.
- Clone tool: `Canvas::begin_clone(layer, offset)` copies the layer's paint
  from a fixed whole-pixel offset, through the smudge window; undoable.
  C API 28 adds `mpaint_canvas_begin_clone`; Dart `beginStroke(cloneFrom:)`
  and `MPaintView(cloneFrom:)`.
- Wrap-around for seamless tiles: `Canvas::set_wrap` copies dabs that cross
  an edge to the far side and shows the drawing repeated on every side.
  C API 28 adds `mpaint_canvas_set_wrap`; Dart `MPaintCanvas.wrap`.
- App notes: `Document::app_notes` and `Canvas::app_notes`/`set_app_notes`
  keep up to 1 MB of the app's own text (such as saved layer combinations)
  in `.mpaint` files; MPaint doesn't read it. C API 29 adds
  `mpaint_canvas_app_notes` and `mpaint_canvas_set_app_notes`; Dart
  `MPaintCanvas.appNotes`.
- Flutter: `MPaintCanvasView(panOnly:)` makes one finger, a pen or the mouse
  move the canvas, for a hand tool.
- Flutter: `PenResponse`, a pressure curve for how a pen feels (soft, firm
  or a custom Bézier), passed as `MPaintCanvasView(penResponse:)`.
- Ellipse ruler: `GuideKind::Ellipse` keeps strokes started near it on the
  ellipse, and others on a smaller or larger one of the same shape. C API
  kind 7 in `mpaint_canvas_set_guide_points`; Dart `MPaintGuideKind.ellipse`
  with draggable centre and axis handles.
- Two paint looks as filters: `Filter::WetEdges` (paint thins in the middle
  and gathers at the edges, like dried watercolour) and `Filter::ThickPaint`
  (the layer lit as if its paint stood up from the paper). C API filter
  kinds 17 and 18; Dart `MPaintFilter.wetEdges` and `MPaintFilter.thickPaint`.
- Stroke layers: a layer can keep its strokes (pen samples, brush, colour,
  symmetry) so they can be moved, turned, scaled, recoloured, resized,
  reshaped, smoothed, reordered, duplicated or deleted after they are
  drawn, and are drawn again crisp (`mpaint_core::vector`,
  `Canvas::set_stroke_layer`, `Canvas::edit_strokes`). Moving or scaling a
  stroke layer with the transform tool moves the strokes. Undo restores
  pixels and strokes together. Saved in `.mpaint` files as
  `strokes/<layer>.mpv`. mpaint-gpu gains layer data kept with a layer and
  its history, and `begin_batch`/`end_batch` to make several changes one
  undo step. C API 30 adds `mpaint_canvas_set_stroke_layer`,
  `_is_stroke_layer`, `_edit_strokes`, `_stroke_outlines`, `_stroke_at` and
  `_strokes_in_lasso`; Dart `MPaintCanvas.setStrokeLayer`, `editStrokes`
  (`MPaintStrokeEdit`), `strokeOutlines`, `strokeAt`, `strokesInLasso` and
  `MPaintLayer.strokes`.
- Wet paint: watercolour that keeps moving after it goes down. Pigment
  spreads through wet paper, runs out to the drying edges so they come out
  darker, settles into the paper grain, and mixes with strokes made while
  it is wet; the water dries over a few seconds (`mpaint_core::WetPaint`,
  `Canvas::begin_wet`). It runs on the CPU over a window round the wet
  area, at half size on large canvases, and becomes one undo step once
  dry, or at once when anything else changes the drawing. C API
  `mpaint_canvas_begin_wet`; Dart `beginStroke(wet:)` and
  `MPaintCanvasView(wet:)`.
- Flutter: `MPaintSound` plays a sound with the system's own player
  (Android `MediaPlayer`, iOS and macOS `AVAudioPlayer`) and reads its
  length and a loudness outline for a timeline (`MPaintSoundInfo`); WAV
  files are read in Dart on every platform. `MPaintTimelapse.encodeVideo`
  takes `audio` and `audioStart` to put a sound under the video: AAC (M4A)
  is copied as it is and other sounds are encoded with the system's AAC
  encoder on Android; iOS and macOS mix it in with `AVAssetExportSession`.
  Not yet run on a device.
- Fills can close gaps in line art (`mpaint_core::fill::flood_fill_closing`,
  `Canvas::set_fill_gap`): lines are thickened to close gaps up to the set
  width, the area is filled, then grown back right up to the real lines.
  Colour range selection (`fill::color_range`,
  `Canvas::select_color_range`) picks the tapped colour everywhere, with a
  soft edge. C API `mpaint_canvas_set_fill_gap` and
  `mpaint_canvas_select_color_range`; Dart `MPaintCanvas.fillGap` and
  `selectColorRange`.
- Export each layer as its own full-size, see-through PNG in one zip
  (`mpaint_format::encode_layers_zip`, `Canvas::export_layers`, C API
  `mpaint_canvas_export_layers`, Dart `MPaintCanvas.exportLayers`).
- `MPaintCanvasView` can mirror the view left to right (`flipView`,
  `flipped`); only the screen changes, and a fit keeps the mirror.
- Picture brush tips (API 31): `mpaint_core::Tip`, `Brush::tip`,
  `Canvas::set_brush_tip`; the GPU and CPU renderers paint the same pixels.
  Stroke layers keep each stroke's tip, also in saved files.
- Brush import: `mpaint_format::import_brushes` reads Photoshop `.abr`
  sampled brushes (versions 1, 2, 6 and 10), Procreate `.brush` and
  `.brushset` (shape, name and spacing) and PNG or JPEG pictures. C API
  `mpaint_canvas_set_brush_tip`, `mpaint_import_brushes`; Dart
  `MPaintBrushTip`, `MPaintCanvas.setBrushTip`, `MPaintBrushImport.read`.
- Adjustment layers (API 31): a layer whose data is a colour change
  (`mpaint_core::adjust`: hue and saturation, brightness and contrast,
  levels, curves, colour balance, gradient map, invert, posterize) applied
  to everything below it as the picture is put together, through a 17³
  look-up table on the GPU and the same table when flattening on the CPU.
  Changeable and undoable without touching paint, masked by a layer mask,
  kept in `.mpaint` files. `Canvas::set_adjustment`, `add_adjustment_layer`,
  `adjustment`; C API `mpaint_canvas_set_adjustment`, `_adjustment`,
  `_is_adjustment_layer`; Dart `MPaintAdjustment`, `MPaintLayer.adjust`.
  PSD and OpenRaster files leave adjustment layers out.
- Print colour (API 32): `mpaint_format::icc` reads CMYK printer profiles
  (ICC version 2 and 4 tables: lut8, lut16, lutAtoB, lutBtoA), works out the
  separation when a profile only describes its inks, and ships a small CC0
  coated-paper press profile as the default. `PrintProof` previews a picture
  as it may print, marks colours print can't show, gives the inks for one
  colour and writes a CMYK TIFF with the profile inside. C API
  `mpaint_print_proof_*`; Dart `MPaintPrinter`.
- SVG and PDF with sharp lines (API 32): `mpaint_format::encode_svg` and
  `encode_vector_pdf` turn stroke layers into filled outlines that follow
  pen pressure and symmetry; other layers go in as pictures, with opacity
  and blend modes. `Canvas::export_vector`, C API
  `mpaint_canvas_export_vector`, Dart `MPaintCanvas.exportVector`.
- The GPU is opened with Vulkan, Metal or DirectX 12 first, and OpenGL ES
  only when none of them works.
- Warps (API 33): `mpaint_core::Warp` bends a layer with a mesh (Catmull-Rom
  through the points you drag, fading out past its box) or with puppet pins
  (a rigid moving-least-squares warp: pins left still hold their part).
  `Liquify::set_warp`, `Canvas::liquify_warp`; C API
  `mpaint_canvas_liquify_warp`; Dart `liquifyMesh` and `liquifyPins`.
- Pixel brushes (API 33): `Brush::pixel` paints solid whole pixels, square
  and snapped to the pixel grid, on the GPU and CPU alike.
  `Canvas::set_pixel_view` shows the drawing with sharp pixels when zoomed
  in. C API `MpBrush.pixel` and `mpaint_canvas_set_pixel_view`; Dart
  `BrushSettings.pixel` and `MPaintCanvas.pixelView`.
- Flutter: `MPaintCanvas.editListener` hears each brush and colour change,
  stroke, fill, new layer, undo and redo, to send them to another device or
  record them. `MPaintCanvasView.onFingerTap` lets an app set what two-,
  three- and four-finger taps do, and `onButton` reports a pen touch with a
  side button held or a mouse back or forward button (`MPaintButton`).
