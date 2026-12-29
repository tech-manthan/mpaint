//! Adjustments, filters, gradients and pasted pictures: changes worked out
//! on the CPU over a whole layer, held as premultiplied RGBA8 rows of
//! `width` x `height` pixels.
//!
//! Colour adjustments work on straight (un-premultiplied) colour and keep
//! each pixel's alpha. Blurs work on premultiplied colour, so edges do not
//! pick up dark fringes.

use crate::{Color, Point};

/// A change to every pixel of a layer.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// `hue` in degrees (-180 to 180), `saturation` and `lightness` from -1
    /// to 1 (0 leaves them).
    HueSaturation {
        hue: f32,
        saturation: f32,
        lightness: f32,
    },
    /// Both from -1 to 1.
    BrightnessContrast { brightness: f32, contrast: f32 },
    /// Input black and white points (0 to 1) and the middle gamma (0.1 to 10).
    Levels { black: f32, white: f32, gamma: f32 },
    /// A tone curve through these (input, output) points, each 0 to 1. The
    /// ends (0, 0) and (1, 1) are added when missing.
    Curves { points: Vec<[f32; 2]> },
    /// Red, green and blue pushes (-1 to 1) for shadows, midtones and
    /// highlights.
    ColorBalance {
        shadows: [f32; 3],
        midtones: [f32; 3],
        highlights: [f32; 3],
    },
    /// Dark parts take `from`, light parts `to`, in between a blend.
    GradientMap { from: Color, to: Color },
    /// Every colour turned to its opposite.
    Invert,
    /// Gaussian-like blur of this radius in pixels.
    Blur { radius: f32 },
    /// Blur along a line `distance` pixels long at `angle` radians.
    MotionBlur { distance: f32, angle: f32 },
    /// Unsharp mask: `amount` (0 to 5) of the difference from a blur of
    /// `radius` pixels added back.
    Sharpen { amount: f32, radius: f32 },
    /// Random light and dark grain, `amount` from 0 to 1.
    Noise { amount: f32, seed: u32 },
    /// Squares of `size` pixels (2 to 256), each the average of its pixels.
    Pixelate { size: f32 },
    /// Round dots on a grid `size` pixels apart (3 to 128), turned by
    /// `angle` radians; each dot's area follows how covered its cell is.
    Halftone { size: f32, angle: f32 },
    /// Red pushed one way and blue the other by `amount` pixels (0 to 64),
    /// with some bands of rows slid sideways.
    Glitch { amount: f32, seed: u32 },
    /// A soft glow of `radius` pixels around the bright parts, `strength`
    /// from 0 to 2.
    Bloom { radius: f32, strength: f32 },
    /// Each channel kept to `levels` steps (2 to 32).
    Posterize { levels: f32 },
    /// A repeating pattern in `color` laid over the layer: `kind` 0 stripes,
    /// 1 dots, 2 checks, 3 grid lines, 4 crosshatch; one repeat is `size`
    /// pixels (4 to 512), turned by `angle` radians.
    Pattern {
        kind: u32,
        size: f32,
        angle: f32,
        color: Color,
    },
    /// Watercolour edges: paint thins in the middle of each shape and
    /// gathers at its edges, as it does when wet paint dries; `width`
    /// pixels (1 to 64), `strength` 0 to 1.
    WetEdges { width: f32, strength: f32 },
    /// Thick paint: the layer lit as if its paint stood up from the paper,
    /// thicker where it is more solid and darker, with light from `angle`
    /// radians; `depth` 0 to 4.
    ThickPaint { depth: f32, angle: f32 },
}

/// The shape of a gradient fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GradientKind {
    /// Straight bands from `from` to `to`.
    Linear,
    /// Rings around `from`, reaching `to` at the end colour.
    Radial,
    /// Turning around `from`, starting in the direction of `to`.
    Sweep,
}

/// A gradient painted over a layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub from: Point,
    pub to: Point,
    pub start: Color,
    pub end: Color,
}

/// A picture laid over a layer, its top-left corner at (`x`, `y`) in canvas
/// pixels. `rgba` is straight (not premultiplied) RGBA8.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Anything that changes a layer's pixels on the CPU.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Filter(Filter),
    Gradient(Gradient),
    Picture(Picture),
}

impl Edit {
    /// Applies the edit to `img` (premultiplied RGBA8, `width` x `height`).
    /// Returns false when the edit is not valid (wrong sizes, not finite).
    pub fn apply(&self, width: u32, height: u32, img: &mut [u8]) -> bool {
        if img.len() != width as usize * height as usize * 4 {
            return false;
        }
        match self {
            Edit::Filter(f) => apply_filter(f, width, height, img),
            Edit::Gradient(g) => paint_gradient(g, width, height, img),
            Edit::Picture(p) => paste_picture(p, width, height, img),
        }
    }
}

fn unit(v: u8) -> f32 {
    f32::from(v) / 255.0
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Straight colour of a premultiplied pixel, and its alpha.
fn straight(p: [u8; 4]) -> ([f32; 3], f32) {
    let a = unit(p[3]);
    if a <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    (
        [
            (unit(p[0]) / a).min(1.0),
            (unit(p[1]) / a).min(1.0),
            (unit(p[2]) / a).min(1.0),
        ],
        a,
    )
}

fn premultiplied(c: [f32; 3], a: f32) -> [u8; 4] {
    let c = c.map(|v| v.clamp(0.0, 1.0));
    [byte(c[0] * a), byte(c[1] * a), byte(c[2] * a), byte(a)]
}

/// Runs `f` on the straight colour of every pixel that has some alpha.
fn map_colour(img: &mut [u8], f: impl Fn([f32; 3]) -> [f32; 3]) {
    let (px, _) = img.as_chunks_mut::<4>();
    for p in px {
        if p[3] == 0 {
            continue;
        }
        let (c, a) = straight(*p);
        let out = f(c);
        *p = premultiplied(out, a);
    }
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn apply_filter(filter: &Filter, width: u32, height: u32, img: &mut [u8]) -> bool {
    match *filter {
        Filter::HueSaturation {
            hue,
            saturation,
            lightness,
        } => {
            if !finite(&[hue, saturation, lightness]) {
                return false;
            }
            let (s, l) = (saturation.clamp(-1.0, 1.0), lightness.clamp(-1.0, 1.0));
            map_colour(img, |c| {
                let (h0, s0, l0) = to_hsl(c);
                let h1 = (h0 + hue / 360.0).rem_euclid(1.0);
                let s1 = if s > 0.0 {
                    s0 + (1.0 - s0) * s
                } else {
                    s0 * (1.0 + s)
                };
                let l1 = if l > 0.0 {
                    l0 + (1.0 - l0) * l
                } else {
                    l0 * (1.0 + l)
                };
                from_hsl(h1, s1, l1)
            });
        }
        Filter::BrightnessContrast {
            brightness,
            contrast,
        } => {
            if !finite(&[brightness, contrast]) {
                return false;
            }
            let (b, k) = (brightness.clamp(-1.0, 1.0), contrast.clamp(-1.0, 1.0));
            // Contrast from 0x (flat grey) to about 4x.
            let gain = if k >= 0.0 { 1.0 + 3.0 * k } else { 1.0 + k };
            map_colour(img, |c| c.map(|v| (v - 0.5) * gain + 0.5 + b));
        }
        Filter::Levels {
            black,
            white,
            gamma,
        } => {
            if !finite(&[black, white, gamma]) {
                return false;
            }
            let lo = black.clamp(0.0, 1.0);
            let hi = white.clamp(0.0, 1.0).max(lo + 1.0 / 255.0);
            let g = 1.0 / gamma.clamp(0.1, 10.0);
            let lut = lut(|v| ((v - lo) / (hi - lo)).clamp(0.0, 1.0).powf(g));
            map_colour(img, |c| c.map(|v| look(&lut, v)));
        }
        Filter::Curves { ref points } => {
            if points.iter().any(|p| !finite(p)) || points.len() > 64 {
                return false;
            }
            let curve = Curve::new(points);
            let lut = lut(|v| curve.at(v));
            map_colour(img, |c| c.map(|v| look(&lut, v)));
        }
        Filter::ColorBalance {
            shadows,
            midtones,
            highlights,
        } => {
            if !finite(&shadows) || !finite(&midtones) || !finite(&highlights) {
                return false;
            }
            let clamp3 = |v: [f32; 3]| v.map(|x| x.clamp(-1.0, 1.0) * 0.4);
            let (sh, mi, hi) = (clamp3(shadows), clamp3(midtones), clamp3(highlights));
            map_colour(img, |c| {
                let l = luma(c);
                let ws = (1.0 - l) * (1.0 - l);
                let wh = l * l;
                let wm = (1.0 - ws - wh).max(0.0);
                [
                    c[0] + sh[0] * ws + mi[0] * wm + hi[0] * wh,
                    c[1] + sh[1] * ws + mi[1] * wm + hi[1] * wh,
                    c[2] + sh[2] * ws + mi[2] * wm + hi[2] * wh,
                ]
            });
        }
        Filter::GradientMap { from, to } => {
            let (f, t) = (from.sanitized(), to.sanitized());
            map_colour(img, |c| {
                let l = luma(c);
                [
                    f.r + (t.r - f.r) * l,
                    f.g + (t.g - f.g) * l,
                    f.b + (t.b - f.b) * l,
                ]
            });
        }
        Filter::Invert => map_colour(img, |c| c.map(|v| 1.0 - v)),
        Filter::Blur { radius } => {
            if !radius.is_finite() {
                return false;
            }
            gaussian(img, width, height, radius.clamp(0.0, 250.0));
        }
        Filter::MotionBlur { distance, angle } => {
            if !finite(&[distance, angle]) {
                return false;
            }
            motion(img, width, height, distance.clamp(0.0, 500.0), angle);
        }
        Filter::Sharpen { amount, radius } => {
            if !finite(&[amount, radius]) {
                return false;
            }
            let mut blurred = img.to_vec();
            gaussian(&mut blurred, width, height, radius.clamp(0.5, 50.0));
            let k = amount.clamp(0.0, 5.0);
            let (px, _) = img.as_chunks_mut::<4>();
            let (bl, _) = blurred.as_chunks::<4>();
            for (p, b) in px.iter_mut().zip(bl) {
                let a = f32::from(p[3]);
                for (v, bv) in p.iter_mut().take(3).zip(b) {
                    let x = f32::from(*v) + k * (f32::from(*v) - f32::from(*bv));
                    *v = x.round().clamp(0.0, a) as u8;
                }
            }
        }
        Filter::Noise { amount, seed } => {
            if !amount.is_finite() {
                return false;
            }
            let k = amount.clamp(0.0, 1.0) * 0.5;
            let mut state = seed.max(1) ^ 0x9E37_79B9;
            let mut rand = move || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 8) as f32 / (1u32 << 24) as f32
            };
            let (px, _) = img.as_chunks_mut::<4>();
            for p in px {
                if p[3] == 0 {
                    continue;
                }
                let (c, a) = straight(*p);
                let d = (rand() - 0.5) * 2.0 * k;
                *p = premultiplied(c.map(|v| v + d), a);
            }
        }
        Filter::Pixelate { size } => {
            if !size.is_finite() {
                return false;
            }
            pixelate(img, width, height, size.clamp(2.0, 256.0) as usize);
        }
        Filter::Halftone { size, angle } => {
            if !finite(&[size, angle]) {
                return false;
            }
            halftone(img, width, height, size.clamp(3.0, 128.0), angle);
        }
        Filter::Glitch { amount, seed } => {
            if !amount.is_finite() {
                return false;
            }
            glitch(img, width, height, amount.clamp(0.0, 64.0), seed);
        }
        Filter::Bloom { radius, strength } => {
            if !finite(&[radius, strength]) {
                return false;
            }
            bloom(
                img,
                width,
                height,
                radius.clamp(1.0, 100.0),
                strength.clamp(0.0, 2.0),
            );
        }
        Filter::Posterize { levels } => {
            if !levels.is_finite() {
                return false;
            }
            let n = levels.clamp(2.0, 32.0).round() - 1.0;
            map_colour(img, |c| c.map(|v| (v * n).round() / n));
        }
        Filter::Pattern {
            kind,
            size,
            angle,
            color,
        } => {
            if !finite(&[size, angle]) || kind > 4 {
                return false;
            }
            pattern(img, width, kind, size.clamp(4.0, 512.0), angle, color);
        }
        Filter::WetEdges { width: w, strength } => {
            if !finite(&[w, strength]) {
                return false;
            }
            wet_edges(
                img,
                width,
                height,
                w.clamp(1.0, 64.0),
                strength.clamp(0.0, 1.0),
            );
        }
        Filter::ThickPaint { depth, angle } => {
            if !finite(&[depth, angle]) {
                return false;
            }
            thick_paint(img, width, height, depth.clamp(0.0, 4.0), angle);
        }
    }
    true
}

fn pixelate(img: &mut [u8], width: u32, height: u32, size: usize) {
    let (w, h) = (width as usize, height as usize);
    let (px, _) = img.as_chunks_mut::<4>();
    for by in (0..h).step_by(size) {
        for bx in (0..w).step_by(size) {
            let (x1, y1) = ((bx + size).min(w), (by + size).min(h));
            let mut sum = [0.0f32; 4];
            for y in by..y1 {
                for x in bx..x1 {
                    if let Some(p) = px.get(y * w + x) {
                        add4(&mut sum, p.map(f32::from), 1.0);
                    }
                }
            }
            let n = ((x1 - bx) * (y1 - by)).max(1) as f32;
            let avg = sum.map(|v| (v / n).round().clamp(0.0, 255.0) as u8);
            for y in by..y1 {
                for x in bx..x1 {
                    if let Some(p) = px.get_mut(y * w + x) {
                        *p = avg;
                    }
                }
            }
        }
    }
}

fn halftone(img: &mut [u8], width: u32, height: u32, size: f32, angle: f32) {
    let (w, h) = (width as usize, height as usize);
    let src: Vec<[u8; 4]> = img.as_chunks::<4>().0.to_vec();
    let (cos, sin) = (angle.cos(), angle.sin());
    // Grid cell (in turned space) of each pixel, and the average colour of
    // every cell.
    let cell_of = |x: f32, y: f32| -> (i64, i64, f32, f32) {
        let (u, v) = (x * cos + y * sin, -x * sin + y * cos);
        let (cu, cv) = ((u / size).floor(), (v / size).floor());
        (
            cu as i64,
            cv as i64,
            u - (cu + 0.5) * size,
            v - (cv + 0.5) * size,
        )
    };
    // Cell numbers span a box set by the turned corners of the layer.
    let corners = [
        (0.0, 0.0),
        (w as f32, 0.0),
        (0.0, h as f32),
        (w as f32, h as f32),
    ];
    let (mut u0, mut v0, mut u1, mut v1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for (x, y) in corners {
        let (cu, cv, _, _) = cell_of(x, y);
        u0 = u0.min(cu);
        v0 = v0.min(cv);
        u1 = u1.max(cu);
        v1 = v1.max(cv);
    }
    let cols = (u1 - u0 + 1).max(1) as usize;
    let rows = (v1 - v0 + 1).max(1) as usize;
    let index = |cu: i64, cv: i64| -> usize { (cv - v0) as usize * cols + (cu - u0) as usize };
    let mut cells = vec![([0.0f32; 4], 0.0f32); cols * rows];
    for (i, p) in src.iter().enumerate() {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let (cu, cv, _, _) = cell_of(x, y);
        if let Some(e) = cells.get_mut(index(cu, cv)) {
            add4(&mut e.0, p.map(f32::from), 1.0);
            e.1 += 1.0;
        }
    }
    let (px, _) = img.as_chunks_mut::<4>();
    for (i, p) in px.iter_mut().enumerate().take(w * h) {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let (cu, cv, du, dv) = cell_of(x, y);
        let Some((sum, n)) = cells.get(index(cu, cv)) else {
            continue;
        };
        let avg = sum.map(|v| v / n.max(1.0) / 255.0);
        let cover = avg[3];
        if cover <= 0.0 {
            *p = [0; 4];
            continue;
        }
        // A dot whose area is `cover` of the cell.
        let r = (cover / std::f32::consts::PI).sqrt() * size;
        let d = (du * du + dv * dv).sqrt();
        let k = (r - d + 0.5).clamp(0.0, 1.0);
        let c = [avg[0] / cover, avg[1] / cover, avg[2] / cover];
        *p = premultiplied(c, k);
    }
}

fn glitch(img: &mut [u8], width: u32, height: u32, amount: f32, seed: u32) {
    if amount < 0.5 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    let src: Vec<[u8; 4]> = img.as_chunks::<4>().0.to_vec();
    let mut state = seed.max(1) ^ 0x85EB_CA6B;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    // Bands of rows slid sideways.
    let mut slide = vec![0isize; h];
    let mut y = 0;
    while y < h {
        let band = 4 + (rand() * 40.0) as usize;
        let s = if rand() < 0.3 {
            ((rand() - 0.5) * amount * 4.0).round() as isize
        } else {
            0
        };
        for v in slide.iter_mut().skip(y).take(band) {
            *v = s;
        }
        y += band;
    }
    let shift = amount.round() as isize;
    let at = |x: isize, y: usize| -> [u8; 4] {
        let x = x.clamp(0, w as isize - 1) as usize;
        src.get(y * w + x).copied().unwrap_or([0; 4])
    };
    let (px, _) = img.as_chunks_mut::<4>();
    for (i, p) in px.iter_mut().enumerate().take(w * h) {
        let (x, y) = ((i % w) as isize, i / w);
        let o = x - slide.get(y).copied().unwrap_or(0);
        let r = at(o - shift, y);
        let g = at(o, y);
        let b = at(o + shift, y);
        let a = r[3].max(g[3]).max(b[3]);
        *p = [r[0].min(a), g[1].min(a), b[2].min(a), a];
    }
}

fn bloom(img: &mut [u8], width: u32, height: u32, radius: f32, strength: f32) {
    let mut glow = img.to_vec();
    {
        let (px, _) = glow.as_chunks_mut::<4>();
        for p in px {
            let (c, a) = straight(*p);
            let k = ((luma(c) - 0.55) / 0.45).clamp(0.0, 1.0);
            *p = premultiplied(c, a * k);
        }
    }
    gaussian(&mut glow, width, height, radius);
    let (px, _) = img.as_chunks_mut::<4>();
    let (gl, _) = glow.as_chunks::<4>();
    for (p, g) in px.iter_mut().zip(gl) {
        // Screen the glow over the layer.
        for (v, gv) in p.iter_mut().zip(g) {
            let (a, b) = (unit(*v), unit(*gv) * strength);
            *v = byte(a + b - a * b.min(1.0));
        }
        let a = p[3];
        for c in p.iter_mut().take(3) {
            *c = (*c).min(a);
        }
    }
}

fn wet_edges(img: &mut [u8], width: u32, height: u32, w: f32, strength: f32) {
    // How solid the paint is around each pixel.
    let mut around = img.to_vec();
    gaussian(&mut around, width, height, w);
    let (px, _) = img.as_chunks_mut::<4>();
    let (ar, _) = around.as_chunks::<4>();
    for (p, b) in px.iter_mut().zip(ar) {
        let (c, a) = straight(*p);
        if a <= 0.0 {
            continue;
        }
        let near = unit(b[3]);
        // Inside a shape `near` is about `a`; at its edge it falls away.
        // Measured against the paint itself, so soft strokes get edges too.
        let edge = ((a - near) / a.max(0.02) * 3.0).clamp(0.0, 1.0);
        let thin = 1.0 - strength * 0.45;
        let out = (a * thin + edge * strength * 0.9 * a).clamp(0.0, 1.0);
        // Gathered pigment is a little deeper in colour.
        let deepen = 1.0 - edge * strength * 0.25;
        *p = premultiplied(c.map(|v| v * deepen), out);
    }
}

fn thick_paint(img: &mut [u8], width: u32, height: u32, depth: f32, angle: f32) {
    let (w, h) = (width as usize, height as usize);
    // Height: solid, darker paint stands higher, smoothed a little so the
    // light rolls over it.
    let mut height_map = img.to_vec();
    {
        let (px, _) = height_map.as_chunks_mut::<4>();
        for p in px {
            let (c, a) = straight(*p);
            let v = a * (0.6 + 0.4 * (1.0 - luma(c)));
            let b = byte(v);
            *p = [b, b, b, 255];
        }
    }
    gaussian(&mut height_map, width, height, 1.5);
    let hm = |x: usize, y: usize| -> f32 {
        height_map
            .get((y.min(h - 1) * w + x.min(w - 1)) * 4)
            .map_or(0.0, |&v| unit(v))
    };
    let (lx, ly) = (angle.cos(), angle.sin());
    let (lz, scale) = (0.75_f32, depth * 6.0);
    let (px, _) = img.as_chunks_mut::<4>();
    for (i, p) in px.iter_mut().enumerate() {
        let (c, a) = straight(*p);
        if a <= 0.0 {
            continue;
        }
        let (x, y) = (i % w, i / w);
        let dx = (hm(x + 1, y) - hm(x.saturating_sub(1), y)) * scale;
        let dy = (hm(x, y + 1) - hm(x, y.saturating_sub(1))) * scale;
        // The surface normal and how much it faces the light.
        let n = (dx * dx + dy * dy + 1.0).sqrt();
        let (nx, ny, nz) = (-dx / n, -dy / n, 1.0 / n);
        let ll = (lx * lx + ly * ly + lz * lz).sqrt();
        let facing = (nx * lx + ny * ly + nz * lz) / ll;
        let flat = lz / ll;
        let shade = 1.0 + (facing - flat) * 1.4;
        // A little shine where the paint faces the light most.
        let shine = ((facing - 0.92).max(0.0) / 0.08).powi(2) * 0.35 * depth.min(1.0);
        *p = premultiplied(c.map(|v| (v * shade + shine).clamp(0.0, 1.0)), a);
    }
}

fn pattern(img: &mut [u8], width: u32, kind: u32, size: f32, angle: f32, color: Color) {
    let base = color.sanitized().premultiplied();
    let (cos, sin) = (angle.cos(), angle.sin());
    let w = width as usize;
    // Distance in pixels to the nearest line through multiples of `size`.
    let line = |t: f32| -> f32 {
        let f = (t / size).rem_euclid(1.0);
        f.min(1.0 - f) * size
    };
    let thick = (size * 0.12).max(1.0);
    let (px, _) = img.as_chunks_mut::<4>();
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let (u, v) = (x * cos + y * sin, -x * sin + y * cos);
        let cover = match kind {
            0 => (size * 0.25 - line(u) + 0.5).clamp(0.0, 1.0),
            1 => {
                let (du, dv) = (line(u), line(v));
                (size * 0.3 - (du * du + dv * dv).sqrt() + 0.5).clamp(0.0, 1.0)
            }
            2 => {
                let a = ((u / size).floor() + (v / size).floor()).rem_euclid(2.0) < 1.0;
                if a { 1.0 } else { 0.0 }
            }
            3 => (thick * 0.5 - line(u).min(line(v)) + 0.5).clamp(0.0, 1.0),
            _ => {
                let (d1, d2) = (line(u + v), line(u - v));
                (thick * 0.5 - d1.min(d2) + 0.5).clamp(0.0, 1.0)
            }
        };
        if cover > 0.0 {
            over(p, base.map(|c| c * cover));
        }
    }
}

fn lut(f: impl Fn(f32) -> f32) -> [f32; 256] {
    std::array::from_fn(|i| f(i as f32 / 255.0))
}

fn look(lut: &[f32; 256], v: f32) -> f32 {
    let i = (v.clamp(0.0, 1.0) * 255.0).round() as usize;
    lut.get(i).copied().unwrap_or(v)
}

/// A smooth curve through points that never overshoots between them
/// (monotone cubic, Fritsch and Carlson).
struct Curve {
    xs: Vec<f32>,
    ys: Vec<f32>,
    ms: Vec<f32>,
}

impl Curve {
    fn new(points: &[[f32; 2]]) -> Self {
        let mut pts: Vec<[f32; 2]> = points
            .iter()
            .map(|p| [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0)])
            .collect();
        pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
        pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4);
        if pts.first().is_none_or(|p| p[0] > 1e-4) {
            pts.insert(0, [0.0, 0.0]);
        }
        if pts.last().is_none_or(|p| p[0] < 1.0 - 1e-4) {
            pts.push([1.0, 1.0]);
        }
        let xs: Vec<f32> = pts.iter().map(|p| p[0]).collect();
        let ys: Vec<f32> = pts.iter().map(|p| p[1]).collect();
        let n = xs.len();
        let delta: Vec<f32> = xs
            .windows(2)
            .zip(ys.windows(2))
            .map(|(x, y)| match (x, y) {
                ([x0, x1], [y0, y1]) => (y1 - y0) / (x1 - x0).max(1e-6),
                _ => 0.0,
            })
            .collect();
        let mut ms = vec![0.0; n];
        for (i, m) in ms.iter_mut().enumerate() {
            let before = i.checked_sub(1).and_then(|j| delta.get(j)).copied();
            let after = delta.get(i).copied();
            *m = match (before, after) {
                (Some(a), Some(b)) if a * b > 0.0 => 2.0 / (1.0 / a + 1.0 / b),
                (Some(_), Some(_)) => 0.0,
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => 1.0,
            };
        }
        Curve { xs, ys, ms }
    }

    fn at(&self, x: f32) -> f32 {
        let i = self
            .xs
            .iter()
            .rposition(|v| *v <= x)
            .unwrap_or(0)
            .min(self.xs.len().saturating_sub(2));
        let (Some(&x0), Some(&x1), Some(&y0), Some(&y1), Some(&m0), Some(&m1)) = (
            self.xs.get(i),
            self.xs.get(i + 1),
            self.ys.get(i),
            self.ys.get(i + 1),
            self.ms.get(i),
            self.ms.get(i + 1),
        ) else {
            return x;
        };
        let h = (x1 - x0).max(1e-6);
        let t = ((x - x0) / h).clamp(0.0, 1.0);
        let (t2, t3) = (t * t, t * t * t);
        let v = (2.0 * t3 - 3.0 * t2 + 1.0) * y0
            + (t3 - 2.0 * t2 + t) * h * m0
            + (-2.0 * t3 + 3.0 * t2) * y1
            + (t3 - t2) * h * m1;
        v.clamp(0.0, 1.0)
    }
}

fn to_hsl(c: [f32; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0], c[1], c[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, s, l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let (s, l) = (s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    if s < 1e-6 {
        return [l; 3];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let channel = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
}

/// Three box blurs in a row look like a Gaussian of `radius` (its sigma).
pub(crate) fn gaussian(img: &mut [u8], width: u32, height: u32, radius: f32) {
    if radius < 0.5 {
        return;
    }
    // Box sizes for three passes (Kovesi).
    let sigma = radius;
    let n = 3.0;
    let wl = ((12.0 * sigma * sigma / n + 1.0).sqrt()).floor();
    let wl = if wl as i64 % 2 == 0 { wl - 1.0 } else { wl };
    let m =
        ((12.0 * sigma * sigma - n * wl * wl - 4.0 * n * wl - 3.0 * n) / (-4.0 * wl - 4.0)).round();
    let (w, h) = (width as usize, height as usize);
    let mut buf: Vec<[f32; 4]> = {
        let (px, _) = img.as_chunks::<4>();
        px.iter().map(|p| p.map(f32::from)).collect()
    };
    let mut tmp = buf.clone();
    for pass in 0..3 {
        let size = if (pass as f32) < m { wl } else { wl + 2.0 };
        let r = ((size - 1.0) / 2.0).max(0.0) as usize;
        if r == 0 {
            continue;
        }
        box_rows(&buf, &mut tmp, w, h, r);
        box_cols(&tmp, &mut buf, w, h, r);
    }
    let (px, _) = img.as_chunks_mut::<4>();
    for (p, v) in px.iter_mut().zip(&buf) {
        *p = v.map(|x| x.round().clamp(0.0, 255.0) as u8);
        // Keep colour inside alpha after rounding.
        let a = p[3];
        for c in p.iter_mut().take(3) {
            *c = (*c).min(a);
        }
    }
}

fn add4(a: &mut [f32; 4], b: [f32; 4], k: f32) {
    for (x, y) in a.iter_mut().zip(b) {
        *x += y * k;
    }
}

/// Box blur along each row, edges repeated.
fn box_rows(src: &[[f32; 4]], dst: &mut [[f32; 4]], w: usize, h: usize, r: usize) {
    let inv = 1.0 / (2 * r + 1) as f32;
    for (row_in, row_out) in src.chunks(w).zip(dst.chunks_mut(w)).take(h) {
        let at = |i: isize| -> [f32; 4] {
            let j = i.clamp(0, w as isize - 1) as usize;
            row_in.get(j).copied().unwrap_or([0.0; 4])
        };
        let mut sum = [0.0f32; 4];
        for i in -(r as isize)..=(r as isize) {
            add4(&mut sum, at(i), 1.0);
        }
        for (x, out) in row_out.iter_mut().enumerate() {
            *out = sum.map(|v| v * inv);
            let x = x as isize;
            add4(&mut sum, at(x + r as isize + 1), 1.0);
            add4(&mut sum, at(x - r as isize), -1.0);
        }
    }
}

/// Box blur down each column, edges repeated.
fn box_cols(src: &[[f32; 4]], dst: &mut [[f32; 4]], w: usize, h: usize, r: usize) {
    let inv = 1.0 / (2 * r + 1) as f32;
    let mut col = vec![[0.0f32; 4]; h];
    for x in 0..w {
        for (y, c) in col.iter_mut().enumerate() {
            *c = src.get(y * w + x).copied().unwrap_or([0.0; 4]);
        }
        let at = |i: isize| -> [f32; 4] {
            let j = i.clamp(0, h as isize - 1) as usize;
            col.get(j).copied().unwrap_or([0.0; 4])
        };
        let mut sum = [0.0f32; 4];
        for i in -(r as isize)..=(r as isize) {
            add4(&mut sum, at(i), 1.0);
        }
        for y in 0..h {
            if let Some(out) = dst.get_mut(y * w + x) {
                *out = sum.map(|v| v * inv);
            }
            let yi = y as isize;
            add4(&mut sum, at(yi + r as isize + 1), 1.0);
            add4(&mut sum, at(yi - r as isize), -1.0);
        }
    }
}

/// Averages each pixel with samples along a line through it.
fn motion(img: &mut [u8], width: u32, height: u32, distance: f32, angle: f32) {
    if distance < 1.0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    let src: Vec<[u8; 4]> = img.as_chunks::<4>().0.to_vec();
    let steps = (distance.ceil() as usize).clamp(2, 64);
    let (dx, dy) = (angle.cos() * distance, angle.sin() * distance);
    let offsets: Vec<(isize, isize)> = (0..steps)
        .map(|i| {
            let t = i as f32 / (steps - 1) as f32 - 0.5;
            ((dx * t).round() as isize, (dy * t).round() as isize)
        })
        .collect();
    let inv = 1.0 / steps as f32;
    let (px, _) = img.as_chunks_mut::<4>();
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = ((i % w) as isize, (i / w) as isize);
        let mut sum = [0.0f32; 4];
        for (ox, oy) in &offsets {
            let sx = (x + ox).clamp(0, w as isize - 1) as usize;
            let sy = (y + oy).clamp(0, h as isize - 1) as usize;
            if let Some(s) = src.get(sy * w + sx) {
                add4(&mut sum, s.map(f32::from), 1.0);
            }
        }
        *p = sum.map(|v| (v * inv).round().clamp(0.0, 255.0) as u8);
        let a = p[3];
        for c in p.iter_mut().take(3) {
            *c = (*c).min(a);
        }
    }
}

/// Lays premultiplied `src` over premultiplied `dst` (source over).
fn over(dst: &mut [u8; 4], src: [f32; 4]) {
    let k = 1.0 - src[3];
    for (d, s) in dst.iter_mut().zip(src) {
        *d = byte(s + unit(*d) * k);
    }
}

fn paint_gradient(g: &Gradient, width: u32, _height: u32, img: &mut [u8]) -> bool {
    if !finite(&[g.from.x, g.from.y, g.to.x, g.to.y]) {
        return false;
    }
    let (a, b) = (
        g.start.sanitized().premultiplied(),
        g.end.sanitized().premultiplied(),
    );
    let (vx, vy) = (g.to.x - g.from.x, g.to.y - g.from.y);
    let len2 = (vx * vx + vy * vy).max(1e-6);
    let len = len2.sqrt();
    let base = vy.atan2(vx);
    let w = width as usize;
    let (px, _) = img.as_chunks_mut::<4>();
    for (i, p) in px.iter_mut().enumerate() {
        let x = (i % w) as f32 + 0.5 - g.from.x;
        let y = (i / w) as f32 + 0.5 - g.from.y;
        let t = match g.kind {
            GradientKind::Linear => (x * vx + y * vy) / len2,
            GradientKind::Radial => (x * x + y * y).sqrt() / len,
            GradientKind::Sweep => {
                (y.atan2(x) - base).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU
            }
        }
        .clamp(0.0, 1.0);
        let mut c = a;
        for (v, e) in c.iter_mut().zip(b) {
            *v += (e - *v) * t;
        }
        over(p, c);
    }
    true
}

fn paste_picture(pic: &Picture, width: u32, height: u32, img: &mut [u8]) -> bool {
    let (pw, ph) = (pic.width as usize, pic.height as usize);
    if pw == 0 || ph == 0 || pic.rgba.len() != pw * ph * 4 {
        return false;
    }
    let (w, h) = (width as i64, height as i64);
    let (src, _) = pic.rgba.as_chunks::<4>();
    let (dst, _) = img.as_chunks_mut::<4>();
    for (row, line) in src.chunks(pw).enumerate() {
        let y = i64::from(pic.y) + row as i64;
        if y < 0 || y >= h {
            continue;
        }
        for (col, s) in line.iter().enumerate() {
            let x = i64::from(pic.x) + col as i64;
            if x < 0 || x >= w || s[3] == 0 {
                continue;
            }
            if let Some(d) = dst.get_mut((y * w + x) as usize) {
                let a = unit(s[3]);
                over(d, [unit(s[0]) * a, unit(s[1]) * a, unit(s[2]) * a, a]);
            }
        }
    }
    true
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, p: [u8; 4]) -> Vec<u8> {
        p.repeat((w * h) as usize)
    }

    #[test]
    fn invert_twice_is_the_same() {
        let mut img = solid(4, 4, [200, 100, 50, 255]);
        Edit::Filter(Filter::Invert).apply(4, 4, &mut img);
        assert_eq!(&img[..4], &[55, 155, 205, 255]);
        Edit::Filter(Filter::Invert).apply(4, 4, &mut img);
        assert_eq!(&img[..4], &[200, 100, 50, 255]);
    }

    #[test]
    fn colour_filters_keep_alpha_and_empty_pixels() {
        let mut img = solid(2, 1, [100, 50, 25, 128]);
        img[4..8].copy_from_slice(&[0, 0, 0, 0]);
        for f in [
            Filter::HueSaturation {
                hue: 90.0,
                saturation: 0.5,
                lightness: 0.2,
            },
            Filter::BrightnessContrast {
                brightness: 0.3,
                contrast: 0.5,
            },
            Filter::Levels {
                black: 0.1,
                white: 0.9,
                gamma: 1.5,
            },
            Filter::Curves {
                points: vec![[0.25, 0.4], [0.75, 0.9]],
            },
            Filter::Invert,
        ] {
            let mut x = img.clone();
            assert!(Edit::Filter(f).apply(2, 1, &mut x));
            assert_eq!(x[3], 128);
            assert!(x[0] <= 128 && x[1] <= 128 && x[2] <= 128);
            assert_eq!(&x[4..8], &[0, 0, 0, 0]);
        }
    }

    #[test]
    fn hue_turns_red_into_green() {
        let mut img = solid(1, 1, [255, 0, 0, 255]);
        Edit::Filter(Filter::HueSaturation {
            hue: 120.0,
            saturation: 0.0,
            lightness: 0.0,
        })
        .apply(1, 1, &mut img);
        assert_eq!(&img[..3], &[0, 255, 0]);
        let mut grey = solid(1, 1, [255, 0, 0, 255]);
        Edit::Filter(Filter::HueSaturation {
            hue: 0.0,
            saturation: -1.0,
            lightness: 0.0,
        })
        .apply(1, 1, &mut grey);
        assert_eq!(grey[0], grey[1]);
        assert_eq!(grey[1], grey[2]);
    }

    #[test]
    fn curve_through_the_ends_changes_nothing() {
        let c = Curve::new(&[]);
        for i in 0..=10 {
            let v = i as f32 / 10.0;
            assert!((c.at(v) - v).abs() < 1e-4);
        }
        let c = Curve::new(&[[0.5, 0.8]]);
        assert!((c.at(0.5) - 0.8).abs() < 1e-4);
        // Monotone: never goes down.
        let mut last = 0.0;
        for i in 0..=100 {
            let v = c.at(i as f32 / 100.0);
            assert!(v + 1e-5 >= last);
            last = v;
        }
    }

    #[test]
    fn levels_stretch_and_gradient_map() {
        let mut img = solid(1, 1, [128, 128, 128, 255]);
        Edit::Filter(Filter::Levels {
            black: 0.25,
            white: 0.75,
            gamma: 1.0,
        })
        .apply(1, 1, &mut img);
        assert!((img[0] as i32 - 128).abs() <= 2);
        let mut dark = solid(1, 1, [0, 0, 0, 255]);
        Edit::Filter(Filter::GradientMap {
            from: Color::rgba(0.0, 0.0, 1.0, 1.0),
            to: Color::WHITE,
        })
        .apply(1, 1, &mut dark);
        assert_eq!(&dark[..3], &[0, 0, 255]);
    }

    #[test]
    fn blur_spreads_a_dot_and_keeps_its_total() {
        let (w, h) = (41u32, 41u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        let mid = ((20 * w + 20) * 4) as usize;
        img[mid..mid + 4].copy_from_slice(&[255, 255, 255, 255]);
        // A bigger dot, so rounding does not lose it.
        for y in 18..23 {
            for x in 18..23 {
                let i = ((y * w + x) * 4) as usize;
                img[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let before: u32 = img.iter().skip(3).step_by(4).map(|v| u32::from(*v)).sum();
        Edit::Filter(Filter::Blur { radius: 3.0 }).apply(w, h, &mut img);
        let after: u32 = img.iter().skip(3).step_by(4).map(|v| u32::from(*v)).sum();
        assert!((before as f32 - after as f32).abs() / (before as f32) < 0.05);
        // The centre got lighter and a pixel 5 away picked some up.
        assert!(img[mid + 3] < 255);
        let near = (((20 * w) + 25) * 4 + 3) as usize;
        assert!(img[near] > 0);
        // Premultiplied colour never exceeds alpha.
        for p in img.chunks(4) {
            assert!(p[0] <= p[3]);
        }
    }

    #[test]
    fn motion_blur_spreads_along_its_line_only() {
        let (w, h) = (31u32, 31u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        let i = ((15 * w + 15) * 4) as usize;
        img[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        Edit::Filter(Filter::MotionBlur {
            distance: 10.0,
            angle: 0.0,
        })
        .apply(w, h, &mut img);
        let at = |x: u32, y: u32| img[((y * w + x) * 4 + 3) as usize];
        assert!(at(19, 15) > 0);
        assert_eq!(at(15, 19), 0);
    }

    #[test]
    fn gradients_run_from_start_to_end() {
        let (w, h) = (100u32, 1u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        let g = Gradient {
            kind: GradientKind::Linear,
            from: Point::new(0.0, 0.0),
            to: Point::new(100.0, 0.0),
            start: Color::rgba(0.0, 0.0, 0.0, 1.0),
            end: Color::WHITE,
        };
        assert!(Edit::Gradient(g).apply(w, h, &mut img));
        assert!(img[0] < 5);
        assert!(img[99 * 4] > 250);
        let mut r = vec![0u8; (w * h * 4) as usize];
        Edit::Gradient(Gradient {
            kind: GradientKind::Radial,
            ..g
        })
        .apply(w, h, &mut r);
        assert!(r[0] < 5 && r[60 * 4] > 140);
        let mut s = vec![0u8; 16 * 16 * 4];
        let sweep = Gradient {
            kind: GradientKind::Sweep,
            from: Point::new(8.0, 8.0),
            to: Point::new(16.0, 8.0),
            ..g
        };
        Edit::Gradient(sweep).apply(16, 16, &mut s);
        assert!(s.iter().skip(3).step_by(4).all(|a| *a == 255));
    }

    #[test]
    fn pictures_land_where_asked_and_clip_at_the_edges() {
        let mut img = vec![0u8; 8 * 8 * 4];
        let pic = Picture {
            x: 6,
            y: -1,
            width: 3,
            height: 3,
            rgba: [255, 0, 0, 255].repeat(9),
        };
        assert!(Edit::Picture(pic).apply(8, 8, &mut img));
        let at = |x: usize, y: usize| &img[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
        assert_eq!(at(6, 0), &[255, 0, 0, 255]);
        assert_eq!(at(7, 1), &[255, 0, 0, 255]);
        assert_eq!(at(5, 0), &[0, 0, 0, 0]);
        assert_eq!(at(6, 2), &[0, 0, 0, 0]);
        let bad = Picture {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            rgba: vec![0; 3],
        };
        assert!(!Edit::Picture(bad).apply(8, 8, &mut img));
    }

    #[test]
    fn effect_filters_change_pixels_and_stay_premultiplied() {
        let (w, h) = (32u32, 32u32);
        let mut src = solid(w, h, [0, 0, 0, 0]);
        for y in 8..24 {
            for x in 8..24 {
                let i = (y * w as usize + x) * 4;
                src[i..i + 4].copy_from_slice(&[230, 200, 40, 255]);
            }
        }
        let filters = [
            Filter::Pixelate { size: 6.0 },
            Filter::Halftone {
                size: 6.0,
                angle: 0.4,
            },
            Filter::Glitch {
                amount: 3.0,
                seed: 7,
            },
            Filter::Bloom {
                radius: 3.0,
                strength: 1.0,
            },
            Filter::Posterize { levels: 3.0 },
            Filter::WetEdges {
                width: 4.0,
                strength: 0.8,
            },
            Filter::ThickPaint {
                depth: 1.0,
                angle: 2.4,
            },
            Filter::Pattern {
                kind: 1,
                size: 8.0,
                angle: 0.0,
                color: Color::rgba(0.0, 0.0, 1.0, 1.0),
            },
        ];
        for f in filters {
            let mut img = src.clone();
            assert!(Edit::Filter(f.clone()).apply(w, h, &mut img), "{f:?}");
            assert_ne!(img, src, "{f:?} changed nothing");
            for p in img.chunks(4) {
                assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3], "{f:?}");
            }
        }
    }

    #[test]
    fn pixelate_makes_flat_squares_and_patterns_cover_empty_layers() {
        let (w, h) = (8u32, 8u32);
        let mut img: Vec<u8> = (0..w * h)
            .flat_map(|i| [0, 0, (i * 3) as u8, 255])
            .collect();
        assert!(Edit::Filter(Filter::Pixelate { size: 4.0 }).apply(w, h, &mut img));
        assert_eq!(img[0..4], img[3 * 4..3 * 4 + 4]);
        assert_eq!(img[0..4], img[(3 * 8 + 3) * 4..(3 * 8 + 3) * 4 + 4]);
        let mut empty = solid(16, 16, [0, 0, 0, 0]);
        let stripes = Filter::Pattern {
            kind: 0,
            size: 8.0,
            angle: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        };
        assert!(Edit::Filter(stripes).apply(16, 16, &mut empty));
        let covered = empty.chunks(4).filter(|p| p[3] > 128).count();
        assert!(covered > 40 && covered < 200, "{covered}");
        let bad = Filter::Pattern {
            kind: 9,
            size: 8.0,
            angle: 0.0,
            color: Color::rgba(1.0, 0.0, 0.0, 1.0),
        };
        assert!(!Edit::Filter(bad).apply(16, 16, &mut empty));
    }

    #[test]
    fn bad_numbers_are_refused() {
        let mut img = solid(2, 2, [10, 10, 10, 255]);
        assert!(!Edit::Filter(Filter::Blur { radius: f32::NAN }).apply(2, 2, &mut img));
        assert!(!Edit::Filter(Filter::Invert).apply(3, 2, &mut img));
    }

    #[test]
    fn wet_edges_thin_the_middle_and_darken_the_edge() {
        let (w, h) = (64u32, 64u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        for y in 16..48 {
            for x in 16..48 {
                let i = ((y * w + x) * 4) as usize;
                img[i..i + 4].copy_from_slice(&[40, 80, 160, 255]);
            }
        }
        assert!(apply_filter(
            &Filter::WetEdges {
                width: 6.0,
                strength: 1.0,
            },
            w,
            h,
            &mut img,
        ));
        let a = |x: u32, y: u32| img[((y * w + x) * 4 + 3) as usize];
        assert!(a(32, 32) < 200, "middle thinned: {}", a(32, 32));
        assert!(a(16, 32) > a(32, 32), "edge stays stronger");
        assert_eq!(a(4, 4), 0, "outside stays clear");
    }

    #[test]
    fn thick_paint_lights_one_side_and_shades_the_other() {
        let (w, h) = (64u32, 64u32);
        let mut img = vec![0u8; (w * h * 4) as usize];
        // A soft round dab of paint.
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - 32.0).hypot(y as f32 - 32.0) / 20.0).min(1.0);
                let a = ((1.0 - d) * 255.0) as u8;
                let i = ((y * w + x) * 4) as usize;
                img[i..i + 4].copy_from_slice(&[a / 2, a / 2, a / 2, a]);
            }
        }
        let before = img.clone();
        // Light from the left.
        assert!(apply_filter(
            &Filter::ThickPaint {
                depth: 2.0,
                angle: std::f32::consts::PI,
            },
            w,
            h,
            &mut img,
        ));
        let lit =
            img[((32 * w + 22) * 4) as usize] as i32 - before[((32 * w + 22) * 4) as usize] as i32;
        let dark =
            img[((32 * w + 42) * 4) as usize] as i32 - before[((32 * w + 42) * 4) as usize] as i32;
        assert!(lit > 0 && dark < 0, "lit {lit}, dark {dark}");
        assert_eq!(
            img[((32 * w + 22) * 4 + 3) as usize],
            before[((32 * w + 22) * 4 + 3) as usize]
        );
    }
}
