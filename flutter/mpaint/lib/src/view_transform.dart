import 'dart:math' as math;
import 'dart:ui';

/// Maps canvas pixels to view pixels: `vx = a*x + c*y + tx`,
/// `vy = b*x + d*y + ty`. Same layout as the Rust `ViewTransform`.
class ViewTransform {
  const ViewTransform(this.a, this.b, this.c, this.d, this.tx, this.ty);

  static const identity = ViewTransform(1, 0, 0, 1, 0, 0);

  /// Scale, then rotate (radians, clockwise on screen), then move.
  factory ViewTransform.from({double scale = 1, double rotation = 0, double tx = 0, double ty = 0}) {
    final s = math.sin(rotation), c = math.cos(rotation);
    return ViewTransform(scale * c, scale * s, -scale * s, scale * c, tx, ty);
  }

  /// Fits a canvas inside a view, centred, with a margin.
  factory ViewTransform.fit(Size canvas, Size view, {double margin = 16}) {
    final w = math.max(1.0, view.width - 2 * margin), h = math.max(1.0, view.height - 2 * margin);
    final scale = math.min(w / math.max(1.0, canvas.width), h / math.max(1.0, canvas.height));
    return ViewTransform.from(
      scale: scale,
      tx: (view.width - canvas.width * scale) / 2,
      ty: (view.height - canvas.height * scale) / 2,
    );
  }

  final double a, b, c, d, tx, ty;

  Offset apply(Offset p) => Offset(a * p.dx + c * p.dy + tx, b * p.dx + d * p.dy + ty);

  double get determinant => a * d - b * c;

  double get scale => math.sqrt(determinant.abs());

  double get rotation => math.atan2(b, a);

  ViewTransform? inverse() {
    final det = determinant;
    if (!det.isFinite || det.abs() < 1e-12) return null;
    final ia = d / det, ib = -b / det, ic = -c / det, id = a / det;
    return ViewTransform(ia, ib, ic, id, -(ia * tx + ic * ty), -(ib * tx + id * ty));
  }

  /// This transform followed by [next].
  ViewTransform then(ViewTransform next) => ViewTransform(
    next.a * a + next.c * b,
    next.b * a + next.d * b,
    next.a * c + next.c * d,
    next.b * c + next.d * d,
    next.a * tx + next.c * ty + next.tx,
    next.b * tx + next.d * ty + next.ty,
  );

  /// Scales by [scale] and turns by [rotation] radians around [focal],
  /// which stays where it is.
  factory ViewTransform.about(Offset focal, {double scale = 1, double rotation = 0}) {
    final r = ViewTransform.from(scale: scale, rotation: rotation);
    final moved = r.apply(focal);
    return ViewTransform(r.a, r.b, r.c, r.d, focal.dx - moved.dx, focal.dy - moved.dy);
  }

  /// The similarity transform that moves the two points [from1], [from2] onto
  /// [to1], [to2]: what a two-finger pan, pinch and rotate does.
  static ViewTransform? twoPoint(Offset from1, Offset from2, Offset to1, Offset to2) {
    final f = from2 - from1, t = to2 - to1;
    final fl = f.distance, tl = t.distance;
    if (fl < 1e-3 || tl < 1e-3) return null;
    final scale = tl / fl;
    final rot = math.atan2(t.dy, t.dx) - math.atan2(f.dy, f.dx);
    final r = ViewTransform.from(scale: scale, rotation: rot);
    final moved = r.apply(from1);
    return ViewTransform(r.a, r.b, r.c, r.d, to1.dx - moved.dx, to1.dy - moved.dy);
  }

  bool get isValid => [a, b, c, d, tx, ty].every((v) => v.isFinite) && inverse() != null;

  @override
  bool operator ==(Object other) =>
      other is ViewTransform &&
      a == other.a &&
      b == other.b &&
      c == other.c &&
      d == other.d &&
      tx == other.tx &&
      ty == other.ty;

  @override
  int get hashCode => Object.hash(a, b, c, d, tx, ty);

  @override
  String toString() => 'ViewTransform(scale ${scale.toStringAsFixed(3)}, rot ${rotation.toStringAsFixed(3)}, $tx, $ty)';
}
