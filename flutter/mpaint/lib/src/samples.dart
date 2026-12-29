import 'dart:math' as math;

import 'package:flutter/foundation.dart';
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

/// How pen pressure feels: a curve from the pen's pressure (0..1) to the
/// pressure brushes get, for people who press lightly or firmly. A cubic
/// Bézier from (0, 0) to (1, 1) with control points [c1] and [c2].
@immutable
class PenResponse {
  const PenResponse(this.c1, this.c2);

  /// Pressure passes straight through.
  static const linear = PenResponse(Offset(1 / 3, 1 / 3), Offset(2 / 3, 2 / 3));

  /// A light touch already gives a full line.
  static const soft = PenResponse(Offset(0.1, 0.55), Offset(0.4, 0.95));

  /// Needs a firm press for a full line.
  static const firm = PenResponse(Offset(0.55, 0.05), Offset(0.9, 0.45));

  final Offset c1, c2;

  bool get isLinear => this == linear;

  /// The pressure brushes get for pen pressure [p].
  double apply(double p) {
    if (!p.isFinite) return 1;
    final x = p.clamp(0.0, 1.0);
    if (isLinear) return x;
    // Find t where the curve's x is [x] (x(t) rises when the control
    // points' x are within 0..1), then read y.
    double bez(double a, double b, double t) {
      final u = 1 - t;
      return 3 * u * u * t * a + 3 * u * t * t * b + t * t * t;
    }

    final ax = c1.dx.clamp(0.0, 1.0), bx = c2.dx.clamp(0.0, 1.0);
    var lo = 0.0, hi = 1.0;
    for (var i = 0; i < 30; i++) {
      final mid = (lo + hi) / 2;
      if (bez(ax, bx, mid) < x) {
        lo = mid;
      } else {
        hi = mid;
      }
    }
    return bez(c1.dy.clamp(0.0, 1.0), c2.dy.clamp(0.0, 1.0), (lo + hi) / 2).clamp(0.0, 1.0);
  }

  List<double> toList() => [c1.dx, c1.dy, c2.dx, c2.dy];

  static PenResponse? fromList(Object? v) {
    if (v is! List || v.length != 4 || v.any((e) => e is! num)) return null;
    final d = [for (final e in v) (e as num).toDouble().clamp(0.0, 1.0)];
    return PenResponse(Offset(d[0], d[1]), Offset(d[2], d[3]));
  }

  @override
  bool operator ==(Object other) => other is PenResponse && other.c1 == c1 && other.c2 == c2;

  @override
  int get hashCode => Object.hash(c1, c2);
}

/// Turns pointer events into engine samples in canvas pixels.
class SampleWriter {
  SampleWriter();

  /// Applied to pressure from pens that sense it.
  PenResponse response = PenResponse.linear;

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
    out[offset + 2] = response.apply(normalizedPressure(e));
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
