import 'dart:ffi';
import 'dart:typed_data';
import 'dart:ui' show Color;

import 'package:ffi/ffi.dart';

import 'brush.dart';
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
  });
  final int frames, dabs, gpuBytes, layerTiles, undoSteps, redoSteps;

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
    );
  }

  set color(Color c) {
    _check();
    _n.setColor(handle, c.toARGB32());
  }

  /// Starts a stroke. With [erase], the brush's shape removes paint.
  void beginStroke({int layer = 0, bool erase = false}) {
    _check();
    _stroking = true;
    if (erase) {
      _n.beginErase(handle, layer);
    } else {
      _n.beginStroke(handle, layer);
    }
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

  /// Empties a layer. Undoable.
  void clearLayer([int layer = 0]) {
    _check();
    _n.clearLayer(handle, layer);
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
