//! Stroke layers: strokes kept as their pen samples, brush and colour, so
//! they can be moved, reshaped, recoloured, resized or deleted after they
//! are drawn and then drawn again, crisp at any size.
//!
//! The list is stored as bytes ([`encode`] and [`decode`]) so a renderer can
//! keep it with a layer and its undo history without knowing what is in it.

use crate::{
    Brush, Color, PenSample, Point, PointerKind, PressureCurve, Rect, Symmetry, SymmetryKind,
    ViewTransform,
};

/// One stroke on a stroke layer: everything needed to draw it again.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorStroke {
    pub brush: Brush,
    pub color: Color,
    /// An eraser stroke: it takes paint away from the strokes below it.
    pub erase: bool,
    /// Drawn with these mirrored or turned copies.
    pub symmetry: Symmetry,
    /// Drawn with tile mode on: parts past an edge come back at the other.
    pub wrap: bool,
    /// The samples the brush was given (after guides or shape snapping).
    pub samples: Vec<PenSample>,
}

impl VectorStroke {
    /// The area the stroke's own line covers (not its symmetric copies),
    /// widened by the brush radius.
    pub fn bounds(&self) -> Rect {
        let mut r = Rect::EMPTY;
        for s in &self.samples {
            r.min.x = r.min.x.min(s.x);
            r.min.y = r.min.y.min(s.y);
            r.max.x = r.max.x.max(s.x);
            r.max.y = r.max.y.max(s.y);
        }
        let pad = self.brush.radius.max(0.5);
        if r.min.x.is_finite() {
            r.min.x -= pad;
            r.min.y -= pad;
            r.max.x += pad;
            r.max.y += pad;
        }
        r
    }

    /// The line's points, at most `max` of them, evenly picked.
    pub fn outline(&self, max: usize) -> Vec<Point> {
        let n = self.samples.len();
        if n == 0 || max == 0 {
            return Vec::new();
        }
        if n <= max {
            return self.samples.iter().map(PenSample::point).collect();
        }
        (0..max)
            .filter_map(|i| {
                let j = if max == 1 { 0 } else { i * (n - 1) / (max - 1) };
                self.samples.get(j).map(PenSample::point)
            })
            .collect()
    }

    /// Distance from `p` to the line itself (not its width).
    pub fn distance(&self, p: Point) -> f32 {
        let mut best = f32::INFINITY;
        let mut prev: Option<Point> = None;
        for s in &self.samples {
            let q = s.point();
            best = best.min(match prev {
                Some(a) => segment_distance(p, a, q),
                None => p.distance(q),
            });
            prev = Some(q);
        }
        best
    }
}

fn segment_distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.distance(Point::new(a.x + dx * t, a.y + dy * t))
}

/// The topmost paint stroke within `tolerance` pixels of `p` (plus its own
/// half width), if any. Eraser strokes are never picked.
pub fn hit(strokes: &[VectorStroke], p: Point, tolerance: f32) -> Option<usize> {
    let tolerance = if tolerance.is_finite() {
        tolerance.max(0.0)
    } else {
        0.0
    };
    strokes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, s)| !s.erase)
        .find(|(_, s)| s.distance(p) <= s.brush.radius.max(0.5) + tolerance)
        .map(|(i, _)| i)
}

/// The paint strokes with at least half their samples inside `polygon`.
pub fn in_lasso(strokes: &[VectorStroke], polygon: &[Point]) -> Vec<usize> {
    if polygon.len() < 3 {
        return Vec::new();
    }
    strokes
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.erase && !s.samples.is_empty())
        .filter(|(_, s)| {
            let inside = s
                .samples
                .iter()
                .filter(|q| contains(polygon, q.point()))
                .count();
            inside * 2 >= s.samples.len()
        })
        .map(|(i, _)| i)
        .collect()
}

fn contains(poly: &[Point], p: Point) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for (i, a) in poly.iter().enumerate() {
        let Some(b) = poly.get(j) else { break };
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// A change to some strokes of a stroke layer. Stroke numbers count from
/// the bottom stroke, 0.
#[derive(Clone, Debug, PartialEq)]
pub enum VectorEdit {
    /// Takes the strokes away.
    Delete(Vec<usize>),
    /// Moves, turns or scales the strokes. With `size`, line widths scale too.
    Transform {
        ids: Vec<usize>,
        m: ViewTransform,
        size: bool,
    },
    /// Gives the paint strokes a new colour.
    Recolor { ids: Vec<usize>, color: Color },
    /// Makes the lines this many times as wide.
    Resize { ids: Vec<usize>, factor: f32 },
    /// Sets each stroke's most opacity, 0 to 1.
    Opacity { ids: Vec<usize>, opacity: f32 },
    /// Pulls the part of one stroke near `from` over to `to`; points within
    /// `reach` pixels move, the nearest the most.
    Reshape {
        id: usize,
        from: Point,
        to: Point,
        reach: f32,
    },
    /// Evens out wobbles in the lines, 0 (none) to 1 (a lot).
    Smooth { ids: Vec<usize>, amount: f32 },
    /// Puts the strokes on top of the others (or below them), in order.
    Order { ids: Vec<usize>, front: bool },
    /// Adds copies of the strokes on top, moved by `offset`.
    Duplicate { ids: Vec<usize>, offset: Point },
}

fn finite_or(v: f32, d: f32) -> f32 {
    if v.is_finite() { v } else { d }
}

/// Applies `edit`. Numbers past the end are ignored. Returns whether
/// anything changed.
pub fn apply(strokes: &mut Vec<VectorStroke>, edit: &VectorEdit) -> bool {
    let picked = |ids: &[usize], n: usize| -> Vec<usize> {
        let mut v: Vec<usize> = ids.iter().copied().filter(|&i| i < n).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let n = strokes.len();
    match edit {
        VectorEdit::Delete(ids) => {
            let ids = picked(ids, n);
            for &i in ids.iter().rev() {
                strokes.remove(i);
            }
            !ids.is_empty()
        }
        VectorEdit::Transform { ids, m, size } => {
            if !m.is_valid() {
                return false;
            }
            let ids = picked(ids, n);
            let scale = m.determinant().abs().sqrt();
            let turn = m.b.atan2(m.a);
            for &i in &ids {
                let Some(s) = strokes.get_mut(i) else {
                    continue;
                };
                for p in &mut s.samples {
                    let q = m.apply(p.point());
                    p.x = q.x;
                    p.y = q.y;
                }
                s.brush.angle += turn;
                if *size && scale.is_finite() && scale > 0.0 {
                    s.brush.radius = (s.brush.radius * scale).clamp(0.25, 2000.0);
                }
                if !s.symmetry.is_off() {
                    s.symmetry.center = m.apply(s.symmetry.center);
                }
            }
            !ids.is_empty()
        }
        VectorEdit::Recolor { ids, color } => {
            let mut changed = false;
            for &i in &picked(ids, n) {
                if let Some(s) = strokes.get_mut(i)
                    && !s.erase
                {
                    s.color = *color;
                    changed = true;
                }
            }
            changed
        }
        VectorEdit::Resize { ids, factor } => {
            let f = finite_or(*factor, 1.0).clamp(0.01, 100.0);
            let ids = picked(ids, n);
            for &i in &ids {
                if let Some(s) = strokes.get_mut(i) {
                    s.brush.radius = (s.brush.radius * f).clamp(0.25, 2000.0);
                }
            }
            !ids.is_empty()
        }
        VectorEdit::Opacity { ids, opacity } => {
            let o = finite_or(*opacity, 1.0).clamp(0.0, 1.0);
            let ids = picked(ids, n);
            for &i in &ids {
                if let Some(s) = strokes.get_mut(i) {
                    s.brush.opacity = o;
                }
            }
            !ids.is_empty()
        }
        VectorEdit::Reshape {
            id,
            from,
            to,
            reach,
        } => {
            let reach = finite_or(*reach, 0.0);
            let Some(s) = strokes.get_mut(*id) else {
                return false;
            };
            if reach <= 0.0 || !to.x.is_finite() || !to.y.is_finite() {
                return false;
            }
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            // More points where the line bends, so the bend comes out as a
            // smooth curve rather than a few straight pieces.
            densify(&mut s.samples, (reach / 12.0).max(0.5), *from, reach * 1.5);
            let mut changed = false;
            for p in &mut s.samples {
                let d = p.point().distance(*from);
                if d < reach {
                    // Smooth fall-off: 1 at the point, 0 at the edge of reach.
                    let t = 1.0 - d / reach;
                    let w = t * t * (3.0 - 2.0 * t);
                    p.x += dx * w;
                    p.y += dy * w;
                    changed = true;
                }
            }
            changed
        }
        VectorEdit::Smooth { ids, amount } => {
            let a = finite_or(*amount, 0.0).clamp(0.0, 1.0);
            let passes = (a * 8.0).round() as usize;
            let ids = picked(ids, n);
            if passes == 0 {
                return false;
            }
            for &i in &ids {
                let Some(s) = strokes.get_mut(i) else {
                    continue;
                };
                for _ in 0..passes {
                    let old: Vec<Point> = s.samples.iter().map(PenSample::point).collect();
                    for (k, p) in s.samples.iter_mut().enumerate() {
                        // The ends stay put.
                        if k == 0 || k + 1 >= old.len() {
                            continue;
                        }
                        if let (Some(a), Some(b), Some(c)) =
                            (old.get(k - 1), old.get(k), old.get(k + 1))
                        {
                            p.x = 0.25 * a.x + 0.5 * b.x + 0.25 * c.x;
                            p.y = 0.25 * a.y + 0.5 * b.y + 0.25 * c.y;
                        }
                    }
                }
            }
            !ids.is_empty()
        }
        VectorEdit::Order { ids, front } => {
            let ids = picked(ids, n);
            if ids.is_empty() {
                return false;
            }
            let mut moved = Vec::with_capacity(ids.len());
            for &i in ids.iter().rev() {
                moved.push(strokes.remove(i));
            }
            moved.reverse();
            if *front {
                strokes.extend(moved);
            } else {
                strokes.splice(0..0, moved);
            }
            true
        }
        VectorEdit::Duplicate { ids, offset } => {
            let ids = picked(ids, n);
            for &i in &ids {
                if let Some(s) = strokes.get(i) {
                    let mut c = s.clone();
                    for p in &mut c.samples {
                        p.x += offset.x;
                        p.y += offset.y;
                    }
                    strokes.push(c);
                }
            }
            !ids.is_empty()
        }
    }
}

/// Adds points between samples further apart than `step`, where the
/// segment comes within `near` of `around`. Pressure, tilt and time are
/// blended along.
fn densify(samples: &mut Vec<PenSample>, step: f32, around: Point, near: f32) {
    if samples.len() < 2 || !step.is_finite() || step <= 0.0 {
        return;
    }
    let mut out = Vec::with_capacity(samples.len() * 2);
    for pair in samples.windows(2) {
        let [a, b] = pair else { continue };
        out.push(*a);
        let len = a.point().distance(b.point());
        if len <= step || segment_distance(around, a.point(), b.point()) > near {
            continue;
        }
        let n = ((len / step).ceil() as usize).min(256);
        for k in 1..n {
            let t = k as f32 / n as f32;
            out.push(PenSample {
                x: a.x + (b.x - a.x) * t,
                y: a.y + (b.y - a.y) * t,
                pressure: a.pressure + (b.pressure - a.pressure) * t,
                tilt_x: a.tilt_x + (b.tilt_x - a.tilt_x) * t,
                tilt_y: a.tilt_y + (b.tilt_y - a.tilt_y) * t,
                time_ms: a.time_ms + (b.time_ms - a.time_ms) * f64::from(t),
                kind: a.kind,
            });
        }
    }
    if let Some(last) = samples.last() {
        out.push(*last);
    }
    *samples = out;
}

const MAGIC: &[u8; 4] = b"MPV1";

/// Brush numbers written per stroke, in this order. New ones go at the end.
fn brush_values(b: &Brush) -> [f32; 26] {
    [
        b.radius,
        b.hardness,
        b.flow,
        b.opacity,
        b.spacing,
        b.size_pressure.min,
        b.size_pressure.gamma,
        b.flow_pressure.min,
        b.flow_pressure.gamma,
        b.smoothing,
        b.angle,
        b.roundness,
        b.tilt_shape,
        b.grain,
        b.grain_scale,
        b.scatter,
        b.count as f32,
        b.size_jitter,
        b.flow_jitter,
        b.angle_jitter,
        b.follow_direction,
        b.lightness_jitter,
        b.hue_jitter,
        b.saturation_jitter,
        b.speed_size,
        b.speed_flow,
    ]
}

fn set_brush_value(b: &mut Brush, i: usize, v: f32) {
    match i {
        0 => b.radius = v,
        1 => b.hardness = v,
        2 => b.flow = v,
        3 => b.opacity = v,
        4 => b.spacing = v,
        5 => b.size_pressure = PressureCurve::new(v, b.size_pressure.gamma),
        6 => b.size_pressure = PressureCurve::new(b.size_pressure.min, v),
        7 => b.flow_pressure = PressureCurve::new(v, b.flow_pressure.gamma),
        8 => b.flow_pressure = PressureCurve::new(b.flow_pressure.min, v),
        9 => b.smoothing = v,
        10 => b.angle = v,
        11 => b.roundness = v,
        12 => b.tilt_shape = v,
        13 => b.grain = v,
        14 => b.grain_scale = v,
        15 => b.scatter = v,
        16 => b.count = v.clamp(1.0, 16.0) as u32,
        17 => b.size_jitter = v,
        18 => b.flow_jitter = v,
        19 => b.angle_jitter = v,
        20 => b.follow_direction = v,
        21 => b.lightness_jitter = v,
        22 => b.hue_jitter = v,
        23 => b.saturation_jitter = v,
        24 => b.speed_size = v,
        25 => b.speed_flow = v,
        _ => {}
    }
}

/// The strokes as bytes, for keeping with a layer or in a file.
pub fn encode(strokes: &[VectorStroke]) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        16 + strokes
            .iter()
            .map(|s| 160 + s.samples.len() * 25)
            .sum::<usize>(),
    );
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(strokes.len() as u32).to_le_bytes());
    let f = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    for s in strokes {
        out.push(u8::from(s.erase) | (u8::from(s.wrap) << 1));
        let (kind, n) = match s.symmetry.kind {
            SymmetryKind::Off => (0u8, 0u32),
            SymmetryKind::Vertical => (1, 0),
            SymmetryKind::Horizontal => (2, 0),
            SymmetryKind::Quadrant => (3, 0),
            SymmetryKind::Radial(n) => (4, n),
            SymmetryKind::Kaleidoscope(n) => (5, n),
        };
        out.push(kind);
        out.extend_from_slice(&n.to_le_bytes());
        f(&mut out, s.symmetry.center.x);
        f(&mut out, s.symmetry.center.y);
        for v in [s.color.r, s.color.g, s.color.b, s.color.a] {
            f(&mut out, v);
        }
        let name = s.brush.name.as_bytes();
        let name = name.get(..name.len().min(255)).unwrap_or_default();
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        let values = brush_values(&s.brush);
        out.push(values.len() as u8);
        for v in values {
            f(&mut out, v);
        }
        out.extend_from_slice(&(s.samples.len() as u32).to_le_bytes());
        let t0 = s.samples.first().map_or(0.0, |p| p.time_ms);
        for p in &s.samples {
            for v in [
                p.x,
                p.y,
                p.pressure,
                p.tilt_x,
                p.tilt_y,
                (p.time_ms - t0) as f32,
            ] {
                f(&mut out, v);
            }
            out.push(p.kind as u8);
        }
    }
    // Picture tips, after the strokes so older readers skip them: "TIPS",
    // the distinct tips, then each stroke's tip number (u16::MAX for round).
    if strokes.iter().any(|s| s.brush.tip.is_some()) {
        let mut tips: Vec<&std::sync::Arc<crate::Tip>> = Vec::new();
        let mut which = Vec::with_capacity(strokes.len());
        for s in strokes {
            which.push(match &s.brush.tip {
                Some(t) => match tips
                    .iter()
                    .position(|o| std::sync::Arc::ptr_eq(o, t) || **o == *t)
                {
                    Some(i) => i as u16,
                    None => {
                        tips.push(t);
                        (tips.len() - 1) as u16
                    }
                },
                None => u16::MAX,
            });
        }
        out.extend_from_slice(b"TIPS");
        out.extend_from_slice(&(tips.len() as u32).to_le_bytes());
        for t in &tips {
            out.extend_from_slice(&t.width.to_le_bytes());
            out.extend_from_slice(&t.height.to_le_bytes());
            out.extend_from_slice(&t.alpha);
        }
        for w in which {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// Reads strokes written by [`encode`]. `None` if the bytes are not a
/// stroke list or are cut short.
pub fn decode(bytes: &[u8]) -> Option<Vec<VectorStroke>> {
    let mut r = Reader { bytes, at: 0 };
    if r.take(4)? != MAGIC {
        return None;
    }
    let count = r.u32()? as usize;
    // Each stroke takes at least 40 bytes, so a bad count can't make a huge list.
    let mut strokes = Vec::with_capacity(count.min(bytes.len() / 40));
    for _ in 0..count {
        let flags = r.u8()?;
        let kind = r.u8()?;
        let n = r.u32()?;
        let center = Point::new(r.f32()?, r.f32()?);
        let kind = match kind {
            1 => SymmetryKind::Vertical,
            2 => SymmetryKind::Horizontal,
            3 => SymmetryKind::Quadrant,
            4 => SymmetryKind::Radial(n.clamp(2, 64)),
            5 => SymmetryKind::Kaleidoscope(n.clamp(2, 64)),
            _ => SymmetryKind::Off,
        };
        let color = Color {
            r: r.f32()?,
            g: r.f32()?,
            b: r.f32()?,
            a: r.f32()?,
        };
        let name_len = r.u8()? as usize;
        let name = String::from_utf8_lossy(r.take(name_len)?).into_owned();
        let mut brush = Brush {
            name,
            ..Brush::default()
        };
        let values = r.u8()? as usize;
        for i in 0..values {
            let v = r.f32()?;
            if v.is_finite() {
                set_brush_value(&mut brush, i, v);
            }
        }
        let samples_n = r.u32()? as usize;
        if samples_n > bytes.len() / 25 {
            return None;
        }
        let mut samples = Vec::with_capacity(samples_n);
        for _ in 0..samples_n {
            let (x, y, pressure, tilt_x, tilt_y, t) =
                (r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?, r.f32()?);
            let kind = match r.u8()? {
                1 => PointerKind::Finger,
                2 => PointerKind::Mouse,
                3 => PointerKind::Eraser,
                _ => PointerKind::Pen,
            };
            samples.push(PenSample {
                x,
                y,
                pressure,
                tilt_x,
                tilt_y,
                time_ms: f64::from(t),
                kind,
            });
        }
        strokes.push(VectorStroke {
            brush,
            color,
            erase: flags & 1 != 0,
            wrap: flags & 2 != 0,
            symmetry: Symmetry::new(kind, center),
            samples,
        });
    }
    if r.take(4) == Some(b"TIPS".as_slice()) {
        let n = r.u32()? as usize;
        let mut tips = Vec::with_capacity(n.min(64));
        for _ in 0..n {
            let (w, h) = (r.u32()?, r.u32()?);
            if w > crate::Tip::MAX_SIDE || h > crate::Tip::MAX_SIDE {
                return None;
            }
            let alpha = r.take((w * h) as usize)?.to_vec();
            tips.push(std::sync::Arc::new(crate::Tip::new(w, h, alpha)?));
        }
        for s in &mut strokes {
            let i = u16::from_le_bytes(r.take(2)?.try_into().ok()?);
            s.brush.tip = tips.get(usize::from(i)).cloned();
        }
    }
    Some(strokes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BrushPreset;

    fn line(x0: f32, y0: f32, x1: f32, y1: f32) -> VectorStroke {
        VectorStroke {
            brush: Brush {
                radius: 4.0,
                ..Brush::preset(BrushPreset::Ink)
            },
            color: Color::BLACK,
            erase: false,
            symmetry: Symmetry::default(),
            wrap: false,
            samples: (0..=10)
                .map(|i| {
                    let t = i as f32 / 10.0;
                    PenSample {
                        x: x0 + (x1 - x0) * t,
                        y: y0 + (y1 - y0) * t,
                        pressure: 0.8,
                        tilt_x: 0.0,
                        tilt_y: 0.0,
                        time_ms: 1000.0 + f64::from(i) * 8.0,
                        kind: PointerKind::Pen,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn encode_round_trips() {
        let mut a = line(0.0, 0.0, 100.0, 50.0);
        a.symmetry = Symmetry::new(SymmetryKind::Radial(6), Point::new(50.0, 50.0));
        a.wrap = true;
        a.brush.scatter = 2.5;
        a.brush.count = 3;
        let mut b = line(10.0, 10.0, 20.0, 90.0);
        b.erase = true;
        let bytes = encode(&[a.clone(), b.clone()]);
        let back = decode(&bytes).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].brush, a.brush);
        assert_eq!(back[0].symmetry, a.symmetry);
        assert!(back[0].wrap && back[1].erase);
        assert_eq!(back[1].samples.len(), 11);
        // Times keep their spacing, from 0.
        assert_eq!(back[0].samples[3].time_ms, 24.0);
        assert_eq!(decode(&bytes[..bytes.len() - 3]), None);
        assert_eq!(decode(b"nope"), None);
        assert_eq!(decode(&encode(&[])).unwrap(), Vec::new());
    }

    #[test]
    fn picture_tips_round_trip() {
        let tip =
            std::sync::Arc::new(crate::Tip::new(3, 2, vec![0, 128, 255, 10, 20, 30]).unwrap());
        let mut a = line(0.0, 0.0, 100.0, 50.0);
        a.brush.tip = Some(tip.clone());
        let b = line(10.0, 10.0, 20.0, 90.0);
        let mut c = line(5.0, 5.0, 6.0, 6.0);
        c.brush.tip = Some(tip);
        let back = decode(&encode(&[a.clone(), b, c])).unwrap();
        assert_eq!(back[0].brush.tip, a.brush.tip);
        assert_eq!(back[1].brush.tip, None);
        assert!(back[2].brush.tip.is_some());
    }

    #[test]
    fn hit_lasso_and_edits() {
        let mut s = vec![line(0.0, 0.0, 100.0, 0.0), line(0.0, 50.0, 100.0, 50.0)];
        assert_eq!(hit(&s, Point::new(50.0, 3.0), 2.0), Some(0));
        assert_eq!(hit(&s, Point::new(50.0, 25.0), 2.0), None);
        let lasso = [
            Point::new(-10.0, 40.0),
            Point::new(110.0, 40.0),
            Point::new(110.0, 60.0),
            Point::new(-10.0, 60.0),
        ];
        assert_eq!(in_lasso(&s, &lasso), vec![1]);

        assert!(apply(
            &mut s,
            &VectorEdit::Transform {
                ids: vec![1],
                m: ViewTransform::new(2.0, 0.0, 0.0, 0.0),
                size: true
            }
        ));
        assert_eq!(s[1].samples[10].x, 200.0);
        assert_eq!(s[1].brush.radius, 8.0);
        assert!(apply(
            &mut s,
            &VectorEdit::Recolor {
                ids: vec![0],
                color: Color::WHITE
            }
        ));
        assert_eq!(s[0].color, Color::WHITE);
        assert!(apply(
            &mut s,
            &VectorEdit::Reshape {
                id: 0,
                from: Point::new(50.0, 0.0),
                to: Point::new(50.0, 20.0),
                reach: 30.0
            }
        ));
        let peak = s[0].samples.iter().map(|p| p.y).fold(0.0, f32::max);
        assert!((peak - 20.0).abs() < 0.01, "{peak}");
        assert_eq!(s[0].samples[0].y, 0.0);
        assert!(s[0].samples.len() > 11, "points added where it bends");
        assert!(apply(
            &mut s,
            &VectorEdit::Order {
                ids: vec![0],
                front: true
            }
        ));
        assert_eq!(s[1].color, Color::WHITE);
        assert!(apply(
            &mut s,
            &VectorEdit::Duplicate {
                ids: vec![1],
                offset: Point::new(5.0, 0.0)
            }
        ));
        assert_eq!(s.len(), 3);
        assert!(apply(
            &mut s,
            &VectorEdit::Smooth {
                ids: vec![2],
                amount: 1.0
            }
        ));
        assert!(s[2].samples[5].y < 20.0);
        assert!(apply(&mut s, &VectorEdit::Delete(vec![0, 2, 9])));
        assert_eq!(s.len(), 1);
        assert!(!apply(&mut s, &VectorEdit::Delete(vec![7])));
    }
}
