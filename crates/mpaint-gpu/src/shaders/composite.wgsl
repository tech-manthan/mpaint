// MPaint layer compositing: one pass per layer per tile, reading the result
// below from one texture and writing another (no render-target reads).
// Blend formulas match mpaint_core::blend; single exit per function.

struct CompositeUniform {
    // layer array index (-1 none), stroke array index (-1 none), mode, first
    idx: vec4<i32>,
    // layer opacity, stroke opacity, stroke grain strength, grain scale
    f: vec4<f32>,
    // background, premultiplied (used when `first` is 1)
    bg: vec4<f32>,
    // tile origin in canvas pixels
    origin: vec4<f32>,
    // a layer being transformed: map from canvas to source pixels
    xf_m: vec4<f32>,
    // tx, ty, 1 when the layer is transformed, 1 when the transformed part
    // is a lifted selection shown over what is left of the layer
    xf_t: vec4<f32>,
    // clip base array index (-1 none), 1 if clipped, 1 if alpha locked,
    // layer mask array index (-1 none)
    clip: vec4<i32>,
    // onion skin: rgb tint and how much of it (0 = none), display only
    tint: vec4<f32>,
};

@group(0) @binding(0) var below_tex: texture_2d<f32>;
@group(0) @binding(1) var grain_tex: texture_2d<f32>;
// Full-canvas copy of a layer being transformed.
@group(0) @binding(2) var source_tex: texture_2d<f32>;
// Adjustment layers' look-up tables, LUT_N x LUT_N wide and LUT_N tall each,
// one below the other (mpaint_core::adjust).
@group(0) @binding(3) var lut_tex: texture_2d<f32>;

const LUT_N: i32 = 17;
const ADJUST_MODE: i32 = 1000;

fn lut_at(row: i32, r: i32, g: i32, b: i32) -> vec3<f32> {
    return textureLoad(lut_tex, vec2<i32>(r + g * LUT_N, b + row * LUT_N), 0).rgb;
}

// Same as mpaint_core::adjust::apply_lut.
fn lut_sample(row: i32, c: vec3<f32>) -> vec3<f32> {
    let pos = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * f32(LUT_N - 1);
    let i0 = min(vec3<i32>(floor(pos)), vec3<i32>(LUT_N - 2));
    let f = pos - vec3<f32>(i0);
    let c00 = mix(lut_at(row, i0.x, i0.y, i0.z), lut_at(row, i0.x + 1, i0.y, i0.z), f.x);
    let c10 = mix(lut_at(row, i0.x, i0.y + 1, i0.z), lut_at(row, i0.x + 1, i0.y + 1, i0.z), f.x);
    let c01 = mix(lut_at(row, i0.x, i0.y, i0.z + 1), lut_at(row, i0.x + 1, i0.y, i0.z + 1), f.x);
    let c11 = mix(lut_at(row, i0.x, i0.y + 1, i0.z + 1), lut_at(row, i0.x + 1, i0.y + 1, i0.z + 1), f.x);
    return mix(mix(c00, c10, f.y), mix(c01, c11, f.y), f.z);
}

// Same as mpaint_core::adjust::adjust_premultiplied.
fn adjusted(row: i32, below: vec4<f32>, amount: f32) -> vec4<f32> {
    let a = below.a;
    let m = lut_sample(row, below.rgb / max(a, 1e-6));
    let k = clamp(amount, 0.0, 1.0);
    let out = vec4<f32>(below.rgb + (m * a - below.rgb) * k, a);
    return select(below, out, a > 0.0 && k > 0.0);
}

// Same as mpaint_cpu's transform: bilinear between texel centres,
// transparent outside the source.
fn source_texel(i: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(source_tex));
    let inside = all(i >= vec2<i32>(0, 0)) && all(i < size);
    let t = textureLoad(source_tex, clamp(i, vec2<i32>(0, 0), size - vec2<i32>(1, 1)), 0);
    return select(vec4<f32>(0.0), t, inside);
}

fn source_bilinear(p: vec2<f32>) -> vec4<f32> {
    let q = p - 0.5;
    let i0 = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = mix(source_texel(i0), source_texel(i0 + vec2<i32>(1, 0)), f.x);
    let b = mix(source_texel(i0 + vec2<i32>(0, 1)), source_texel(i0 + vec2<i32>(1, 1)), f.x);
    return mix(a, b, f.y);
}

fn transformed_texel(canvas: vec2<f32>) -> vec4<f32> {
    let src = vec2<f32>(
        u.xf_m.x * canvas.x + u.xf_m.z * canvas.y + u.xf_t.x,
        u.xf_m.y * canvas.x + u.xf_m.w * canvas.y + u.xf_t.y,
    );
    return source_bilinear(src);
}
@group(1) @binding(0) var layer_tiles: texture_2d_array<f32>;
// The clip base layer's page, for a clipping mask.
@group(1) @binding(1) var clip_tiles: texture_2d_array<f32>;
// The layer mask's page: its paint hides the layer.
@group(1) @binding(2) var mask_tiles: texture_2d_array<f32>;
@group(2) @binding(0) var stroke_tiles: texture_2d_array<f32>;
@group(3) @binding(0) var<uniform> u: CompositeUniform;

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

fn lum(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.3, 0.59, 0.11));
}

fn clip_color(c: vec3<f32>) -> vec3<f32> {
    let l = lum(c);
    let n = min(min(c.r, c.g), c.b);
    let x = max(max(c.r, c.g), c.b);
    var out = c;
    if (n < 0.0) {
        out = vec3<f32>(l) + (out - vec3<f32>(l)) * l / max(l - n, 1e-6);
    }
    if (x > 1.0) {
        out = vec3<f32>(l) + (out - vec3<f32>(l)) * (1.0 - l) / max(x - l, 1e-6);
    }
    return out;
}

fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
    return clip_color(c + vec3<f32>(l - lum(c)));
}

fn sat(c: vec3<f32>) -> f32 {
    return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b);
}

fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mx = max(max(c.r, c.g), c.b);
    let mn = min(min(c.r, c.g), c.b);
    let range = mx - mn;
    return select((c - vec3<f32>(mn)) * s / max(range, 1e-6), vec3<f32>(0.0), range <= 1e-6);
}

fn dodge(b: f32, s: f32) -> f32 {
    var r = min(b / max(1.0 - s, 1e-6), 1.0);
    r = select(r, 1.0, s >= 1.0);
    r = select(r, 0.0, b <= 0.0);
    return r;
}

fn burn(b: f32, s: f32) -> f32 {
    var r = 1.0 - min((1.0 - b) / max(s, 1e-6), 1.0);
    r = select(r, 0.0, s <= 0.0);
    r = select(r, 1.0, b >= 1.0);
    return r;
}

fn hard_light(b: f32, s: f32) -> f32 {
    let t = 2.0 * s - 1.0;
    return select(b + t - b * t, b * 2.0 * s, s <= 0.5);
}

fn soft_light(b: f32, s: f32) -> f32 {
    let d = select(sqrt(b), ((16.0 * b - 12.0) * b + 4.0) * b, b <= 0.25);
    return select(b + (2.0 * s - 1.0) * (d - b), b - (1.0 - 2.0 * s) * b * (1.0 - b), s <= 0.5);
}

fn separable(mode: i32, b: f32, s: f32) -> f32 {
    var r = s;
    switch mode {
        case 1: { r = b * s; }
        case 2: { r = b + s - b * s; }
        case 3: { r = hard_light(s, b); }
        case 4: { r = min(b, s); }
        case 5: { r = max(b, s); }
        case 6: { r = dodge(b, s); }
        case 7: { r = burn(b, s); }
        case 8: { r = hard_light(b, s); }
        case 9: { r = soft_light(b, s); }
        case 10: { r = abs(b - s); }
        case 11: { r = b + s - 2.0 * b * s; }
        case 16, 20: { r = min(b + s, 1.0); }
        case 17: { r = max(b - s, 0.0); }
        case 18: { r = select(min(b / max(s, 1e-6), 1.0), select(0.0, 1.0, b > 0.0), s <= 0.0); }
        case 19: { r = max(b + s - 1.0, 0.0); }
        case 21: { r = clamp(b + 2.0 * s - 1.0, 0.0, 1.0); }
        case 22: { r = select(dodge(b, 2.0 * s - 1.0), burn(b, 2.0 * s), s <= 0.5); }
        case 23: { r = select(max(b, 2.0 * s - 1.0), min(b, 2.0 * s), s <= 0.5); }
        case 24: { r = select(0.0, 1.0, b + s >= 1.0); }
        default: { r = s; }
    }
    return r;
}

fn blend_color(mode: i32, b: vec3<f32>, s: vec3<f32>) -> vec3<f32> {
    var r = vec3<f32>(separable(mode, b.r, s.r), separable(mode, b.g, s.g), separable(mode, b.b, s.b));
    switch mode {
        case 0: { r = s; }
        case 12: { r = set_lum(set_sat(s, sat(b)), lum(b)); }
        case 13: { r = set_lum(set_sat(b, sat(s)), lum(b)); }
        case 14: { r = set_lum(s, lum(b)); }
        case 15: { r = set_lum(b, lum(s)); }
        case 25: { r = select(b, s, lum(s) < lum(b)); }
        case 26: { r = select(b, s, lum(s) > lum(b)); }
        default: {}
    }
    return r;
}

fn composite(mode: i32, below: vec4<f32>, src: vec4<f32>, opacity: f32) -> vec4<f32> {
    let a_s = src.a * opacity;
    let a_b = below.a;
    let cs = select(vec3<f32>(0.0), src.rgb / max(src.a, 1e-6), src.a > 0.0);
    let cb = select(vec3<f32>(0.0), below.rgb / max(below.a, 1e-6), below.a > 0.0);
    let mixed = blend_color(mode, cb, cs);
    let rgb = src.rgb * opacity * (1.0 - a_b) + below.rgb * (1.0 - a_s) + a_s * a_b * mixed;
    let out = vec4<f32>(rgb, a_s + a_b * (1.0 - a_s));
    return select(out, below, a_s <= 0.0);
}

@fragment
fn fs_composite(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(pos.xy);
    let below = select(textureLoad(below_tex, p, 0), u.bg, u.idx.w == 1);
    let layer_texel = textureLoad(layer_tiles, p, max(u.idx.x, 0), 0);
    var src = select(vec4<f32>(0.0), layer_texel, u.idx.x >= 0);
    let moved = transformed_texel(u.origin.xy + pos.xy);
    let lifted = moved + src * (1.0 - moved.a);
    src = select(src, select(moved, lifted, u.xf_t.w > 0.5), u.xf_t.z > 0.5);
    // Paper grain on the live stroke, as fs_merge applies it when merging.
    let gi = vec2<i32>(floor((u.origin.xy + pos.xy) / max(u.f.w, 0.5)));
    let g = textureLoad(grain_tex, ((gi % 256) + 256) % 256, 0).r;
    let grain = 1.0 - u.f.z * (1.0 - g);
    let stroke_texel = textureLoad(stroke_tiles, p, max(u.idx.y, 0), 0) * (u.f.y * grain);
    // Alpha lock: the stroke paints only where the layer has paint.
    let over = stroke_texel + src * (1.0 - stroke_texel.a);
    let atop = vec4<f32>(stroke_texel.rgb * src.a + src.rgb * (1.0 - stroke_texel.a), src.a);
    src = select(src, select(over, atop, u.clip.z == 1), u.idx.y >= 0);
    // Clipping mask: shown only through the base layer's paint.
    let base = textureLoad(clip_tiles, p, max(u.clip.x, 0), 0).a;
    src = select(src, src * base, u.clip.y == 1);
    // Layer mask: hidden where the mask has paint.
    let hidden = textureLoad(mask_tiles, p, max(u.clip.w, 0), 0).a;
    src = select(src, src * (1.0 - hidden), u.clip.w >= 0);
    // Onion skin: neighbouring animation frames show tinted.
    src = vec4<f32>(mix(src.rgb, u.tint.rgb * src.a, u.tint.a), src.a);
    // An adjustment layer: its colour change on what is below, less where
    // its layer mask has paint.
    let keep = select(1.0, 1.0 - hidden, u.clip.w >= 0);
    let adjust = adjusted(max(u.idx.z - ADJUST_MODE, 0), below, u.f.x * keep);
    return select(composite(u.idx.z, below, src, u.f.x), adjust, u.idx.z >= ADJUST_MODE);
}
