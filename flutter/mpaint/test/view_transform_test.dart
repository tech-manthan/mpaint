import 'dart:math' as math;
import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

void main() {
  test('inverse round trips', () {
    final t = ViewTransform.from(scale: 2.5, rotation: 0.7, tx: 30, ty: -12);
    final p = const Offset(123, 45);
    final q = t.inverse()!.apply(t.apply(p));
    expect((p - q).distance, lessThan(1e-9));
  });

  test('fit centres the canvas', () {
    final t = ViewTransform.fit(const Size(100, 50), const Size(400, 400), margin: 0);
    expect(t.apply(Offset.zero), const Offset(0, 100));
    expect(t.apply(const Offset(100, 50)), const Offset(400, 300));
  });

  test('about keeps its focal point still', () {
    const f = Offset(40, -15);
    final t = ViewTransform.about(f, scale: 3, rotation: 1.1);
    expect((t.apply(f) - f).distance, lessThan(1e-9));
    expect(t.scale, closeTo(3, 1e-9));
    expect(t.rotation, closeTo(1.1, 1e-9));
  });

  test('then composes in order', () {
    final a = ViewTransform.from(scale: 2);
    final b = ViewTransform.from(tx: 10);
    expect(a.then(b).apply(const Offset(1, 1)), const Offset(12, 2));
  });

  test('two point gesture maps both fingers', () {
    const f1 = Offset(10, 10), f2 = Offset(30, 10), t1 = Offset(50, 50), t2 = Offset(50, 90);
    final g = ViewTransform.twoPoint(f1, f2, t1, t2)!;
    expect((g.apply(f1) - t1).distance, lessThan(1e-9));
    expect((g.apply(f2) - t2).distance, lessThan(1e-9));
    expect(g.scale, closeTo(2, 1e-9));
    expect(g.rotation, closeTo(math.pi / 2, 1e-9));
  });

  test('flat transform is invalid', () {
    expect(const ViewTransform(0, 0, 0, 0, 0, 0).isValid, isFalse);
    expect(ViewTransform.twoPoint(Offset.zero, Offset.zero, Offset.zero, const Offset(1, 1)), isNull);
  });
}
