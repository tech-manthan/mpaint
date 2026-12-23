# Changelog

MPaint follows semantic versioning. Until 1.0, minor versions may change the
API; every change is listed here.

## Unreleased

- mpaint-core: pen samples, pulled-string smoothing, round brush with pressure
  curves, evenly spaced dabs, 256 px tiles, view transform, blend mode numbers.
- mpaint-cpu: tiled CPU reference renderer.
- mpaint-gpu: wgpu renderer with tiled layers, a half-float stroke buffer and a
  display pass with zoom and rotation; tested against the CPU renderer.
- mpaint: engine, canvas and render thread with a command queue.
- mpaint-ffi: C API, Android Surface and iOS IOSurface targets.
- mpaint-format: `.mpaint` project file (zip of LZ4 tiles and a JSON
  manifest), OpenRaster read and write, PNG and JPEG export, with checks
  against damaged files.
- mpaint: `Canvas::save`, `Engine::open`, `Canvas::document`, layer names.
- mpaint-ffi: C API version 6 adds open, save, canvas size and layer names.
- Flutter package `mpaint`: canvas widget with pen pressure, palm rejection and
  two-finger move, zoom and rotate; demo app.
