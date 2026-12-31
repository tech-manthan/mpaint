/*
 * MPaint C API, version 13. Layers are named by 64-bit ids that never change. MIT OR Apache-2.0.
 *
 * Every function is safe to call with NULL handles and bad values: it then
 * does nothing and returns 0 or false. Calls on a canvas return at once; the
 * engine paints on the canvas's own thread. Colours are 0xAARRGGBB.
 *
 * MPaint is a separate project from MyPaint.
 */
#ifndef MPAINT_H
#define MPAINT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct MpEngine MpEngine;
typedef struct MpCanvas MpCanvas;

typedef struct MpStats {
  uint64_t frames;
  uint64_t dabs;
  uint64_t gpu_bytes;
  float input_to_frame_ms;
  float input_to_frame_max_ms;
  float frame_ms;
  uint32_t layer_tiles;
  uint32_t undo_steps;
  uint32_t redo_steps;
  uint64_t layers_revision; /* goes up when layers change */
  float wait_ms;            /* last frame's wait for a display buffer */
  uint32_t timelapse_frames; /* API 20 */
} MpStats;

typedef struct MpLayer {
  uint64_t id;
  float opacity;
  uint32_t blend; /* blend mode number, 0 = normal */
  uint32_t tiles;
  bool visible;
  bool clipped;      /* clipping mask on the layer below (API 18) */
  bool alpha_locked; /* strokes keep see-through parts see-through (API 18) */
  bool mask;         /* a layer mask on the layer below; visible turns it on (API 25) */
  uint32_t group;    /* its group, 0 for none (API 25) */
} MpLayer;

/* A layer group (API 25): its visibility and opacity apply to its layers. */
typedef struct MpGroup {
  uint32_t id;
  float opacity;
  bool visible;
  bool collapsed;
} MpGroup;

/* Floats per sample: x, y, pressure, tilt_x, tilt_y, time_ms, kind
 * (0 pen, 1 finger, 2 mouse, 3 eraser). x and y are canvas pixels. */
#define MPAINT_SAMPLE_STRIDE 7

enum { MPAINT_BRUSH_PENCIL = 0, MPAINT_BRUSH_INK = 1, MPAINT_BRUSH_AIRBRUSH = 2, MPAINT_BRUSH_CHARCOAL = 3 };

uint32_t mpaint_api_version(void);
size_t mpaint_last_error(char *buf, size_t len);

MpEngine *mpaint_engine_new(void);
void mpaint_engine_free(MpEngine *engine);
size_t mpaint_engine_adapter_name(const MpEngine *engine, char *buf, size_t len);

MpCanvas *mpaint_canvas_new(const MpEngine *engine, uint32_t width, uint32_t height, uint32_t background);
void mpaint_canvas_free(MpCanvas *canvas);
bool mpaint_canvas_size(const MpCanvas *canvas, uint32_t *width, uint32_t *height);

/* Files: .mpaint (project), .ora (OpenRaster), .png, .jpg. Paths are UTF-8,
   len bytes, no NUL needed. Both calls block; run them off the UI thread. */
MpCanvas *mpaint_canvas_open(const MpEngine *engine, const char *path, size_t len);
bool mpaint_canvas_save(const MpCanvas *canvas, const char *path, size_t len, bool transparent);

bool mpaint_canvas_set_brush_preset(const MpCanvas *canvas, uint32_t preset);
void mpaint_canvas_set_brush(const MpCanvas *canvas, float radius, float hardness, float flow, float opacity,
                             float spacing, float size_min, float size_gamma, float flow_min, float flow_gamma,
                             float smoothing, float angle, float roundness, float tilt_shape, float grain,
                             float grain_scale);

/* Every brush value (API 19). Values are clamped to their ranges. */
typedef struct MpBrush {
  float radius, hardness, flow, opacity, spacing;
  float size_min, size_gamma, flow_min, flow_gamma;
  float smoothing, angle, roundness, tilt_shape, grain, grain_scale;
  float scatter;          /* dab radii off the line, 0 to 20 */
  float size_jitter, flow_jitter, angle_jitter; /* 0 to 1 */
  float follow_direction; /* tip turns with the stroke, 0 to 1 */
  float lightness_jitter; /* 0 to 1 */
  uint32_t count;         /* dabs per step, 1 to 16 */
  /* API 27: */
  float hue_jitter, saturation_jitter; /* 0 to 1 */
  float speed_size, speed_flow;        /* fast strokes thinner, lighter: 0 to 1 */
  /* API 33: */
  uint32_t pixel;                      /* 1: pixel art, whole pixels, no soft edge */
} MpBrush;
void mpaint_canvas_set_brush_values(const MpCanvas *canvas, const MpBrush *brush);
uint32_t mpaint_brush_preset_count(void);
/* Fills out, category (0 sketching, 1 inking, 2 painting, 3 airbrush,
   4 texture) and name; returns the name's length, 0 if unknown. */
size_t mpaint_brush_preset(uint32_t preset, MpBrush *out, uint32_t *category, char *name, size_t name_len);
void mpaint_canvas_set_color(const MpCanvas *canvas, uint32_t argb);

void mpaint_canvas_begin_stroke(const MpCanvas *canvas, uint64_t layer);
void mpaint_canvas_push_samples(const MpCanvas *canvas, const float *values, size_t count);
void mpaint_canvas_end_stroke(const MpCanvas *canvas);
void mpaint_canvas_cancel_stroke(const MpCanvas *canvas);
/* Eraser stroke with the current brush's shape; end it with end_stroke. */
void mpaint_canvas_begin_erase(const MpCanvas *canvas, uint64_t layer);
/* Drags the paint under the brush along the stroke; flow sets the strength. */
void mpaint_canvas_begin_smudge(const MpCanvas *canvas, uint64_t layer);
/* Starts a clone stroke (API 28): dabs copy paint from (offset_x, offset_y) pixels away (dab minus source). */
void mpaint_canvas_begin_clone(const MpCanvas *canvas, uint64_t layer, float offset_x, float offset_y);
/* The app's notes kept with the drawing (API 29): copies into buf, returns the full length. */
size_t mpaint_canvas_app_notes(const MpCanvas *canvas, char *buf, size_t len);
/* Replaces the app's notes (API 29): len bytes of UTF-8, at most 1 MB, saved in .mpaint files. */
void mpaint_canvas_set_app_notes(const MpCanvas *canvas, const char *notes, size_t len);

/* Stroke layers (API 30): strokes kept so they can be edited after they are drawn.
 * set_stroke_layer: only an empty layer can become one; off keeps the pixels. Undoable.
 * edit_strokes kinds (p holds 8 floats): 0 delete, 1 transform (a, b, c, d, tx, ty, 1 to scale widths),
 * 2 recolour (rgba), 3 widths times (factor), 4 opacity, 5 reshape ids[0] (from x, y, to x, y, reach),
 * 6 smooth (amount), 7 to top (p0 1) or bottom, 8 duplicate (dx, dy). One undo step each.
 * stroke_outlines: per stroke erase, r, g, b, a, radius, n, then n x/y pairs; returns floats needed.
 * Fill, filters, liquify and clearing a selection on a stroke layer make it a plain layer. */
/* Wet paint (API 30): watercolour that spreads, darkens at its edges and dries over a few seconds;
 * wetness 0 to 1. One undo step once dry, or at once when anything else changes the drawing. */
/* Colour range (API 30): every pixel of the tapped colour anywhere, soft-edged; arguments as select_wand. */
void mpaint_canvas_select_color_range(const MpCanvas *canvas, uint64_t layer, float x, float y, uint32_t tolerance,
                                      bool all_layers, uint32_t mode);
/* Adjustment layers (API 31). Kinds: 1 hue/sat/light, 2 brightness/contrast, 3 levels black/white/gamma,
   4 curve x,y pairs, 5 colour balance (9), 6 gradient map from/to rgba, 7 invert, 8 posterize; 0 plain layer. */
bool mpaint_canvas_is_adjustment_layer(const MpCanvas *canvas, uint64_t layer);
bool mpaint_canvas_set_adjustment(const MpCanvas *canvas, uint64_t layer, uint32_t kind, const float *values, size_t n,
                                  bool record);
uint32_t mpaint_canvas_adjustment(const MpCanvas *canvas, uint64_t layer, float *out, size_t cap, size_t *n);
/* A picture tip for this and later brushes (API 31): width x height bytes, null alpha for round. */
bool mpaint_canvas_set_brush_tip(const MpCanvas *canvas, uint32_t width, uint32_t height, const uint8_t *alpha,
                                 size_t len);
/* Brush tips in an .abr, .brush, .brushset, PNG or JPEG (API 31): count, then per brush name length, name,
   spacing (f32, -1 none), width, height, tip bytes; little-endian. Returns the size; cap 0 asks for it. */
size_t mpaint_import_brushes(const uint8_t *data, size_t len, uint8_t *out, size_t cap);

/* Sharp pixel squares when zoomed in, for pixel art (API 33). */
void mpaint_canvas_set_pixel_view(const MpCanvas *canvas, bool on);
/* Whole-layer warp during a liquify (API 33). kind 0: mesh of cols x rows
 * points, values = x0, y0, x1, y1, then x, y per point row by row.
 * kind 1: cols pins, values = start x, y per pin, then end x, y per pin. */
bool mpaint_canvas_liquify_warp(const MpCanvas *canvas, uint32_t kind, uint32_t cols, uint32_t rows,
                                const float *values, size_t len);

/* Print colour (API 32). A CMYK printer profile ready to preview and
 * separate pictures. mpaint_print_proof_new(NULL, 0) gives the built-in
 * coated-paper profile; NULL on failure (see mpaint_last_error). */
typedef struct MpPrintProof MpPrintProof;
MpPrintProof *mpaint_print_proof_new(const uint8_t *icc, size_t len);
void mpaint_print_proof_free(MpPrintProof *proof);
size_t mpaint_print_proof_name(const MpPrintProof *proof, char *buf, size_t len);
/* Printed look of straight RGBA into out_rgba; 255 per pixel in
 * out_outside (may be NULL) where print can't show the colour. Returns the
 * share of visible pixels outside, or -1. */
float mpaint_print_proof_apply(const MpPrintProof *proof, const uint8_t *rgba, size_t len, uint8_t *out_rgba,
                               uint8_t *out_outside);
/* Inks (C, M, Y, K in 0..1) for 0x00RRGGBB into out[4]; 1 when outside print, 0 inside, -1 on failure. */
int32_t mpaint_print_proof_cmyk(const MpPrintProof *proof, uint32_t rgb, float *out);
/* CMYK TIFF on white paper with the profile inside; returns its size and
 * writes it when cap is big enough. */
size_t mpaint_print_proof_tiff(const MpPrintProof *proof, const uint8_t *rgba, uint32_t width, uint32_t height,
                               uint32_t dpi, uint8_t *out, size_t cap);
/* An .svg or .pdf with sharp lines: stroke layers as outlines, other layers
 * as pictures (API 32); false on failure. */
bool mpaint_canvas_export_vector(const MpCanvas *canvas, const char *path, size_t len, bool transparent);
/* Every layer as its own see-through PNG in a zip (API 30); false on failure. */
bool mpaint_canvas_export_layers(const MpCanvas *canvas, const char *path, size_t len);
/* Fills close gaps in lines up to `pixels` wide (API 30); 0 is an ordinary fill. */
void mpaint_canvas_set_fill_gap(const MpCanvas *canvas, uint32_t pixels);
void mpaint_canvas_begin_wet(const MpCanvas *canvas, uint64_t layer, float wetness);
bool mpaint_canvas_set_stroke_layer(const MpCanvas *canvas, uint64_t layer, bool on);
bool mpaint_canvas_is_stroke_layer(const MpCanvas *canvas, uint64_t layer);
bool mpaint_canvas_edit_strokes(const MpCanvas *canvas, uint64_t layer, uint32_t kind, const uint32_t *ids,
                                size_t count, const float *p);
size_t mpaint_canvas_stroke_outlines(const MpCanvas *canvas, uint64_t layer, uint32_t max_points, float *buf,
                                     size_t len);
int32_t mpaint_canvas_stroke_at(const MpCanvas *canvas, uint64_t layer, float x, float y, float tolerance);
size_t mpaint_canvas_strokes_in_lasso(const MpCanvas *canvas, uint64_t layer, const float *xy, size_t count,
                                      uint32_t *out, size_t len);
/* Wrap-around for seamless tiles (API 28). */
void mpaint_canvas_set_wrap(const MpCanvas *canvas, bool on);
void mpaint_canvas_undo(const MpCanvas *canvas);
void mpaint_canvas_redo(const MpCanvas *canvas);
void mpaint_canvas_set_history_limit(const MpCanvas *canvas, uint32_t steps);
void mpaint_canvas_clear_layer(const MpCanvas *canvas, uint64_t layer);

/* Layers, bottom first. Changes are queued; the list updates once the render
 * thread has done them (layers_revision in MpStats goes up). */
uint32_t mpaint_canvas_layer_count(const MpCanvas *canvas);
/* Timelapse (API 20): a JPEG of at most max_side pixels after each finished
   change, frame_000000.jpg and on, in dir. Both return the folder's frame
   count, or -1 (see mpaint_last_error). */
int64_t mpaint_canvas_start_timelapse(const MpCanvas *canvas, const char *dir, size_t len, uint32_t max_side);
int64_t mpaint_canvas_stop_timelapse(const MpCanvas *canvas);
/* Drawing guides (API 21): kind 0 off, 1 grid, 2 isometric (a = spacing),
   3 one-point (a, b = vanishing point), 4 two-point (a, b and c, d). With
   assist, strokes run straight along the guides. */
void mpaint_canvas_set_guides(const MpCanvas *canvas, uint32_t kind, float a, float b, float c, float d, bool assist);
/* Frames in memory (API 22) for desktops that show a pixel buffer. The frame
   callback gets index 0; copy_pixels gives the latest RGBA8 frame and its
   size (false if none yet or dst holds fewer than width*height*4 bytes). */
bool mpaint_canvas_attach_pixels(const MpCanvas *canvas, uint32_t width, uint32_t height);
bool mpaint_canvas_copy_pixels(const MpCanvas *canvas, uint8_t *dst, size_t len, uint32_t *width, uint32_t *height);
bool mpaint_canvas_layer_at(const MpCanvas *canvas, uint32_t index, MpLayer *out);
uint64_t mpaint_canvas_add_layer(const MpCanvas *canvas, uint32_t index);
void mpaint_canvas_remove_layer(const MpCanvas *canvas, uint64_t layer);
void mpaint_canvas_move_layer(const MpCanvas *canvas, uint64_t layer, uint32_t index);
void mpaint_canvas_set_layer_props(const MpCanvas *canvas, uint64_t layer, float opacity, bool visible, uint32_t blend,
                                   bool record);
void mpaint_canvas_record_layer_props(const MpCanvas *canvas, uint64_t layer, float opacity, bool visible,
                                      uint32_t blend);
/* Clipping mask and alpha lock; keeps the other settings. Undoable (API 18). */
void mpaint_canvas_set_layer_flags(const MpCanvas *canvas, uint64_t layer, bool clipped, bool alpha_locked);
/* Layer mask on the layer below, and group (0 none); keeps the other settings. Undoable (API 25). */
void mpaint_canvas_set_layer_mask_group(const MpCanvas *canvas, uint64_t layer, bool mask, uint32_t group);
/* Layer groups (API 25). set_groups replaces them all; names come one after another, name_lens[i] bytes each. */
uint32_t mpaint_canvas_group_count(const MpCanvas *canvas);
bool mpaint_canvas_group_at(const MpCanvas *canvas, uint32_t index, MpGroup *out);
size_t mpaint_canvas_group_name(const MpCanvas *canvas, uint32_t id, char *buf, size_t len);
void mpaint_canvas_set_groups(const MpCanvas *canvas, const MpGroup *groups, size_t count, const char *names,
                              const size_t *name_lens);
/* Layer names are UTF-8. layer_name returns the full length in bytes. */
size_t mpaint_canvas_layer_name(const MpCanvas *canvas, uint64_t layer, char *buf, size_t len);
void mpaint_canvas_set_layer_name(const MpCanvas *canvas, uint64_t layer, const char *name, size_t len);

/* vx = a*x + c*y + tx, vy = b*x + d*y + ty, in target pixels. */
void mpaint_canvas_set_view(const MpCanvas *canvas, float a, float b, float c, float d, float tx, float ty);
void mpaint_canvas_resize_target(const MpCanvas *canvas, uint32_t width, uint32_t height);
void mpaint_canvas_set_desk_color(const MpCanvas *canvas, uint32_t argb);
void mpaint_canvas_redraw(const MpCanvas *canvas);

bool mpaint_canvas_stats(const MpCanvas *canvas, MpStats *out);
/* Move, scale or rotate a layer: shown live, then applied (one undo step) or cancelled. */
void mpaint_canvas_begin_transform(const MpCanvas *canvas, uint64_t layer);
void mpaint_canvas_set_transform(const MpCanvas *canvas, float a, float b, float c, float d, float tx, float ty);
void mpaint_canvas_end_transform(const MpCanvas *canvas, bool apply);
/* Selection. Painting, erasing, smudging, filling, clearing and moving then
 * work only inside it. Lasso: count points as x, y pairs; mode 0 replace,
 * 1 add, 2 subtract. select op: 0 deselect, 1 all, 2 invert. Bounds are
 * x0, y0, x1, y1 as of the last finished command; false when none. */
void mpaint_canvas_select_lasso(const MpCanvas *canvas, const float *xy, size_t count, uint32_t mode);
void mpaint_canvas_select(const MpCanvas *canvas, uint32_t op);
bool mpaint_canvas_selection_bounds(const MpCanvas *canvas, uint32_t *out4);
/* The paper colour as 0xAARRGGBB, and changing it (not an undo step). */
uint32_t mpaint_canvas_background(const MpCanvas *canvas);
void mpaint_canvas_set_background(const MpCanvas *canvas, uint32_t argb);
/* How far ahead of the pen (ms) a painting stroke is guessed; 0 is off, at most 50. */
void mpaint_canvas_set_prediction(const MpCanvas *canvas, float ms);
/* Repeats strokes: kind 0 off, 1 left-right, 2 top-bottom, 3 both, 4 radial (count), 5 kaleidoscope (count). */
void mpaint_canvas_set_symmetry(const MpCanvas *canvas, uint32_t kind, uint32_t count, float center_x, float center_y);
/* QuickShape: the stroke in progress becomes a line (1), ellipse (2) or box (3); 0 leaves it. */
uint32_t mpaint_canvas_snap_shape(const MpCanvas *canvas);
/* Caps the bytes layers and undo history may take (at least 16 MiB); old undo steps go first. */
void mpaint_canvas_set_memory_budget(const MpCanvas *canvas, uint64_t bytes);
/* Bytes in use and the budget; true when nine tenths of it or more is used. */
bool mpaint_canvas_memory(const MpCanvas *canvas, uint64_t *used, uint64_t *budget);
/* Copies a layer (pixels, properties, name) just above it; returns the copy's id or 0. Undoable. */
uint64_t mpaint_canvas_duplicate_layer(const MpCanvas *canvas, uint64_t layer);
/* Clears what is selected on a layer, or all of it with no selection. Undoable. */
void mpaint_canvas_clear_selected(const MpCanvas *canvas, uint64_t layer);
/* Bucket fill with the current colour; tolerance 0..255. Undoable. */
void mpaint_canvas_fill(const MpCanvas *canvas, uint64_t layer, float x, float y, uint32_t tolerance, bool all_layers);
/* Adjustments and filters (API 23), inside the selection; one undo step. kind: 0 hue/saturation (hue, sat,
 * light), 1 brightness/contrast, 2 levels (black, white, gamma), 3 curves (x, y pairs), 4 colour balance (9 floats),
 * 5 gradient map (dark rgba, light rgba), 6 invert, 7 blur (radius), 8 motion blur (distance, angle), 9 sharpen
 * (amount, radius), 10 noise (amount, seed); from API 26: 11 pixelate (size), 12 halftone (size, angle), 13 glitch
 * (amount, seed), 14 glow (radius, strength), 15 posterize (levels), 16 pattern (kind, size, angle, rgba); from API 29:
 * 17 watercolour edges (width, strength), 18 thick paint (depth, light angle). */
void mpaint_canvas_apply_filter(const MpCanvas *canvas, uint64_t layer, uint32_t kind, const float *params,
                                size_t count);
/* Gradient over a layer (API 23): kind 0 linear, 1 radial, 2 sweep; colours 0xAARRGGBB. Undoable. */
void mpaint_canvas_fill_gradient(const MpCanvas *canvas, uint64_t layer, uint32_t kind, float x0, float y0, float x1,
                                 float y1, uint32_t start_argb, uint32_t end_argb);
/* Lays straight RGBA8 (width*height*4 bytes) over a layer at x, y (API 23). Undoable. */
void mpaint_canvas_paste_rgba(const MpCanvas *canvas, uint64_t layer, int32_t x, int32_t y, uint32_t width,
                              uint32_t height, const uint8_t *rgba, size_t len);
/* Magic wand (API 23): mode 0 replace, 1 add, 2 subtract; tolerance 0..255. */
void mpaint_canvas_select_wand(const MpCanvas *canvas, uint64_t layer, float x, float y, uint32_t tolerance,
                               bool all_layers, uint32_t mode);
/* Selection edges after queued work (API 23): writes [loops, n, x, y, ...] up to cap floats; returns the size. */
size_t mpaint_canvas_selection_outline(const MpCanvas *canvas, float *out, size_t cap);
/* Animation view (API 23): shows only these layers, each with an opacity and an onion-skin tint (r, g, b, amount;
 * tints may be null). Null ids shows the layers as they are. */
void mpaint_canvas_set_frames(const MpCanvas *canvas, const uint64_t *ids, const float *opacity, const float *tints,
                              size_t count);
/* Saves an animation (API 23): each frame layer alone over the background plus the always layers. A path ending in
 * .gif gets a looping GIF; any other path is a folder of frame_000000.jpg... Returns files written or -1. */
int32_t mpaint_canvas_export_animation(const MpCanvas *canvas, const char *path, size_t len, const uint64_t *frames,
                                       size_t count, const uint64_t *always, size_t always_count, float fps,
                                       uint32_t max_side);
/* Sets the drawing guide from count x,y pairs (API 24). Kinds as mpaint_canvas_set_guides plus 5 three-point
 * perspective (left, right, third point), 6 ruler (its two ends) and, from API 29, 7 ellipse ruler (centre, end of one
 * axis, a point at the other axis's distance). size is the grid spacing. */
void mpaint_canvas_set_guide_points(const MpCanvas *canvas, uint32_t kind, float size, const float *points, size_t count,
                                    bool assist);
/* Starts a liquify on a layer (API 24); false when there is no such layer. */
bool mpaint_canvas_liquify_begin(const MpCanvas *canvas, uint64_t layer);
/* One liquify move (API 24). Modes: 0 push, 1 twirl right, 2 twirl left, 3 pinch, 4 expand, 5 restore. */
void mpaint_canvas_liquify(const MpCanvas *canvas, float x, float y, float dx, float dy, float radius, float strength,
                           uint32_t mode);
/* Ends a liquify (API 24): keep makes it one undo step, otherwise the layer goes back. */
void mpaint_canvas_liquify_end(const MpCanvas *canvas, bool keep);
/* Softens the selection's edge over about radius pixels (API 23). */
void mpaint_canvas_feather_selection(const MpCanvas *canvas, float radius);
/* Colour shown at a canvas position as 0xAARRGGBB (eyedropper). False outside the canvas. */
bool mpaint_canvas_pick_color(const MpCanvas *canvas, float x, float y, uint32_t *out_argb);
/* Straight RGBA8, width*height*4 bytes. Blocks until queued work is done. */
bool mpaint_canvas_snapshot_rgba(const MpCanvas *canvas, uint8_t *out, size_t len);

typedef void (*MpFrameCallback)(void *user, uint32_t index);
/* Called on the render thread after each finished frame. */
void mpaint_canvas_set_frame_callback(const MpCanvas *canvas, MpFrameCallback callback, void *user);
/* Stops drawing to the platform target; returns once it is released. */
void mpaint_canvas_detach(const MpCanvas *canvas);

#if defined(__APPLE__)
/* Draws into a ring of BGRA IOSurfaces (IOSurfaceRef), in turn. */
bool mpaint_canvas_attach_iosurfaces(const MpCanvas *canvas, void *const *surfaces, uint32_t count, uint32_t width,
                                     uint32_t height);
#endif

size_t mpaint_symbols(void);

#ifdef __cplusplus
}
#endif
#endif /* MPAINT_H */
