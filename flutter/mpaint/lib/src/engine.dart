import 'dart:ffi';
import 'dart:typed_data';
import 'dart:ui' show Color;

import 'package:ffi/ffi.dart';

import 'brush.dart';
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

  /// A new canvas of [width] by [height] pixels with one empty layer.
  MPaintCanvas newCanvas({required int width, required int height, Color background = const Color(0xFFFFFFFF)}) {
    _check();
    final n = Native.instance;
    final p = n.canvasNew(_ptr, width, height, background.toARGB32());
    if (p == nullptr) throw MPaintException(n.error);
    return MPaintCanvas._(p, width, height);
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
  });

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

/// A canvas. Calls return at once; the engine paints on its own thread.
class MPaintCanvas {
  MPaintCanvas._(this.handle, this.width, this.height) {
    _samples = calloc<Float>(_capacity * sampleStride);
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

  void setBrush(BrushSettings b) {
    _check();
    _n.setBrush(
      handle,
      b.radius,
      b.hardness,
      b.flow,
      b.opacity,
      b.spacing,
      b.sizeMin,
      b.sizeGamma,
      b.flowMin,
      b.flowGamma,
      b.smoothing,
      b.angle,
      b.roundness,
      b.tiltShape,
    );
  }

  set color(Color c) {
    _check();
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
            ),
      ];
    } finally {
      calloc.free(out);
    }
  }

  /// Adds an empty layer at [index] (0 is the bottom; past the end means on
  /// top) and returns its id. Undoable.
  int addLayer({int index = 1 << 30}) {
    _check();
    return _n.addLayer(handle, index.clamp(0, 1 << 30));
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

  void recordLayerProps(int id, MPaintLayer before) {
    _check();
    _n.recordLayerProps(handle, id, before.opacity, before.visible, before.blend.index);
  }

  /// Starts a stroke on layer [layer] (an id; null means the bottom layer).
  /// With [erase], the brush's shape removes paint.
  void beginStroke({int? layer, bool erase = false}) {
    _check();
    _stroking = true;
    final id = layer ?? _firstLayerId();
    if (erase) {
      _n.beginErase(handle, id);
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
    _n.undo(handle);
  }

  void redo() {
    _check();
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
    _stroking = false;
    _n.endStroke(handle);
  }

  void cancelStroke() {
    _check();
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
      );
    } finally {
      calloc.free(s);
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

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _n.canvasFree(handle);
    calloc.free(_samples);
  }

  void _check() {
    if (_disposed) throw StateError('MPaintCanvas used after dispose');
  }
}
