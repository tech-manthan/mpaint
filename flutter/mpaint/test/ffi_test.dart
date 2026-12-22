// Runs the real engine through the Dart bindings on a desktop host.
// Build first: cargo build -p mpaint-ffi, then
// MPAINT_FFI_LIB=<target>/debug/libmpaint_ffi.so flutter test
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

void main() {
  final lib = Platform.environment['MPAINT_FFI_LIB'];
  test('paints a stroke through the C API', () {
    final engine = MPaintEngine.init();
    expect(engine.adapterName, isNotEmpty);
    final canvas = engine.newCanvas(width: 200, height: 100);
    canvas.setBrushPreset(BrushPreset.ink);
    canvas.color = const Color(0xFF000000);
    canvas.beginStroke();
    final v = Float32List(sampleStride * 40);
    for (var i = 0; i < 40; i++) {
      v.setAll(i * sampleStride, [20.0 + i * 4, 50, 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(v);
    canvas.endStroke();
    final px = canvas.snapshot();
    expect(px.length, 200 * 100 * 4);
    expect(px[(50 * 200 + 100) * 4], lessThan(40));
    expect(px[(5 * 200 + 100) * 4], 255);
    expect(canvas.stats.dabs, greaterThan(10));
    expect(canvas.stats.canUndo, isTrue);

    canvas.beginStroke(erase: true);
    canvas.pushSamples(v);
    canvas.endStroke();
    expect(canvas.snapshot()[(50 * 200 + 100) * 4], greaterThan(240));
    canvas.undo();
    expect(canvas.snapshot()[(50 * 200 + 100) * 4], lessThan(40));
    expect(canvas.stats.redoSteps, 1);

    final base = canvas.layers.single.id;
    final top = canvas.addLayer();
    canvas.setLayerProps(top, opacity: 0.5, visible: true, blend: MPaintBlendMode.multiply);
    canvas.snapshot(); // waits for the queue
    expect(canvas.layers.map((l) => l.id), [base, top]);
    expect(canvas.layers.last.blend, MPaintBlendMode.multiply);
    expect(canvas.layers.last.opacity, 0.5);
    canvas.moveLayer(top, 0);
    canvas.snapshot();
    expect(canvas.layers.map((l) => l.id), [top, base]);
    canvas.removeLayer(top);
    canvas.snapshot();
    expect(canvas.layers.length, 1);
    canvas.undo();
    canvas.snapshot();
    expect(canvas.layers.length, 2);
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);
}
