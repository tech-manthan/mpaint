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
}
