import 'package:flutter/gestures.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

void main() {
  test('stylus sample is written in canvas pixels', () {
    final e = PointerMoveEvent(
      kind: PointerDeviceKind.stylus,
      position: const Offset(10, 20),
      pressure: 0.75,
      pressureMin: 0,
      pressureMax: 1,
      timeStamp: const Duration(milliseconds: 16),
    );
    final out = List<double>.filled(sampleStride, 0);
    final toCanvas = ViewTransform.from(scale: 0.5);
    final next = SampleWriter().write(e, 2, toCanvas, out, 0);
    expect(next, sampleStride);
    expect(out[0], 10); // 10 logical * 2 dpr * 0.5
    expect(out[1], 20);
    expect(out[2], 0.75);
    expect(out[5], 0, reason: 'times count from the first sample');
    expect(out[6], SampleKind.pen.toDouble());
  });

  test('sample times count from the stroke start and keep their precision', () {
    final w = SampleWriter();
    final out = List<double>.filled(sampleStride, 0);
    final toCanvas = ViewTransform.from(scale: 1);
    // Ten hours after boot, where a plain float would round to 4 ms steps.
    const boot = Duration(hours: 10);
    final start = PointerDownEvent(timeStamp: boot);
    w.begin(start);
    w.write(PointerMoveEvent(timeStamp: boot + const Duration(microseconds: 4250)), 1, toCanvas, out, 0);
    expect(out[5], closeTo(4.25, 0.001));
  });

  test('pressure without a range is full', () {
    final e = PointerMoveEvent(kind: PointerDeviceKind.touch, pressure: 1, pressureMin: 1, pressureMax: 1);
    expect(normalizedPressure(e), 1);
  });

  test('inverted stylus is the eraser', () {
    expect(SampleKind.of(PointerDeviceKind.invertedStylus), SampleKind.eraser);
    expect(SampleKind.of(PointerDeviceKind.touch), SampleKind.finger);
  });

  test('pen response: linear passes through, soft lifts light presses, firm lowers them', () {
    for (final p in [0.0, 0.25, 0.5, 1.0]) {
      expect(PenResponse.linear.apply(p), p);
    }
    expect(PenResponse.soft.apply(0.3), greaterThan(0.5));
    expect(PenResponse.firm.apply(0.3), lessThan(0.15));
    for (final r in [PenResponse.soft, PenResponse.firm]) {
      expect(r.apply(0), closeTo(0, 1e-6));
      expect(r.apply(1), closeTo(1, 1e-6));
      var last = -1.0;
      for (var i = 0; i <= 20; i++) {
        final v = r.apply(i / 20);
        expect(v, greaterThanOrEqualTo(last - 1e-9), reason: 'never goes down');
        last = v;
      }
    }
    expect(PenResponse.fromList(PenResponse.soft.toList()), PenResponse.soft);
    expect(PenResponse.fromList([1, 2]), isNull);
    expect(PenResponse.soft.apply(double.nan), 1);
  });
}
