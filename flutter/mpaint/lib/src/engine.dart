import 'dart:convert' show utf8;
import 'dart:ffi' hide Size;
import 'dart:ffi' as ffi show Size;
import 'dart:io' show Directory, File;
import 'dart:isolate';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' show Color, Offset, Rect, Size;

import 'package:ffi/ffi.dart';

import 'brush.dart';
import 'brush_tip.dart';
import 'layers.dart';
import 'native.dart';
import 'samples.dart';
import 'view_transform.dart';

/// Thrown when the engine can't do what was asked; the message comes from
/// the engine.
class MPaintException implements Exception {
  MPaintException(this.message);
  final String message;
  @override
  String toString() => 'MPaintException: $message';
}

/// The GPU engine. Make one per app and share it between canvases.
class MPaintEngine {
  MPaintEngine._(this._ptr);

  final Pointer<Void> _ptr;
  bool _disposed = false;

  /// Opens the GPU (Metal on Apple, Vulkan or OpenGL ES on Android).
  static MPaintEngine init() {
    final n = Native.instance;
    final p = n.engineNew();
    if (p == nullptr) throw MPaintException(n.error);
    return MPaintEngine._(p);
  }

  /// The GPU in use, for logs and bug reports.
  String get adapterName => Native.instance.readString((b, l) => Native.instance.engineAdapterName(_ptr, b, l));

  /// The engine's own values for preset [id], with its name and category,
  /// or null past the last preset. [BrushSettings.preset] gives the same
  /// values without the engine loaded.
  static ({BrushSettings settings, String name, BrushCategory category})? enginePreset(int id) {
    final n = Native.instance;
    if (id < 0 || id >= n.brushPresetCount()) return null;
    final b = calloc<MpBrush>();
    final cat = calloc<Uint32>();
    try {
      final name = n.readLong((buf, l) => n.brushPreset(id, b, cat, buf, l));
      final r = b.ref;
      return (
        settings: BrushSettings(
          radius: r.radius,
          hardness: r.hardness,
          flow: r.flow,
          opacity: r.opacity,
          spacing: r.spacing,
          sizeMin: r.sizeMin,
          sizeGamma: r.sizeGamma,
          flowMin: r.flowMin,
          flowGamma: r.flowGamma,
          smoothing: r.smoothing,
          angle: r.angle,
          roundness: r.roundness,
          tiltShape: r.tiltShape,
          grain: r.grain,
          grainScale: r.grainScale,
          scatter: r.scatter,
          count: r.count,
          sizeJitter: r.sizeJitter,
          flowJitter: r.flowJitter,
          angleJitter: r.angleJitter,
          followDirection: r.followDirection,
          lightnessJitter: r.lightnessJitter,
          hueJitter: r.hueJitter,
          saturationJitter: r.saturationJitter,
          speedSize: r.speedSize,
          speedFlow: r.speedFlow,
          pixel: r.pixel != 0,
        ),
        name: name,
        category: BrushCategory.values[cat.value.clamp(0, BrushCategory.values.length - 1)],
      );
    } finally {
      calloc.free(b);
      calloc.free(cat);
    }
  }

  /// How many presets the engine has.
  static int get enginePresetCount => Native.instance.brushPresetCount();

  /// A new canvas of [width] by [height] pixels with one empty layer.
  MPaintCanvas newCanvas({required int width, required int height, Color background = const Color(0xFFFFFFFF)}) {
    _check();
    final n = Native.instance;
    final p = n.canvasNew(_ptr, width, height, background.toARGB32());
    if (p == nullptr) throw MPaintException(n.error);
    return MPaintCanvas._(p, width, height);
  }

  /// Opens a drawing: an `.mpaint` project, an OpenRaster `.ora`, a
  /// Photoshop `.psd` or `.psb` with its layers, or a PNG or JPEG as a
  /// one-layer drawing. Reads the file on a background isolate,
  /// so the UI keeps running. Throws [MPaintException] if it can't be read.
  Future<MPaintCanvas> openCanvas(String path) async {
    _check();
    final engine = _ptr.address;
    final address = await Isolate.run(() {
      final n = Native.instance;
      final p = n.withUtf8(path, (s, len) => n.canvasOpen(Pointer<Void>.fromAddress(engine), s, len));
      if (p == nullptr) throw MPaintException(n.error);
      return p.address;
    });
    return MPaintCanvas._fromHandle(Pointer<Void>.fromAddress(address));
  }

  /// Like [openCanvas], but blocks the calling isolate.
  MPaintCanvas openCanvasSync(String path) {
    _check();
    final n = Native.instance;
    final p = n.withUtf8(path, (s, len) => n.canvasOpen(_ptr, s, len));
    if (p == nullptr) throw MPaintException(n.error);
    return MPaintCanvas._fromHandle(p);
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    Native.instance.engineFree(_ptr);
  }

  void _check() {
    if (_disposed) throw StateError('MPaintEngine used after dispose');
  }
}

/// Counters for benchmarks and the debug overlay.
class MPaintStats {
  const MPaintStats({
    required this.frames,
    required this.dabs,
    required this.gpuBytes,
    required this.inputToFrameMs,
    required this.inputToFrameMaxMs,
    required this.frameMs,
    required this.layerTiles,
    required this.undoSteps,
    required this.redoSteps,
    required this.layersRevision,
    required this.waitMs,
    this.timelapseFrames = 0,
  });

  /// Timelapse frames on disk in the folder being recorded; 0 when not
  /// recording.
  final int timelapseFrames;

  /// How long the last frame waited for the display to free a buffer. It is
  /// part of [inputToFrameMs]; on a 60 Hz screen it can reach about 16 ms.
  final double waitMs;
  final int frames, dabs, gpuBytes, layerTiles, undoSteps, redoSteps;

  /// Goes up whenever the layer list changes; re-read [MPaintCanvas.layers].
  final int layersRevision;

  bool get canUndo => undoSteps > 0;
  bool get canRedo => redoSteps > 0;

  /// Time from samples reaching the engine to their frame being drawn,
  /// averaged. Platform input delay and display scan-out come on top.
  final double inputToFrameMs, inputToFrameMaxMs, frameMs;
}

/// How strokes repeat; see [MPaintSymmetry].
enum MPaintSymmetryKind {
  off,

  /// Mirrored left and right of an up-down line.
  vertical,

  /// Mirrored above and below a left-right line.
  horizontal,

  /// Both mirrors: four copies.
  quadrant,

  /// Turned round the centre [MPaintSymmetry.count] times.
  radial,

  /// Turned like [radial], each copy mirrored too.
  kaleidoscope,
}

/// Strokes repeated mirrored or turned round [center] (canvas pixels).
class MPaintSymmetry {
  const MPaintSymmetry(this.kind, {required this.center, this.count = 6});

  static const off = MPaintSymmetry(MPaintSymmetryKind.off, center: Offset.zero);

  final MPaintSymmetryKind kind;
  final Offset center;

  /// Copies for [MPaintSymmetryKind.radial] and kaleidoscope, 2 to 64.
  final int count;

  bool get isOff => kind == MPaintSymmetryKind.off;

  MPaintSymmetry copyWith({MPaintSymmetryKind? kind, Offset? center, int? count}) =>
      MPaintSymmetry(kind ?? this.kind, center: center ?? this.center, count: count ?? this.count);

  /// Lines that show where the symmetry works, in canvas pixels.
  List<(Offset, Offset)> guides(Size canvas) {
    final c = center;
    final vertical = (Offset(c.dx, 0), Offset(c.dx, canvas.height));
    final horizontal = (Offset(0, c.dy), Offset(canvas.width, c.dy));
    final reach = canvas.longestSide * 2;
    final n = count.clamp(2, 64);
    return switch (kind) {
      MPaintSymmetryKind.off => const [],
      MPaintSymmetryKind.vertical => [vertical],
      MPaintSymmetryKind.horizontal => [horizontal],
      MPaintSymmetryKind.quadrant => [vertical, horizontal],
      MPaintSymmetryKind.radial || MPaintSymmetryKind.kaleidoscope => [
        for (var i = 0; i < n; i++) (c, c + Offset.fromDirection(-math.pi / 2 + i * 2 * math.pi / n, reach)),
      ],
    };
  }

  @override
  bool operator ==(Object other) =>
      other is MPaintSymmetry && other.kind == kind && other.center == center && other.count == count;

  @override
  int get hashCode => Object.hash(kind, center, count);
}

/// Which drawing guide is shown; numbers match the C API.
enum MPaintGuideKind { off, grid, isometric, onePoint, twoPoint, threePoint, ruler, ellipse }

/// What a liquify move does; numbers match the C API.
enum MPaintLiquifyMode { push, twirlRight, twirlLeft, pinch, expand, restore }

/// A grid, isometric grid or perspective guide, in canvas pixels. With
/// [assist], strokes run straight along the guide direction they start
/// closest to.
class MPaintGuides {
  const MPaintGuides(
    this.kind, {
    this.size = 64,
    this.left = Offset.zero,
    this.right = Offset.zero,
    this.third = Offset.zero,
    this.assist = false,
  });

  static const off = MPaintGuides(MPaintGuideKind.off);

  final MPaintGuideKind kind;

  /// Grid and isometric spacing.
  final double size;

  /// The vanishing point (one-point), or the left one (two-point).
  final Offset left;

  /// The right vanishing point (two- and three-point), or the ruler's
  /// second end; the ruler's first end is [left]. For an ellipse ruler,
  /// [left] is the centre and [right] the end of one axis.
  final Offset right;

  /// The third vanishing point, above or below (three-point). For an
  /// ellipse ruler, a point at the other axis's distance from the centre.
  final Offset third;

  /// An ellipse ruler's radii and turn (radians), worked out from its
  /// points.
  ({double rx, double ry, double angle}) get ellipse {
    final a = right - left;
    final rx = a.distance;
    final angle = a.direction;
    final d = third - left;
    final ry = rx == 0 ? 0.0 : ((d.dx * -a.dy + d.dy * a.dx) / rx).abs();
    return (rx: rx, ry: ry, angle: angle);
  }

  bool get isPerspective =>
      kind == MPaintGuideKind.onePoint || kind == MPaintGuideKind.twoPoint || kind == MPaintGuideKind.threePoint;
  final bool assist;

  bool get isOff => kind == MPaintGuideKind.off;

  /// Perspective guides on a canvas: the horizon a little above the middle,
  /// and two points well apart.
  factory MPaintGuides.forCanvas(MPaintGuideKind kind, Size canvas, {bool assist = true}) {
    final y = canvas.height * 0.42;
    return switch (kind) {
      MPaintGuideKind.onePoint => MPaintGuides(kind, left: Offset(canvas.width / 2, y), assist: assist),
      MPaintGuideKind.twoPoint => MPaintGuides(
        kind,
        left: Offset(canvas.width * 0.05, y),
        right: Offset(canvas.width * 0.95, y),
        assist: assist,
      ),
      // Looking up at something tall: the third point high above.
      MPaintGuideKind.threePoint => MPaintGuides(
        kind,
        left: Offset(-canvas.width * 0.3, canvas.height * 0.7),
        right: Offset(canvas.width * 1.3, canvas.height * 0.7),
        third: Offset(canvas.width / 2, -canvas.height * 1.2),
        assist: assist,
      ),
      // A ruler across the middle, a little turned.
      MPaintGuideKind.ruler => MPaintGuides(
        kind,
        left: Offset(canvas.width * 0.15, canvas.height * 0.6),
        right: Offset(canvas.width * 0.85, canvas.height * 0.45),
        assist: assist,
      ),
      // An ellipse a little wider than tall, in the middle.
      MPaintGuideKind.ellipse => MPaintGuides(
        kind,
        left: Offset(canvas.width / 2, canvas.height / 2),
        right: Offset(canvas.width / 2 + canvas.shortestSide * 0.3, canvas.height / 2),
        third: Offset(canvas.width / 2, canvas.height / 2 - canvas.shortestSide * 0.17),
        assist: assist,
      ),
      _ => MPaintGuides(kind, size: (canvas.shortestSide / 16).roundToDouble().clamp(8, 512), assist: assist),
    };
  }

  MPaintGuides copyWith({
    MPaintGuideKind? kind,
    double? size,
    Offset? left,
    Offset? right,
    Offset? third,
    bool? assist,
  }) => MPaintGuides(
    kind ?? this.kind,
    size: size ?? this.size,
    left: left ?? this.left,
    right: right ?? this.right,
    third: third ?? this.third,
    assist: assist ?? this.assist,
  );

  /// The lines to draw, in canvas pixels, and the vanishing points.
  List<(Offset, Offset)> lines(Size canvas) {
    final w = canvas.width, h = canvas.height;
    final out = <(Offset, Offset)>[];
    final s = size.clamp(4.0, 4096.0);
    switch (kind) {
      case MPaintGuideKind.off:
        break;
      case MPaintGuideKind.grid:
        for (var x = s; x < w; x += s) {
          out.add((Offset(x, 0), Offset(x, h)));
        }
        for (var y = s; y < h; y += s) {
          out.add((Offset(0, y), Offset(w, y)));
        }
      case MPaintGuideKind.isometric:
        for (var x = s; x < w; x += s) {
          out.add((Offset(x, 0), Offset(x, h)));
        }
        // Lines at 30° and 150°, spaced `s` apart across the canvas.
        final k = math.tan(math.pi / 6);
        final step = s / math.cos(math.pi / 6);
        for (var c = -w * k; c < h + w * k; c += step) {
          out.add((Offset(0, c), Offset(w, c + w * k)));
          out.add((Offset(0, c + w * k), Offset(w, c)));
        }
      case MPaintGuideKind.onePoint || MPaintGuideKind.twoPoint:
        final points = kind == MPaintGuideKind.onePoint ? [left] : [left, right];
        out.add((Offset(0, left.dy), Offset(w, left.dy)));
        final reach = canvas.longestSide * 3;
        for (final p in points) {
          for (var i = 0; i < 24; i++) {
            out.add((p, p + Offset.fromDirection(i * math.pi / 12, reach)));
          }
        }
        if (kind == MPaintGuideKind.twoPoint) {
          for (var x = s * 2; x < w; x += s * 2) {
            out.add((Offset(x, 0), Offset(x, h)));
          }
        }
      case MPaintGuideKind.threePoint:
        // The horizon through the two side points.
        final along = right - left;
        out.add((left - along * 6, right + along * 6));
        final reach = canvas.longestSide * 6;
        for (final p in [left, right, third]) {
          // Rays toward the canvas only, so the lines are useful.
          final toMiddle = (Offset(w / 2, h / 2) - p).direction;
          for (var i = -8; i <= 8; i++) {
            out.add((p, p + Offset.fromDirection(toMiddle + i * math.pi / 64, reach)));
          }
        }
      case MPaintGuideKind.ruler || MPaintGuideKind.ellipse:
        // Drawn by the view itself; no grid lines.
        break;
    }
    return out;
  }

  @override
  bool operator ==(Object other) =>
      other is MPaintGuides &&
      other.kind == kind &&
      other.size == size &&
      other.left == left &&
      other.right == right &&
      other.third == third &&
      other.assist == assist;

  @override
  int get hashCode => Object.hash(kind, size, left, right, third, assist);
}

/// What a stroke snapped to; see [MPaintCanvas.snapShape].
enum MPaintShape { line, ellipse, box }

/// A canvas. Calls return at once; the engine paints on its own thread.
class MPaintCanvas {
  MPaintCanvas._(this.handle, this.width, this.height) {
    _samples = calloc<Float>(_capacity * sampleStride);
  }

  factory MPaintCanvas._fromHandle(Pointer<Void> handle) {
    final w = calloc<Uint32>(2);
    try {
      Native.instance.canvasSize(handle, w, w + 1);
      return MPaintCanvas._(handle, w[0], w[1]);
    } finally {
      calloc.free(w);
    }
  }

  /// The native canvas pointer, for the platform plugin.
  final Pointer<Void> handle;
  final int width, height;
  static const _capacity = 256;
  late final Pointer<Float> _samples;
  bool _disposed = false;
  bool _stroking = false;

  Native get _n => Native.instance;

  bool get isStroking => _stroking;

  void setBrushPreset(BrushPreset preset) {
    _check();
    _n.setBrushPreset(handle, preset.id);
  }

  MPaintBrushTip? _tip;

  /// The picture tip every brush uses, or null for round.
  MPaintBrushTip? get brushTip => _tip;

  /// Gives this and later brushes a picture tip, or null for round.
  void setBrushTip(MPaintBrushTip? tip) {
    _check();
    if (tip == _tip) return;
    _tip = tip;
    if (tip == null) {
      _n.setBrushTip(handle, 0, 0, nullptr, 0);
      return;
    }
    final p = calloc<Uint8>(tip.alpha.length);
    try {
      p.asTypedList(tip.alpha.length).setAll(0, tip.alpha);
      if (!_n.setBrushTip(handle, tip.width, tip.height, p, tip.alpha.length)) throw MPaintException(_n.error);
    } finally {
      calloc.free(p);
    }
  }

  /// Told about each brush, colour, stroke and undo as it happens, to
  /// send it elsewhere: two people drawing on one drawing, or a recording.
  MPaintEditListener? editListener;

  void setBrush(BrushSettings b) {
    editListener?.brushChanged(b);
    _check();
    final p = calloc<MpBrush>();
    try {
      p.ref
        ..radius = b.radius
        ..hardness = b.hardness
        ..flow = b.flow
        ..opacity = b.opacity
        ..spacing = b.spacing
        ..sizeMin = b.sizeMin
        ..sizeGamma = b.sizeGamma
        ..flowMin = b.flowMin
        ..flowGamma = b.flowGamma
        ..smoothing = b.smoothing
        ..angle = b.angle
        ..roundness = b.roundness
        ..tiltShape = b.tiltShape
        ..grain = b.grain
        ..grainScale = b.grainScale
        ..scatter = b.scatter
        ..sizeJitter = b.sizeJitter
        ..flowJitter = b.flowJitter
        ..angleJitter = b.angleJitter
        ..followDirection = b.followDirection
        ..lightnessJitter = b.lightnessJitter
        ..count = b.count
        ..hueJitter = b.hueJitter
        ..saturationJitter = b.saturationJitter
        ..speedSize = b.speedSize
        ..speedFlow = b.speedFlow
        ..pixel = b.pixel ? 1 : 0;
      _n.setBrushValues(handle, p);
    } finally {
      calloc.free(p);
    }
  }

  set color(Color c) {
    _check();
    editListener?.colorChanged(c);
    _n.setColor(handle, c.toARGB32());
  }

  /// Layers bottom first, as of the last change the engine finished.
  List<MPaintLayer> get layers {
    _check();
    final out = calloc<MpLayer>();
    try {
      final n = _n.layerCount(handle);
      return [
        for (var i = 0; i < n; i++)
          if (_n.layerAt(handle, i, out))
            MPaintLayer(
              id: out.ref.id,
              opacity: out.ref.opacity,
              visible: out.ref.visible,
              blend: MPaintBlendMode.fromId(out.ref.blend),
              tiles: out.ref.tiles,
              name: _layerName(out.ref.id),
              clipped: out.ref.clipped,
              alphaLocked: out.ref.alphaLocked,
              mask: out.ref.mask,
              group: out.ref.group,
              strokes: _n.isStrokeLayer(handle, out.ref.id),
              adjust: _n.isAdjustmentLayer(handle, out.ref.id),
            ),
      ];
    } finally {
      calloc.free(out);
    }
  }

  String _layerName(int id) => _n.readLong((b, l) => _n.layerName(handle, id, b, l));

  /// Renames a layer. Not undoable.
  void renameLayer(int id, String name) {
    _check();
    _n.withUtf8(name, (s, len) => _n.setLayerName(handle, id, s, len));
  }

  /// Makes [layer] a stroke layer, whose strokes are kept so they can be
  /// moved, reshaped, recoloured, resized or deleted after they are drawn
  /// ([editStrokes]), or a plain layer again. Only an empty layer can become
  /// one. Fill, filters, liquify and clearing a selection on a stroke layer
  /// make it a plain layer; smudge and clone don't work on it. Undoable.
  /// Returns whether the layer is now as asked.
  bool setStrokeLayer(int layer, bool on) {
    _check();
    return _n.setStrokeLayer(handle, layer, on);
  }

  /// A stroke layer's strokes, bottom first, with at most [maxPoints] points
  /// each along their lines. Empty for a plain layer.
  List<MPaintStrokeOutline> strokeOutlines(int layer, {int maxPoints = 64}) {
    _check();
    final need = _n.strokeOutlines(handle, layer, maxPoints, nullptr, 0);
    if (need == 0) return const [];
    final buf = calloc<Float>(need);
    try {
      final got = _n.strokeOutlines(handle, layer, maxPoints, buf, need);
      if (got > need) return const [];
      final out = <MPaintStrokeOutline>[];
      var i = 0;
      while (i + 7 <= got) {
        final n = buf[i + 6].toInt();
        if (i + 7 + n * 2 > got) break;
        out.add(
          MPaintStrokeOutline(
            erase: buf[i] > 0.5,
            color: Color.from(alpha: buf[i + 4], red: buf[i + 1], green: buf[i + 2], blue: buf[i + 3]),
            radius: buf[i + 5],
            points: [for (var k = 0; k < n; k++) Offset(buf[i + 7 + k * 2], buf[i + 8 + k * 2])],
          ),
        );
        i += 7 + n * 2;
      }
      return out;
    } finally {
      calloc.free(buf);
    }
  }

  /// The topmost paint stroke of a stroke layer within [tolerance] canvas
  /// pixels of [at] (plus its own half width), or null.
  int? strokeAt(int layer, Offset at, {double tolerance = 8}) {
    _check();
    final i = _n.strokeAt(handle, layer, at.dx, at.dy, tolerance);
    return i < 0 ? null : i;
  }

  /// The paint strokes of a stroke layer mostly inside [outline].
  List<int> strokesInLasso(int layer, List<Offset> outline) {
    _check();
    if (outline.length < 3) return const [];
    final pts = calloc<Float>(outline.length * 2);
    final out = calloc<Uint32>(4096);
    try {
      for (var i = 0; i < outline.length; i++) {
        pts[i * 2] = outline[i].dx;
        pts[i * 2 + 1] = outline[i].dy;
      }
      final n = _n.strokesInLasso(handle, layer, pts, outline.length, out, 4096);
      return [for (var i = 0; i < n && i < 4096; i++) out[i]];
    } finally {
      calloc.free(pts);
      calloc.free(out);
    }
  }

  /// Changes strokes of a stroke layer ([ids] count from the bottom
  /// stroke, 0) and draws the layer again, as one undo step.
  void editStrokes(int layer, MPaintStrokeEdit edit) {
    _check();
    final ids = calloc<Uint32>(edit.ids.isEmpty ? 1 : edit.ids.length);
    final p = calloc<Float>(8);
    try {
      for (var i = 0; i < edit.ids.length; i++) {
        ids[i] = edit.ids[i];
      }
      for (var i = 0; i < 8 && i < edit.p.length; i++) {
        p[i] = edit.p[i];
      }
      _n.editStrokes(handle, layer, edit.kind, ids, edit.ids.length, p);
    } finally {
      calloc.free(ids);
      calloc.free(p);
    }
  }

  /// The app's own notes kept with the drawing in `.mpaint` files, such as
  /// saved layer combinations: any text (JSON suits), up to 1 MB. MPaint
  /// keeps them as they are. Empty for a new drawing.
  String get appNotes {
    _check();
    return _n.readLong((b, l) => _n.appNotes(handle, b, l));
  }

  set appNotes(String notes) {
    _check();
    _n.withUtf8(notes, (s, len) => _n.setAppNotes(handle, s, len));
  }

  /// Saves the drawing; the file type comes from the extension: `.mpaint`
  /// (project, keeps layers), `.ora` (OpenRaster, for Krita and others),
  /// `.psd` (Photoshop, keeps layers), `.png` or `.jpg` (flattened). With
  /// [transparent], a PNG leaves out the background colour. The file is written on a background isolate and
  /// replaces any old file only once complete. Throws [MPaintException].
  Future<void> save(String path, {bool transparent = false}) async {
    _check();
    final address = handle.address;
    _saving++;
    try {
      await Isolate.run(() {
        final n = Native.instance;
        final ok = n.withUtf8(path, (s, len) => n.canvasSave(Pointer<Void>.fromAddress(address), s, len, transparent));
        if (!ok) throw MPaintException(n.error);
      });
    } finally {
      _saving--;
      if (_saving == 0 && _disposeWhenSaved) _free();
    }
  }

  /// Writes every layer as its own full-size, see-through PNG, all in one
  /// zip at [path], bottom layer first and named by place and name, for
  /// game engines, motion and web tools. Runs on a background isolate.
  /// Throws [MPaintException].
  Future<void> exportLayers(String path) async {
    _check();
    final address = handle.address;
    _saving++;
    try {
      await Isolate.run(() {
        final n = Native.instance;
        final ok = n.withUtf8(path, (s, len) => n.exportLayers(Pointer<Void>.fromAddress(address), s, len));
        if (!ok) throw MPaintException(n.error);
      });
    } finally {
      _saving--;
      if (_saving == 0 && _disposeWhenSaved) _free();
    }
  }

  /// Writes an `.svg` or `.pdf` with sharp lines: stroke layers become
  /// outlines that stay crisp at any size, other layers go in as pictures.
  /// With [transparent], the background colour is left out.
  Future<void> exportVector(String path, {bool transparent = false}) async {
    _check();
    final address = handle.address;
    _saving++;
    try {
      await Isolate.run(() {
        final n = Native.instance;
        final ok = n.withUtf8(
          path,
          (s, len) => n.exportVector(Pointer<Void>.fromAddress(address), s, len, transparent),
        );
        if (!ok) throw MPaintException(n.error);
      });
    } finally {
      _saving--;
      if (_saving == 0 && _disposeWhenSaved) _free();
    }
  }

  /// Shows only [frames] (an animation's frames), each with its opacity
  /// and onion-skin tint, instead of the visible layers. The layers don't
  /// change; null shows them as they are again.
  void setFrames(List<MPaintFrameShow>? frames) {
    _check();
    if (frames == null) {
      _n.setFrames(handle, nullptr, nullptr, nullptr, 0);
      return;
    }
    final n = frames.length;
    final ids = calloc<Uint64>(n == 0 ? 1 : n);
    final op = calloc<Float>(n == 0 ? 1 : n);
    final tints = calloc<Float>(n == 0 ? 4 : n * 4);
    try {
      for (var i = 0; i < n; i++) {
        final f = frames[i];
        ids[i] = f.layer;
        op[i] = f.opacity;
        final t = f.tint;
        tints[i * 4] = t?.r ?? 0;
        tints[i * 4 + 1] = t?.g ?? 0;
        tints[i * 4 + 2] = t?.b ?? 0;
        tints[i * 4 + 3] = t == null ? 0 : f.tintAmount;
      }
      _n.setFrames(handle, ids, op, tints, n);
    } finally {
      calloc
        ..free(ids)
        ..free(op)
        ..free(tints);
    }
  }

  /// Saves an animation whose frames are the layers [frames], in play
  /// order, each alone over the background with the layers in [always], at
  /// most [maxSide] pixels across. A path ending in `.gif` gets a looping
  /// GIF at [fps]; any other path is a folder that gets `frame_000000.jpg`
  /// and on (for [MPaintTimelapse.encodeVideo]). Returns how many files were
  /// written; runs on a background isolate. Throws [MPaintException].
  Future<int> exportAnimation(
    String path,
    List<int> frames, {
    List<int> always = const [],
    double fps = 12,
    int maxSide = 1080,
  }) async {
    _check();
    final address = handle.address;
    _saving++;
    try {
      return await Isolate.run(() {
        final n = Native.instance;
        final f = calloc<Uint64>(frames.isEmpty ? 1 : frames.length);
        final a = calloc<Uint64>(always.isEmpty ? 1 : always.length);
        try {
          for (var i = 0; i < frames.length; i++) {
            f[i] = frames[i];
          }
          for (var i = 0; i < always.length; i++) {
            a[i] = always[i];
          }
          final written = n.withUtf8(
            path,
            (s, len) => n.exportAnimation(
              Pointer<Void>.fromAddress(address),
              s,
              len,
              f,
              frames.length,
              a,
              always.length,
              fps,
              maxSide,
            ),
          );
          if (written < 0) throw MPaintException(n.error);
          return written;
        } finally {
          calloc
            ..free(f)
            ..free(a);
        }
      });
    } finally {
      _saving--;
      if (_saving == 0 && _disposeWhenSaved) _free();
    }
  }

  /// Records a timelapse into the folder [dir]: after each finished change
  /// (a stroke, a fill, an undo...) a JPEG of at most [maxSide] pixels on
  /// its longer side, named `frame_000000.jpg` and on, after any frames
  /// already there, so one folder per drawing grows across sessions.
  /// Returns the number of frames in the folder. Throws [MPaintException].
  int startTimelapse(String dir, {int maxSide = 720}) {
    _check();
    final n = _n.withUtf8(dir, (s, len) => _n.startTimelapse(handle, s, len, maxSide));
    if (n < 0) throw MPaintException(_n.error);
    return n;
  }

  /// Stops recording once the frames taken are on disk; returns how many
  /// the folder holds.
  int stopTimelapse() {
    _check();
    final n = _n.stopTimelapse(handle);
    if (n < 0) throw MPaintException(_n.error);
    return n;
  }

  /// The frames in a timelapse folder, oldest first.
  static List<File> timelapseFrames(String dir) {
    final d = Directory(dir);
    if (!d.existsSync()) return const [];
    final re = RegExp(r'frame_(\d{6,})\.jpg$');
    final found = <(int, File)>[];
    for (final e in d.listSync()) {
      if (e is! File) continue;
      final m = re.firstMatch(e.path);
      if (m != null) found.add((int.parse(m.group(1)!), e));
    }
    found.sort((a, b) => a.$1.compareTo(b.$1));
    return [for (final (_, f) in found) f];
  }

  /// Like [save], but blocks the calling isolate.
  void saveSync(String path, {bool transparent = false}) {
    _check();
    final ok = _n.withUtf8(path, (s, len) => _n.canvasSave(handle, s, len, transparent));
    if (!ok) throw MPaintException(_n.error);
  }

  int _saving = 0;
  bool _disposeWhenSaved = false;

  /// Adds an empty layer at [index] (0 is the bottom; past the end means on
  /// top) and returns its id. Undoable.
  int addLayer({int index = 1 << 30}) {
    _check();
    final id = _n.addLayer(handle, index.clamp(0, 1 << 30));
    editListener?.layerAdded(index.clamp(0, 1 << 30), id);
    return id;
  }

  /// Adds an adjustment layer at [index] (top by default) that changes the
  /// colours of everything below it, and returns its id. Undoable.
  int addAdjustmentLayer(MPaintAdjustment adjustment, {int index = 1 << 30}) {
    final id = addLayer(index: index);
    setAdjustment(id, adjustment, record: false);
    return id;
  }

  /// Changes an adjustment layer's colour change (an empty layer becomes
  /// one), or with null makes it a plain layer. Shown at once; with
  /// [record] it is an undo step, so send a slider's steps without it and
  /// the last one with it.
  void setAdjustment(int layer, MPaintAdjustment? adjustment, {bool record = true}) {
    _check();
    if (adjustment == null) {
      _n.setAdjustment(handle, layer, 0, nullptr, 0, record);
      return;
    }
    final v = adjustment.values;
    final p = calloc<Float>(v.isEmpty ? 1 : v.length);
    try {
      for (var i = 0; i < v.length; i++) {
        p[i] = v[i];
      }
      if (!_n.setAdjustment(handle, layer, adjustment.kind.id, p, v.length, record)) {
        throw MPaintException(_n.error);
      }
    } finally {
      calloc.free(p);
    }
  }

  /// An adjustment layer's colour change, or null for any other layer.
  MPaintAdjustment? adjustment(int layer) {
    _check();
    final out = calloc<Float>(256);
    final n = calloc<ffi.Size>();
    try {
      final kind = _n.adjustment(handle, layer, out, 256, n);
      final k = MPaintAdjustKind.values.where((e) => e.id == kind).firstOrNull;
      if (k == null) return null;
      return MPaintAdjustment(k, [for (var i = 0; i < n.value; i++) out[i]]);
    } finally {
      calloc
        ..free(out)
        ..free(n);
    }
  }

  /// Removes a layer. Undoable. The last layer stays.
  void removeLayer(int id) {
    _check();
    _n.removeLayer(handle, id);
  }

  /// Moves a layer to [index] (0 is the bottom). Undoable.
  void moveLayer(int id, int index) {
    _check();
    _n.moveLayer(handle, id, index.clamp(0, 1 << 30));
  }

  /// Sets opacity, visibility and blend mode. With [record] the change is an
  /// undo step. While a slider moves pass `record: false`, then call
  /// [recordLayerProps] with the values from before the drag.
  void setLayerProps(
    int id, {
    required double opacity,
    required bool visible,
    MPaintBlendMode blend = MPaintBlendMode.normal,
    bool record = true,
  }) {
    _check();
    _n.setLayerProps(handle, id, opacity, visible, blend.index, record);
  }

  /// Makes layer [id] a clipping mask on the layer below it, and locks or
  /// unlocks its alpha. Keeps opacity, visibility and blend. Undoable.
  void setLayerFlags(int id, {required bool clipped, required bool alphaLocked}) {
    _check();
    _n.setLayerFlags(handle, id, clipped, alphaLocked);
  }

  /// Makes a layer a layer mask on the layer below it, or not, and puts it
  /// in [group] (0: none). Undoable.
  void setLayerMaskAndGroup(int id, {required bool mask, required int group}) {
    _check();
    _n.setLayerMaskGroup(handle, id, mask, group);
  }

  /// The layer groups.
  List<MPaintGroup> get groups {
    _check();
    final out = calloc<MpGroup>();
    try {
      final n = _n.groupCount(handle);
      return [
        for (var i = 0; i < n; i++)
          if (_n.groupAt(handle, i, out))
            MPaintGroup(
              id: out.ref.id,
              name: _n.readLong((b, l) => _n.groupName(handle, out.ref.id, b, l)),
              visible: out.ref.visible,
              opacity: out.ref.opacity,
              collapsed: out.ref.collapsed,
            ),
      ];
    } finally {
      calloc.free(out);
    }
  }

  /// Replaces the layer groups. Not undoable; which group a layer is in is
  /// a layer setting ([setLayerMaskAndGroup]) and is.
  void setGroups(List<MPaintGroup> groups) {
    _check();
    final names = [for (final g in groups) utf8.encode(g.name)];
    final total = names.fold<int>(0, (a, n) => a + n.length);
    final gs = calloc<MpGroup>(groups.isEmpty ? 1 : groups.length);
    final lens = calloc<UintPtr>(groups.isEmpty ? 1 : groups.length);
    final bytes = calloc<Uint8>(total == 0 ? 1 : total);
    try {
      var at = 0;
      for (final (i, g) in groups.indexed) {
        gs[i]
          ..id = g.id
          ..opacity = g.opacity
          ..visible = g.visible
          ..collapsed = g.collapsed;
        lens[i] = names[i].length;
        bytes.asTypedList(total == 0 ? 1 : total).setAll(at, names[i]);
        at += names[i].length;
      }
      _n.setGroups(handle, gs, groups.length, bytes.cast(), lens);
    } finally {
      calloc.free(gs);
      calloc.free(lens);
      calloc.free(bytes);
    }
  }

  void recordLayerProps(int id, MPaintLayer before) {
    _check();
    _n.recordLayerProps(handle, id, before.opacity, before.visible, before.blend.index);
  }

  /// Starts a stroke on layer [layer] (an id; null means the bottom layer).
  /// With [erase], the brush's shape removes paint; with [smudge], it drags
  /// the paint under it along the stroke (its flow sets how strongly).
  ///
  /// With [cloneFrom], the stroke copies paint from that far away instead:
  /// each dab takes the layer's pixels at its own place minus [cloneFrom].
  ///
  /// With [wet] (0 to 1, how much water the brush carries), the paint is
  /// wet watercolour: it keeps spreading, runs to its edges and dries over a
  /// few seconds, and strokes made while it is wet mix with it. It becomes
  /// one undo step once dry, or at once when anything else is done to the
  /// drawing. Not on stroke layers.
  void beginStroke({int? layer, bool erase = false, bool smudge = false, Offset? cloneFrom, double? wet}) {
    _check();
    _stroking = true;
    final id = layer ?? _firstLayerId();
    editListener?.strokeBegan(layer: id, erase: erase, smudge: smudge, cloneFrom: cloneFrom, wet: wet);
    if (erase) {
      _n.beginErase(handle, id);
    } else if (cloneFrom != null) {
      _n.beginClone(handle, id, cloneFrom.dx, cloneFrom.dy);
    } else if (smudge) {
      _n.beginSmudge(handle, id);
    } else if (wet != null) {
      _n.beginWet(handle, id, wet);
    } else {
      _n.beginStroke(handle, id);
    }
  }

  int _firstLayerId() {
    final l = layers;
    return l.isEmpty ? 0 : l.first.id;
  }

  /// Undoes the last stroke or clear. A stroke in progress is cancelled.
  void undo() {
    _check();
    _stroking = false;
    editListener?.undone();
    _n.undo(handle);
  }

  void redo() {
    _check();
    editListener?.redone();
    _stroking = false;
    _n.redo(handle);
  }

  /// How many undo steps to keep. History is also capped by memory.
  set historyLimit(int steps) {
    _check();
    _n.setHistoryLimit(handle, steps.clamp(1, 1 << 20));
  }

  /// Adds samples in the flat layout (see [sampleStride]).
  void pushSamples(Float32List values) {
    _check();
    editListener?.samplesPushed(values);
    var offset = 0;
    while (offset < values.length) {
      final n = (values.length - offset).clamp(0, _capacity * sampleStride);
      final count = n - n % sampleStride;
      if (count == 0) break;
      _samples.asTypedList(count).setRange(0, count, values, offset);
      _n.pushSamples(handle, _samples, count);
      offset += count;
    }
  }

  void endStroke() {
    _check();
    if (_stroking) editListener?.strokeEnded(cancelled: false);
    _stroking = false;
    _n.endStroke(handle);
  }

  void cancelStroke() {
    _check();
    if (_stroking) editListener?.strokeEnded(cancelled: true);
    _stroking = false;
    _n.cancelStroke(handle);
  }

  /// Empties a layer (an id; null means the bottom layer). Undoable.
  void clearLayer([int? layer]) {
    _check();
    _n.clearLayer(handle, layer ?? _firstLayerId());
  }

  /// Canvas-to-view transform in physical view pixels.
  set view(ViewTransform t) {
    _check();
    if (t.isValid) _n.setView(handle, t.a, t.b, t.c, t.d, t.tx, t.ty);
  }

  set deskColor(Color c) {
    _check();
    _n.setDeskColor(handle, c.toARGB32());
  }

  void redraw() {
    _check();
    _n.redraw(handle);
  }

  MPaintStats get stats {
    _check();
    final s = calloc<MpStats>();
    try {
      _n.stats(handle, s);
      final r = s.ref;
      return MPaintStats(
        frames: r.frames,
        dabs: r.dabs,
        gpuBytes: r.gpuBytes,
        inputToFrameMs: r.inputToFrameMs,
        inputToFrameMaxMs: r.inputToFrameMaxMs,
        frameMs: r.frameMs,
        layerTiles: r.layerTiles,
        undoSteps: r.undoSteps,
        redoSteps: r.redoSteps,
        layersRevision: r.layersRevision,
        waitMs: r.waitMs,
        timelapseFrames: r.timelapseFrames,
      );
    } finally {
      calloc.free(s);
    }
  }

  /// Starts moving, scaling or rotating [layer] (null means the bottom
  /// layer). It is shown through [layerTransform] until [endTransform].
  /// Any other change to the drawing applies it first; undo cancels it.
  void beginTransform({int? layer}) {
    _check();
    _n.beginTransform(handle, layer ?? _firstLayerId());
  }

  /// Where the layer being transformed is shown: a map from where it was,
  /// in canvas pixels.
  set layerTransform(ViewTransform t) {
    _check();
    if (t.isValid) _n.setTransform(handle, t.a, t.b, t.c, t.d, t.tx, t.ty);
  }

  /// Applies the transform as one undo step, or puts the layer back.
  void endTransform({bool apply = true}) {
    _check();
    _n.endTransform(handle, apply);
  }

  /// Selects inside a closed outline of canvas points, or adds it to or
  /// takes it from the selection. While something is selected, painting,
  /// erasing, smudging, filling, [clearSelected] and [beginTransform] work
  /// only inside it. Selections are not undo steps.
  void selectLasso(List<Offset> outline, {SelectMode mode = SelectMode.replace}) {
    _check();
    if (outline.length < 3) {
      if (mode == SelectMode.replace) deselect();
      return;
    }
    final buf = calloc<Float>(outline.length * 2);
    try {
      for (var i = 0; i < outline.length; i++) {
        buf[i * 2] = outline[i].dx;
        buf[i * 2 + 1] = outline[i].dy;
      }
      _n.selectLasso(handle, buf, outline.length, mode.index);
    } finally {
      calloc.free(buf);
    }
  }

  void selectAll() {
    _check();
    _n.select(handle, 1);
  }

  /// Selects what was not selected.
  void invertSelection() {
    _check();
    _n.select(handle, 2);
  }

  /// Drops the selection: everything can be painted again.
  void deselect() {
    _check();
    _n.select(handle, 0);
  }

  /// The selected area's bounds in canvas pixels, or null when nothing is
  /// selected. Reflects commands the render thread has finished, so it can
  /// lag a call made just before.
  Rect? get selectionBounds {
    _check();
    final out = calloc<Uint32>(4);
    try {
      if (!_n.selectionBounds(handle, out)) return null;
      return Rect.fromLTRB(out[0].toDouble(), out[1].toDouble(), out[2].toDouble(), out[3].toDouble());
    } finally {
      calloc.free(out);
    }
  }

  /// The paper colour under every layer.
  Color get background {
    _check();
    return Color(_n.background(handle));
  }

  /// Changes the paper colour. Not an undo step; saved with the drawing.
  set background(Color c) {
    _check();
    _n.setBackground(handle, c.toARGB32());
  }

  /// How far ahead of the pen, in milliseconds, a painting stroke is drawn
  /// as a guess, so the line keeps up with a fast pen; the next samples
  /// replace the guess. 0 turns it off; at most 50. The engine starts at 12.
  set predictionMs(double ms) {
    _check();
    _n.setPrediction(handle, ms);
  }

  MPaintSymmetry _symmetry = MPaintSymmetry.off;
  MPaintGuides _guides = MPaintGuides.off;

  /// The drawing guide; with its assist on, strokes run straight along it.
  MPaintGuides get guides => _guides;

  set guides(MPaintGuides g) {
    _check();
    _guides = g;
    final pts = switch (g.kind) {
      MPaintGuideKind.onePoint => [g.left],
      MPaintGuideKind.twoPoint => [g.left, g.right],
      MPaintGuideKind.threePoint => [g.left, g.right, g.third],
      MPaintGuideKind.ruler => [g.left, g.right],
      MPaintGuideKind.ellipse => [g.left, g.right, g.third],
      _ => const <Offset>[],
    };
    final buf = calloc<Float>(6);
    try {
      for (final (i, p) in pts.indexed) {
        buf[i * 2] = p.dx;
        buf[i * 2 + 1] = p.dy;
      }
      _n.setGuidePoints(handle, g.kind.index, g.size, buf, pts.length, g.assist);
    } finally {
      calloc.free(buf);
    }
  }

  /// Wrap-around, for seamless patterns: strokes that leave one edge come
  /// back in at the other, and the view shows the drawing repeated on
  /// every side.
  bool get wrap => _wrap;
  bool _wrap = false;

  set wrap(bool on) {
    _check();
    _wrap = on;
    _n.setWrap(handle, on);
  }

  /// Repeats the following strokes mirrored or turned; painting and erasing
  /// repeat, smudging doesn't.
  MPaintSymmetry get symmetry => _symmetry;

  set symmetry(MPaintSymmetry s) {
    _check();
    _symmetry = s;
    _n.setSymmetry(handle, s.kind.index, s.count.clamp(2, 64), s.center.dx, s.center.dy);
  }

  /// QuickShape: turns the stroke in progress into the line, ellipse or box
  /// it looks like, drawn with the same brush, and says which; null when it
  /// looks like free drawing and stays as drawn. A snapped line keeps
  /// following the pen until it lifts. [MPaintCanvasView] calls this when
  /// the pen holds still at the end of a stroke.
  MPaintShape? snapShape() {
    _check();
    return switch (_n.snapShape(handle)) {
      1 => MPaintShape.line,
      2 => MPaintShape.ellipse,
      3 => MPaintShape.box,
      _ => null,
    };
  }

  /// Caps the memory, in bytes, that layers and undo history may take (at
  /// least 16 MiB). Past it, the oldest undo steps are dropped first.
  set memoryBudget(int bytes) {
    _check();
    _n.setMemoryBudget(handle, bytes);
  }

  /// Bytes held by layers, undo history and the stroke in progress, the
  /// budget (null when none), and whether nine tenths of it or more is used.
  ({int used, int? budget, bool tight}) get memory {
    _check();
    final p = calloc<Uint64>(2);
    try {
      final tight = _n.memory(handle, p, p + 1);
      final budget = p[1];
      // UINT64_MAX reads as -1 in Dart's signed 64-bit int.
      return (used: p[0], budget: budget == -1 ? null : budget, tight: tight);
    } finally {
      calloc.free(p);
    }
  }

  /// Adds a copy of [layer] (pixels, opacity, blend, visibility and name
  /// plus " copy") just above it and returns the copy's id. Undoable.
  int duplicateLayer(int layer) {
    _check();
    return _n.duplicateLayer(handle, layer);
  }

  /// Clears what is selected on [layer] (null means the bottom layer), or
  /// all of it with nothing selected. Undoable.
  void clearSelected({int? layer}) {
    _check();
    _n.clearSelected(handle, layer ?? _firstLayerId());
  }

  /// Bucket fill at canvas position [p] with the current colour, on [layer]
  /// (null means the bottom layer). The area is found in that layer, or in
  /// everything shown with [allLayers], among colours within [tolerance]
  /// (0 to 255) of the tapped one. Undoable.
  void fill(Offset p, {int? layer, int tolerance = 32, bool allLayers = true}) {
    _check();
    editListener?.filled(p, layer: layer ?? _firstLayerId(), tolerance: tolerance, allLayers: allLayers);
    _n.fill(handle, layer ?? _firstLayerId(), p.dx, p.dy, tolerance.clamp(0, 255), allLayers);
  }

  /// Applies an adjustment or filter to a layer (the bottom one when
  /// [layer] is null), inside the selection if there is one. One undo step.
  void applyFilter(MPaintFilter filter, {int? layer}) {
    _check();
    final values = filter.params;
    final buf = calloc<Float>(values.isEmpty ? 1 : values.length);
    try {
      for (var i = 0; i < values.length; i++) {
        buf[i] = values[i];
      }
      _n.applyFilter(handle, layer ?? _firstLayerId(), filter.kind, buf, values.length);
    } finally {
      calloc.free(buf);
    }
  }

  /// Paints a gradient from [from] to [to] (canvas pixels) over a layer,
  /// inside the selection if there is one. One undo step.
  void fillGradient(
    Offset from,
    Offset to,
    Color start,
    Color end, {
    MPaintGradientKind kind = MPaintGradientKind.linear,
    int? layer,
  }) {
    _check();
    _n.fillGradient(
      handle,
      layer ?? _firstLayerId(),
      kind.index,
      from.dx,
      from.dy,
      to.dx,
      to.dy,
      start.toARGB32(),
      end.toARGB32(),
    );
  }

  /// Lays a picture over a layer with its top-left corner at [at] (canvas
  /// pixels). [rgba] is straight RGBA8, `width * height * 4` bytes, such as
  /// `ui.Image.toByteData(format: ImageByteFormat.rawStraightRgba)`. One
  /// undo step.
  void pasteRgba(Uint8List rgba, int width, int height, {Offset at = Offset.zero, int? layer}) {
    _check();
    if (width <= 0 || height <= 0 || rgba.length != width * height * 4) {
      throw ArgumentError('rgba must hold width * height * 4 bytes');
    }
    final buf = calloc<Uint8>(rgba.length);
    try {
      buf.asTypedList(rgba.length).setAll(0, rgba);
      _n.pasteRgba(handle, layer ?? _firstLayerId(), at.dx.round(), at.dy.round(), width, height, buf, rgba.length);
    } finally {
      calloc.free(buf);
    }
  }

  /// Magic wand: selects the area around [p] within [tolerance] (0 to 255)
  /// of its colour, looking at one layer or, with [allLayers], everything
  /// shown.
  void selectWand(
    Offset p, {
    int tolerance = 32,
    bool allLayers = true,
    SelectMode mode = SelectMode.replace,
    int? layer,
  }) {
    _check();
    _n.selectWand(handle, layer ?? _firstLayerId(), p.dx, p.dy, tolerance.clamp(0, 255), allLayers, mode.index);
  }

  /// Selects every pixel of the colour at [p], wherever it is in the
  /// drawing (not only those joined to it), within [tolerance] (0 to 255),
  /// with a soft edge.
  void selectColorRange(
    Offset p, {
    int tolerance = 32,
    bool allLayers = true,
    SelectMode mode = SelectMode.replace,
    int? layer,
  }) {
    _check();
    _n.selectColorRange(handle, layer ?? _firstLayerId(), p.dx, p.dy, tolerance.clamp(0, 255), allLayers, mode.index);
  }

  int _fillGap = 0;

  /// Gaps in lines, in canvas pixels, that a fill treats as closed so it
  /// doesn't run out of a shape whose outline doesn't quite meet. 0 (the
  /// default) is an ordinary fill.
  int get fillGap => _fillGap;

  set fillGap(int pixels) {
    _check();
    _fillGap = pixels.clamp(0, 32);
    _n.setFillGap(handle, _fillGap);
  }

  /// The selection's edges as closed outlines in canvas pixels, for
  /// marching ants; empty with no selection. Waits for queued work, so a
  /// wand or feather just sent is included.
  List<List<Offset>> selectionOutlines() {
    _check();
    final size = _n.selectionOutline(handle, nullptr, 0);
    if (size == 0) return const [];
    final buf = calloc<Float>(size);
    try {
      if (_n.selectionOutline(handle, buf, size) != size) return const [];
      final v = buf.asTypedList(size);
      final loops = <List<Offset>>[];
      var i = 1;
      for (var l = 0; l < v[0].toInt() && i < size; l++) {
        final n = v[i++].toInt();
        final pts = <Offset>[];
        for (var k = 0; k < n && i + 1 < size; k++, i += 2) {
          pts.add(Offset(v[i], v[i + 1]));
        }
        loops.add(pts);
      }
      return loops;
    } finally {
      calloc.free(buf);
    }
  }

  /// Starts a liquify on [layer]: [liquify] moves show at once, and
  /// [liquifyEnd] keeps them as one undo step or puts the layer back.
  /// False when there is no such layer.
  bool liquifyBegin(int layer) {
    _check();
    return _n.liquifyBegin(handle, layer);
  }

  /// One liquify brush move at [at], having moved [delta] since the last,
  /// in canvas pixels; [strength] from 0 to 1.
  void liquify(
    Offset at,
    Offset delta, {
    double radius = 80,
    double strength = 0.5,
    MPaintLiquifyMode mode = MPaintLiquifyMode.push,
  }) {
    _check();
    _n.liquify(handle, at.dx, at.dy, delta.dx, delta.dy, radius, strength, mode.index);
  }

  bool _pixelView = false;

  /// Shows every drawing pixel as a sharp square when zoomed in, for pixel
  /// art. Only the screen changes.
  bool get pixelView => _pixelView;
  set pixelView(bool on) {
    _check();
    _pixelView = on;
    _n.setPixelView(handle, on);
  }

  bool _warp(int kind, int cols, int rows, List<double> values) {
    _check();
    final p = calloc<Float>(values.isEmpty ? 1 : values.length);
    try {
      p.asTypedList(values.length).setAll(0, values);
      return _n.liquifyWarp(handle, kind, cols, rows, p, values.length);
    } finally {
      calloc.free(p);
    }
  }

  /// During a liquify, bends the whole layer with a mesh: [cols] by [rows]
  /// points spread over [box], row by row, each where it has been dragged
  /// to. Send it again as the points move.
  bool liquifyMesh(Rect box, int cols, int rows, List<Offset> points) => _warp(0, cols, rows, [
    box.left,
    box.top,
    box.right,
    box.bottom,
    for (final p in points) ...[p.dx, p.dy],
  ]);

  /// During a liquify, bends the whole layer with pins put on it at [from]
  /// and dragged to [to]; pins left where they are hold their part still.
  bool liquifyPins(List<Offset> from, List<Offset> to) => _warp(1, from.length, 0, [
    for (final p in from) ...[p.dx, p.dy],
    for (final p in to) ...[p.dx, p.dy],
  ]);

  /// Ends a liquify: [keep] makes it one undo step, otherwise the layer goes
  /// back to how it was.
  void liquifyEnd({required bool keep}) {
    _check();
    _n.liquifyEnd(handle, keep);
  }

  /// Softens the selection's edge over about [radius] pixels.
  void featherSelection(double radius) {
    _check();
    _n.featherSelection(handle, radius);
  }

  /// The colour shown at canvas position [p] (all visible layers over the
  /// background), for an eyedropper; null outside the canvas. Waits for
  /// queued work, so call it at most once a frame.
  Color? pickColor(Offset p) {
    _check();
    final out = calloc<Uint32>();
    try {
      return _n.pickColor(handle, p.dx, p.dy, out) ? Color(out.value) : null;
    } finally {
      calloc.free(out);
    }
  }

  /// The whole canvas as straight RGBA8 bytes. Waits for queued work.
  Uint8List snapshot() {
    _check();
    final len = width * height * 4;
    final buf = calloc<Uint8>(len);
    try {
      if (!_n.snapshot(handle, buf, len)) throw MPaintException(_n.error);
      return Uint8List.fromList(buf.asTypedList(len));
    } finally {
      calloc.free(buf);
    }
  }

  /// Frees the canvas. A save still running finishes first.
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    if (_saving > 0) {
      _disposeWhenSaved = true;
    } else {
      _free();
    }
  }

  void _free() {
    _n.canvasFree(handle);
    calloc.free(_samples);
  }

  void _check() {
    if (_disposed) throw StateError('MPaintCanvas used after dispose');
  }
}

/// How a new lasso combines with the selection already there.
/// How one layer shows in [MPaintCanvas.setFrames]: an animation frame,
/// or a neighbouring frame as an onion skin.
class MPaintFrameShow {
  const MPaintFrameShow(this.layer, {this.opacity = 1, this.tint, this.tintAmount = 1});

  /// The layer's id.
  final int layer;

  /// Opacity, times the layer's own (0 to 1).
  final double opacity;

  /// The colour it is shown in (null: its own colours).
  final Color? tint;

  /// How much of [tint] (0 to 1).
  final double tintAmount;
}

/// The shape of a gradient fill.
enum MPaintGradientKind {
  /// Straight bands from start to end.
  linear,

  /// Rings around the start point.
  radial,

  /// Turning around the start point.
  sweep,
}

/// An adjustment or filter for [MPaintCanvas.applyFilter].
class MPaintFilter {
  const MPaintFilter._(this.kind, this.params);

  /// Hue in degrees (-180 to 180); saturation and lightness from -1 to 1.
  factory MPaintFilter.hueSaturation({double hue = 0, double saturation = 0, double lightness = 0}) =>
      MPaintFilter._(0, [hue, saturation, lightness]);

  /// Both from -1 to 1.
  factory MPaintFilter.brightnessContrast({double brightness = 0, double contrast = 0}) =>
      MPaintFilter._(1, [brightness, contrast]);

  /// Input black and white points (0 to 1) and the middle gamma (0.1 to 10).
  factory MPaintFilter.levels({double black = 0, double white = 1, double gamma = 1}) =>
      MPaintFilter._(2, [black, white, gamma]);

  /// A tone curve through (input, output) points, each 0 to 1.
  factory MPaintFilter.curves(List<Offset> points) => MPaintFilter._(3, [
    for (final p in points.take(64)) ...[p.dx, p.dy],
  ]);

  /// Red, green and blue pushes (-1 to 1) for each tonal range.
  factory MPaintFilter.colorBalance({
    List<double> shadows = const [0, 0, 0],
    List<double> midtones = const [0, 0, 0],
    List<double> highlights = const [0, 0, 0],
  }) => MPaintFilter._(4, [...shadows.take(3), ...midtones.take(3), ...highlights.take(3)]);

  /// Dark parts take [dark], light parts [light].
  factory MPaintFilter.gradientMap(Color dark, Color light) =>
      MPaintFilter._(5, [dark.r, dark.g, dark.b, dark.a, light.r, light.g, light.b, light.a]);

  /// Every colour turned to its opposite.
  static const invert = MPaintFilter._(6, []);

  /// Gaussian blur of [radius] pixels.
  factory MPaintFilter.blur(double radius) => MPaintFilter._(7, [radius]);

  /// Blur along a line [distance] pixels long at [angle] radians.
  factory MPaintFilter.motionBlur(double distance, double angle) => MPaintFilter._(8, [distance, angle]);

  /// Unsharp mask: [amount] 0 to 5, [radius] in pixels.
  factory MPaintFilter.sharpen({double amount = 1, double radius = 2}) => MPaintFilter._(9, [amount, radius]);

  /// Random grain, [amount] 0 to 1.
  factory MPaintFilter.noise(double amount, {int seed = 1}) => MPaintFilter._(10, [amount, seed.toDouble()]);

  /// Squares of [size] pixels, each the average of its pixels.
  factory MPaintFilter.pixelate(double size) => MPaintFilter._(11, [size]);

  /// Round dots [size] pixels apart, the grid turned by [angle] radians.
  factory MPaintFilter.halftone(double size, {double angle = 0.785398}) => MPaintFilter._(12, [size, angle]);

  /// Red and blue pulled apart by [amount] pixels, with rows slid sideways.
  factory MPaintFilter.glitch(double amount, {int seed = 1}) => MPaintFilter._(13, [amount, seed.toDouble()]);

  /// A glow of [radius] pixels around bright parts, [strength] 0 to 2.
  factory MPaintFilter.bloom(double radius, {double strength = 1}) => MPaintFilter._(14, [radius, strength]);

  /// Each channel kept to [levels] steps.
  factory MPaintFilter.posterize(double levels) => MPaintFilter._(15, [levels]);

  /// A repeating [pattern] in [color], one repeat [size] pixels, turned by
  /// [angle] radians, laid over the layer.
  factory MPaintFilter.pattern(MPaintPattern pattern, double size, Color color, {double angle = 0}) =>
      MPaintFilter._(16, [pattern.index.toDouble(), size, angle, color.r, color.g, color.b, color.a]);

  /// Watercolour edges: paint thins in the middle of each shape and
  /// gathers at its edges, [width] pixels wide, [strength] 0 to 1.
  factory MPaintFilter.wetEdges(double width, double strength) => MPaintFilter._(17, [width, strength]);

  /// Thick paint: the layer lit as if the paint stood up from the paper,
  /// [depth] 0 to 4, with light from [angle] radians (0 is from the right,
  /// counting clockwise on screen).
  factory MPaintFilter.thickPaint(double depth, {double angle = -2.36}) => MPaintFilter._(18, [depth, angle]);

  /// The C API's filter number.
  final int kind;

  /// Its values, as the C API reads them.
  final List<double> params;
}

/// Patterns for [MPaintFilter.pattern].
enum MPaintPattern { stripes, dots, checks, grid, crosshatch }

enum SelectMode {
  /// The lasso becomes the selection.
  replace,

  /// The lasso is added to it.
  add,

  /// The lasso is taken away from it.
  subtract,
}

/// Hears what is done to a canvas, as [MPaintCanvas.editListener]. Every
/// method does nothing unless overridden.
abstract class MPaintEditListener {
  void brushChanged(BrushSettings brush) {}
  void colorChanged(Color color) {}
  void strokeBegan({required int layer, required bool erase, required bool smudge, Offset? cloneFrom, double? wet}) {}

  /// Samples in the flat layout of [sampleStride], in canvas pixels.
  void samplesPushed(Float32List values) {}
  void strokeEnded({required bool cancelled}) {}
  void undone() {}
  void redone() {}
  void filled(Offset at, {required int layer, required int tolerance, required bool allLayers}) {}

  /// A layer was added at [index] (bottom first; past the top means on top).
  void layerAdded(int index, int id) {}
}
