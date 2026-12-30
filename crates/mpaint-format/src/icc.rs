//! Print colour: reading ICC printer profiles, previewing how a drawing
//! will print, and making CMYK files for print shops.
//!
//! Reads the colour tables of version 2 and 4 profiles (`mft1`, `mft2`,
//! `mAB ` and `mBA `) for CMYK printers. When a profile only has the
//! CMYK-to-colour table, the other direction is worked out from it. The
//! built-in profile is a small coated-paper press profile released as CC0
//! (see `profiles/LICENSE-CC0`).
//!
//! All conversions use the relative colorimetric intent: paper white maps
//! to screen white, and colours the press can't reach move to the nearest
//! one it can.

use std::io::Write as _;

/// The built-in printer profile: coated paper on an offset press.
pub const BUILT_IN_PROFILE: &[u8] = include_bytes!("../profiles/CGATS001Compat-v2-micro.icc");

/// Why a profile couldn't be used.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum IccError {
    #[error("this isn't an ICC colour profile")]
    NotAProfile,
    #[error("this profile is for {0}, not a CMYK printer")]
    NotCmyk(String),
    #[error("this profile's colour tables are in a form MPaint can't read yet")]
    Unsupported,
    #[error("this profile is damaged")]
    Damaged,
}

type Res<T> = Result<T, IccError>;

fn bytes<const N: usize>(d: &[u8], o: usize) -> Res<[u8; N]> {
    d.get(o..o + N)
        .and_then(|b| b.try_into().ok())
        .ok_or(IccError::Damaged)
}

fn be16(d: &[u8], o: usize) -> Res<u16> {
    Ok(u16::from_be_bytes(bytes(d, o)?))
}

fn be32(d: &[u8], o: usize) -> Res<u32> {
    Ok(u32::from_be_bytes(bytes(d, o)?))
}

fn s15(d: &[u8], o: usize) -> Res<f32> {
    Ok(be32(d, o)? as i32 as f32 / 65536.0)
}

fn sig(d: &[u8], o: usize) -> Res<[u8; 4]> {
    bytes(d, o)
}

/// A 1D curve from 0..1 to 0..1.
#[derive(Debug, Clone)]
enum Curve {
    Identity,
    Gamma(f32),
    Table(Vec<f32>),
    /// ICC parametric curve: kind and its parameters `g a b c d e f`.
    Param(u16, [f32; 7]),
}

impl Curve {
    fn eval(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Curve::Identity => x,
            Curve::Gamma(g) => x.powf(*g),
            Curve::Table(t) => table(t, x),
            Curve::Param(kind, [g, a, b, c, d, e, f]) => {
                let y = match kind {
                    0 => x.powf(*g),
                    1 => {
                        if x >= -b / a {
                            (a * x + b).max(0.0).powf(*g)
                        } else {
                            0.0
                        }
                    }
                    2 => {
                        if x >= -b / a {
                            (a * x + b).max(0.0).powf(*g) + c
                        } else {
                            *c
                        }
                    }
                    3 => {
                        if x >= *d {
                            (a * x + b).max(0.0).powf(*g)
                        } else {
                            c * x
                        }
                    }
                    _ => {
                        if x >= *d {
                            (a * x + b).max(0.0).powf(*g) + e
                        } else {
                            c * x + f
                        }
                    }
                };
                y.clamp(0.0, 1.0)
            }
        }
    }
}

fn table(t: &[f32], x: f32) -> f32 {
    match t.len() {
        0 => x,
        1 => t.first().copied().unwrap_or(x),
        n => {
            let p = x * (n - 1) as f32;
            let i = (p.floor() as usize).min(n - 2);
            let f = p - i as f32;
            let a = t.get(i).copied().unwrap_or(0.0);
            let b = t.get(i + 1).copied().unwrap_or(a);
            a + (b - a) * f
        }
    }
}

/// Reads a `curv` or `para` element at `o`; returns it and its length.
fn read_curve(d: &[u8], o: usize) -> Res<(Curve, usize)> {
    match &sig(d, o)? {
        b"curv" => {
            let n = be32(d, o + 8)? as usize;
            if n > 65536 {
                return Err(IccError::Damaged);
            }
            let c = match n {
                0 => Curve::Identity,
                1 => Curve::Gamma(be16(d, o + 12)? as f32 / 256.0),
                _ => Curve::Table(
                    (0..n)
                        .map(|i| be16(d, o + 12 + i * 2).map(|v| v as f32 / 65535.0))
                        .collect::<Res<_>>()?,
                ),
            };
            Ok((c, 12 + n * 2))
        }
        b"para" => {
            let kind = be16(d, o + 8)?;
            let count = match kind {
                0 => 1,
                1 => 3,
                2 => 4,
                3 => 5,
                4 => 7,
                _ => return Err(IccError::Unsupported),
            };
            let mut p = [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
            for (i, v) in p.iter_mut().enumerate().take(count) {
                *v = s15(d, o + 12 + i * 4)?;
            }
            // Fill in the shapes the shorter kinds stand for.
            if kind == 0 {
                p[1] = 1.0;
            }
            Ok((Curve::Param(kind, p), 12 + count * 4))
        }
        _ => Err(IccError::Unsupported),
    }
}

fn read_curves(d: &[u8], mut o: usize, n: usize) -> Res<Vec<Curve>> {
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let (c, len) = read_curve(d, o)?;
        v.push(c);
        o += len.div_ceil(4) * 4;
    }
    Ok(v)
}

/// A colour lookup grid with `inputs` dimensions.
#[derive(Debug, Clone)]
struct Clut {
    grid: Vec<usize>,
    outputs: usize,
    data: Vec<f32>,
}

impl Clut {
    fn eval(&self, input: &[f32], out: &mut [f32]) {
        let n = self.grid.len();
        // Position in each dimension and the step to the next point.
        let mut base = 0usize;
        let mut frac = [0f32; 8];
        let mut step = [0usize; 8];
        let mut stride = self.outputs;
        for dim in (0..n).rev() {
            let g = self.grid.get(dim).copied().unwrap_or(1).max(1);
            let x = input.get(dim).copied().unwrap_or(0.0).clamp(0.0, 1.0) * (g - 1) as f32;
            let i = if g > 1 {
                (x.floor() as usize).min(g - 2)
            } else {
                0
            };
            if let (Some(fr), Some(st)) = (frac.get_mut(dim), step.get_mut(dim)) {
                *fr = x - i as f32;
                *st = if g > 1 { stride } else { 0 };
            }
            base += i * stride;
            stride *= g;
        }
        for o in out.iter_mut() {
            *o = 0.0;
        }
        for corner in 0..(1usize << n) {
            let mut w = 1.0;
            let mut at = base;
            for dim in 0..n {
                let f = frac.get(dim).copied().unwrap_or(0.0);
                if corner >> (n - 1 - dim) & 1 == 1 {
                    w *= f;
                    at += step.get(dim).copied().unwrap_or(0);
                } else {
                    w *= 1.0 - f;
                }
            }
            if w == 0.0 {
                continue;
            }
            for (k, o) in out.iter_mut().enumerate() {
                *o += w * self.data.get(at + k).copied().unwrap_or(0.0);
            }
        }
    }
}

/// How the profile writes colours in its tables.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pcs {
    /// Lab in the 16-bit legacy encoding (version 2 `mft2`).
    LabLegacy,
    /// Lab where 1.0 is 100 and 255.
    Lab,
    Xyz,
}

/// One colour table: profile device colour to profile colour or back.
#[derive(Debug, Clone)]
struct Lut {
    inputs: usize,
    outputs: usize,
    /// Applied first: curves, then an optional matrix (input side).
    pre: Vec<Curve>,
    pre_matrix: Option<[f32; 12]>,
    pre2: Vec<Curve>,
    clut: Option<Clut>,
    post: Vec<Curve>,
    post_matrix: Option<[f32; 12]>,
    post2: Vec<Curve>,
    pcs: Pcs,
}

fn apply_matrix(m: &[f32; 12], v: &mut [f32]) {
    if let [x, y, z, ..] = *v {
        let [a, b, c, d, e, f, g, h, i, o1, o2, o3] = *m;
        if let Some(out) = v.get_mut(..3) {
            out.copy_from_slice(&[
                a * x + b * y + c * z + o1,
                d * x + e * y + f * z + o2,
                g * x + h * y + i * z + o3,
            ]);
        }
    }
}

impl Lut {
    fn eval(&self, input: &[f32], out: &mut [f32]) {
        let mut v = [0f32; 16];
        for (i, x) in input.iter().enumerate().take(self.inputs) {
            if let Some(s) = v.get_mut(i) {
                *s = *x;
            }
        }
        let curves = |v: &mut [f32; 16], c: &[Curve], n: usize| {
            for (i, cv) in c.iter().enumerate().take(n) {
                if let Some(s) = v.get_mut(i) {
                    *s = cv.eval(*s);
                }
            }
        };
        curves(&mut v, &self.pre, self.inputs);
        if let Some(m) = &self.pre_matrix {
            apply_matrix(m, &mut v);
        }
        curves(&mut v, &self.pre2, self.inputs);
        let mut w = [0f32; 16];
        if let Some(clut) = &self.clut {
            if let (Some(i), Some(o)) = (
                v.get(..self.inputs.min(8)),
                w.get_mut(..self.outputs.min(16)),
            ) {
                clut.eval(i, o);
            }
        } else {
            w = v;
        }
        curves(&mut w, &self.post, self.outputs);
        if let Some(m) = &self.post_matrix {
            apply_matrix(m, &mut w);
        }
        curves(&mut w, &self.post2, self.outputs);
        for (o, x) in out.iter_mut().zip(w) {
            *o = x.clamp(0.0, 1.0);
        }
    }
}

fn read_lut(d: &[u8], o: usize, pcs_is_xyz: bool, to_pcs: bool) -> Res<Lut> {
    let kind = sig(d, o)?;
    let inputs = *d.get(o + 8).ok_or(IccError::Damaged)? as usize;
    let outputs = *d.get(o + 9).ok_or(IccError::Damaged)? as usize;
    if !(1..=8).contains(&inputs) || !(1..=15).contains(&outputs) {
        return Err(IccError::Unsupported);
    }
    let pcs = |legacy: bool| {
        if pcs_is_xyz {
            Pcs::Xyz
        } else if legacy {
            Pcs::LabLegacy
        } else {
            Pcs::Lab
        }
    };
    match &kind {
        b"mft1" | b"mft2" => {
            let wide = &kind == b"mft2";
            let grid = *d.get(o + 10).ok_or(IccError::Damaged)? as usize;
            let mut m = [0f32; 12];
            for (i, v) in m.iter_mut().take(9).enumerate() {
                *v = s15(d, o + 12 + i * 4)?;
            }
            let identity = m[..9] == [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
            let (n_in, n_out, mut at, size) = if wide {
                (
                    be16(d, o + 48)? as usize,
                    be16(d, o + 50)? as usize,
                    o + 52,
                    2,
                )
            } else {
                (256, 256, o + 48, 1)
            };
            let val = |p: usize| -> Res<f32> {
                if size == 2 {
                    Ok(be16(d, p)? as f32 / 65535.0)
                } else {
                    Ok(*d.get(p).ok_or(IccError::Damaged)? as f32 / 255.0)
                }
            };
            let cells = grid.checked_pow(inputs as u32).ok_or(IccError::Damaged)? * outputs;
            if cells > 16 << 20 || n_in > 4096 || n_out > 4096 || n_in < 2 || n_out < 2 {
                return Err(IccError::Damaged);
            }
            let tables = |n: usize, count: usize, at: &mut usize| -> Res<Vec<Curve>> {
                (0..count)
                    .map(|_| {
                        let t = (0..n)
                            .map(|i| val(*at + i * size))
                            .collect::<Res<Vec<_>>>()?;
                        *at += n * size;
                        Ok(Curve::Table(t))
                    })
                    .collect()
            };
            let pre = tables(n_in, inputs, &mut at)?;
            let data = (0..cells)
                .map(|i| val(at + i * size))
                .collect::<Res<Vec<_>>>()?;
            at += cells * size;
            let post = tables(n_out, outputs, &mut at)?;
            Ok(Lut {
                inputs,
                outputs,
                // The matrix is only used on XYZ input.
                pre_matrix: if !to_pcs && pcs_is_xyz && !identity {
                    Some(m)
                } else {
                    None
                },
                pre: if !to_pcs && pcs_is_xyz && !identity {
                    Vec::new()
                } else {
                    pre.clone()
                },
                pre2: if !to_pcs && pcs_is_xyz && !identity {
                    pre
                } else {
                    Vec::new()
                },
                clut: Some(Clut {
                    grid: vec![grid; inputs],
                    outputs,
                    data,
                }),
                post,
                post_matrix: None,
                post2: Vec::new(),
                pcs: pcs(wide),
            })
        }
        b"mAB " | b"mBA " => {
            let a_to_b = &kind == b"mAB ";
            let off = |k: usize| -> Res<Option<usize>> {
                let v = be32(d, o + 12 + k * 4)? as usize;
                Ok(if v == 0 { None } else { Some(o + v) })
            };
            let (b_off, m_off, mat_off, clut_off, a_off) =
                (off(0)?, off(2)?, off(1)?, off(3)?, off(4)?);
            let matrix = |p: Option<usize>| -> Res<Option<[f32; 12]>> {
                match p {
                    None => Ok(None),
                    Some(p) => {
                        let mut m = [0f32; 12];
                        for (i, v) in m.iter_mut().enumerate() {
                            *v = s15(d, p + i * 4)?;
                        }
                        Ok(Some(m))
                    }
                }
            };
            let clut_in = if a_to_b { inputs } else { 3 };
            let clut_out = if a_to_b { 3 } else { outputs };
            let clut = match clut_off {
                None => None,
                Some(p) => {
                    let grid = (0..clut_in)
                        .map(|i| d.get(p + i).map(|g| *g as usize).ok_or(IccError::Damaged))
                        .collect::<Res<Vec<_>>>()?;
                    let precision = *d.get(p + 16).ok_or(IccError::Damaged)? as usize;
                    let cells = grid
                        .iter()
                        .try_fold(clut_out, |a, g| a.checked_mul(*g))
                        .ok_or(IccError::Damaged)?;
                    if cells > 16 << 20 || !(1..=2).contains(&precision) {
                        return Err(IccError::Damaged);
                    }
                    let data = (0..cells)
                        .map(|i| {
                            if precision == 2 {
                                be16(d, p + 20 + i * 2).map(|v| v as f32 / 65535.0)
                            } else {
                                d.get(p + 20 + i)
                                    .map(|v| *v as f32 / 255.0)
                                    .ok_or(IccError::Damaged)
                            }
                        })
                        .collect::<Res<Vec<_>>>()?;
                    Some(Clut {
                        grid,
                        outputs: clut_out,
                        data,
                    })
                }
            };
            let curves = |p: Option<usize>, n: usize| -> Res<Vec<Curve>> {
                match p {
                    None => Ok(Vec::new()),
                    Some(p) => read_curves(d, p, n),
                }
            };
            let lut = if a_to_b {
                // A curves, grid, M curves, matrix, B curves.
                Lut {
                    inputs,
                    outputs,
                    pre: curves(a_off, inputs)?,
                    pre_matrix: None,
                    pre2: Vec::new(),
                    clut,
                    post: curves(m_off, 3)?,
                    post_matrix: matrix(mat_off)?,
                    post2: curves(b_off, 3)?,
                    pcs: pcs(false),
                }
            } else {
                // B curves, matrix, M curves, grid, A curves.
                Lut {
                    inputs,
                    outputs,
                    pre: curves(b_off, 3)?,
                    pre_matrix: matrix(mat_off)?,
                    pre2: curves(m_off, 3)?,
                    clut,
                    post: curves(a_off, outputs)?,
                    post_matrix: None,
                    post2: Vec::new(),
                    pcs: pcs(false),
                }
            };
            if lut.clut.is_none() && inputs != outputs {
                return Err(IccError::Unsupported);
            }
            Ok(lut)
        }
        _ => Err(IccError::Unsupported),
    }
}

/// A CMYK printer profile.
#[derive(Debug, Clone)]
pub struct PrinterProfile {
    /// The profile's own name for itself.
    pub name: String,
    to_lab: Lut,
    from_lab: Option<Lut>,
    bytes: Vec<u8>,
}

/// Lab colour relative to D50 white: `l` 0..100.
pub type Lab = [f32; 3];

const D50: [f32; 3] = [0.9642, 1.0, 0.8249];

fn lab_f(t: f32) -> f32 {
    if t > 216.0 / 24389.0 {
        t.cbrt()
    } else {
        (24389.0 / 27.0 * t + 16.0) / 116.0
    }
}

fn lab_finv(t: f32) -> f32 {
    if t > 6.0 / 29.0 {
        t * t * t
    } else {
        (116.0 * t - 16.0) * 27.0 / 24389.0
    }
}

fn xyz_to_lab([x, y, z]: [f32; 3]) -> Lab {
    let [fx, fy, fz] = [lab_f(x / D50[0]), lab_f(y / D50[1]), lab_f(z / D50[2])];
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn lab_to_xyz([l, a, b]: Lab) -> [f32; 3] {
    let fy = (l + 16.0) / 116.0;
    [
        lab_finv(fy + a / 500.0) * D50[0],
        lab_finv(fy) * D50[1],
        lab_finv(fy - b / 200.0) * D50[2],
    ]
}

fn srgb_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_encode(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// sRGB (0..1) to Lab D50.
pub fn srgb_to_lab(rgb: [f32; 3]) -> Lab {
    let [r, g, b] = rgb.map(srgb_linear);
    xyz_to_lab([
        0.436_074_7 * r + 0.385_064_9 * g + 0.143_080_4 * b,
        0.222_504_5 * r + 0.716_878_6 * g + 0.060_616_9 * b,
        0.013_932_2 * r + 0.097_104_5 * g + 0.714_173_3 * b,
    ])
}

/// Lab D50 to sRGB (0..1), clipped.
pub fn lab_to_srgb(lab: Lab) -> [f32; 3] {
    let [x, y, z] = lab_to_xyz(lab);
    [
        3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z,
        -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z,
        0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
    ]
    .map(srgb_encode)
}

fn decode_pcs(pcs: Pcs, v: &[f32]) -> Lab {
    let [a, b, c] = [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(0.0));
    match pcs {
        Pcs::LabLegacy => {
            let k = 65535.0 / 65280.0;
            [a * k * 100.0, b * k * 255.0 - 128.0, c * k * 255.0 - 128.0]
        }
        Pcs::Lab => [a * 100.0, b * 255.0 - 128.0, c * 255.0 - 128.0],
        Pcs::Xyz => xyz_to_lab([a, b, c].map(|t| t * 65535.0 / 32768.0)),
    }
}

fn encode_pcs(pcs: Pcs, lab: Lab) -> [f32; 3] {
    match pcs {
        Pcs::LabLegacy => {
            let k = 65280.0 / 65535.0;
            [
                lab[0] / 100.0 * k,
                (lab[1] + 128.0) / 255.0 * k,
                (lab[2] + 128.0) / 255.0 * k,
            ]
        }
        Pcs::Lab => [
            lab[0] / 100.0,
            (lab[1] + 128.0) / 255.0,
            (lab[2] + 128.0) / 255.0,
        ],
        Pcs::Xyz => lab_to_xyz(lab).map(|t| t * 32768.0 / 65535.0),
    }
    .map(|t| t.clamp(0.0, 1.0))
}

/// Colour difference (CIE76).
pub fn delta_e(a: Lab, b: Lab) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl PrinterProfile {
    /// Reads a CMYK printer profile.
    pub fn parse(d: &[u8]) -> Res<Self> {
        if d.len() < 132 || d.get(36..40) != Some(b"acsp") {
            return Err(IccError::NotAProfile);
        }
        let space = sig(d, 16)?;
        if &space != b"CMYK" {
            let name = match &space {
                b"RGB " => "an RGB screen or camera".to_string(),
                b"GRAY" => "greyscale".to_string(),
                other => format!("{} colours", String::from_utf8_lossy(other).trim()),
            };
            return Err(IccError::NotCmyk(name));
        }
        let pcs_is_xyz = match &sig(d, 20)? {
            b"XYZ " => true,
            b"Lab " => false,
            _ => return Err(IccError::Unsupported),
        };
        let count = be32(d, 128)? as usize;
        if count > 1000 {
            return Err(IccError::Damaged);
        }
        let mut tags = std::collections::HashMap::new();
        for i in 0..count {
            let at = 132 + i * 12;
            tags.insert(sig(d, at)?, be32(d, at + 4)? as usize);
        }
        let find = |names: [&[u8; 4]; 2], to_pcs: bool| -> Option<Res<Lut>> {
            names
                .iter()
                .find_map(|n| tags.get(*n))
                .map(|o| read_lut(d, *o, pcs_is_xyz, to_pcs))
        };
        let to_lab = find([b"A2B1", b"A2B0"], true).ok_or(IccError::Unsupported)??;
        if to_lab.inputs != 4 || to_lab.outputs != 3 {
            return Err(IccError::Unsupported);
        }
        let from_lab = match find([b"B2A1", b"B2A0"], false) {
            Some(Ok(l)) if l.inputs == 3 && l.outputs == 4 => Some(l),
            // Worked out from the other table instead.
            _ => None,
        };
        let name = tags
            .get(b"desc")
            .and_then(|o| read_text(d, *o))
            .unwrap_or_default();
        Ok(Self {
            name,
            to_lab,
            from_lab,
            bytes: d.to_vec(),
        })
    }

    /// The built-in coated-paper press profile.
    pub fn built_in() -> Self {
        let mut p = Self::parse(BUILT_IN_PROFILE)
            .unwrap_or_else(|_| unreachable!("the built-in profile reads"));
        p.name = "Coated paper, offset press".into();
        p
    }

    /// The profile file, to put in exported files.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// How CMYK ink amounts (0..1) look, as Lab.
    pub fn cmyk_to_lab(&self, cmyk: [f32; 4]) -> Lab {
        let mut out = [0f32; 3];
        self.to_lab.eval(&cmyk, &mut out);
        decode_pcs(self.to_lab.pcs, &out)
    }

    /// The ink amounts (0..1) that print `lab` as closely as the press can.
    pub fn lab_to_cmyk(&self, lab: Lab) -> [f32; 4] {
        if let Some(l) = &self.from_lab {
            let mut out = [0f32; 4];
            l.eval(&encode_pcs(l.pcs, lab), &mut out);
            return out;
        }
        self.invert(lab)
    }

    /// Searches for ink amounts that print `lab`, with black ink picked
    /// the way presses usually do (more black in dark, dull colours).
    fn invert(&self, lab: Lab) -> [f32; 4] {
        let rgb = lab_to_srgb(lab);
        let max = rgb.iter().copied().fold(0.0, f32::max);
        let mut cmy = rgb.map(|c| if max > 0.0 { 1.0 - c / max } else { 0.0 });
        // Black takes over the grey part of the colour, lighter in lights.
        let grey = 1.0 - max;
        let k = (grey * 1.15 - 0.15).clamp(0.0, 1.0) * 0.9;
        let ink = |cmy: [f32; 3]| [cmy[0], cmy[1], cmy[2], k];
        for _ in 0..24 {
            let here = self.cmyk_to_lab(ink(cmy));
            let err = [lab[0] - here[0], lab[1] - here[1], lab[2] - here[2]];
            if delta_e(lab, here) < 0.3 {
                break;
            }
            // Gauss-Newton on cyan, magenta and yellow.
            let h = 0.01;
            // Column per ink: how Lab moves for a small step of it.
            let cols = [0usize, 1, 2].map(|col| {
                let mut t = cmy;
                let s = t.get(col).map_or(h, |v| if *v > 1.0 - h { -h } else { h });
                if let Some(v) = t.get_mut(col) {
                    *v += s;
                }
                let l2 = self.cmyk_to_lab(ink(t));
                [
                    (l2[0] - here[0]) / s,
                    (l2[1] - here[1]) / s,
                    (l2[2] - here[2]) / s,
                ]
            });
            let j = [0usize, 1, 2].map(|row| cols.map(|c| c.get(row).copied().unwrap_or(0.0)));
            let Some(step) = solve3(j, err) else { break };
            let mut moved = 0.0f32;
            for (c, s) in cmy.iter_mut().zip(step) {
                let n = (*c + s.clamp(-0.3, 0.3)).clamp(0.0, 1.0);
                moved = moved.max((n - *c).abs());
                *c = n;
            }
            if moved < 1e-4 {
                break;
            }
        }
        // Keep the total ink a press can dry.
        let mut out = ink(cmy);
        let total: f32 = out.iter().sum();
        if total > 3.0 {
            let over = (total - 3.0) / (cmy.iter().sum::<f32>()).max(1e-3);
            for c in out.iter_mut().take(3) {
                *c *= 1.0 - over;
            }
        }
        out
    }
}

fn solve3(m: [[f32; 3]; 3], v: [f32; 3]) -> Option<[f32; 3]> {
    let [[a, b, c], [d, e, f], [g, h, i]] = m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det.abs() < 1e-6 {
        return None;
    }
    let inv = [
        [(e * i - f * h), -(b * i - c * h), (b * f - c * e)],
        [-(d * i - f * g), (a * i - c * g), -(a * f - c * d)],
        [(d * h - e * g), -(a * h - b * g), (a * e - b * d)],
    ];
    Some(inv.map(|r| (r[0] * v[0] + r[1] * v[1] + r[2] * v[2]) / det))
}

fn read_text(d: &[u8], o: usize) -> Option<String> {
    match &sig(d, o).ok()? {
        b"desc" => {
            let n = be32(d, o + 8).ok()? as usize;
            let s = d.get(o + 12..o + 12 + n)?;
            Some(
                String::from_utf8_lossy(s)
                    .trim_end_matches('\0')
                    .trim()
                    .to_string(),
            )
        }
        b"mluc" => {
            let len = be32(d, o + 20).ok()? as usize;
            let at = be32(d, o + 24).ok()? as usize;
            let s = d.get(o + at..o + at + len)?;
            let (units, _) = s.as_chunks::<2>();
            let units: Vec<u16> = units.iter().map(|u| u16::from_be_bytes(*u)).collect();
            Some(
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .trim()
                    .to_string(),
            )
        }
        _ => None,
    }
}

const GRID: usize = 33;

/// Ready-made tables for previewing and separating a whole picture fast.
#[derive(Debug, Clone)]
pub struct PrintProof {
    profile: PrinterProfile,
    /// Per grid point: printed look (sRGB 0..1), ink, and 1 where the
    /// colour can't be printed as it looks.
    look: Vec<[f32; 3]>,
    ink: Vec<[f32; 4]>,
    off: Vec<f32>,
}

/// How a picture would print.
#[derive(Debug, Clone)]
pub struct Proofed {
    /// The picture as it may print, straight RGBA.
    pub rgba: Vec<u8>,
    /// 255 where a colour is outside what the press can print.
    pub outside: Vec<u8>,
    /// Part of the visible pixels (0..1) outside what the press can print.
    pub outside_share: f32,
}

impl PrintProof {
    /// Colours further than this from what the press prints count as
    /// outside its range.
    pub const OUTSIDE: f32 = 6.0;

    pub fn new(profile: PrinterProfile) -> Self {
        let n = GRID * GRID * GRID;
        let mut look = Vec::with_capacity(n);
        let mut ink = Vec::with_capacity(n);
        let mut off = Vec::with_capacity(n);
        let step = 1.0 / (GRID - 1) as f32;
        // Screen black is darker than the darkest ink: squeeze lightness
        // into what the press reaches so shadows keep their detail.
        // The darkest black a press puts down: all inks, within the 300%
        // total it can dry.
        let black = profile.cmyk_to_lab([0.67, 0.67, 0.66, 1.0])[0]
            .min(profile.cmyk_to_lab([0.0, 0.0, 0.0, 1.0])[0]);
        let black = black.clamp(0.0, 50.0);
        for r in 0..GRID {
            for g in 0..GRID {
                for b in 0..GRID {
                    let mut lab = srgb_to_lab([r as f32 * step, g as f32 * step, b as f32 * step]);
                    lab[0] = black + lab[0] * (100.0 - black) / 100.0;
                    let k = profile.lab_to_cmyk(lab);
                    let printed = profile.cmyk_to_lab(k);
                    look.push(lab_to_srgb(printed));
                    ink.push(k);
                    off.push(if delta_e(lab, printed) > Self::OUTSIDE {
                        1.0
                    } else {
                        0.0
                    });
                }
            }
        }
        Self {
            profile,
            look,
            ink,
            off,
        }
    }

    pub fn profile(&self) -> &PrinterProfile {
        &self.profile
    }

    fn sample<const N: usize>(table: &[[f32; N]], rgb: [u8; 3]) -> [f32; N] {
        let s = (GRID - 1) as f32 / 255.0;
        let p = rgb.map(|c| c as f32 * s);
        let i = p.map(|v| (v.floor() as usize).min(GRID - 2));
        let f = [p[0] - i[0] as f32, p[1] - i[1] as f32, p[2] - i[2] as f32];
        let mut out = [0f32; N];
        for corner in 0..8 {
            let (dr, dg, db) = (corner >> 2 & 1, corner >> 1 & 1, corner & 1);
            let w = [(dr, 0), (dg, 1), (db, 2)]
                .iter()
                .map(|&(d, k)| {
                    let fk = f.get(k).copied().unwrap_or(0.0);
                    if d == 1 { fk } else { 1.0 - fk }
                })
                .product::<f32>();
            if w == 0.0 {
                continue;
            }
            let at = ((i[0] + dr) * GRID + i[1] + dg) * GRID + i[2] + db;
            if let Some(v) = table.get(at) {
                for (o, x) in out.iter_mut().zip(v) {
                    *o += w * x;
                }
            }
        }
        out
    }

    /// Ink amounts (0..1) for one sRGB colour.
    pub fn cmyk_of(&self, rgb: [u8; 3]) -> [f32; 4] {
        Self::sample(&self.ink, rgb)
    }

    /// How one sRGB colour may print, and whether it is outside what the
    /// press can show.
    pub fn look_of(&self, rgb: [u8; 3]) -> ([u8; 3], bool) {
        let l = Self::sample(&self.look, rgb);
        let off = Self::sample(&self.off.iter().map(|v| [*v]).collect::<Vec<_>>(), rgb);
        (
            l.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8),
            off[0] > 0.5,
        )
    }

    /// Previews straight RGBA pixels.
    pub fn proof(&self, rgba: &[u8]) -> Proofed {
        let (px, _) = rgba.as_chunks::<4>();
        let off: Vec<[f32; 1]> = self.off.iter().map(|v| [*v]).collect();
        let mut out = Vec::with_capacity(rgba.len());
        let mut outside = Vec::with_capacity(px.len());
        let (mut visible, mut bad) = (0usize, 0usize);
        for &[r, g, b, a] in px {
            let l = Self::sample(&self.look, [r, g, b]);
            out.extend(l.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
            out.push(a);
            let o = a > 16 && Self::sample(&off, [r, g, b])[0] > 0.5;
            if a > 16 {
                visible += 1;
            }
            if o {
                bad += 1;
            }
            outside.push(if o { 255 } else { 0 });
        }
        Proofed {
            rgba: out,
            outside,
            outside_share: if visible == 0 {
                0.0
            } else {
                bad as f32 / visible as f32
            },
        }
    }

    /// A CMYK TIFF of straight RGBA pixels laid on white paper, at `dpi`,
    /// with this profile inside it.
    pub fn cmyk_tiff(
        &self,
        rgba: &[u8],
        width: u32,
        height: u32,
        dpi: u32,
    ) -> std::io::Result<Vec<u8>> {
        let (px, _) = rgba.as_chunks::<4>();
        if px.len() != width as usize * height as usize || width == 0 || height == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "picture size doesn't match",
            ));
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        let mut row = Vec::with_capacity(width as usize * 4);
        for line in px.chunks(width as usize) {
            row.clear();
            for &[r, g, b, a] in line {
                // On white paper.
                let over = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
                let k = self.cmyk_of([over(r), over(g), over(b)]);
                row.extend(k.map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8));
            }
            z.write_all(&row)?;
        }
        let data = z.finish()?;
        Ok(write_tiff(
            width,
            height,
            dpi.max(1),
            &data,
            self.profile.bytes(),
        ))
    }
}

/// A little-endian TIFF with one deflate strip of CMYK samples.
fn write_tiff(width: u32, height: u32, dpi: u32, data: &[u8], icc: &[u8]) -> Vec<u8> {
    const SHORT: u16 = 3;
    const LONG: u16 = 4;
    const RATIONAL: u16 = 5;
    const ASCII: u16 = 2;
    const UNDEFINED: u16 = 7;
    let software = b"MPaint\0";
    // Extra data after the header: bits per sample, resolution, software,
    // pixels, profile.
    let entries: u32 = if icc.is_empty() { 15 } else { 16 };
    let ifd_len = 2 + entries * 12 + 4;
    let mut at = 8 + ifd_len;
    let bits_at = at;
    at += 8;
    let res_at = at;
    at += 8;
    let soft_at = at;
    at += software.len() as u32;
    at += at % 2;
    let data_at = at;
    at += data.len() as u32;
    at += at % 2;
    let icc_at = at;
    let mut v = Vec::with_capacity(at as usize + icc.len());
    v.extend_from_slice(b"II*\0");
    v.extend_from_slice(&8u32.to_le_bytes());
    v.extend_from_slice(&(entries as u16).to_le_bytes());
    let tag = |v: &mut Vec<u8>, id: u16, kind: u16, count: u32, value: u32| {
        v.extend_from_slice(&id.to_le_bytes());
        v.extend_from_slice(&kind.to_le_bytes());
        v.extend_from_slice(&count.to_le_bytes());
        v.extend_from_slice(&value.to_le_bytes());
    };
    tag(&mut v, 256, LONG, 1, width);
    tag(&mut v, 257, LONG, 1, height);
    tag(&mut v, 258, SHORT, 4, bits_at);
    tag(&mut v, 259, SHORT, 1, 8); // Deflate
    tag(&mut v, 262, SHORT, 1, 5); // Separated (CMYK)
    tag(&mut v, 273, LONG, 1, data_at);
    tag(&mut v, 277, SHORT, 1, 4);
    tag(&mut v, 278, LONG, 1, height);
    tag(&mut v, 279, LONG, 1, data.len() as u32);
    tag(&mut v, 282, RATIONAL, 1, res_at);
    tag(&mut v, 283, RATIONAL, 1, res_at);
    tag(&mut v, 284, SHORT, 1, 1);
    tag(&mut v, 296, SHORT, 1, 2); // Inches
    tag(&mut v, 305, ASCII, software.len() as u32, soft_at);
    tag(&mut v, 332, SHORT, 1, 1); // CMYK inks
    if !icc.is_empty() {
        tag(&mut v, 34675, UNDEFINED, icc.len() as u32, icc_at);
    }
    v.extend_from_slice(&0u32.to_le_bytes());
    for _ in 0..4 {
        v.extend_from_slice(&8u16.to_le_bytes());
    }
    v.extend_from_slice(&dpi.to_le_bytes());
    v.extend_from_slice(&1u32.to_le_bytes());
    v.extend_from_slice(software);
    v.resize(data_at as usize, 0);
    v.extend_from_slice(data);
    v.resize(icc_at as usize, 0);
    v.extend_from_slice(icc);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_profile_reads_and_separates_colours() {
        let p = PrinterProfile::built_in();
        // Paper is light and solid black ink is dark.
        let paper = p.cmyk_to_lab([0.0; 4]);
        let black = p.cmyk_to_lab([1.0, 1.0, 1.0, 1.0]);
        assert!(paper[0] > 90.0, "{paper:?}");
        assert!(black[0] < 20.0, "{black:?}");
        // Cyan ink is blue-green.
        let cyan = p.cmyk_to_lab([1.0, 0.0, 0.0, 0.0]);
        assert!(cyan[1] < -20.0 && cyan[2] < -20.0, "{cyan:?}");
        // White needs no ink; a mid red mostly magenta and yellow.
        let white = p.lab_to_cmyk(srgb_to_lab([1.0, 1.0, 1.0]));
        assert!(white.iter().all(|v| *v < 0.03), "{white:?}");
        let red = p.lab_to_cmyk(srgb_to_lab([0.8, 0.15, 0.15]));
        assert!(red[1] > 0.6 && red[2] > 0.5 && red[0] < 0.25, "{red:?}");
        // A colour the press can print comes back close.
        let dull = srgb_to_lab([0.55, 0.45, 0.35]);
        assert!(delta_e(dull, p.cmyk_to_lab(p.lab_to_cmyk(dull))) < 3.0);
    }

    #[test]
    fn bright_screen_colours_are_outside_print_and_tiffs_are_cmyk() {
        let proof = PrintProof::new(PrinterProfile::built_in());
        let (_, bright) = proof.look_of([0, 255, 0]);
        let (_, dull) = proof.look_of([120, 110, 100]);
        assert!(bright, "pure screen green can't print");
        assert!(!dull);
        let px = [
            0, 255, 0, 255, 120, 110, 100, 255, 255, 255, 255, 0, 0, 0, 0, 255,
        ];
        let p = proof.proof(&px);
        assert_eq!(p.outside, [255, 0, 0, 0]);
        assert!((p.outside_share - 1.0 / 3.0).abs() < 1e-6);
        let tiff = proof.cmyk_tiff(&px, 2, 2, 300).expect("tiff");
        assert_eq!(&tiff[..4], b"II*\0");
        // The profile is inside.
        assert!(tiff.windows(4).any(|w| w == b"acsp"));
        // The pixels: see-through white needs no ink, black needs lots.
        let data_at = tiff
            .windows(2)
            .position(|w| w == [0x78, 0x9c])
            .expect("deflate data");
        let mut d = flate2::read::ZlibDecoder::new(&tiff[data_at..]);
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut d, &mut raw).expect("inflate");
        assert_eq!(raw.len(), 16);
        assert!(raw[8..12].iter().all(|v| *v < 8), "{raw:?}");
        assert!(raw[15] > 150, "{raw:?}");
    }

    #[test]
    fn other_profiles_are_turned_away_kindly() {
        assert_eq!(
            PrinterProfile::parse(b"hello").unwrap_err(),
            IccError::NotAProfile
        );
        let mut rgb = BUILT_IN_PROFILE.to_vec();
        rgb[16..20].copy_from_slice(b"RGB ");
        assert!(matches!(
            PrinterProfile::parse(&rgb),
            Err(IccError::NotCmyk(_))
        ));
        let mut cut = BUILT_IN_PROFILE.to_vec();
        cut.truncate(600);
        assert!(PrinterProfile::parse(&cut).is_err());
    }
}
