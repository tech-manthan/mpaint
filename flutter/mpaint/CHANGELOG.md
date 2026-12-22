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
- Flutter package `mpaint`: canvas widget with pen pressure, palm rejection and
  two-finger move, zoom and rotate; demo app.
