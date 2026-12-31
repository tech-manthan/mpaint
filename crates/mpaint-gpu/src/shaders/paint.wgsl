// MPaint GPU shaders.
//
// Rules taken from ProCraft's driver experience (MIT OR Apache-2.0):
// every function has a single exit at its end (Samsung Xclipse drivers break
// on early returns), and no shader reads the texture it is drawing into
// (Android GPUs have no portable way to do that).

const TILE: f32 = 256.0;

// ---------------------------------------------------------------- stamp ----

struct TileUniform {
    origin: vec2<f32>,
    // x: 1 when the selection below limits the dabs; y: 1 with a picture tip
    mask: vec2<f32>,
};

@group(0) @binding(0) var<uniform> tile: TileUniform;
// The selection, one value per canvas pixel (1 x 1 when there is none).
@group(0) @binding(1) var stamp_sel: texture_2d<f32>;
// The picture tip (1 x 1 when the tip is round).
@group(0) @binding(2) var stamp_tip: texture_2d<f32>;

fn tip_texel(i: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(stamp_tip));
    let inside = all(i >= vec2<i32>(0, 0)) && all(i < size);
    let v = textureLoad(stamp_tip, clamp(i, vec2<i32>(0, 0), size - vec2<i32>(1, 1)), 0).r;
    return select(0.0, v, inside);
}

// Same as mpaint_core::dab::tip_coverage.
fn tip_coverage(d: vec2<f32>, radius: f32, angle: f32, roundness: f32) -> f32 {
    let s = sin(angle);
    let c = cos(angle);
    let k = 1.41421356 / max(radius, 1e-6);
    let u = (d.x * c + d.y * s) * k;
    let v = ((-d.x * s + d.y * c) / clamp(roundness, 0.05, 1.0)) * k;
    let dims = vec2<f32>(textureDimensions(stamp_tip));
    let side = max(dims.x, dims.y);
    let p = (vec2<f32>(u, v) * 0.5 + 0.5) * side - (side - dims) * 0.5 - 0.5;
    let i0 = vec2<i32>(floor(p));
    let f = p - floor(p);
    let a = mix(tip_texel(i0), tip_texel(i0 + vec2<i32>(1, 0)), f.x);
    let b = mix(tip_texel(i0 + vec2<i32>(0, 1)), tip_texel(i0 + vec2<i32>(1, 1)), f.x);
    return select(0.0, mix(a, b, f.y), radius > 0.0);
}

// Same as mpaint_core::selection::Selection::amount: the pixel holding the
// point, 0 outside the canvas, 1 everywhere when `on` is 0.
fn sel_amount(t: texture_2d<f32>, canvas: vec2<f32>, on: f32) -> f32 {
    let size = vec2<i32>(textureDimensions(t));
    let i = vec2<i32>(floor(canvas));
    let inside = all(i >= vec2<i32>(0, 0)) && all(i < size);
    let v = textureLoad(t, clamp(i, vec2<i32>(0, 0), size - vec2<i32>(1, 1)), 0).r;
    return select(1.0, select(0.0, v, inside), on > 0.5);
}

struct DabIn {
    // x, y, radius, hardness
    @location(0) geom: vec4<f32>,
    // premultiplied colour
    @location(1) color: vec4<f32>,
    // angle, roundness, unused, unused
    @location(2) shape: vec4<f32>,
};

struct StampOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) center: vec2<f32>,
    @location(1) radius_hardness: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) shape: vec4<f32>,
};

fn corner(vi: u32) -> vec2<f32> {
    return vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
}

@vertex
fn vs_stamp(@builtin(vertex_index) vi: u32, dab: DabIn) -> StampOut {
    var out: StampOut;
    let ext = dab.geom.z + 1.0;
    let canvas = dab.geom.xy + (corner(vi) * 2.0 - 1.0) * ext;
    let local = (canvas - tile.origin) / TILE;
    out.pos = vec4<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0, 0.0, 1.0);
    out.center = dab.geom.xy;
    out.radius_hardness = dab.geom.zw;
    out.color = dab.color;
    out.shape = dab.shape;
    return out;
}

// Same as mpaint_core::dab::tip_distance.
fn tip_distance(d: vec2<f32>, angle: f32, roundness: f32) -> f32 {
    let s = sin(angle);
    let c = cos(angle);
    let u = d.x * c + d.y * s;
    let v = -d.x * s + d.y * c;
    return length(vec2<f32>(u, v / clamp(roundness, 0.05, 1.0)));
}

// Same formula as mpaint_core::dab::coverage.
fn coverage(dist: f32, radius: f32, hardness: f32) -> f32 {
    let edge = max(radius * (1.0 - hardness), 1.0);
    let t = clamp((radius - dist) / edge, 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

@fragment
fn fs_stamp(in: StampOut) -> @location(0) vec4<f32> {
    let canvas = tile.origin + in.pos.xy;
    let d = tip_distance(canvas - in.center, in.shape.x, in.shape.y);
    let round = coverage(d, in.radius_hardness.x, in.radius_hardness.y);
    let picture = tip_coverage(canvas - in.center, in.radius_hardness.x, in.shape.x, in.shape.y);
    // Pixel art: whole pixels inside the square, nothing outside.
    let off = abs(canvas - in.center);
    let pixel = select(0.0, 1.0, max(off.x, off.y) < in.radius_hardness.x);
    let shaped = select(round, picture, tile.mask.y > 0.5);
    let c = select(shaped, pixel, in.shape.z > 0.5)
        * sel_amount(stamp_sel, canvas, tile.mask.x);
    return in.color * c;
}

// --------------------------------------------------------------- smudge ----
// Each dab drags paint by `delta`: the result is a mix of the pixel and the
// pixel `delta` behind it, both read from a copy of the area made just
// before the dab (the window), so nothing reads the texture being drawn.

struct SmudgeUniform {
    // tile origin, window origin (canvas pixels)
    origins: vec4<f32>,
    // delta x, delta y, window width, window height
    delta_size: vec4<f32>,
    // x: 1 when the selection limits the smudge
    mask: vec4<f32>,
};

@group(0) @binding(0) var<uniform> sm: SmudgeUniform;
@group(0) @binding(1) var window_tex: texture_2d<f32>;
@group(0) @binding(2) var smudge_sel: texture_2d<f32>;

@vertex
fn vs_smudge(@builtin(vertex_index) vi: u32, dab: DabIn) -> StampOut {
    var out: StampOut;
    let ext = dab.geom.z + 1.0;
    let canvas = dab.geom.xy + (corner(vi) * 2.0 - 1.0) * ext;
    let local = (canvas - sm.origins.xy) / TILE;
    out.pos = vec4<f32>(local.x * 2.0 - 1.0, 1.0 - local.y * 2.0, 0.0, 1.0);
    out.center = dab.geom.xy;
    out.radius_hardness = dab.geom.zw;
    out.color = dab.color;
    out.shape = dab.shape;
    return out;
}

fn window_texel(i: vec2<i32>) -> vec4<f32> {
    let hi = vec2<i32>(sm.delta_size.zw) - vec2<i32>(1, 1);
    return textureLoad(window_tex, clamp(i, vec2<i32>(0, 0), hi), 0);
}

// Same as mpaint_cpu's smudge: bilinear between texel centres.
fn window_bilinear(p: vec2<f32>) -> vec4<f32> {
    let q = p - 0.5;
    let i0 = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = mix(window_texel(i0), window_texel(i0 + vec2<i32>(1, 0)), f.x);
    let b = mix(window_texel(i0 + vec2<i32>(0, 1)), window_texel(i0 + vec2<i32>(1, 1)), f.x);
    return mix(a, b, f.y);
}

@fragment
fn fs_smudge(in: StampOut) -> @location(0) vec4<f32> {
    let canvas = sm.origins.xy + in.pos.xy;
    let d = tip_distance(canvas - in.center, in.shape.x, in.shape.y);
    let k = coverage(d, in.radius_hardness.x, in.radius_hardness.y) * in.color.a
        * sel_amount(smudge_sel, canvas, sm.mask.x);
    let local = canvas - sm.origins.zw;
    let here = window_texel(vec2<i32>(floor(local)));
    let there = window_bilinear(local - sm.delta_size.xy);
    return mix(here, there, k);
}

// ------------------------------------------------------------- resample ----
// Writes a layer tile from the full-canvas copy of a layer through a
// transform, when a move, scale or rotate is applied.

struct ResampleUniform {
    origin: vec4<f32>,
    // canvas to source map: a, b, c, d
    m: vec4<f32>,
    // tx, ty, unused, unused
    t: vec4<f32>,
};

@group(0) @binding(0) var<uniform> rs: ResampleUniform;
@group(0) @binding(1) var rs_source: texture_2d<f32>;

// Same as composite.wgsl's source_texel and mpaint_cpu's transform.
fn rs_texel(i: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(rs_source));
    let inside = all(i >= vec2<i32>(0, 0)) && all(i < size);
    let t = textureLoad(rs_source, clamp(i, vec2<i32>(0, 0), size - vec2<i32>(1, 1)), 0);
    return select(vec4<f32>(0.0), t, inside);
}

@fragment
fn fs_resample(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let canvas = rs.origin.xy + pos.xy;
    let src = vec2<f32>(
        rs.m.x * canvas.x + rs.m.z * canvas.y + rs.t.x,
        rs.m.y * canvas.x + rs.m.w * canvas.y + rs.t.y,
    );
    let q = src - 0.5;
    let i0 = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = mix(rs_texel(i0), rs_texel(i0 + vec2<i32>(1, 0)), f.x);
    let b = mix(rs_texel(i0 + vec2<i32>(0, 1)), rs_texel(i0 + vec2<i32>(1, 1)), f.x);
    return mix(a, b, f.y);
}

// ---------------------------------------------------------------- merge ----

struct MergeUniform {
    // stroke array layer, tile origin x, tile origin y, unused
    layer: vec4<u32>,
    // opacity, grain strength, grain scale, unused
    opacity: vec4<f32>,
};

@group(0) @binding(0) var stroke_tiles: texture_2d_array<f32>;
@group(0) @binding(1) var<uniform> merge: MergeUniform;
// Paper grain, 256 x 256, made by mpaint_core::grain.
@group(0) @binding(2) var grain_tex: texture_2d<f32>;

// Same as mpaint_core::grain::grain_at and apply_grain.
fn grain_factor(p: vec2<f32>, strength: f32, scale: f32) -> f32 {
    let i = vec2<i32>(floor(p / max(scale, 0.5)));
    let m = ((i % 256) + 256) % 256;
    let g = textureLoad(grain_tex, m, 0).r;
    return 1.0 - strength * (1.0 - g);
}

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_merge(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = textureLoad(stroke_tiles, vec2<i32>(pos.xy), i32(merge.layer.x), 0);
    let canvas = vec2<f32>(f32(merge.layer.y), f32(merge.layer.z)) + pos.xy;
    return texel * merge.opacity.x * grain_factor(canvas, merge.opacity.y, merge.opacity.z);
}

// -------------------------------------------------------------- display ----

struct ViewUniform {
    // a, b, c, d of the canvas-to-view map
    m: vec4<f32>,
    // tx, ty, view width, view height
    t_size: vec4<f32>,
};

@group(0) @binding(0) var<uniform> view: ViewUniform;
@group(1) @binding(0) var page: texture_2d_array<f32>;
@group(1) @binding(1) var page_sampler: sampler;

struct TileDrawIn {
    // canvas rect x0, y0, x1, y1
    @location(0) rect: vec4<f32>,
    // array layer, opacity, solid (1) or texture (0), sharp pixels (1)
    @location(1) params: vec4<f32>,
    // UV extent of the tile part drawn (less than 1 on the canvas edge)
    @location(2) uv: vec4<f32>,
    // colour for solid draws, premultiplied
    @location(3) color: vec4<f32>,
};

struct DisplayOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) params: vec4<f32>,
    @location(2) color: vec4<f32>,
};

@vertex
fn vs_display(@builtin(vertex_index) vi: u32, t: TileDrawIn) -> DisplayOut {
    var out: DisplayOut;
    let k = corner(vi);
    let p = mix(t.rect.xy, t.rect.zw, k);
    let v = vec2<f32>(
        view.m.x * p.x + view.m.z * p.y + view.t_size.x,
        view.m.y * p.x + view.m.w * p.y + view.t_size.y,
    );
    let ndc = v / view.t_size.zw * 2.0 - 1.0;
    out.pos = vec4<f32>(ndc.x, -ndc.y, 0.0, 1.0);
    out.uv = k * t.uv.xy;
    out.params = t.params;
    out.color = t.color;
    return out;
}

@fragment
fn fs_display(in: DisplayOut) -> @location(0) vec4<f32> {
    // Pixel view: every screen pixel takes its drawing pixel whole, so
    // pixel art stays sharp when zoomed in.
    let dims = vec2<f32>(textureDimensions(page));
    let snapped = (floor(in.uv * dims) + 0.5) / dims;
    let uv = select(in.uv, snapped, vec2<bool>(in.params.w > 0.5));
    let texel = textureSample(page, page_sampler, uv, i32(in.params.x));
    return select(texel * in.params.y, in.color, in.params.z > 0.5);
}
