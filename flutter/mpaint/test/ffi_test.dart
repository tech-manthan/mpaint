import 'dart:ui' as ui;
import 'dart:convert';
// Runs the real engine through the Dart bindings on a desktop host.
// Build first: cargo build -p mpaint-ffi, then
// MPAINT_FFI_LIB=<target>/debug/libmpaint_ffi.so flutter test
import 'dart:io';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:mpaint/mpaint.dart';

void main() {
  final lib = Platform.environment['MPAINT_FFI_LIB'];
  test('Dart presets match the engine', () {
    expect(MPaintEngine.enginePresetCount, BrushPreset.values.length);
    for (final p in BrushPreset.values) {
      final e = MPaintEngine.enginePreset(p.id)!;
      final d = BrushSettings.preset(p);
      expect(e.name, p.label, reason: p.name);
      expect(e.category, p.category, reason: p.name);
      final pairs = <String, (double, double)>{
        'radius': (e.settings.radius, d.radius),
        'hardness': (e.settings.hardness, d.hardness),
        'flow': (e.settings.flow, d.flow),
        'opacity': (e.settings.opacity, d.opacity),
        'spacing': (e.settings.spacing, d.spacing),
        'sizeMin': (e.settings.sizeMin, d.sizeMin),
        'sizeGamma': (e.settings.sizeGamma, d.sizeGamma),
        'flowMin': (e.settings.flowMin, d.flowMin),
        'flowGamma': (e.settings.flowGamma, d.flowGamma),
        'smoothing': (e.settings.smoothing, d.smoothing),
        'angle': (e.settings.angle, d.angle),
        'roundness': (e.settings.roundness, d.roundness),
        'tiltShape': (e.settings.tiltShape, d.tiltShape),
        'grain': (e.settings.grain, d.grain),
        'grainScale': (e.settings.grainScale, d.grainScale),
        'scatter': (e.settings.scatter, d.scatter),
        'sizeJitter': (e.settings.sizeJitter, d.sizeJitter),
        'flowJitter': (e.settings.flowJitter, d.flowJitter),
        'angleJitter': (e.settings.angleJitter, d.angleJitter),
        'followDirection': (e.settings.followDirection, d.followDirection),
        'lightnessJitter': (e.settings.lightnessJitter, d.lightnessJitter),
      };
      for (final MapEntry(:key, :value) in pairs.entries) {
        expect(value.$1, closeTo(value.$2, 1e-5), reason: '${p.name}.$key');
      }
      expect(e.settings.count, d.count, reason: '${p.name}.count');
    }
    expect(MPaintEngine.enginePreset(BrushPreset.values.length), isNull);
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('records a timelapse', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 400, height: 200);
    final dir = Directory.systemTemp.createTempSync('mpaint-tl').path;
    expect(canvas.startTimelapse(dir, maxSide: 100), 0);
    canvas.setBrushPreset(BrushPreset.ink);
    for (var s = 0; s < 2; s++) {
      canvas.beginStroke();
      final v = Float32List(sampleStride * 30);
      for (var i = 0; i < 30; i++) {
        v.setAll(i * sampleStride, [20.0 + i * 10, 50.0 + s * 80, 1, 0, 0, i * 4.0, 0]);
      }
      canvas.pushSamples(v);
      canvas.endStroke();
    }
    expect(canvas.stopTimelapse(), 3);
    final frames = MPaintCanvas.timelapseFrames(dir);
    expect(frames.map((f) => f.uri.pathSegments.last), ['frame_000000.jpg', 'frame_000001.jpg', 'frame_000002.jpg']);
    expect(canvas.stats.timelapseFrames, 0);
    canvas.dispose();
    engine.dispose();
    Directory(dir).deleteSync(recursive: true);
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('guide assist keeps strokes straight', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 300, height: 120);
    canvas.setBrush(BrushSettings.preset(BrushPreset.technicalPen).copyWith(smoothing: 0));
    canvas.guides = const MPaintGuides(MPaintGuideKind.grid, size: 30, assist: true);
    expect(canvas.guides.assist, isTrue);
    canvas.beginStroke();
    final v = Float32List(sampleStride * 40);
    for (var i = 0; i < 40; i++) {
      v.setAll(i * sampleStride, [20.0 + i * 6, 60.0 + (i % 4) * 3 - i * 0.2, 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(v);
    canvas.endStroke();
    expect(canvas.pickColor(const Offset(150, 60))!.toARGB32() & 0xFF, lessThan(80));
    expect(canvas.pickColor(const Offset(150, 52))!.toARGB32(), 0xFFFFFFFF);
    expect(canvas.pickColor(const Offset(150, 68))!.toARGB32(), 0xFFFFFFFF);
    expect(const MPaintGuides(MPaintGuideKind.grid, size: 30).lines(const Size(300, 120)).length, 9 + 3);
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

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
    expect(canvas.pickColor(const Offset(100, 50))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    expect(canvas.pickColor(const Offset(100, 5))!.toARGB32(), 0xFFFFFFFF);
    expect(canvas.pickColor(const Offset(-3, 5)), isNull);
    // Fill the white area above the line with red; undo takes it away.
    canvas.color = const Color(0xFFFF0000);
    canvas.fill(const Offset(100, 10));
    expect(canvas.pickColor(const Offset(100, 10))!.toARGB32(), 0xFFFF0000);
    expect(canvas.pickColor(const Offset(100, 50))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    canvas.undo();
    expect(canvas.pickColor(const Offset(100, 10))!.toARGB32(), 0xFFFFFFFF);
    canvas.color = const Color(0xFF000000);
    // Move the layer 40 px down: the line follows; undo while moving cancels.
    canvas.beginTransform();
    canvas.layerTransform = const ViewTransform(1, 0, 0, 1, 0, 40);
    expect(canvas.pickColor(const Offset(100, 90))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    expect(canvas.pickColor(const Offset(100, 50))!.toARGB32(), 0xFFFFFFFF);
    canvas.undo();
    expect(canvas.pickColor(const Offset(100, 50))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    // Select the left part and clear it: only that part of the line goes.
    canvas.selectLasso(const [Offset(0, 0), Offset(60, 0), Offset(60, 100), Offset(0, 100)]);
    canvas.clearSelected();
    expect(canvas.pickColor(const Offset(40, 50))!.toARGB32(), 0xFFFFFFFF);
    expect(canvas.pickColor(const Offset(100, 50))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    expect(canvas.selectionBounds, const Rect.fromLTRB(0, 0, 60, 100));
    canvas.undo();
    canvas.deselect();
    expect(canvas.pickColor(const Offset(40, 50))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    expect(canvas.selectionBounds, isNull);
    expect(px[(50 * 200 + 100) * 4], lessThan(40));
    // The paper colour can change.
    canvas.background = const Color(0xFF9A9AA0);
    expect(canvas.background, const Color(0xFF9A9AA0));
    expect(canvas.pickColor(const Offset(5, 5))!.toARGB32(), 0xFF9A9AA0);
    canvas.background = const Color(0xFFFFFFFF);
    // Turning the pen guess off and on is accepted at any time.
    canvas.predictionMs = 0;
    canvas.predictionMs = 12;
    // No budget until one is set; then it is reported back.
    expect(canvas.memory.budget, isNull);
    canvas.memoryBudget = 64 << 20;
    // QuickShape: a wobbly line snaps straight; with no stroke there is none.
    expect(canvas.snapShape(), isNull);
    canvas.beginStroke();
    final line = Float32List(sampleStride * 30);
    for (var i = 0; i < 30; i++) {
      line.setAll(i * sampleStride, [10.0 + i * 6, 50.0 + (i.isEven ? 2 : -2), 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(line);
    expect(canvas.snapShape(), MPaintShape.line);
    canvas.endStroke();
    // Symmetry is remembered and its guides cross the canvas.
    final quad = MPaintSymmetry(MPaintSymmetryKind.quadrant, center: const Offset(150, 60));
    canvas.symmetry = quad;
    expect(canvas.symmetry, quad);
    expect(quad.guides(const Size(300, 120)).length, 2);
    expect(quad.copyWith(kind: MPaintSymmetryKind.radial, count: 8).guides(const Size(300, 120)).length, 8);
    canvas.symmetry = MPaintSymmetry.off;
    canvas.snapshot();
    expect(canvas.memory.budget, 64 << 20);
    expect(canvas.memory.tight, isFalse);
    // A duplicate sits above with the same pixels; undo removes it.
    final copy = canvas.duplicateLayer(canvas.layers.first.id);
    canvas.pickColor(Offset.zero); // waits for the queue
    expect(canvas.layers.map((l) => l.id), contains(copy));
    expect(canvas.layers.last.name, endsWith(' copy'));
    canvas.setLayerProps(canvas.layers.first.id, opacity: 1, visible: false);
    expect(canvas.pickColor(const Offset(100, 50))!.toARGB32() & 0xFFFFFF, lessThan(0x303030));
    canvas.undo();
    canvas.undo();
    canvas.pickColor(Offset.zero);
    expect(canvas.layers.map((l) => l.id), isNot(contains(copy)));
    expect(px[(5 * 200 + 100) * 4], 255);
    expect(canvas.stats.dabs, greaterThan(10));
    expect(canvas.stats.canUndo, isTrue);

    // Every brush value crosses the C API, grain included.
    canvas.setBrush(BrushSettings.preset(BrushPreset.charcoal).copyWith(radius: 20));
    canvas.beginStroke();
    canvas.pushSamples(v);
    canvas.endStroke();
    canvas.undo();
    // Smudge drags the line; undo puts it back.
    final before = canvas.snapshot();
    canvas.setBrush(BrushSettings.preset(BrushPreset.airbrush).copyWith(radius: 12));
    canvas.beginStroke(smudge: true);
    final down = Float32List(sampleStride * 20);
    for (var i = 0; i < 20; i++) {
      down.setAll(i * sampleStride, [100, 30.0 + i * 3, 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(down);
    canvas.endStroke();
    expect(canvas.snapshot(), isNot(equals(before)));
    canvas.undo();
    expect(canvas.snapshot(), before);
    canvas.setBrushPreset(BrushPreset.ink);

    canvas.beginStroke(erase: true);
    canvas.pushSamples(v);
    canvas.endStroke();
    expect(canvas.snapshot()[(50 * 200 + 100) * 4], greaterThan(240));
    canvas.undo();
    expect(canvas.snapshot()[(50 * 200 + 100) * 4], lessThan(40));
    expect(canvas.stats.redoSteps, 1);
    expect(BrushPreset.values.map((p) => p.id), List.generate(BrushPreset.values.length, (i) => i));

    final base = canvas.layers.single.id;
    final top = canvas.addLayer();
    canvas.setLayerProps(top, opacity: 0.5, visible: true, blend: MPaintBlendMode.multiply);
    canvas.snapshot(); // waits for the queue
    expect(canvas.layers.map((l) => l.id), [base, top]);
    expect(canvas.layers.last.blend, MPaintBlendMode.multiply);
    expect(canvas.layers.last.opacity, 0.5);
    // Clipping and alpha lock keep the other settings, and opacity
    // changes keep them.
    canvas.setLayerFlags(top, clipped: true, alphaLocked: true);
    canvas.snapshot();
    expect(canvas.layers.last.clipped, isTrue);
    expect(canvas.layers.last.alphaLocked, isTrue);
    expect(canvas.layers.last.blend, MPaintBlendMode.multiply);
    canvas.setLayerProps(top, opacity: 0.4, visible: true, blend: MPaintBlendMode.multiply);
    canvas.snapshot();
    expect(canvas.layers.last.clipped, isTrue);
    canvas.undo();
    canvas.undo();
    canvas.snapshot();
    expect(canvas.layers.last.clipped, isFalse);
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

  test('saves and opens drawings', () async {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 300, height: 120, background: const Color(0xFFEEDDCC));
    canvas.setBrushPreset(BrushPreset.ink);
    canvas.beginStroke();
    final v = Float32List(sampleStride * 40);
    for (var i = 0; i < 40; i++) {
      v.setAll(i * sampleStride, [20.0 + i * 6, 60, 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(v);
    canvas.endStroke();
    final top = canvas.addLayer();
    canvas.renameLayer(top, 'Ink ✍️');
    final picture = canvas.snapshot();
    expect(canvas.appNotes, '');
    final notes = '{"comps":[{"name":"Line art","shown":[1]}],"हिंदी":"${'x' * 400}"}';
    canvas.appNotes = notes;
    expect(canvas.appNotes, notes);
    final dir = Directory.systemTemp.createTempSync('mpaint_dart');
    try {
      final path = '${dir.path}/drawing.mpaint';
      await canvas.save(path);
      final opened = await engine.openCanvas(path);
      expect(opened.appNotes, notes);
      expect([opened.width, opened.height], [300, 120]);
      expect(opened.layers.map((l) => l.name).last, 'Ink ✍️');
      expect(opened.snapshot(), picture);
      expect(opened.stats.canUndo, isFalse);
      opened.dispose();

      canvas.saveSync('${dir.path}/flat.png');
      final png = engine.openCanvasSync('${dir.path}/flat.png');
      expect(png.layers.length, 1);
      png.dispose();

      // Photoshop files are written with their layers and open again.
      await canvas.save('${dir.path}/layers.psd');
      expect(File('${dir.path}/layers.psd').readAsBytesSync().take(4), '8BPS'.codeUnits);
      final psd = await engine.openCanvas('${dir.path}/layers.psd');
      expect(psd.layers.map((l) => l.name).last, 'Ink ✍️');
      psd.dispose();
      await expectLater(canvas.save('${dir.path}/x.webp'), throwsA(isA<MPaintException>()));
      await expectLater(engine.openCanvas('${dir.path}/missing.ora'), throwsA(isA<MPaintException>()));
      // Dispose while a save runs: the save still finishes.
      final pending = canvas.save('${dir.path}/late.ora');
      canvas.dispose();
      await pending;
      expect(File('${dir.path}/late.ora').existsSync(), isTrue);
    } finally {
      dir.deleteSync(recursive: true);
      engine.dispose();
    }
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('filters, gradients, pictures and the magic wand', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 100, height: 100);
    final red = Uint8List(40 * 40 * 4);
    for (var i = 0; i < red.length; i += 4) {
      red.setAll(i, [255, 0, 0, 255]);
    }
    canvas.pasteRgba(red, 40, 40, at: const Offset(30, 30));
    expect(canvas.pickColor(const Offset(50, 50))!.toARGB32(), 0xFFFF0000);
    canvas.applyFilter(MPaintFilter.invert);
    expect(canvas.pickColor(const Offset(50, 50))!.toARGB32(), 0xFF00FFFF);
    canvas.applyFilter(MPaintFilter.hueSaturation(saturation: -1));
    final grey = canvas.pickColor(const Offset(50, 50))!;
    expect(grey.r, closeTo(grey.g, 0.01));
    canvas.undo();
    canvas.undo();
    expect(canvas.pickColor(const Offset(50, 50))!.toARGB32(), 0xFFFF0000);
    canvas.selectWand(const Offset(50, 50), tolerance: 10);
    canvas.snapshot();
    expect(canvas.selectionBounds, const Rect.fromLTRB(30, 30, 70, 70));
    final outlines = canvas.selectionOutlines();
    expect(outlines, hasLength(1));
    expect(outlines.first.length, inInclusiveRange(4, 12));
    canvas.featherSelection(3);
    canvas.deselect();
    expect(canvas.selectionOutlines(), isEmpty);
    canvas.fillGradient(
      Offset.zero,
      const Offset(100, 0),
      const Color(0xFF000000),
      const Color(0xFFFFFFFF),
      layer: canvas.addLayer(),
    );
    expect(canvas.pickColor(const Offset(2, 2))!.r, lessThan(0.1));
    expect(canvas.pickColor(const Offset(98, 2))!.r, greaterThan(0.9));
    expect(() => canvas.pasteRgba(Uint8List(3), 2, 2), throwsArgumentError);
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('effect filters and pattern fill', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 64, height: 64);
    final layer = canvas.addLayer();
    canvas.applyFilter(MPaintFilter.pattern(MPaintPattern.checks, 16, const Color(0xFF0000FF)), layer: layer);
    expect(canvas.pickColor(const Offset(4, 4))!.toARGB32(), 0xFF0000FF);
    expect(canvas.pickColor(const Offset(20, 4))!.toARGB32(), isNot(0xFF0000FF));
    canvas.applyFilter(MPaintFilter.pixelate(32), layer: layer);
    final a = canvas.pickColor(const Offset(2, 2))!, b = canvas.pickColor(const Offset(30, 30))!;
    expect(a.toARGB32(), b.toARGB32());
    for (final f in [
      MPaintFilter.halftone(6),
      MPaintFilter.glitch(4),
      MPaintFilter.bloom(4),
      MPaintFilter.posterize(3),
      MPaintFilter.wetEdges(4, 0.8),
      MPaintFilter.thickPaint(1.5),
    ]) {
      canvas.applyFilter(f, layer: layer);
    }
    canvas.snapshot();
    expect(canvas.stats.undoSteps, greaterThanOrEqualTo(8));
    for (var i = 0; i < 8; i++) {
      canvas.undo();
    }
    canvas.snapshot();
    expect(canvas.pickColor(const Offset(4, 4))!.toARGB32(), 0xFFFFFFFF);
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('animation frames and export', () async {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 64, height: 64);
    final second = canvas.addLayer();
    final black = Uint8List(16 * 16 * 4);
    for (var i = 0; i < black.length; i += 4) {
      black.setAll(i, [0, 0, 0, 255]);
    }
    final first = canvas.layers.first.id;
    canvas.pasteRgba(black, 16, 16, at: const Offset(4, 4), layer: first);
    canvas.pasteRgba(black, 16, 16, at: const Offset(40, 40), layer: second);
    canvas.setFrames([MPaintFrameShow(first, opacity: 0.4, tint: const Color(0xFFFF0000)), MPaintFrameShow(second)]);
    expect(canvas.pickColor(const Offset(48, 48))!.toARGB32(), 0xFF000000);
    final onion = canvas.pickColor(const Offset(10, 10))!;
    expect(onion.r, greaterThan(0.9));
    expect(onion.g, lessThan(0.8));
    canvas.setFrames([MPaintFrameShow(second)]);
    expect(canvas.pickColor(const Offset(10, 10))!.toARGB32(), 0xFFFFFFFF);
    canvas.setFrames(null);
    expect(canvas.pickColor(const Offset(10, 10))!.toARGB32(), 0xFF000000);
    final dir = Directory.systemTemp.createTempSync('mpaint-anim');
    expect(await canvas.exportAnimation('${dir.path}/a.gif', [first, second], fps: 4), 1);
    expect(File('${dir.path}/a.gif').lengthSync(), greaterThan(50));
    expect(await canvas.exportAnimation('${dir.path}/frames', [first, second]), 2);
    for (final name in ['a.png', 'a.zip', 'a.pdf']) {
      expect(await canvas.exportAnimation('${dir.path}/$name', [first, second]), 1, reason: name);
    }
    expect(File('${dir.path}/a.pdf').readAsStringSync(encoding: latin1), contains('/Count 2'));
    for (final name in ['print.tif', 'print.pdf']) {
      await canvas.save('${dir.path}/$name');
      expect(File('${dir.path}/$name').lengthSync(), greaterThan(100), reason: name);
    }
    await expectLater(canvas.exportAnimation('${dir.path}/b.gif', [12345]), throwsA(isA<MPaintException>()));
    dir.deleteSync(recursive: true);
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('exports SVG and PDF with sharp lines', () async {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 200, height: 120, background: const Color(0xFFFFFFFF));
    final layer = canvas.layers.first.id;
    expect(canvas.setStrokeLayer(layer, true), isTrue);
    canvas.setBrush(BrushSettings.preset(BrushPreset.ink).copyWith(radius: 4));
    canvas.beginStroke(layer: layer);
    canvas.pushSamples(
      Float32List.fromList([
        for (var i = 0; i < 20; i++) ...[20.0 + i * 8, 60, 1, 0, 0, i * 8.0, 0],
      ]),
    );
    canvas.endStroke();
    final dir = Directory.systemTemp.createTempSync('vec');
    await canvas.exportVector('${dir.path}/a.svg');
    await canvas.exportVector('${dir.path}/a.pdf', transparent: true);
    expect(File('${dir.path}/a.svg').readAsStringSync(), contains('<path fill='));
    expect(File('${dir.path}/a.pdf').readAsBytesSync().sublist(0, 4), [0x25, 0x50, 0x44, 0x46]);
    await expectLater(canvas.exportVector('${dir.path}/a.png'), throwsA(isA<MPaintException>()));
    dir.deleteSync(recursive: true);
    canvas.dispose();
    engine.dispose();
  });

  test('print colour: built-in press profile, ink amounts and CMYK TIFFs', () async {
    final printer = await MPaintPrinter.load();
    expect(printer.builtIn, isTrue);
    expect(printer.name, isNotEmpty);
    final green = printer.inkOf(0x00FF00), dull = printer.inkOf(0x786E64);
    expect(green.outside, isTrue);
    expect(dull.outside, isFalse);
    expect(printer.inkOf(0xFFFFFF).toString(), 'C 0 M 0 Y 0 K 0');
    final px = Uint8List.fromList([0, 255, 0, 255, 120, 110, 100, 255]);
    final look = await printer.proof(px);
    expect(look.outside, [255, 0]);
    expect(look.outsideShare, closeTo(0.5, 1e-6));
    final tiff = await printer.cmykTiff(px, 2, 1);
    expect(tiff.sublist(0, 4), [0x49, 0x49, 0x2A, 0]);
    printer.dispose();
    await expectLater(MPaintPrinter.load(Uint8List.fromList([1, 2, 3])), throwsA(isA<MPaintException>()));
  });

  test('warp with pins and a mesh, and a pixel-art brush', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 120, height: 120);
    final layer = canvas.layers.first.id;
    final blue = Uint8List(20 * 20 * 4);
    for (var i = 0; i < blue.length; i += 4) {
      blue.setAll(i, [0, 0, 255, 255]);
    }
    canvas.pasteRgba(blue, 20, 20, at: const Offset(20, 50), layer: layer);
    expect(canvas.liquifyBegin(layer), isTrue);
    // One pin on the square dragged 50 to the right takes it along.
    expect(canvas.liquifyPins([const Offset(30, 60)], [const Offset(80, 60)]), isTrue);
    canvas.liquifyEnd(keep: true);
    expect(canvas.pickColor(const Offset(80, 60))!.toARGB32(), 0xFF0000FF);
    expect(canvas.pickColor(const Offset(30, 60))!.toARGB32(), 0xFFFFFFFF);
    canvas.undo();
    expect(canvas.pickColor(const Offset(30, 60))!.toARGB32(), 0xFF0000FF);
    // A mesh whose points all move 30 down moves the square down.
    expect(canvas.liquifyBegin(layer), isTrue);
    final pts = [
      for (var r = 0; r < 3; r++)
        for (var c = 0; c < 3; c++) Offset(c * 60.0, r * 60.0 + 30),
    ];
    expect(canvas.liquifyMesh(const Rect.fromLTWH(0, 0, 120, 120), 3, 3, pts), isTrue);
    expect(canvas.liquifyMesh(const Rect.fromLTWH(0, 0, 120, 120), 3, 3, pts.sublist(1)), isFalse);
    canvas.liquifyEnd(keep: true);
    expect(canvas.pickColor(const Offset(30, 90))!.toARGB32(), 0xFF0000FF);
    canvas.undo();

    // A pixel-art brush paints whole pixels with no soft edge.
    canvas.setBrush(BrushSettings.preset(BrushPreset.technicalPen).copyWith(radius: 0.5, smoothing: 0, pixel: true));
    canvas.beginStroke(layer: layer);
    canvas.pushSamples(
      Float32List.fromList([
        for (var i = 0; i < 30; i++) ...[60.0 + i * 1.3, 10.0 + i * 0.7, 1, 0, 0, i * 4.0, 0],
      ]),
    );
    canvas.endStroke();
    final px = canvas.snapshot();
    var grey = 0, ink = 0;
    for (var i = 0; i < px.length; i += 4) {
      final v = px[i + 1];
      if (v < 10) ink++;
      if (v >= 10 && v < 245 && px[i + 2] < 250) grey++;
    }
    expect(ink, greaterThan(25));
    expect(grey, 0);
    canvas.dispose();
    engine.dispose();
  });

  test('liquify and ruler guides', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 120, height: 120);
    final layer = canvas.layers.first.id;
    final blue = Uint8List(40 * 40 * 4);
    for (var i = 0; i < blue.length; i += 4) {
      blue.setAll(i, [0, 0, 255, 255]);
    }
    canvas.pasteRgba(blue, 40, 40, at: const Offset(40, 40), layer: layer);
    expect(canvas.liquifyBegin(99999), isFalse);
    expect(canvas.liquifyBegin(layer), isTrue);
    for (var i = 0; i < 6; i++) {
      canvas.liquify(Offset(70.0 + i * 4, 60), const Offset(4, 0), radius: 30, strength: 1);
    }
    canvas.liquifyEnd(keep: true);
    expect(canvas.pickColor(const Offset(86, 60))!.toARGB32(), 0xFF0000FF);
    canvas.undo();
    expect(canvas.pickColor(const Offset(86, 60))!.toARGB32(), 0xFFFFFFFF);

    // A ruler pulls a stroke started next to it onto it.
    canvas.setBrush(BrushSettings.preset(BrushPreset.technicalPen).copyWith(smoothing: 0));
    canvas.guides = const MPaintGuides(
      MPaintGuideKind.ruler,
      left: Offset(0, 100),
      right: Offset(120, 100),
      assist: true,
    );
    canvas.beginStroke();
    final v = Float32List(sampleStride * 20);
    for (var i = 0; i < 20; i++) {
      v.setAll(i * sampleStride, [10.0 + i * 5, 108, 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(v);
    canvas.endStroke();
    expect(canvas.pickColor(const Offset(60, 100))!.toARGB32() & 0xFF, lessThan(80));
    expect(canvas.pickColor(const Offset(60, 108))!.toARGB32(), 0xFFFFFFFF);
    // An ellipse ruler pulls a stroke round it.
    canvas.undo();
    canvas.guides = const MPaintGuides(
      MPaintGuideKind.ellipse,
      left: Offset(60, 60),
      right: Offset(100, 60),
      third: Offset(60, 40),
      assist: true,
    );
    expect(canvas.guides.ellipse.ry, closeTo(20, 1e-9));
    canvas.beginStroke();
    final e = Float32List(sampleStride * 16);
    for (var i = 0; i < 16; i++) {
      final t = i * 0.08;
      e.setAll(i * sampleStride, [60 + 44 * math.cos(t), 60 + 17 * math.sin(t), 1, 0, 0, i * 4.0, 0]);
    }
    canvas.pushSamples(e);
    canvas.endStroke();
    expect(
      canvas.pickColor(Offset(60 + 40 * math.cos(0.6), 60 + 20 * math.sin(0.6)))!.toARGB32() & 0xFF,
      lessThan(120),
    );
    expect(canvas.pickColor(Offset(60 + 44 * math.cos(0.6), 60 + 17 * math.sin(0.6) + 4))!.toARGB32(), 0xFFFFFFFF);
    canvas.undo();
    final three = MPaintGuides.forCanvas(MPaintGuideKind.threePoint, const Size(120, 120));
    expect(three.isPerspective, isTrue);
    expect(three.lines(const Size(120, 120)), isNotEmpty);
    canvas.guides = three;
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('layer masks and groups', () {
    final engine = MPaintEngine.init();
    final canvas = engine.newCanvas(width: 64, height: 64);
    final base = canvas.layers.first.id;
    final blue = Uint8List(32 * 32 * 4);
    for (var i = 0; i < blue.length; i += 4) {
      blue.setAll(i, [0, 0, 255, 255]);
    }
    canvas.pasteRgba(blue, 32, 32, at: const Offset(16, 16), layer: base);
    final mask = canvas.addLayer();
    canvas.setLayerMaskAndGroup(mask, mask: true, group: 0);
    canvas.pasteRgba(blue, 32, 32, at: const Offset(0, 0), layer: mask);
    expect(canvas.pickColor(const Offset(20, 20))!.toARGB32(), 0xFFFFFFFF, reason: 'masked');
    expect(canvas.layers.last.mask, isTrue);
    expect(canvas.pickColor(const Offset(40, 40))!.toARGB32(), 0xFF0000FF);
    canvas.undo(); // the mask's paint
    canvas.undo(); // the mask setting
    canvas.pickColor(Offset.zero);
    expect(canvas.layers.last.mask, isFalse);

    canvas.setLayerMaskAndGroup(base, mask: false, group: 5);
    canvas.setGroups(const [MPaintGroup(id: 5, name: 'Sky ☁️', visible: false)]);
    expect(canvas.groups, const [MPaintGroup(id: 5, name: 'Sky ☁️', visible: false)]);
    expect(canvas.pickColor(const Offset(40, 40))!.toARGB32(), 0xFFFFFFFF, reason: 'group hidden');
    expect(canvas.layers.first.group, 5);
    canvas.setGroups(const []);
    expect(canvas.groups, isEmpty);
    expect(canvas.pickColor(const Offset(40, 40))!.toARGB32(), 0xFF0000FF);
    canvas.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('clone copies paint from the source, and wrap brings strokes round', () {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 200, height: 200);
    Float32List line(double x0, double y, int n) {
      final v = Float32List(sampleStride * n);
      for (var i = 0; i < n; i++) {
        v.setAll(i * sampleStride, [x0 + i * 2.0, y, 1, 0, 0, i * 4.0, 0]);
      }
      return v;
    }

    c.setBrush(BrushSettings.preset(BrushPreset.ink).copyWith(radius: 12, hardness: 1));
    c.color = const Color(0xFFFF0000);
    c.beginStroke();
    c.pushSamples(line(40, 40, 20));
    c.endStroke();
    c.beginStroke(cloneFrom: const Offset(0, 100));
    c.pushSamples(line(40, 140, 20));
    c.endStroke();
    var px = c.snapshot();
    expect(px[(140 * 200 + 60) * 4], greaterThan(200));
    expect(px[(140 * 200 + 60) * 4 + 1], lessThan(80));
    c.undo();
    c.wrap = true;
    expect(c.wrap, isTrue);
    c.color = const Color(0xFF000000);
    c.beginStroke();
    c.pushSamples(line(190, 150, 6));
    c.endStroke();
    px = c.snapshot();
    expect(px[(150 * 200 + 3) * 4], lessThan(60));
    c.dispose();
  });

  test('stroke layers keep strokes to edit later', () {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 200, height: 200, background: const Color(0xFFFFFFFF));
    final layer = c.addLayer();
    expect(c.setStrokeLayer(layer, true), isTrue);
    expect(c.layers.last.strokes, isTrue);
    c.setBrushPreset(BrushPreset.ink);
    c.color = const Color(0xFF000000);
    void line(double y) {
      c.beginStroke(layer: layer);
      final v = Float32List(sampleStride * 30);
      for (var i = 0; i < 30; i++) {
        v.setAll(i * sampleStride, [20.0 + i * 5, y, 1, 0, 0, i * 4.0, 0]);
      }
      c.pushSamples(v);
      c.endStroke();
    }

    line(50);
    line(120);
    final outlines = c.strokeOutlines(layer);
    expect(outlines.length, 2);
    expect(outlines.first.points.length, greaterThan(5));
    expect(outlines.first.bounds.contains(const Offset(80, 50)), isTrue);
    expect(c.strokeAt(layer, const Offset(80, 121)), 1);
    expect(c.strokeAt(layer, const Offset(80, 90)), isNull);
    expect(c.strokesInLasso(layer, const [Offset(0, 100), Offset(200, 100), Offset(200, 140), Offset(0, 140)]), [1]);
    c.editStrokes(layer, MPaintStrokeEdit.recolor([1], const Color(0xFFFF0000)));
    c.editStrokes(layer, MPaintStrokeEdit.move([0], const Offset(0, 100)));
    var px = c.snapshot();
    int r(int x, int y) => px[(y * 200 + x) * 4];
    int g(int x, int y) => px[(y * 200 + x) * 4 + 1];
    expect(g(80, 120), lessThan(60), reason: 'red line');
    expect(r(80, 120), greaterThan(200));
    expect(g(80, 50), 255, reason: 'moved away');
    expect(g(80, 150), lessThan(60), reason: 'moved here');
    c.undo();
    px = c.snapshot();
    expect(g(80, 50), lessThan(60));
    expect(c.setStrokeLayer(layer, false), isTrue);
    expect(c.strokeOutlines(layer), isEmpty);
    c.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('wet paint shows at once and is kept as one step when dry', () async {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 200, height: 120, background: const Color(0xFFFFFFFF));
    c.setBrushPreset(BrushPreset.watercolour);
    c.color = const Color(0xFF2040C0);
    final steps = c.stats.undoSteps;
    c.beginStroke(wet: 0.9);
    final v = Float32List(sampleStride * 30);
    for (var i = 0; i < 30; i++) {
      v.setAll(i * sampleStride, [30.0 + i * 5, 60, 1, 0, 0, i * 4.0, 0]);
    }
    c.pushSamples(v);
    c.endStroke();
    await Future<void>.delayed(const Duration(milliseconds: 150));
    var px = c.snapshot();
    expect(px[(60 * 200 + 100) * 4], lessThan(250), reason: 'shows while wet');
    for (var i = 0; i < 150 && c.stats.undoSteps == steps; i++) {
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    expect(c.stats.undoSteps, steps + 1);
    c.undo();
    px = c.snapshot();
    expect(px[(60 * 200 + 100) * 4], 255);
    c.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('a fill can close gaps, colour range selects a colour anywhere, layers export', () async {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 120, height: 80, background: const Color(0xFFFFFFFF));
    final top = c.addLayer();
    c.setBrushPreset(BrushPreset.technicalPen);
    c.color = const Color(0xFF000000);
    // A box with a small gap in its right side.
    void line(List<Offset> pts) {
      c.beginStroke(layer: 1);
      final v = Float32List(sampleStride * pts.length);
      for (var i = 0; i < pts.length; i++) {
        v.setAll(i * sampleStride, [pts[i].dx, pts[i].dy, 1, 0, 0, i * 4.0, 0]);
      }
      c.pushSamples(v);
      c.endStroke();
    }

    List<Offset> seg(Offset a, Offset b) => [for (var t = 0; t <= 20; t++) Offset.lerp(a, b, t / 20)!];
    line([
      ...seg(const Offset(60, 37), const Offset(60, 10)),
      ...seg(const Offset(60, 10), const Offset(10, 10)),
      ...seg(const Offset(10, 10), const Offset(10, 70)),
      ...seg(const Offset(10, 70), const Offset(60, 70)),
      ...seg(const Offset(60, 70), const Offset(60, 43)),
    ]);
    c.color = const Color(0xFFFF0000);
    c.fillGap = 10;
    expect(c.fillGap, 10);
    c.fill(const Offset(35, 40), layer: top);
    var px = c.snapshot();
    int g(int x, int y) => px[(y * 120 + x) * 4 + 1];
    expect(g(35, 40), lessThan(30), reason: 'filled inside');
    expect(g(100, 40), 255, reason: 'not outside, though the box has a gap');
    c.selectColorRange(const Offset(35, 40));
    expect(c.selectionOutlines(), isNotEmpty);
    final out = '${Directory.systemTemp.createTempSync('mp-layers').path}/layers.zip';
    await c.exportLayers(out);
    final zip = File(out).readAsBytesSync();
    expect(zip.sublist(0, 2), [0x50, 0x4B], reason: 'a zip');
    expect(String.fromCharCodes(zip).contains('.png'), isTrue);
    c.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('a picture tip paints its own shape, and brush files import', () async {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 200, height: 120, background: const Color(0xFFFFFFFF));
    // A hollow square tip: paint at the edges only.
    const n = 32;
    final a = Uint8List(n * n);
    for (var y = 0; y < n; y++) {
      for (var x = 0; x < n; x++) {
        a[y * n + x] = (x < 4 || y < 4 || x >= n - 4 || y >= n - 4) ? 255 : 0;
      }
    }
    final tip = MPaintBrushTip(n, n, a);
    c.setBrushPreset(BrushPreset.ink);
    c.setBrush(BrushSettings.preset(BrushPreset.ink).copyWith(radius: 40, smoothing: 0));
    c.setBrushTip(tip);
    expect(c.brushTip, tip);
    c.color = const Color(0xFF000000);
    c.beginStroke(layer: 1);
    c.pushSamples(Float32List.fromList([100, 60, 1, 0, 0, 0, 0]));
    c.endStroke();
    final px = c.snapshot();
    int r(int x, int y) => px[(y * 200 + x) * 4];
    expect(r(100, 60), greaterThan(200), reason: 'the middle of a hollow tip stays empty');
    expect(r(100 - 26, 60), lessThan(120), reason: 'its edge paints');
    expect(MPaintBrushTip.fromJson(tip.toJson()), tip);
    // Back to round: the middle paints.
    c.setBrushTip(null);
    c.beginStroke(layer: 1);
    c.pushSamples(Float32List.fromList([40, 60, 1, 0, 0, 0, 0]));
    c.endStroke();
    expect(c.snapshot()[(60 * 200 + 40) * 4], lessThan(60));
    // A black dot on white, as a PNG, becomes a tip.
    final png = await _pngOf(20, 20);
    final brushes = await MPaintBrushImport.read(png);
    expect(brushes.single.tip.width, inInclusiveRange(1, 20));
    await expectLater(MPaintBrushImport.read(Uint8List.fromList([1, 2, 3])), throwsA(isA<MPaintException>()));
    c.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('an adjustment layer turns red green, can change and goes away', () {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 100, height: 60, background: const Color(0xFFFFFFFF));
    c.setBrushPreset(BrushPreset.ink);
    c.setBrush(BrushSettings.preset(BrushPreset.ink).copyWith(radius: 20));
    c.color = const Color(0xFFFF0000);
    c.beginStroke(layer: 1);
    c.pushSamples(Float32List.fromList([50, 30, 1, 0, 0, 0, 0]));
    c.endStroke();
    final adj = c.addAdjustmentLayer(MPaintAdjustment.hueSaturation(hue: 120));
    int g() => c.snapshot()[(30 * 100 + 50) * 4 + 1];
    expect(g(), greaterThan(200));
    expect(c.layers.firstWhere((l) => l.id == adj).adjust, isTrue);
    expect(c.adjustment(adj), MPaintAdjustment.hueSaturation(hue: 120));
    expect(c.adjustment(1), isNull);
    c.setAdjustment(adj, MPaintAdjustment.curves(const [Offset(0, 0), Offset(1, 0.5)]));
    expect(c.adjustment(adj)!.points.last, const Offset(1, 0.5));
    c.setAdjustment(adj, null);
    expect(g(), lessThan(60));
    c.dispose();
    engine.dispose();
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);

  test('an edit listener hears strokes, fills, layers and undo', () {
    final engine = MPaintEngine.init();
    final c = engine.newCanvas(width: 64, height: 64);
    addTearDown(() {
      c.dispose();
      engine.dispose();
    });
    final heard = <String>[];
    c.editListener = _Recorder(heard);
    c.color = const Color(0xFF112233);
    final l = c.addLayer();
    c.beginStroke(layer: l);
    c.pushSamples(Float32List.fromList([10, 10, 1, 0, 0, 0, 0, 30, 30, 1, 0, 0, 8, 0]));
    c.endStroke();
    c.fill(const Offset(50, 50), layer: l);
    c.undo();
    c.redo();
    c.cancelStroke(); // Nothing under way: not heard.
    expect(heard, ['color', 'layer', 'begin $l', 'samples 14', 'end', 'fill', 'undo', 'redo']);
  }, skip: lib == null ? 'set MPAINT_FFI_LIB to run' : false);
}

Future<Uint8List> _pngOf(int w, int h) async {
  final rec = ui.PictureRecorder();
  final canvas = ui.Canvas(rec);
  canvas.drawRect(ui.Rect.fromLTWH(0, 0, w.toDouble(), h.toDouble()), ui.Paint()..color = const Color(0xFFFFFFFF));
  canvas.drawCircle(ui.Offset(w / 2, h / 2), w / 4, ui.Paint()..color = const Color(0xFF000000));
  final img = await rec.endRecording().toImage(w, h);
  final data = await img.toByteData(format: ui.ImageByteFormat.png);
  return data!.buffer.asUint8List();
}

class _Recorder extends MPaintEditListener {
  _Recorder(this.heard);
  final List<String> heard;
  @override
  void colorChanged(Color color) => heard.add('color');
  @override
  void layerAdded(int index, int id) => heard.add('layer');
  @override
  void strokeBegan({required int layer, required bool erase, required bool smudge, Offset? cloneFrom, double? wet}) =>
      heard.add('begin $layer');
  @override
  void samplesPushed(Float32List values) => heard.add('samples ${values.length}');
  @override
  void strokeEnded({required bool cancelled}) => heard.add(cancelled ? 'cancel' : 'end');
  @override
  void filled(Offset at, {required int layer, required int tolerance, required bool allLayers}) => heard.add('fill');
  @override
  void undone() => heard.add('undo');
  @override
  void redone() => heard.add('redo');
}
