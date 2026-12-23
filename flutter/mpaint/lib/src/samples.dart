import 'dart:math' as math;

import 'package:flutter/gestures.dart';

import 'view_transform.dart';

/// Floats per sample in the engine's flat layout:
/// x, y, pressure, tilt x, tilt y, time (ms), kind.
const int sampleStride = 7;

/// Pointer kinds, matching the Rust `PointerKind`.
abstract final class SampleKind {
  static const pen = 0;
  static const finger = 1;
  static const mouse = 2;
  static const eraser = 3;

  static int of(PointerDeviceKind kind) => switch (kind) {
    PointerDeviceKind.stylus => pen,
    PointerDeviceKind.invertedStylus => eraser,
    PointerDeviceKind.touch => finger,
    _ => mouse,
  };
}

/// Pressure as 0..1. Devices that don't sense pressure get 1 (the engine
/// gives fingers and mice a steady middle value).
double normalizedPressure(PointerEvent e) {
  final range = e.pressureMax - e.pressureMin;
  if (range <= 0 || !e.pressure.isFinite) return 1;
  return ((e.pressure - e.pressureMin) / range).clamp(0.0, 1.0);
}

/// Turns pointer events into engine samples in canvas pixels.
class SampleWriter {
  SampleWriter();

  /// Times are sent from here, so they stay small enough for a 32-bit float
  /// to keep them to the microsecond (event times count from boot).
  Duration? _origin;

  /// Starts sample times from [e], for a new stroke.
  void begin(PointerEvent e) => _origin = e.timeStamp;

  /// Writes one sample for [e] into [out] at [offset] and returns the next
  /// offset. [devicePixelRatio] converts logical to view pixels and [toCanvas]
  /// maps view pixels to canvas pixels.
  int write(PointerEvent e, double devicePixelRatio, ViewTransform toCanvas, List<double> out, int offset) {
    final v = e.localPosition * devicePixelRatio;
    final p = toCanvas.apply(v);
    final tilt = e.tilt.isFinite ? e.tilt : 0.0;
    final orient = e.orientation.isFinite ? e.orientation : 0.0;
    out[offset] = p.dx;
    out[offset + 1] = p.dy;
    out[offset + 2] = normalizedPressure(e);
    out[offset + 3] = tilt * math.sin(orient);
    out[offset + 4] = -tilt * math.cos(orient);
    final origin = _origin ??= e.timeStamp;
    out[offset + 5] = (e.timeStamp - origin).inMicroseconds / 1000.0;
    out[offset + 6] = SampleKind.of(e.kind).toDouble();
    return offset + sampleStride;
  }

  /// Canvas position of an event, for hit tests and tools.
  Offset canvasPosition(PointerEvent e, double devicePixelRatio, ViewTransform toCanvas) =>
      toCanvas.apply(e.localPosition * devicePixelRatio);
}
