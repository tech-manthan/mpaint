# mpaint

A GPU painting engine for Flutter: pressure brushes and tiled layers drawn by
MPaint's Rust engine straight into a Flutter texture, with no per-frame copy.

> MPaint is a separate project from MyPaint and is not affiliated with it.

**Status: early test build. Not yet tested on real devices.**

```dart
final engine = MPaintEngine.init();
final canvas = engine.newCanvas(width: 2048, height: 2048);
canvas.setBrushPreset(BrushPreset.pencil);
canvas.color = const Color(0xFF202020);

MPaintCanvasView(canvas: canvas, penOnly: false)
```

One pointer paints; two fingers move, zoom and rotate. Once a stylus is seen,
fingers stop painting (palm rejection).

Platforms: Android 8 (API 26) and later, iOS 15 and later. The native library
is built by `tool/build_android.sh` and `tool/build_ios.sh` in the MPaint
repository.
