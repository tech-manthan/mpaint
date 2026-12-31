use std::ffi::{c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

use mpaint::{
    BlendMode, Brush, BrushPreset, Canvas, CanvasSpec, Color, Edit, Engine, EngineConfig, Filter,
    FrameShow, Gradient, GradientKind, GuideKind, Guides, LayerProps, PenSample, Picture, Point,
    PressureCurve, SelectMode, Tip, VectorEdit, ViewTransform, vector,
};

static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

pub(crate) fn set_error(msg: impl Into<String>) {
    let msg = msg.into();
    log::error!("mpaint: {msg}");
    if let Ok(mut e) = LAST_ERROR.lock() {
        *e = msg;
    }
}

/// Runs `f`, turning a panic into `fallback` so it never unwinds into C.
pub(crate) fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => {
            set_error("internal error (panic caught at the FFI boundary)");
            fallback
        }
    }
}

/// An engine handle.
pub struct MpEngine {
    pub(crate) engine: Engine,
}

/// A canvas handle, with whatever the platform attached to it.
pub struct MpCanvas {
    pub(crate) canvas: Canvas,
    #[cfg_attr(
        not(any(target_os = "android", target_vendor = "apple")),
        allow(dead_code)
    )]
    pub(crate) engine: Engine,
    #[cfg(target_os = "android")]
    pub(crate) window: Mutex<Option<crate::android::NativeWindow>>,
}

/// Engine and canvas counters, filled by `mpaint_canvas_stats`.
#[repr(C)]
#[derive(Default)]
pub struct MpStats {
    pub frames: u64,
    pub dabs: u64,
    pub gpu_bytes: u64,
    pub input_to_frame_ms: f32,
    pub input_to_frame_max_ms: f32,
    pub frame_ms: f32,
    pub layer_tiles: u32,
    pub undo_steps: u32,
    pub redo_steps: u32,
    pub layers_revision: u64,
    pub wait_ms: f32,
    /// Timelapse frames on disk; 0 when not recording (API 20).
    pub timelapse_frames: u32,
}

/// One layer, filled by `mpaint_canvas_layer_at`.
#[repr(C)]
#[derive(Default)]
pub struct MpLayer {
    pub id: u64,
    pub opacity: f32,
    pub blend: u32,
    pub tiles: u32,
    pub visible: bool,
    /// A clipping mask on the layer below (API 18).
    pub clipped: bool,
    /// Strokes keep its see-through parts see-through (API 18).
    pub alpha_locked: bool,
    /// A layer mask on the layer below (API 25); `visible` turns it on.
    pub mask: bool,
    /// Its group; 0 is none (API 25).
    pub group: u32,
}

/// One layer group (API 25), filled by `mpaint_canvas_group_at`.
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct MpGroup {
    pub id: u32,
    pub opacity: f32,
    pub visible: bool,
    pub collapsed: bool,
}

pub(crate) unsafe fn canvas_ref<'a>(c: *const MpCanvas) -> Option<&'a MpCanvas> {
    // SAFETY: the caller passes a pointer from mpaint_canvas_new that has not
    // been freed, or null.
    unsafe { c.as_ref() }
}

fn copy_str(s: &str, buf: *mut c_char, len: usize) -> usize {
    let bytes = s.as_bytes();
    if !buf.is_null() && len > 0 {
        let n = bytes.len().min(len - 1);
        // SAFETY: the caller gives a buffer of `len` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf.cast::<u8>(), n);
            *buf.add(n) = 0;
        }
    }
    bytes.len()
}

/// Copies the last error message into `buf` (NUL-terminated, cut to `len`).
/// Returns the full length of the message.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_last_error(buf: *mut c_char, len: usize) -> usize {
    guard(0, || {
        let msg = LAST_ERROR.lock().map(|e| e.clone()).unwrap_or_default();
        copy_str(&msg, buf, len)
    })
}

/// Version of the C API. Bumped when a function changes.
#[unsafe(no_mangle)]
pub extern "C" fn mpaint_api_version() -> u32 {
    33
}

/// Opens the GPU. Returns null on failure (see `mpaint_last_error`).
#[unsafe(no_mangle)]
pub extern "C" fn mpaint_engine_new() -> *mut MpEngine {
    guard(std::ptr::null_mut(), || {
        #[cfg(target_os = "android")]
        crate::android::init_logging();
        match Engine::new(EngineConfig::default()) {
            Ok(engine) => Box::into_raw(Box::new(MpEngine { engine })),
            Err(e) => {
                set_error(e.to_string());
                std::ptr::null_mut()
            }
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_engine_free(engine: *mut MpEngine) {
    guard((), || {
        if !engine.is_null() {
            // SAFETY: from mpaint_engine_new, freed once.
            drop(unsafe { Box::from_raw(engine) });
        }
    })
}

/// Name of the GPU in use. Returns the full length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_engine_adapter_name(
    engine: *const MpEngine,
    buf: *mut c_char,
    len: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_engine_new or null.
        let Some(e) = (unsafe { engine.as_ref() }) else {
            return 0;
        };
        copy_str(&e.engine.adapter_name(), buf, len)
    })
}

/// Creates a canvas with one empty layer. `background` is 0xAARRGGBB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_new(
    engine: *const MpEngine,
    width: u32,
    height: u32,
    background: u32,
) -> *mut MpCanvas {
    guard(std::ptr::null_mut(), || {
        // SAFETY: pointer from mpaint_engine_new or null.
        let Some(e) = (unsafe { engine.as_ref() }) else {
            set_error("no engine");
            return std::ptr::null_mut();
        };
        let spec = CanvasSpec::new(width, height).background(Color::from_argb32(background));
        wrap_canvas(e, e.engine.new_canvas(spec))
    })
}

fn wrap_canvas(e: &MpEngine, made: Result<Canvas, mpaint::Error>) -> *mut MpCanvas {
    match made {
        Ok(canvas) => Box::into_raw(Box::new(MpCanvas {
            canvas,
            engine: e.engine.clone(),
            #[cfg(target_os = "android")]
            window: Mutex::new(None),
        })),
        Err(err) => {
            set_error(err.to_string());
            std::ptr::null_mut()
        }
    }
}

/// Reads `len` bytes of UTF-8 at `ptr`. None for null or bad UTF-8.
unsafe fn utf8<'a>(ptr: *const c_char, len: usize) -> Option<&'a str> {
    if ptr.is_null() || len > 1 << 20 {
        return None;
    }
    // SAFETY: the caller gives `len` readable bytes at `ptr`.
    let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
    std::str::from_utf8(bytes).ok()
}

/// Opens a drawing file (`.mpaint`, `.ora`, `.png`, `.jpg`) as a new canvas.
/// `path` is UTF-8, `len` bytes, no NUL needed. Slow for big files: call it
/// off the UI thread. Returns null on failure (see `mpaint_last_error`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_open(
    engine: *const MpEngine,
    path: *const c_char,
    len: usize,
) -> *mut MpCanvas {
    guard(std::ptr::null_mut(), || {
        // SAFETY: pointer from mpaint_engine_new or null.
        let Some(e) = (unsafe { engine.as_ref() }) else {
            set_error("no engine");
            return std::ptr::null_mut();
        };
        // SAFETY: as documented.
        let Some(path) = (unsafe { utf8(path, len) }) else {
            set_error("bad path");
            return std::ptr::null_mut();
        };
        wrap_canvas(e, e.engine.open(path))
    })
}

/// Saves the drawing by the path's extension (`.mpaint`, `.ora`, `.png`,
/// `.jpg`). With `transparent`, a PNG leaves out the background colour.
/// Blocks while tiles are read back and the file is written: call it off
/// the UI thread. Returns false on failure (see `mpaint_last_error`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_save(
    canvas: *const MpCanvas,
    path: *const c_char,
    len: usize,
    transparent: bool,
) -> bool {
    guard(false, || {
        // SAFETY: as documented.
        let (Some(c), Some(path)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(path, len) })
        else {
            set_error("no canvas or bad path");
            return false;
        };
        match c.canvas.save_with(path, transparent) {
            Ok(()) => true,
            Err(e) => {
                set_error(e.to_string());
                false
            }
        }
    })
}

/// Writes every layer as its own see-through PNG in a zip at `path`
/// (API 30). False on failure, with the reason in `mpaint_last_error`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_export_layers(
    canvas: *const MpCanvas,
    path: *const c_char,
    len: usize,
) -> bool {
    guard(false, || {
        // SAFETY: as documented.
        let (Some(c), Some(path)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(path, len) })
        else {
            set_error("no canvas or bad path");
            return false;
        };
        match c.canvas.export_layers(path) {
            Ok(()) => true,
            Err(e) => {
                set_error(e.to_string());
                false
            }
        }
    })
}

/// Writes an `.svg` or `.pdf` with sharp lines (API 32): stroke layers as
/// outlines, other layers as pictures. False on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_export_vector(
    canvas: *const MpCanvas,
    path: *const c_char,
    len: usize,
    transparent: bool,
) -> bool {
    guard(false, || {
        // SAFETY: as documented.
        let (Some(c), Some(path)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(path, len) })
        else {
            set_error("no canvas or bad path");
            return false;
        };
        match c.canvas.export_vector(path, transparent) {
            Ok(()) => true,
            Err(e) => {
                set_error(e.to_string());
                false
            }
        }
    })
}

/// Shows only `count` layers (API 23), an animation's frames: `ids`, each
/// with an opacity in `opacity` and an onion-skin tint of four floats (r,
/// g, b, amount) in `tints` (or null for none). The layers don't change.
/// Null `ids` shows the layers as they are again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_frames(
    canvas: *const MpCanvas,
    ids: *const u64,
    opacity: *const f32,
    tints: *const f32,
    count: usize,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        if ids.is_null() || count > 4096 {
            c.canvas.set_frames(None);
            return;
        }
        // SAFETY: the caller gives `count` ids, opacities and 4 * `count`
        // tint floats (when not null).
        let ids = unsafe { std::slice::from_raw_parts(ids, count) };
        let op: &[f32] = if opacity.is_null() {
            &[]
        } else {
            // SAFETY: as above.
            unsafe { std::slice::from_raw_parts(opacity, count) }
        };
        let tint: &[f32] = if tints.is_null() {
            &[]
        } else {
            // SAFETY: as above.
            unsafe { std::slice::from_raw_parts(tints, count * 4) }
        };
        let frames: Vec<(u64, FrameShow)> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let t = |k: usize| tint.get(i * 4 + k).copied().unwrap_or(0.0);
                (
                    *id,
                    FrameShow {
                        opacity: op.get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0),
                        tint: [t(0), t(1), t(2), t(3).clamp(0.0, 1.0)],
                    },
                )
            })
            .collect();
        c.canvas.set_frames(Some(&frames));
    })
}

/// Saves an animation (API 23) whose frames are the `count` layers in
/// `frames`, in play order, each shown alone over the background together
/// with the `always_count` layers in `always`, at most `max_side` pixels
/// across. A path (UTF-8, `len` bytes) ending in `.gif` gets a looping GIF
/// at `fps`; any other path is a folder that gets `frame_000000.jpg` and
/// on. Returns how many files were written, or -1 (see
/// `mpaint_last_error`). Slow: call it off the UI thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_export_animation(
    canvas: *const MpCanvas,
    path: *const c_char,
    len: usize,
    frames: *const u64,
    count: usize,
    always: *const u64,
    always_count: usize,
    fps: f32,
    max_side: u32,
) -> i32 {
    guard(-1, || {
        // SAFETY: as documented.
        let (Some(c), Some(path)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(path, len) })
        else {
            set_error("no canvas or bad path");
            return -1;
        };
        if frames.is_null() || count == 0 || count > 4096 || always_count > 4096 {
            set_error("no frames");
            return -1;
        }
        // SAFETY: the caller gives `count` ids.
        let frames = unsafe { std::slice::from_raw_parts(frames, count) };
        let always: &[u64] = if always.is_null() {
            &[]
        } else {
            // SAFETY: the caller gives `always_count` ids.
            unsafe { std::slice::from_raw_parts(always, always_count) }
        };
        match c
            .canvas
            .export_animation(path, frames, always, fps, max_side)
        {
            Ok(files) => files.len() as i32,
            Err(e) => {
                set_error(e.to_string());
                -1
            }
        }
    })
}

/// Records a timelapse into the folder `dir` (UTF-8, `len` bytes): a
/// picture of at most `max_side` pixels after each finished change, as
/// `frame_000000.jpg` and on, after any frames already there. Returns the
/// number of frames in the folder, or -1 (see `mpaint_last_error`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_start_timelapse(
    canvas: *const MpCanvas,
    dir: *const c_char,
    len: usize,
    max_side: u32,
) -> i64 {
    guard(-1, || {
        // SAFETY: as documented.
        let (Some(c), Some(dir)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(dir, len) })
        else {
            set_error("no canvas or bad folder");
            return -1;
        };
        match c.canvas.start_timelapse(dir, max_side) {
            Ok(n) => i64::from(n),
            Err(e) => {
                set_error(e.to_string());
                -1
            }
        }
    })
}

/// Stops recording once taken frames are on disk; returns the folder's
/// frame count, or -1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_stop_timelapse(canvas: *const MpCanvas) -> i64 {
    guard(-1, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return -1;
        };
        match c.canvas.stop_timelapse() {
            Ok(n) => i64::from(n),
            Err(e) => {
                set_error(e.to_string());
                -1
            }
        }
    })
}

/// Drawing guides (API 21): kind 0 off, 1 grid and 2 isometric (`a` is
/// the spacing), 3 one-point perspective (`a`, `b` the vanishing point),
/// 4 two-point (`a`, `b` left and `c`, `d` right point), in canvas pixels.
/// With `assist`, strokes run straight along the guides.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_guides(
    canvas: *const MpCanvas,
    kind: u32,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    assist: bool,
) {
    guard((), || {
        let Some(cv) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
        let size = |v: f32| {
            if v.is_finite() {
                v.clamp(4.0, 4096.0)
            } else {
                64.0
            }
        };
        let kind = match kind {
            1 => GuideKind::Grid { size: size(a) },
            2 => GuideKind::Isometric { size: size(a) },
            3 => GuideKind::OnePoint {
                vp: Point::new(fin(a), fin(b)),
            },
            4 => GuideKind::TwoPoint {
                left: Point::new(fin(a), fin(b)),
                right: Point::new(fin(c), fin(d)),
            },
            _ => GuideKind::Off,
        };
        cv.canvas.set_guides(Guides::new(kind, assist));
    })
}

/// Shows the canvas in memory (API 22), for desktops that show a pixel
/// buffer: each frame is drawn `width` by `height` through the view and
/// kept for `mpaint_canvas_copy_pixels`; the frame callback gets index 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_attach_pixels(
    canvas: *const MpCanvas,
    width: u32,
    height: u32,
) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            set_error("bad size");
            return false;
        }
        c.canvas.attach(mpaint::Target::Pixels { width, height });
        true
    })
}

/// Copies the latest in-memory frame (RGBA8, row by row) into `dst`, which
/// holds `len` bytes, and writes its size. False if there is no frame yet
/// or `dst` is too small; `width` and `height` still give the size needed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_copy_pixels(
    canvas: *const MpCanvas,
    dst: *mut u8,
    len: usize,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let (w, h) = c.canvas.pixels_size();
        // SAFETY: the caller passes writable pointers or null.
        unsafe {
            if let Some(o) = width.as_mut() {
                *o = w;
            }
            if let Some(o) = height.as_mut() {
                *o = h;
            }
        }
        if dst.is_null() || len == 0 {
            return false;
        }
        // SAFETY: the caller gives a buffer of `len` bytes.
        let buf = unsafe { std::slice::from_raw_parts_mut(dst, len) };
        c.canvas.copy_pixels(buf).is_some()
    })
}

/// The canvas size in pixels. False for a null canvas.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_size(
    canvas: *const MpCanvas,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let (w, h) = c.canvas.size();
        // SAFETY: the caller gives writable pointers or null.
        unsafe {
            if let Some(o) = width.as_mut() {
                *o = w;
            }
            if let Some(o) = height.as_mut() {
                *o = h;
            }
        }
        true
    })
}

/// Copies a layer's name (UTF-8, NUL-terminated, cut to `len`) and returns
/// its full length in bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_layer_name(
    canvas: *const MpCanvas,
    layer: u64,
    buf: *mut c_char,
    len: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        match unsafe { canvas_ref(canvas) } {
            Some(c) => copy_str(&c.canvas.layer_name(layer), buf, len),
            None => 0,
        }
    })
}

/// Renames a layer. `name` is UTF-8, `len` bytes. Not undoable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_layer_name(
    canvas: *const MpCanvas,
    layer: u64,
    name: *const c_char,
    len: usize,
) {
    guard((), || {
        // SAFETY: as documented.
        if let (Some(c), Some(name)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(name, len) }) {
            c.canvas.set_layer_name(layer, name);
        }
    })
}

/// Copies the app's notes kept with the drawing (API 29) into `buf`
/// (NUL-terminated, cut to `len`). Returns their full length in bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_app_notes(
    canvas: *const MpCanvas,
    buf: *mut c_char,
    len: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return 0;
        };
        copy_str(&c.canvas.app_notes(), buf, len)
    })
}

/// Replaces the app's notes kept with the drawing (API 29): `len` bytes of
/// UTF-8, at most 1 MB. Saved in `.mpaint` files.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_app_notes(
    canvas: *const MpCanvas,
    notes: *const c_char,
    len: usize,
) {
    guard((), || {
        // SAFETY: as documented.
        if let (Some(c), Some(notes)) = (unsafe { canvas_ref(canvas) }, unsafe { utf8(notes, len) })
        {
            c.canvas.set_app_notes(notes);
        }
    })
}

/// Makes `layer` a stroke layer (`on`), whose strokes can be edited after
/// they are drawn, or a plain one again (API 30). Only an empty layer can
/// become a stroke layer. Undoable. Returns whether the layer is now as
/// asked.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_stroke_layer(
    canvas: *const MpCanvas,
    layer: u64,
    on: bool,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }.is_some_and(|c| c.canvas.set_stroke_layer(layer, on))
    })
}

/// Whether `layer` is a stroke layer (API 30).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_is_stroke_layer(
    canvas: *const MpCanvas,
    layer: u64,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }.is_some_and(|c| c.canvas.is_stroke_layer(layer))
    })
}

/// Whether `layer` is an adjustment layer (API 31).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_is_adjustment_layer(
    canvas: *const MpCanvas,
    layer: u64,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }
            .is_some_and(|c| c.canvas.layers().iter().any(|l| l.id == layer && l.adjust))
    })
}

/// Makes an empty layer an adjustment layer, or changes its adjustment
/// (API 31): `kind` and `n` values as `mpaint_core::adjust::to_parts`
/// gives them (1 hue/saturation/lightness, 2 brightness/contrast, 3 levels,
/// 4 curve x,y pairs, 5 colour balance, 6 gradient map, 7 invert, 8
/// posterize); `kind` 0 makes it a plain layer. With `record`, an undo step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_adjustment(
    canvas: *const MpCanvas,
    layer: u64,
    kind: u32,
    values: *const f32,
    n: usize,
    record: bool,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        if kind == 0 {
            c.canvas.set_adjustment(layer, None, record);
            return true;
        }
        let vals: &[f32] = if values.is_null() || n == 0 {
            &[]
        } else {
            // SAFETY: the caller gives `n` readable floats.
            unsafe { std::slice::from_raw_parts(values, n.min(255)) }
        };
        match u8::try_from(kind)
            .ok()
            .and_then(|k| mpaint::adjust::from_parts(k, vals))
        {
            Some(f) => {
                c.canvas.set_adjustment(layer, Some(f), record);
                true
            }
            None => {
                set_error("not an adjustment");
                false
            }
        }
    })
}

/// An adjustment layer's kind (0 for any other layer), after queued work
/// is done (API 31); its values go into `out` (up to `cap`), and how many
/// there are into `n`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_adjustment(
    canvas: *const MpCanvas,
    layer: u64,
    out: *mut f32,
    cap: usize,
    n: *mut usize,
) -> u32 {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return 0;
        };
        let Some((kind, vals)) = c
            .canvas
            .adjustment(layer)
            .and_then(|f| mpaint::adjust::to_parts(&f))
        else {
            return 0;
        };
        if !n.is_null() {
            // SAFETY: the caller gives a writable size.
            unsafe { *n = vals.len() };
        }
        if !out.is_null() && cap >= vals.len() {
            // SAFETY: the caller gives `cap` writable floats.
            unsafe { std::slice::from_raw_parts_mut(out, vals.len()) }.copy_from_slice(&vals);
        }
        u32::from(kind)
    })
}

/// Changes strokes of a stroke layer and draws it again, as one undo step
/// (API 30). `ids` are stroke numbers from the bottom, 0 first. `p` holds 8
/// numbers whose meaning depends on `kind`:
///
/// | kind | does | p |
/// |---|---|---|
/// | 0 | delete | |
/// | 1 | move, turn or scale | a, b, c, d, tx, ty, then 1 to scale widths too |
/// | 2 | recolour | r, g, b, a |
/// | 3 | widths times | factor |
/// | 4 | opacity | 0 to 1 |
/// | 5 | reshape the first id | from x, from y, to x, to y, reach |
/// | 6 | smooth | amount 0 to 1 |
/// | 7 | to the top (p0 1) or bottom (0) | |
/// | 8 | duplicate on top | dx, dy |
///
/// Returns false for an unknown kind.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_edit_strokes(
    canvas: *const MpCanvas,
    layer: u64,
    kind: u32,
    ids: *const u32,
    count: usize,
    p: *const f32,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let ids: Vec<usize> = if ids.is_null() || count == 0 || count > 1 << 20 {
            Vec::new()
        } else {
            // SAFETY: the caller gives `count` readable ids.
            unsafe { std::slice::from_raw_parts(ids, count) }
                .iter()
                .map(|&i| i as usize)
                .collect()
        };
        let p: [f32; 8] = if p.is_null() {
            [0.0; 8]
        } else {
            // SAFETY: the caller gives 8 readable floats.
            unsafe { std::slice::from_raw_parts(p, 8) }
                .try_into()
                .unwrap_or([0.0; 8])
        };
        let [p0, p1, p2, p3, p4, p5, p6, _] = p;
        let edit = match kind {
            0 => VectorEdit::Delete(ids),
            1 => VectorEdit::Transform {
                ids,
                m: ViewTransform {
                    a: p0,
                    b: p1,
                    c: p2,
                    d: p3,
                    tx: p4,
                    ty: p5,
                },
                size: p6 > 0.5,
            },
            2 => VectorEdit::Recolor {
                ids,
                color: Color::rgba(p0, p1, p2, p3).sanitized(),
            },
            3 => VectorEdit::Resize { ids, factor: p0 },
            4 => VectorEdit::Opacity { ids, opacity: p0 },
            5 => VectorEdit::Reshape {
                id: ids.first().copied().unwrap_or(usize::MAX),
                from: Point::new(p0, p1),
                to: Point::new(p2, p3),
                reach: p4,
            },
            6 => VectorEdit::Smooth { ids, amount: p0 },
            7 => VectorEdit::Order {
                ids,
                front: p0 > 0.5,
            },
            8 => VectorEdit::Duplicate {
                ids,
                offset: Point::new(p0, p1),
            },
            _ => return false,
        };
        c.canvas.edit_strokes(layer, edit);
        true
    })
}

/// A stroke layer's strokes, bottom first, as floats in `buf` (API 30):
/// for each, `erase` (0 or 1), r, g, b, a, the brush radius, the number of
/// points n, then n x, y pairs (at most `max_points`, evenly picked along
/// the line). Returns how many floats that takes; nothing is written if
/// `len` is smaller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_stroke_outlines(
    canvas: *const MpCanvas,
    layer: u64,
    max_points: u32,
    buf: *mut f32,
    len: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return 0;
        };
        let mut out = Vec::new();
        for s in c.canvas.strokes(layer) {
            let pts = s.outline(max_points.clamp(2, 4096) as usize);
            out.extend([
                if s.erase { 1.0 } else { 0.0 },
                s.color.r,
                s.color.g,
                s.color.b,
                s.color.a,
                s.brush.radius,
                pts.len() as f32,
            ]);
            for p in pts {
                out.extend([p.x, p.y]);
            }
        }
        if !buf.is_null() && len >= out.len() {
            // SAFETY: the caller gives `len` writable floats.
            unsafe { std::ptr::copy_nonoverlapping(out.as_ptr(), buf, out.len()) };
        }
        out.len()
    })
}

/// The topmost paint stroke within `tolerance` pixels of (x, y) on a
/// stroke layer, or -1 (API 30).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_stroke_at(
    canvas: *const MpCanvas,
    layer: u64,
    x: f32,
    y: f32,
    tolerance: f32,
) -> i32 {
    guard(-1, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return -1;
        };
        vector::hit(&c.canvas.strokes(layer), Point::new(x, y), tolerance).map_or(-1, |i| i as i32)
    })
}

/// The paint strokes of a stroke layer mostly inside the polygon of
/// `count` x, y pairs, written to `out` (API 30). Returns how many there
/// are; only the first `len` are written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_strokes_in_lasso(
    canvas: *const MpCanvas,
    layer: u64,
    xy: *const f32,
    count: usize,
    out: *mut u32,
    len: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return 0;
        };
        if xy.is_null() || !(3..=1 << 22).contains(&count) {
            return 0;
        }
        // SAFETY: the caller gives `2 * count` readable floats.
        let flat = unsafe { std::slice::from_raw_parts(xy, count * 2) };
        let poly: Vec<Point> = flat
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[x, y]| Point::new(*x, *y))
            .collect();
        let ids = vector::in_lasso(&c.canvas.strokes(layer), &poly);
        if !out.is_null() {
            for (k, i) in ids.iter().take(len).enumerate() {
                // SAFETY: k < len, which the caller gives writable.
                unsafe { out.add(k).write(*i as u32) };
            }
        }
        ids.len()
    })
}

/// Frees a canvas. Detach any platform target first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_free(canvas: *mut MpCanvas) {
    guard((), || {
        if !canvas.is_null() {
            // SAFETY: from mpaint_canvas_new, freed once.
            let c = unsafe { Box::from_raw(canvas) };
            c.canvas.detach();
            drop(c);
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_brush_preset(
    canvas: *const MpCanvas,
    preset: u32,
) -> bool {
    guard(false, || {
        let (Some(c), Some(p)) = (unsafe { canvas_ref(canvas) }, BrushPreset::from_u32(preset))
        else {
            return false;
        };
        c.canvas.set_brush(Brush::preset(p));
        true
    })
}

/// Sets every brush value at once. Values are clamped to their ranges.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mpaint_canvas_set_brush(
    canvas: *const MpCanvas,
    radius: f32,
    hardness: f32,
    flow: f32,
    opacity: f32,
    spacing: f32,
    size_min: f32,
    size_gamma: f32,
    flow_min: f32,
    flow_gamma: f32,
    smoothing: f32,
    angle: f32,
    roundness: f32,
    tilt_shape: f32,
    grain: f32,
    grain_scale: f32,
) {
    guard((), || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        c.canvas.set_brush(Brush {
            name: String::new(),
            radius,
            hardness,
            flow,
            opacity,
            spacing,
            size_pressure: PressureCurve::new(size_min, size_gamma),
            flow_pressure: PressureCurve::new(flow_min, flow_gamma),
            smoothing,
            angle,
            roundness,
            tilt_shape,
            grain,
            grain_scale,
            scatter: 0.0,
            count: 1,
            size_jitter: 0.0,
            flow_jitter: 0.0,
            angle_jitter: 0.0,
            follow_direction: 0.0,
            lightness_jitter: 0.0,
            hue_jitter: 0.0,
            saturation_jitter: 0.0,
            speed_size: 0.0,
            speed_flow: 0.0,
            tip: None,
            pixel: false,
        });
    })
}

/// Every brush value (API 19). The engine clamps each to its range.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MpBrush {
    pub radius: f32,
    pub hardness: f32,
    pub flow: f32,
    pub opacity: f32,
    pub spacing: f32,
    pub size_min: f32,
    pub size_gamma: f32,
    pub flow_min: f32,
    pub flow_gamma: f32,
    pub smoothing: f32,
    pub angle: f32,
    pub roundness: f32,
    pub tilt_shape: f32,
    pub grain: f32,
    pub grain_scale: f32,
    pub scatter: f32,
    pub size_jitter: f32,
    pub flow_jitter: f32,
    pub angle_jitter: f32,
    pub follow_direction: f32,
    pub lightness_jitter: f32,
    pub count: u32,
    /// API 27.
    pub hue_jitter: f32,
    pub saturation_jitter: f32,
    pub speed_size: f32,
    pub speed_flow: f32,
    /// API 33: 1 for a pixel-art brush (whole pixels, no soft edge).
    pub pixel: u32,
}

impl From<&Brush> for MpBrush {
    fn from(b: &Brush) -> Self {
        Self {
            radius: b.radius,
            hardness: b.hardness,
            flow: b.flow,
            opacity: b.opacity,
            spacing: b.spacing,
            size_min: b.size_pressure.min,
            size_gamma: b.size_pressure.gamma,
            flow_min: b.flow_pressure.min,
            flow_gamma: b.flow_pressure.gamma,
            smoothing: b.smoothing,
            angle: b.angle,
            roundness: b.roundness,
            tilt_shape: b.tilt_shape,
            grain: b.grain,
            grain_scale: b.grain_scale,
            scatter: b.scatter,
            size_jitter: b.size_jitter,
            flow_jitter: b.flow_jitter,
            angle_jitter: b.angle_jitter,
            follow_direction: b.follow_direction,
            lightness_jitter: b.lightness_jitter,
            count: b.count,
            hue_jitter: b.hue_jitter,
            saturation_jitter: b.saturation_jitter,
            speed_size: b.speed_size,
            speed_flow: b.speed_flow,
            pixel: u32::from(b.pixel),
        }
    }
}

impl From<&MpBrush> for Brush {
    fn from(b: &MpBrush) -> Self {
        Brush {
            name: String::new(),
            radius: b.radius,
            hardness: b.hardness,
            flow: b.flow,
            opacity: b.opacity,
            spacing: b.spacing,
            size_pressure: PressureCurve::new(b.size_min, b.size_gamma),
            flow_pressure: PressureCurve::new(b.flow_min, b.flow_gamma),
            smoothing: b.smoothing,
            angle: b.angle,
            roundness: b.roundness,
            tilt_shape: b.tilt_shape,
            grain: b.grain,
            grain_scale: b.grain_scale,
            scatter: b.scatter,
            count: b.count,
            size_jitter: b.size_jitter,
            flow_jitter: b.flow_jitter,
            angle_jitter: b.angle_jitter,
            follow_direction: b.follow_direction,
            lightness_jitter: b.lightness_jitter,
            hue_jitter: b.hue_jitter,
            saturation_jitter: b.saturation_jitter,
            speed_size: b.speed_size,
            speed_flow: b.speed_flow,
            tip: None,
            pixel: b.pixel != 0,
        }
    }
}

/// Sets every brush value from `brush`, scatter and jitter included.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_brush_values(
    canvas: *const MpCanvas,
    brush: *const MpBrush,
) {
    guard((), || {
        // SAFETY: the caller passes a readable MpBrush or null.
        let (Some(c), Some(b)) = (unsafe { canvas_ref(canvas) }, unsafe { brush.as_ref() }) else {
            return;
        };
        c.canvas.set_brush(Brush::from(b));
    })
}

/// How many brush presets there are; numbers run from 0.
#[unsafe(no_mangle)]
pub extern "C" fn mpaint_brush_preset_count() -> u32 {
    BrushPreset::ALL.len() as u32
}

/// Fills `out` with preset `preset`'s values and its name (UTF-8, cut to
/// fit `name_len`, NUL-ended). Returns the name's full length in bytes, or
/// 0 for an unknown preset.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_brush_preset(
    preset: u32,
    out: *mut MpBrush,
    category: *mut u32,
    name: *mut c_char,
    name_len: usize,
) -> usize {
    guard(0, || {
        let Some(p) = BrushPreset::from_u32(preset) else {
            return 0;
        };
        let b = Brush::preset(p);
        // SAFETY: the caller passes writable pointers or null.
        if let Some(o) = unsafe { out.as_mut() } {
            *o = MpBrush::from(&b);
        }
        if let Some(c) = unsafe { category.as_mut() } {
            *c = p.category() as u32;
        }
        copy_str(&b.name, name, name_len)
    })
}

/// Brush colour as 0xAARRGGBB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_color(canvas: *const MpCanvas, argb: u32) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_color(Color::from_argb32(argb));
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_begin_stroke(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.begin_stroke(layer);
        }
    })
}

/// Adds samples: `count` floats, 7 per sample:
/// x, y (canvas pixels), pressure 0..1, tilt x, tilt y (radians), time (ms), kind
/// (0 pen, 1 finger, 2 mouse, 3 eraser).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_push_samples(
    canvas: *const MpCanvas,
    values: *const f32,
    count: usize,
) {
    guard((), || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        if values.is_null() || count == 0 || count > 1 << 24 {
            return;
        }
        // SAFETY: the caller gives `count` readable floats.
        let slice = unsafe { std::slice::from_raw_parts(values, count) };
        c.canvas.push_samples(PenSample::from_flat(slice));
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_end_stroke(canvas: *const MpCanvas) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.end_stroke();
        }
    })
}

/// Starts an eraser stroke with the current brush's shape.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_begin_erase(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.begin_erase(layer);
        }
    })
}

/// Starts moving, scaling or rotating a layer (see the Rust docs).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_begin_transform(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.begin_transform(layer);
        }
    })
}

/// The layer transform, canvas pixels to canvas pixels:
/// `x' = a*x + c*y + tx`, `y' = b*x + d*y + ty`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_transform(
    canvas: *const MpCanvas,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(cv) = unsafe { canvas_ref(canvas) } {
            let m = ViewTransform { a, b, c, d, tx, ty };
            if [a, b, c, d, tx, ty].iter().all(|v| v.is_finite()) {
                cv.canvas.set_transform(m);
            }
        }
    })
}

/// Applies the layer transform, or with `apply` false cancels it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_end_transform(canvas: *const MpCanvas, apply: bool) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.end_transform(apply);
        }
    })
}

/// Selects inside a closed outline of `count` canvas points given as x, y
/// pairs (`2 * count` floats). `mode`: 0 replaces the selection, 1 adds to
/// it, 2 takes away from it. Painting, erasing, smudging, filling, clearing
/// and moving then work only inside the selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_select_lasso(
    canvas: *const MpCanvas,
    xy: *const f32,
    count: usize,
    mode: u32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        if xy.is_null() || count == 0 || count > 1 << 22 {
            return;
        }
        // SAFETY: the caller gives `2 * count` readable floats.
        let flat = unsafe { std::slice::from_raw_parts(xy, count * 2) };
        let points: Vec<[f32; 2]> = flat.as_chunks::<2>().0.to_vec();
        let mode = match mode {
            1 => SelectMode::Add,
            2 => SelectMode::Subtract,
            _ => SelectMode::Replace,
        };
        c.canvas.select_lasso(&points, mode);
    })
}

/// `op`: 0 drops the selection, 1 selects all, 2 inverts it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_select(canvas: *const MpCanvas, op: u32) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            match op {
                1 => c.canvas.select_all(),
                2 => c.canvas.invert_selection(),
                _ => c.canvas.deselect(),
            }
        }
    })
}

/// The selected area's bounds `x0, y0, x1, y1` in canvas pixels, as of the
/// last command the render thread finished. False when nothing is selected.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_selection_bounds(
    canvas: *const MpCanvas,
    out: *mut u32,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let Some(b) = c.canvas.selection().and_then(|s| s.bounds()) else {
            return false;
        };
        if !out.is_null() {
            // SAFETY: the caller gives four writable u32s.
            unsafe { std::ptr::copy_nonoverlapping([b.x0, b.y0, b.x1, b.y1].as_ptr(), out, 4) };
        }
        true
    })
}

/// The paper colour as 0xAARRGGBB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_background(canvas: *const MpCanvas) -> u32 {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }.map_or(0, |c| c.canvas.background().to_argb32())
    })
}

/// Changes the paper colour (0xAARRGGBB). Not an undo step; saved with the
/// drawing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_background(canvas: *const MpCanvas, argb: u32) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_background(Color::from_argb32(argb));
        }
    })
}

/// How far ahead of the pen, in milliseconds, a painting stroke is drawn
/// as a guess that the next samples replace. 0 turns it off; at most 50.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_prediction(canvas: *const MpCanvas, ms: f32) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_prediction(ms);
        }
    })
}

/// Repeats strokes: `kind` 0 off, 1 left-right mirror, 2 top-bottom mirror,
/// 3 both, 4 turned `count` times round the centre, 5 the same with each copy
/// mirrored. The centre is in canvas pixels.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_symmetry(
    canvas: *const MpCanvas,
    kind: u32,
    count: u32,
    center_x: f32,
    center_y: f32,
) {
    guard((), || {
        use mpaint::SymmetryKind as K;
        let kind = match kind {
            1 => K::Vertical,
            2 => K::Horizontal,
            3 => K::Quadrant,
            4 => K::Radial(count),
            5 => K::Kaleidoscope(count),
            _ => K::Off,
        };
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_symmetry(mpaint::Symmetry::new(
                kind,
                mpaint::Point::new(center_x, center_y),
            ));
        }
    })
}

/// QuickShape: turns the stroke in progress into the line (1), ellipse (2)
/// or box (3) it looks like, or leaves it (0). Waits for the render thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_snap_shape(canvas: *const MpCanvas) -> u32 {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }.map_or(0, |c| c.canvas.snap_shape())
    })
}

/// Caps the memory, in bytes, that layers and undo history may take (at
/// least 16 MiB). Past it, the oldest undo steps are dropped.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_memory_budget(canvas: *const MpCanvas, bytes: u64) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_memory_budget(bytes);
        }
    })
}

/// Writes the bytes the drawing holds and its budget (`UINT64_MAX` when
/// none); either pointer may be null. Returns true when the drawing uses
/// nine tenths of its budget or more.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_memory(
    canvas: *const MpCanvas,
    used: *mut u64,
    budget: *mut u64,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let s = c.canvas.stats();
        // SAFETY: the caller gives writable u64s or null.
        unsafe {
            if let Some(u) = used.as_mut() {
                *u = s.memory_bytes;
            }
            if let Some(b) = budget.as_mut() {
                *b = s.memory_budget;
            }
        }
        s.memory_tight()
    })
}

/// Adds a copy of a layer (pixels, properties, name plus " copy") just
/// above it and returns the copy's id, or 0. Undoable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_duplicate_layer(canvas: *const MpCanvas, layer: u64) -> u64 {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }.map_or(0, |c| c.canvas.duplicate_layer(layer))
    })
}

/// Clears what is selected on a layer (all of it with no selection).
/// Undoable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_clear_selected(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.clear_selected(layer);
        }
    })
}

/// Bucket fill on a layer at a canvas position with the current colour.
/// `tolerance` is 0 to 255; with `all_layers` the area is found in
/// everything shown. Undoable; queued like a stroke.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_fill(
    canvas: *const MpCanvas,
    layer: u64,
    x: f32,
    y: f32,
    tolerance: u32,
    all_layers: bool,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas
                .fill(layer, x, y, tolerance.min(255) as u8, all_layers);
        }
    })
}

/// Applies an adjustment or filter to a layer (API 23), inside the
/// selection if there is one; one undo step. `params` holds `count` floats
/// whose meaning depends on `kind`:
///
/// - 0 hue and saturation: hue (-180 to 180), saturation, lightness (-1 to 1)
/// - 1 brightness and contrast: brightness, contrast (-1 to 1)
/// - 2 levels: black, white (0 to 1), gamma (0.1 to 10)
/// - 3 curves: x, y pairs (0 to 1), up to 64 points
/// - 4 colour balance: red, green, blue for shadows, midtones, highlights
/// - 5 gradient map: dark r, g, b, a, then light r, g, b, a (0 to 1)
/// - 6 invert: none
/// - 7 blur: radius
/// - 8 motion blur: distance, angle in radians
/// - 9 sharpen: amount (0 to 5), radius
/// - 10 noise: amount (0 to 1), seed
/// - 11 pixelate: square size (API 26)
/// - 12 halftone: dot spacing, angle in radians (API 26)
/// - 13 glitch: amount in pixels (0 to 64), seed (API 26)
/// - 14 bloom: radius, strength (0 to 2) (API 26)
/// - 15 posterize: levels (2 to 32) (API 26)
/// - 16 pattern: kind (0 stripes, 1 dots, 2 checks, 3 grid, 4 crosshatch),
///   size, angle in radians, then colour r, g, b, a (0 to 1) (API 26)
///
/// Missing values count as 0. Unknown kinds do nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_apply_filter(
    canvas: *const MpCanvas,
    layer: u64,
    kind: u32,
    params: *const f32,
    count: usize,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        let p: &[f32] = if params.is_null() || count == 0 || count > 256 {
            &[]
        } else {
            // SAFETY: the caller gives `count` readable floats.
            unsafe { std::slice::from_raw_parts(params, count) }
        };
        let v = |i: usize| p.get(i).copied().unwrap_or(0.0);
        let filter = match kind {
            0 => Filter::HueSaturation {
                hue: v(0),
                saturation: v(1),
                lightness: v(2),
            },
            1 => Filter::BrightnessContrast {
                brightness: v(0),
                contrast: v(1),
            },
            2 => Filter::Levels {
                black: v(0),
                white: v(1),
                gamma: v(2),
            },
            3 => Filter::Curves {
                points: p.as_chunks::<2>().0.to_vec(),
            },
            4 => Filter::ColorBalance {
                shadows: [v(0), v(1), v(2)],
                midtones: [v(3), v(4), v(5)],
                highlights: [v(6), v(7), v(8)],
            },
            5 => Filter::GradientMap {
                from: Color::rgba(v(0), v(1), v(2), v(3)),
                to: Color::rgba(v(4), v(5), v(6), v(7)),
            },
            6 => Filter::Invert,
            7 => Filter::Blur { radius: v(0) },
            8 => Filter::MotionBlur {
                distance: v(0),
                angle: v(1),
            },
            9 => Filter::Sharpen {
                amount: v(0),
                radius: v(1),
            },
            10 => Filter::Noise {
                amount: v(0),
                seed: v(1).max(0.0) as u32,
            },
            11 => Filter::Pixelate { size: v(0) },
            12 => Filter::Halftone {
                size: v(0),
                angle: v(1),
            },
            13 => Filter::Glitch {
                amount: v(0),
                seed: v(1).max(0.0) as u32,
            },
            14 => Filter::Bloom {
                radius: v(0),
                strength: v(1),
            },
            15 => Filter::Posterize { levels: v(0) },
            16 => Filter::Pattern {
                kind: v(0).max(0.0) as u32,
                size: v(1),
                angle: v(2),
                color: Color::rgba(v(3), v(4), v(5), v(6)),
            },
            17 => Filter::WetEdges {
                width: v(0),
                strength: v(1),
            },
            18 => Filter::ThickPaint {
                depth: v(0),
                angle: v(1),
            },
            _ => return,
        };
        c.canvas.apply_filter(layer, filter);
    })
}

/// Paints a gradient over a layer from (`x0`, `y0`) to (`x1`, `y1`) in
/// canvas pixels (API 23). `kind`: 0 linear, 1 radial, 2 sweep. Colours are
/// 0xAARRGGBB. Inside the selection if there is one; one undo step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_fill_gradient(
    canvas: *const MpCanvas,
    layer: u64,
    kind: u32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    start_argb: u32,
    end_argb: u32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            let kind = match kind {
                1 => GradientKind::Radial,
                2 => GradientKind::Sweep,
                _ => GradientKind::Linear,
            };
            c.canvas.edit(
                layer,
                Edit::Gradient(Gradient {
                    kind,
                    from: Point::new(x0, y0),
                    to: Point::new(x1, y1),
                    start: Color::from_argb32(start_argb),
                    end: Color::from_argb32(end_argb),
                }),
            );
        }
    })
}

/// Lays a picture over a layer with its top-left corner at (`x`, `y`)
/// (API 23). `rgba` holds `width * height * 4` bytes of straight (not
/// premultiplied) RGBA8, copied before this returns. One undo step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_paste_rgba(
    canvas: *const MpCanvas,
    layer: u64,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    rgba: *const u8,
    len: usize,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        let need = width as usize * height as usize * 4;
        if rgba.is_null()
            || width == 0
            || height == 0
            || len != need
            || width > 16384
            || height > 16384
        {
            return;
        }
        // SAFETY: the caller gives `len` readable bytes.
        let data = unsafe { std::slice::from_raw_parts(rgba, len) }.to_vec();
        c.canvas.edit(
            layer,
            Edit::Picture(Picture {
                x,
                y,
                width,
                height,
                rgba: data,
            }),
        );
    })
}

/// Magic wand (API 23): selects the area around (`x`, `y`) within
/// `tolerance` (0 to 255) of its colour, looking at `layer` or, with
/// `all_layers`, at everything shown. `mode`: 0 replace, 1 add, 2 subtract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_select_wand(
    canvas: *const MpCanvas,
    layer: u64,
    x: f32,
    y: f32,
    tolerance: u32,
    all_layers: bool,
    mode: u32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            let mode = match mode {
                1 => SelectMode::Add,
                2 => SelectMode::Subtract,
                _ => SelectMode::Replace,
            };
            c.canvas
                .select_wand(layer, x, y, tolerance.min(255) as u8, all_layers, mode);
        }
    })
}

/// Selects every pixel of the colour at (`x`, `y`), wherever it is, within
/// `tolerance` (0 to 255), with a soft edge (API 30). Arguments as for
/// `mpaint_canvas_select_wand`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_select_color_range(
    canvas: *const MpCanvas,
    layer: u64,
    x: f32,
    y: f32,
    tolerance: u32,
    all_layers: bool,
    mode: u32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            let mode = match mode {
                1 => SelectMode::Add,
                2 => SelectMode::Subtract,
                _ => SelectMode::Replace,
            };
            c.canvas
                .select_color_range(layer, x, y, tolerance.min(255) as u8, all_layers, mode);
        }
    })
}

/// Lets fills close gaps in lines up to `pixels` wide (API 30); 0 is an
/// ordinary fill.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_fill_gap(canvas: *const MpCanvas, pixels: u32) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_fill_gap(pixels);
        }
    })
}

/// Softens the selection's edge over about `radius` pixels (API 23).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_feather_selection(canvas: *const MpCanvas, radius: f32) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.feather_selection(radius);
        }
    })
}

/// Sets the drawing guide from a list of points (API 24): `points` holds
/// `count` x, y pairs in canvas pixels. Kinds as `mpaint_canvas_set_guides`,
/// plus 5 three-point perspective (left, right and third point) and 6 a
/// ruler (its two ends). `size` is the grid spacing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_guide_points(
    canvas: *const MpCanvas,
    kind: u32,
    size: f32,
    points: *const f32,
    count: usize,
    assist: bool,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(cv) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        let pts: Vec<Point> = if points.is_null() || count == 0 || count > 16 {
            Vec::new()
        } else {
            // SAFETY: the caller passes `count` pairs of floats.
            let raw = unsafe { std::slice::from_raw_parts(points, count * 2) };
            let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
            raw.as_chunks::<2>()
                .0
                .iter()
                .map(|&[x, y]| Point::new(fin(x), fin(y)))
                .collect()
        };
        let p = |i: usize| pts.get(i).copied();
        let size = if size.is_finite() {
            size.clamp(4.0, 4096.0)
        } else {
            64.0
        };
        let kind = match (kind, p(0), p(1), p(2)) {
            (1, ..) => GuideKind::Grid { size },
            (2, ..) => GuideKind::Isometric { size },
            (3, Some(vp), ..) => GuideKind::OnePoint { vp },
            (4, Some(left), Some(right), _) => GuideKind::TwoPoint { left, right },
            (5, Some(left), Some(right), Some(third)) => {
                GuideKind::ThreePoint { left, right, third }
            }
            (6, Some(a), Some(b), _) => GuideKind::Ruler { a, b },
            (7, Some(center), Some(major), Some(minor)) => GuideKind::Ellipse {
                center,
                major,
                minor,
            },
            _ => GuideKind::Off,
        };
        cv.canvas.set_guides(Guides::new(kind, assist));
    })
}

/// Starts a liquify on `layer` (API 24). False when there is no such
/// layer. Moves show at once until `mpaint_canvas_liquify_end`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_liquify_begin(canvas: *const MpCanvas, layer: u64) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        unsafe { canvas_ref(canvas) }.is_some_and(|c| c.canvas.liquify_begin(layer))
    })
}

/// One liquify brush move (API 24) at x, y that travelled dx, dy, with a
/// radius in canvas pixels and a strength from 0 to 1. Modes: 0 push,
/// 1 twirl right, 2 twirl left, 3 pinch, 4 expand, 5 restore.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn mpaint_canvas_liquify(
    canvas: *const MpCanvas,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    radius: f32,
    strength: f32,
    mode: u32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.liquify(mpaint::LiquifyMove {
                x,
                y,
                dx,
                dy,
                radius,
                strength,
                mode: mpaint::LiquifyMode::from_number(mode),
            });
        }
    })
}

/// Ends a liquify (API 24): `keep` makes it one undo step, otherwise the
/// layer goes back as it was.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_liquify_end(canvas: *const MpCanvas, keep: bool) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.liquify_end(keep);
        }
    })
}

/// Shows drawing pixels as sharp squares when zoomed in (API 33), for
/// pixel art.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_pixel_view(canvas: *const MpCanvas, on: bool) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_pixel_view(on);
        }
    })
}

/// Replaces a liquify in progress with a whole-layer warp (API 33).
/// `kind` 0 is a mesh of `cols` by `rows` points: `values` holds the box
/// `x0, y0, x1, y1`, then each point's `x, y`, row by row. `kind` 1 is
/// `cols` pins: `values` holds each pin's start `x, y`, then each pin's
/// end `x, y`. False when the values don't add up.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_liquify_warp(
    canvas: *const MpCanvas,
    kind: u32,
    cols: u32,
    rows: u32,
    values: *const f32,
    len: usize,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let v: &[f32] = if values.is_null() || len == 0 {
            &[]
        } else {
            // SAFETY: the caller gives `len` readable floats.
            unsafe { std::slice::from_raw_parts(values, len) }
        };
        if v.iter().any(|x| !x.is_finite()) || cols > 64 || rows > 64 {
            return false;
        }
        let pairs = |s: &[f32]| s.as_chunks::<2>().0.to_vec();
        let warp = match kind {
            0 => {
                let n = cols as usize * rows as usize;
                let ([x0, y0, x1, y1], rest) = match v.split_first_chunk::<4>() {
                    Some((h, r)) => (*h, r),
                    None => return false,
                };
                if rest.len() != n * 2 {
                    return false;
                }
                mpaint::Warp::Mesh {
                    x0,
                    y0,
                    x1,
                    y1,
                    cols,
                    rows,
                    points: pairs(rest),
                }
            }
            1 => {
                let n = cols as usize;
                if v.len() != n * 4 {
                    return false;
                }
                let (a, b) = v.split_at(n * 2);
                mpaint::Warp::Pins {
                    from: pairs(a),
                    to: pairs(b),
                }
            }
            _ => return false,
        };
        c.canvas.liquify_warp(warp);
        true
    })
}

/// Gives this and later brushes a picture tip (API 31): `width` by
/// `height` bytes of how much paint each texel lays down, row by row, each
/// side at most 512. Null `alpha` goes back to the round tip.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_brush_tip(
    canvas: *const MpCanvas,
    width: u32,
    height: u32,
    alpha: *const u8,
    len: usize,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        if alpha.is_null() {
            c.canvas.set_brush_tip(None);
            return true;
        }
        if len != (width as usize).saturating_mul(height as usize) {
            set_error("tip size and bytes differ");
            return false;
        }
        // SAFETY: the caller gives `len` readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(alpha, len) }.to_vec();
        match Tip::new(width, height, bytes) {
            Some(t) => {
                c.canvas.set_brush_tip(Some(t));
                true
            }
            None => {
                set_error("bad tip size");
                false
            }
        }
    })
}

/// Reads the brush tips in a Photoshop `.abr`, a Procreate `.brush` or
/// `.brushset`, or a PNG or JPEG (API 31). Writes into `out` (up to `cap`
/// bytes) a list, little-endian: brush count (u32), then for each its name
/// length (u32), name (UTF-8), spacing (f32, -1 when the file gives none),
/// width and height (u32) and its tip bytes. Returns the whole answer's
/// size, so `cap` 0 asks for the size, or 0 when the file holds no tips.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_import_brushes(
    data: *const u8,
    len: usize,
    out: *mut u8,
    cap: usize,
) -> usize {
    guard(0, || {
        if data.is_null() {
            return 0;
        }
        // SAFETY: the caller gives `len` readable bytes.
        let bytes = unsafe { std::slice::from_raw_parts(data, len) };
        let brushes = match mpaint::format::import_brushes(bytes) {
            Ok(b) => b,
            Err(e) => {
                set_error(e.to_string());
                return 0;
            }
        };
        let mut v: Vec<u8> = Vec::new();
        v.extend_from_slice(&(brushes.len() as u32).to_le_bytes());
        for b in &brushes {
            v.extend_from_slice(&(b.name.len() as u32).to_le_bytes());
            v.extend_from_slice(b.name.as_bytes());
            v.extend_from_slice(&b.spacing.unwrap_or(-1.0).to_le_bytes());
            v.extend_from_slice(&b.tip.width.to_le_bytes());
            v.extend_from_slice(&b.tip.height.to_le_bytes());
            v.extend_from_slice(&b.tip.alpha);
        }
        if !out.is_null() && cap >= v.len() {
            // SAFETY: the caller gives `cap` writable bytes.
            unsafe { std::slice::from_raw_parts_mut(out, v.len()) }.copy_from_slice(&v);
        }
        v.len()
    })
}

/// The selection's edges as closed outlines (API 23), after queued work is
/// done. Writes `[loops, n0, x, y, ..., n1, x, y, ...]` into `out` (up to
/// `cap` floats) and returns how many floats the whole answer takes, so a
/// call with `cap` 0 gives the size. Returns 0 with no selection.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_selection_outline(
    canvas: *const MpCanvas,
    out: *mut f32,
    cap: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return 0;
        };
        c.canvas.sync();
        let Some(sel) = c.canvas.selection() else {
            return 0;
        };
        let loops = sel.outlines(1024);
        let mut flat: Vec<f32> = vec![loops.len() as f32];
        for l in &loops {
            flat.push(l.len() as f32);
            flat.extend(l.iter().flatten());
        }
        if !out.is_null() && cap >= flat.len() {
            // SAFETY: the caller gives `cap` writable floats.
            let dst = unsafe { std::slice::from_raw_parts_mut(out, flat.len()) };
            dst.copy_from_slice(&flat);
        }
        flat.len()
    })
}

/// The colour shown at canvas position (`x`, `y`) as 0xAARRGGBB, for an
/// eyedropper. Returns false outside the canvas or on error. Waits for
/// queued work, so it is quick but not free: call it at most every frame.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_pick_color(
    canvas: *const MpCanvas,
    x: f32,
    y: f32,
    out_argb: *mut u32,
) -> bool {
    guard(false, || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        match c.canvas.pick_color(x, y) {
            Ok(Some(col)) => {
                let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
                let argb = b(col.a) << 24 | b(col.r) << 16 | b(col.g) << 8 | b(col.b);
                // SAFETY: the caller gives a writable pointer or null.
                if let Some(o) = unsafe { out_argb.as_mut() } {
                    *o = argb;
                }
                true
            }
            Ok(None) => false,
            Err(e) => {
                set_error(e.to_string());
                false
            }
        }
    })
}

/// Starts a smudge stroke on a layer with the current brush's shape.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_begin_smudge(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.begin_smudge(layer);
        }
    })
}

/// Starts a clone stroke (API 28): each dab copies the layer's paint from
/// (offset_x, offset_y) pixels away, the dab's place minus the source.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_begin_clone(
    canvas: *const MpCanvas,
    layer: u64,
    offset_x: f32,
    offset_y: f32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.begin_clone(layer, [offset_x, offset_y]);
        }
    })
}

/// Starts a wet paint stroke (API 30): watercolour that spreads, runs to
/// its edges and dries over a few seconds. `wetness` 0 to 1. The paint
/// becomes one undo step when it dries, or at once when anything else is
/// done to the drawing. Not on stroke layers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_begin_wet(
    canvas: *const MpCanvas,
    layer: u64,
    wetness: f32,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.begin_wet(layer, wetness);
        }
    })
}

/// Wrap-around for seamless tiles (API 28): strokes come back in at the
/// far edge and the view repeats the drawing on every side.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_wrap(canvas: *const MpCanvas, on: bool) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new or null.
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_wrap(on);
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_undo(canvas: *const MpCanvas) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.undo();
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_redo(canvas: *const MpCanvas) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.redo();
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_history_limit(canvas: *const MpCanvas, steps: u32) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_history_limit(steps as usize);
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_cancel_stroke(canvas: *const MpCanvas) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.cancel_stroke();
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_clear_layer(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.clear_layer(layer);
        }
    })
}

/// Number of layers (as of the last finished command).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_layer_count(canvas: *const MpCanvas) -> u32 {
    guard(0, || {
        unsafe { canvas_ref(canvas) }.map_or(0, |c| c.canvas.layers().len() as u32)
    })
}

/// Fills `out` with layer `index`, bottom first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_layer_at(
    canvas: *const MpCanvas,
    index: u32,
    out: *mut MpLayer,
) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let layers = c.canvas.layers();
        let Some(l) = layers.get(index as usize) else {
            return false;
        };
        if out.is_null() {
            return false;
        }
        // SAFETY: the caller gives a writable MpLayer.
        unsafe {
            *out = MpLayer {
                id: l.id,
                opacity: l.props.opacity,
                blend: l.props.blend.as_u32(),
                tiles: l.tiles,
                visible: l.props.visible,
                clipped: l.props.clipped,
                alpha_locked: l.props.alpha_locked,
                mask: l.props.mask,
                group: l.props.group,
            };
        }
        true
    })
}

/// Adds an empty layer at `index` (0 is the bottom) and returns its id.
/// Undoable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_add_layer(canvas: *const MpCanvas, index: u32) -> u64 {
    guard(0, || {
        unsafe { canvas_ref(canvas) }.map_or(0, |c| c.canvas.add_layer(index as usize))
    })
}

/// Removes a layer. Undoable. The last layer stays.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_remove_layer(canvas: *const MpCanvas, layer: u64) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.remove_layer(layer);
        }
    })
}

/// Moves a layer to `index` (0 is the bottom). Undoable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_move_layer(canvas: *const MpCanvas, layer: u64, index: u32) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.move_layer(layer, index as usize);
        }
    })
}

/// New opacity, visibility and blend, keeping the layer's other settings.
/// A layer as it is now, waiting for queued work if it was only just added.
fn current_layer(c: &MpCanvas, layer: u64) -> Option<mpaint::LayerInfo> {
    let find = || c.canvas.layers().into_iter().find(|l| l.id == layer);
    find().or_else(|| {
        c.canvas.sync();
        find()
    })
}

fn props(c: &MpCanvas, layer: u64, opacity: f32, visible: bool, blend: u32) -> LayerProps {
    let current = current_layer(c, layer).map(|l| l.props).unwrap_or_default();
    LayerProps {
        opacity,
        visible,
        blend: BlendMode::from_u32(blend).unwrap_or_default(),
        ..current
    }
}

/// Makes the layer a clipping mask on the layer below, and locks or
/// unlocks its alpha. Undoable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_layer_flags(
    canvas: *const MpCanvas,
    layer: u64,
    clipped: bool,
    alpha_locked: bool,
) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            let Some(current) = current_layer(c, layer) else {
                return;
            };
            let props = LayerProps {
                clipped,
                alpha_locked,
                ..current.props
            };
            c.canvas.set_layer_props(layer, props, true);
        }
    })
}

/// Makes a layer a layer mask on the layer below it, or not, and puts it in
/// a group (0: none). Keeps the other settings. Undoable (API 25).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_layer_mask_group(
    canvas: *const MpCanvas,
    layer: u64,
    mask: bool,
    group: u32,
) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            let Some(current) = current_layer(c, layer) else {
                return;
            };
            let props = LayerProps {
                mask,
                group,
                ..current.props
            };
            c.canvas.set_layer_props(layer, props, true);
        }
    })
}

/// How many layer groups there are (API 25).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_group_count(canvas: *const MpCanvas) -> u32 {
    guard(0, || {
        unsafe { canvas_ref(canvas) }.map_or(0, |c| c.canvas.groups().len() as u32)
    })
}

/// Fills `out` with group `index` (API 25).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_group_at(
    canvas: *const MpCanvas,
    index: u32,
    out: *mut MpGroup,
) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        let groups = c.canvas.groups();
        let (Some(g), false) = (groups.get(index as usize), out.is_null()) else {
            return false;
        };
        // SAFETY: the caller gives a writable MpGroup.
        unsafe {
            *out = MpGroup {
                id: g.id,
                opacity: g.opacity,
                visible: g.visible,
                collapsed: g.collapsed,
            };
        }
        true
    })
}

/// A group's name, UTF-8; returns its full length in bytes (API 25).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_group_name(
    canvas: *const MpCanvas,
    id: u32,
    buf: *mut c_char,
    len: usize,
) -> usize {
    guard(0, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return 0;
        };
        let name = c
            .canvas
            .groups()
            .into_iter()
            .find(|g| g.id == id)
            .map(|g| g.name)
            .unwrap_or_default();
        copy_str(&name, buf, len)
    })
}

/// Replaces the layer groups (API 25): `count` groups, with their names in
/// `names` one after another, `name_lens[i]` bytes each. Not an undo step.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_groups(
    canvas: *const MpCanvas,
    groups: *const MpGroup,
    count: usize,
    names: *const c_char,
    name_lens: *const usize,
) {
    guard((), || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        if count > 1000 || (count > 0 && (groups.is_null() || name_lens.is_null())) {
            return;
        }
        let (gs, lens) = if count == 0 {
            (&[][..], &[][..])
        } else {
            // SAFETY: the caller gives `count` groups and name lengths.
            unsafe {
                (
                    std::slice::from_raw_parts(groups, count),
                    std::slice::from_raw_parts(name_lens, count),
                )
            }
        };
        let total: usize = lens.iter().fold(0usize, |a, &n| a.saturating_add(n));
        let bytes = if total == 0 || names.is_null() || total > 1 << 20 {
            &[][..]
        } else {
            // SAFETY: the caller gives the names, `total` bytes.
            unsafe { std::slice::from_raw_parts(names.cast::<u8>(), total) }
        };
        let mut at = 0usize;
        let out = gs
            .iter()
            .zip(lens)
            .map(|(g, &n)| {
                let name = bytes
                    .get(at..at.saturating_add(n))
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default();
                at = at.saturating_add(n);
                mpaint::GroupData {
                    id: g.id,
                    name,
                    visible: g.visible,
                    opacity: g.opacity,
                    collapsed: g.collapsed,
                }
            })
            .collect();
        c.canvas.set_groups(out);
    })
}

/// Sets opacity, visibility and blend mode. With `record` it is an undo
/// step; during a slider drag pass false, then call
/// `mpaint_canvas_record_layer_props` with the old values.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_layer_props(
    canvas: *const MpCanvas,
    layer: u64,
    opacity: f32,
    visible: bool,
    blend: u32,
    record: bool,
) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas
                .set_layer_props(layer, props(c, layer, opacity, visible, blend), record);
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_record_layer_props(
    canvas: *const MpCanvas,
    layer: u64,
    opacity: f32,
    visible: bool,
    blend: u32,
) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas
                .record_layer_props(layer, props(c, layer, opacity, visible, blend));
        }
    })
}

/// Canvas-to-target transform in target pixels:
/// `vx = a*x + c*y + tx`, `vy = b*x + d*y + ty`. Ignored if not invertible.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_view(
    canvas: *const MpCanvas,
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    tx: f32,
    ty: f32,
) {
    guard((), || {
        if let Some(cv) = unsafe { canvas_ref(canvas) } {
            cv.canvas.set_view(ViewTransform { a, b, c, d, tx, ty });
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_resize_target(
    canvas: *const MpCanvas,
    width: u32,
    height: u32,
) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.resize_target(width, height);
        }
    })
}

/// Colour around the canvas, 0xAARRGGBB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_desk_color(canvas: *const MpCanvas, argb: u32) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.set_desk_color(Color::from_argb32(argb));
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_redraw(canvas: *const MpCanvas) {
    guard((), || {
        if let Some(c) = unsafe { canvas_ref(canvas) } {
            c.canvas.redraw();
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_stats(canvas: *const MpCanvas, out: *mut MpStats) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        if out.is_null() {
            return false;
        }
        let s = c.canvas.stats();
        // SAFETY: the caller gives a writable MpStats.
        unsafe {
            *out = MpStats {
                frames: s.frames,
                dabs: s.dabs,
                gpu_bytes: s.gpu_bytes,
                input_to_frame_ms: s.input_to_frame_ms,
                input_to_frame_max_ms: s.input_to_frame_max_ms,
                frame_ms: s.frame_ms,
                layer_tiles: s.layer_tiles,
                undo_steps: s.undo_steps,
                redo_steps: s.redo_steps,
                layers_revision: s.layers_revision,
                wait_ms: s.wait_ms,
                timelapse_frames: s.timelapse_frames,
            };
        }
        true
    })
}

/// Copies the canvas as straight RGBA8 into `out` (`width*height*4` bytes).
/// Blocks until queued work is done.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_snapshot_rgba(
    canvas: *const MpCanvas,
    out: *mut u8,
    len: usize,
) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        match c.canvas.snapshot() {
            Ok(px) if !out.is_null() && len >= px.len() => {
                // SAFETY: the caller gives `len` writable bytes.
                unsafe { std::ptr::copy_nonoverlapping(px.as_ptr(), out, px.len()) };
                true
            }
            Ok(_) => {
                set_error("snapshot buffer too small");
                false
            }
            Err(e) => {
                set_error(e.to_string());
                false
            }
        }
    })
}

/// Called on the render thread after each frame with the index of the
/// texture drawn.
pub type MpFrameCallback = Option<unsafe extern "C" fn(user: *mut c_void, index: u32)>;

struct SendPtr(*mut c_void);
// SAFETY: the pointer is only handed back to the caller's own callback, which
// the caller promises is safe to run on another thread.
unsafe impl Send for SendPtr {}
// SAFETY: as above; the pointer is never dereferenced here.
unsafe impl Sync for SendPtr {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_set_frame_callback(
    canvas: *const MpCanvas,
    callback: MpFrameCallback,
    user: *mut c_void,
) {
    guard((), || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        match callback {
            Some(cb) => {
                let user = SendPtr(user);
                c.canvas.on_frame(Some(Box::new(move |i| {
                    let u = &user;
                    // SAFETY: the caller's callback and pointer.
                    unsafe { cb(u.0, i) }
                })));
            }
            None => c.canvas.on_frame(None),
        }
    })
}

/// Stops drawing to the platform target and waits until it is released.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_detach(canvas: *const MpCanvas) {
    guard((), || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return;
        };
        c.canvas.detach();
        #[cfg(target_os = "android")]
        if let Ok(mut w) = c.window.lock() {
            *w = None;
        }
    })
}

/// The last TIFF made and the picture it was made from.
type LastTiff = ((usize, u32, u32, u32), Vec<u8>);

/// A printer profile ready to preview and separate pictures (API 32).
pub struct MpPrintProof {
    proof: mpaint::format::icc::PrintProof,
    last_tiff: Mutex<Option<LastTiff>>,
}

/// Reads a CMYK printer profile (`.icc`/`.icm`); null and 0 give the
/// built-in coated-paper profile. Null on failure (see `mpaint_last_error`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_print_proof_new(icc: *const u8, len: usize) -> *mut MpPrintProof {
    guard(std::ptr::null_mut(), || {
        use mpaint::format::icc::{PrintProof, PrinterProfile};
        let profile = if icc.is_null() || len == 0 {
            PrinterProfile::built_in()
        } else {
            // SAFETY: the caller gives `len` readable bytes.
            let bytes = unsafe { std::slice::from_raw_parts(icc, len) };
            match PrinterProfile::parse(bytes) {
                Ok(p) => p,
                Err(e) => {
                    set_error(e.to_string());
                    return std::ptr::null_mut();
                }
            }
        };
        Box::into_raw(Box::new(MpPrintProof {
            proof: PrintProof::new(profile),
            last_tiff: Mutex::new(None),
        }))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_print_proof_free(p: *mut MpPrintProof) {
    guard((), || {
        if !p.is_null() {
            // SAFETY: from mpaint_print_proof_new, freed once.
            drop(unsafe { Box::from_raw(p) });
        }
    })
}

/// The profile's name, UTF-8 with a closing NUL; returns its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_print_proof_name(
    p: *const MpPrintProof,
    buf: *mut c_char,
    len: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_print_proof_new or null.
        let Some(p) = (unsafe { p.as_ref() }) else {
            return 0;
        };
        copy_str(&p.proof.profile().name, buf, len)
    })
}

/// How straight RGBA pixels may print: writes the printed look to
/// `out_rgba` (same size) and 255 per pixel to `out_outside` (`len / 4`
/// bytes, may be null) where the colour is outside what the press prints.
/// Returns the share of visible pixels outside, or -1 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_print_proof_apply(
    p: *const MpPrintProof,
    rgba: *const u8,
    len: usize,
    out_rgba: *mut u8,
    out_outside: *mut u8,
) -> f32 {
    guard(-1.0, || {
        // SAFETY: pointer from mpaint_print_proof_new or null.
        let Some(p) = (unsafe { p.as_ref() }) else {
            return -1.0;
        };
        if rgba.is_null() || out_rgba.is_null() || !len.is_multiple_of(4) {
            return -1.0;
        }
        // SAFETY: the caller gives `len` readable bytes.
        let px = unsafe { std::slice::from_raw_parts(rgba, len) };
        let r = p.proof.proof(px);
        // SAFETY: the caller gives `len` writable bytes.
        unsafe { std::slice::from_raw_parts_mut(out_rgba, len) }.copy_from_slice(&r.rgba);
        if !out_outside.is_null() {
            // SAFETY: the caller gives `len / 4` writable bytes.
            unsafe { std::slice::from_raw_parts_mut(out_outside, len / 4) }
                .copy_from_slice(&r.outside);
        }
        r.outside_share
    })
}

/// Ink amounts (0..1, cyan magenta yellow black) for one sRGB colour into
/// `out` (4 floats). Returns 1 when the colour is outside what the press
/// prints, 0 when inside, -1 on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_print_proof_cmyk(
    p: *const MpPrintProof,
    rgb: u32,
    out: *mut f32,
) -> i32 {
    guard(-1, || {
        // SAFETY: pointer from mpaint_print_proof_new or null.
        let Some(p) = (unsafe { p.as_ref() }) else {
            return -1;
        };
        let c = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
        if !out.is_null() {
            // SAFETY: the caller gives 4 writable floats.
            unsafe { std::slice::from_raw_parts_mut(out, 4) }.copy_from_slice(&p.proof.cmyk_of(c));
        }
        i32::from(p.proof.look_of(c).1)
    })
}

/// A CMYK TIFF of straight RGBA pixels on white paper with the profile
/// inside. Returns the file's size; it is written only when `cap` is big
/// enough (call again with the same picture to get it without redoing it).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_print_proof_tiff(
    p: *const MpPrintProof,
    rgba: *const u8,
    width: u32,
    height: u32,
    dpi: u32,
    out: *mut u8,
    cap: usize,
) -> usize {
    guard(0, || {
        // SAFETY: pointer from mpaint_print_proof_new or null.
        let Some(p) = (unsafe { p.as_ref() }) else {
            return 0;
        };
        let len = width as usize * height as usize * 4;
        if rgba.is_null() || len == 0 {
            return 0;
        }
        let key = (rgba as usize, width, height, dpi);
        let Ok(mut last) = p.last_tiff.lock() else {
            return 0;
        };
        let file = match last.take() {
            Some((k, f)) if k == key => f,
            _ => {
                // SAFETY: the caller gives width * height * 4 readable bytes.
                let px = unsafe { std::slice::from_raw_parts(rgba, len) };
                match p.proof.cmyk_tiff(px, width, height, dpi) {
                    Ok(f) => f,
                    Err(e) => {
                        set_error(e.to_string());
                        return 0;
                    }
                }
            }
        };
        let n = file.len();
        if !out.is_null() && cap >= n {
            // SAFETY: the caller gives `cap` writable bytes.
            unsafe { std::slice::from_raw_parts_mut(out, n) }.copy_from_slice(&file);
        } else {
            *last = Some((key, file));
        }
        n
    })
}

/// Keeps every exported function in a static link (iOS). Returns a count.
#[unsafe(no_mangle)]
pub extern "C" fn mpaint_symbols() -> usize {
    let list: [*const c_void; 110] = [
        mpaint_last_error as *const c_void,
        mpaint_api_version as *const c_void,
        mpaint_engine_new as *const c_void,
        mpaint_engine_free as *const c_void,
        mpaint_engine_adapter_name as *const c_void,
        mpaint_canvas_new as *const c_void,
        mpaint_canvas_free as *const c_void,
        mpaint_canvas_set_brush_preset as *const c_void,
        mpaint_canvas_set_brush as *const c_void,
        mpaint_canvas_set_color as *const c_void,
        mpaint_canvas_begin_stroke as *const c_void,
        mpaint_canvas_push_samples as *const c_void,
        mpaint_canvas_end_stroke as *const c_void,
        mpaint_canvas_cancel_stroke as *const c_void,
        mpaint_canvas_clear_layer as *const c_void,
        mpaint_canvas_set_view as *const c_void,
        mpaint_canvas_resize_target as *const c_void,
        mpaint_canvas_set_desk_color as *const c_void,
        mpaint_canvas_redraw as *const c_void,
        mpaint_canvas_stats as *const c_void,
        mpaint_canvas_snapshot_rgba as *const c_void,
        mpaint_canvas_set_frame_callback as *const c_void,
        mpaint_canvas_begin_erase as *const c_void,
        mpaint_canvas_undo as *const c_void,
        mpaint_canvas_redo as *const c_void,
        mpaint_canvas_set_history_limit as *const c_void,
        mpaint_canvas_layer_count as *const c_void,
        mpaint_canvas_layer_at as *const c_void,
        mpaint_canvas_add_layer as *const c_void,
        mpaint_canvas_remove_layer as *const c_void,
        mpaint_canvas_move_layer as *const c_void,
        mpaint_canvas_set_layer_props as *const c_void,
        mpaint_canvas_record_layer_props as *const c_void,
        mpaint_canvas_set_layer_flags as *const c_void,
        mpaint_canvas_set_brush_values as *const c_void,
        mpaint_brush_preset_count as *const c_void,
        mpaint_brush_preset as *const c_void,
        mpaint_canvas_start_timelapse as *const c_void,
        mpaint_canvas_stop_timelapse as *const c_void,
        mpaint_canvas_set_guides as *const c_void,
        mpaint_canvas_attach_pixels as *const c_void,
        mpaint_canvas_copy_pixels as *const c_void,
        mpaint_canvas_open as *const c_void,
        mpaint_canvas_save as *const c_void,
        mpaint_canvas_size as *const c_void,
        mpaint_canvas_layer_name as *const c_void,
        mpaint_canvas_set_layer_name as *const c_void,
        mpaint_canvas_begin_smudge as *const c_void,
        mpaint_canvas_pick_color as *const c_void,
        mpaint_canvas_fill as *const c_void,
        mpaint_canvas_begin_transform as *const c_void,
        mpaint_canvas_set_transform as *const c_void,
        mpaint_canvas_end_transform as *const c_void,
        mpaint_canvas_select_lasso as *const c_void,
        mpaint_canvas_select as *const c_void,
        mpaint_canvas_selection_bounds as *const c_void,
        mpaint_canvas_clear_selected as *const c_void,
        mpaint_canvas_duplicate_layer as *const c_void,
        mpaint_canvas_background as *const c_void,
        mpaint_canvas_set_background as *const c_void,
        mpaint_canvas_set_prediction as *const c_void,
        mpaint_canvas_set_memory_budget as *const c_void,
        mpaint_canvas_memory as *const c_void,
        mpaint_canvas_snap_shape as *const c_void,
        mpaint_canvas_set_symmetry as *const c_void,
        mpaint_canvas_apply_filter as *const c_void,
        mpaint_canvas_fill_gradient as *const c_void,
        mpaint_canvas_paste_rgba as *const c_void,
        mpaint_canvas_select_wand as *const c_void,
        mpaint_canvas_feather_selection as *const c_void,
        mpaint_canvas_selection_outline as *const c_void,
        mpaint_canvas_set_frames as *const c_void,
        mpaint_canvas_export_animation as *const c_void,
        mpaint_canvas_set_guide_points as *const c_void,
        mpaint_canvas_liquify_begin as *const c_void,
        mpaint_canvas_liquify as *const c_void,
        mpaint_canvas_liquify_end as *const c_void,
        mpaint_canvas_set_layer_mask_group as *const c_void,
        mpaint_canvas_group_count as *const c_void,
        mpaint_canvas_group_at as *const c_void,
        mpaint_canvas_group_name as *const c_void,
        mpaint_canvas_set_groups as *const c_void,
        mpaint_canvas_begin_clone as *const c_void,
        mpaint_canvas_set_wrap as *const c_void,
        mpaint_canvas_app_notes as *const c_void,
        mpaint_canvas_set_app_notes as *const c_void,
        mpaint_canvas_set_stroke_layer as *const c_void,
        mpaint_canvas_is_stroke_layer as *const c_void,
        mpaint_canvas_edit_strokes as *const c_void,
        mpaint_canvas_stroke_outlines as *const c_void,
        mpaint_canvas_stroke_at as *const c_void,
        mpaint_canvas_strokes_in_lasso as *const c_void,
        mpaint_canvas_begin_wet as *const c_void,
        mpaint_canvas_select_color_range as *const c_void,
        mpaint_canvas_set_fill_gap as *const c_void,
        mpaint_canvas_export_layers as *const c_void,
        mpaint_canvas_set_brush_tip as *const c_void,
        mpaint_import_brushes as *const c_void,
        mpaint_canvas_is_adjustment_layer as *const c_void,
        mpaint_canvas_set_adjustment as *const c_void,
        mpaint_canvas_adjustment as *const c_void,
        mpaint_print_proof_new as *const c_void,
        mpaint_print_proof_free as *const c_void,
        mpaint_print_proof_name as *const c_void,
        mpaint_print_proof_apply as *const c_void,
        mpaint_print_proof_cmyk as *const c_void,
        mpaint_print_proof_tiff as *const c_void,
        mpaint_canvas_export_vector as *const c_void,
        mpaint_canvas_liquify_warp as *const c_void,
        mpaint_canvas_set_pixel_view as *const c_void,
    ];
    list.iter().filter(|p| !p.is_null()).count()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn null_pointers_are_harmless() {
        unsafe {
            mpaint_canvas_push_samples(std::ptr::null(), std::ptr::null(), 10);
            mpaint_canvas_end_stroke(std::ptr::null());
            mpaint_canvas_free(std::ptr::null_mut());
            mpaint_engine_free(std::ptr::null_mut());
            assert!(!mpaint_canvas_stats(std::ptr::null(), std::ptr::null_mut()));
            assert!(mpaint_canvas_new(std::ptr::null(), 10, 10, 0).is_null());
            assert_eq!(
                mpaint_last_error(std::ptr::null_mut(), 0),
                "no engine".len()
            );
        }
    }

    #[test]
    fn round_trip_through_c_api() {
        let engine = mpaint_engine_new();
        if engine.is_null() {
            assert!(std::env::var_os("MPAINT_REQUIRE_GPU").is_none());
            return;
        }
        unsafe {
            let canvas = mpaint_canvas_new(engine, 128, 64, 0xFFFF_FFFF);
            assert!(!canvas.is_null());
            assert!(mpaint_canvas_set_brush_preset(canvas, 1));
            assert!(!mpaint_canvas_set_brush_preset(canvas, 99));
            mpaint_canvas_set_color(canvas, 0xFF00_0000);
            assert_eq!(mpaint_canvas_layer_count(canvas), 1);
            let mut layer = MpLayer::default();
            assert!(mpaint_canvas_layer_at(canvas, 0, &mut layer));
            assert!(layer.visible && layer.opacity == 1.0);
            mpaint_canvas_begin_stroke(canvas, layer.id);
            let mut v = Vec::new();
            for i in 0..30 {
                v.extend_from_slice(&[
                    10.0 + i as f32 * 3.0,
                    32.0,
                    1.0,
                    0.0,
                    0.0,
                    i as f32 * 4.0,
                    0.0,
                ]);
            }
            mpaint_canvas_push_samples(canvas, v.as_ptr(), v.len());
            mpaint_canvas_end_stroke(canvas);
            let mut px = vec![0u8; 128 * 64 * 4];
            assert!(mpaint_canvas_snapshot_rgba(
                canvas,
                px.as_mut_ptr(),
                px.len()
            ));
            assert!(px[(32 * 128 + 50) * 4] < 40);
            let mut name = [0 as c_char; 64];
            assert!(mpaint_engine_adapter_name(engine, name.as_mut_ptr(), name.len()) > 0);
            mpaint_canvas_free(canvas);
            mpaint_engine_free(engine);
        }
        assert_eq!(mpaint_symbols(), 110);
    }
    #[test]
    fn presets_cross_the_c_api_unchanged() {
        let n = mpaint_brush_preset_count();
        assert!(n >= 24);
        for i in 0..n {
            let mut b = MpBrush::default();
            let mut cat = 99u32;
            let mut name = [0 as c_char; 64];
            let len =
                unsafe { mpaint_brush_preset(i, &mut b, &mut cat, name.as_mut_ptr(), name.len()) };
            assert!(len > 0 && cat <= 4, "preset {i}");
            let p = BrushPreset::from_u32(i).unwrap();
            let want = Brush::preset(p);
            assert_eq!(
                Brush {
                    name: want.name.clone(),
                    ..Brush::from(&b)
                },
                want
            );
        }
        assert_eq!(
            unsafe {
                mpaint_brush_preset(
                    n,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    0,
                )
            },
            0
        );
    }

    #[test]
    fn print_proofs_cross_the_c_api() {
        unsafe {
            let p = mpaint_print_proof_new(std::ptr::null(), 0);
            assert!(!p.is_null());
            let mut name = [0 as c_char; 64];
            assert!(mpaint_print_proof_name(p, name.as_mut_ptr(), name.len()) > 5);
            let px = [0u8, 255, 0, 255, 120, 110, 100, 255];
            let mut out = [0u8; 8];
            let mut off = [0u8; 2];
            let share =
                mpaint_print_proof_apply(p, px.as_ptr(), 8, out.as_mut_ptr(), off.as_mut_ptr());
            assert!((share - 0.5).abs() < 1e-6);
            assert_eq!(off, [255, 0]);
            let mut ink = [0f32; 4];
            assert_eq!(mpaint_print_proof_cmyk(p, 0x00FF_FFFF, ink.as_mut_ptr()), 0);
            assert!(ink.iter().all(|v| *v < 0.03));
            let n = mpaint_print_proof_tiff(p, px.as_ptr(), 2, 1, 300, std::ptr::null_mut(), 0);
            assert!(n > 100);
            let mut file = vec![0u8; n];
            assert_eq!(
                mpaint_print_proof_tiff(p, px.as_ptr(), 2, 1, 300, file.as_mut_ptr(), n),
                n
            );
            assert_eq!(&file[..4], b"II*\0");
            mpaint_print_proof_free(p);
            assert!(mpaint_print_proof_new(b"nope".as_ptr(), 4).is_null());
        }
    }
}
