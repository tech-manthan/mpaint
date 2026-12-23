# mpaint

A GPU painting engine for Flutter: pressure brushes and tiled layers drawn by
MPaint's Rust engine straight into a Flutter texture, with no per-frame copy.

> MPaint is a separate project from MyPaint and is not affiliated with it.

**Status: early (0.1 in progress). Built for Android, iOS, macOS, Windows
and Linux; only run so far on the Android emulator and Linux with a software
GPU, not on real devices.**

```dart
final engine = MPaintEngine.init();
final canvas = engine.newCanvas(width: 2048, height: 2048);
canvas.setBrushPreset(BrushPreset.pencil);
canvas.color = const Color(0xFF202020);

MPaintCanvasView(canvas: canvas, penOnly: false)
```

One pointer paints; two fingers move, zoom and rotate. Once a stylus is seen,
fingers stop painting (palm rejection).

It also has 40 brush presets, layers with blend modes, clipping and alpha
lock, fill, lasso selection, symmetry, guides, QuickShape, undo, timelapse
video, and saving as `.mpaint`, OpenRaster, Photoshop, PNG and JPEG. See
`docs/GUIDE.md` in the MPaint repository.

Platforms: Android 8 (API 26) and later, iOS 15 and later, macOS 11 and
later, Windows and Linux. The native library is built by the scripts in the
MPaint repository's `tool/` folder (`build_android.sh`, `build_ios.sh`,
`build_macos.sh`, `build_windows.sh`, `build_linux.sh`).
