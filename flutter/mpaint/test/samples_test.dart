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
    expect(out[5], 16);
    expect(out[6], SampleKind.pen.toDouble());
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
