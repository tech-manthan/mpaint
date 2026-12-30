//! A drawing in plain memory.

use std::collections::BTreeMap;

use mpaint_core::{BlendMode, Color, TILE_SIZE, TileCoord};

use crate::{FormatError, invalid};

/// Bytes in one tile: 256 x 256 premultiplied RGBA8.
pub const TILE_BYTES: usize = (TILE_SIZE * TILE_SIZE * 4) as usize;

/// The largest canvas side a file may have. Matches the engine.
pub const MAX_SIDE: u32 = 16_384;

/// The most layers a file may have.
pub const MAX_LAYERS: usize = 1_000;

/// A drawing: canvas size, background and layers, bottom first.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub width: u32,
    pub height: u32,
    pub background: Color,
    pub layers: Vec<LayerData>,
    /// Layer groups; layers name theirs by [`LayerData::group`].
    pub groups: Vec<GroupData>,
    /// Notes the app keeps with the drawing, such as saved layer
    /// combinations or a page layout, as JSON text. MPaint keeps them as
    /// they are and doesn't read them; at most [`MAX_APP_NOTES`] bytes.
    pub app_notes: String,
}

/// The most bytes of [`Document::app_notes`] kept with a drawing.
pub const MAX_APP_NOTES: usize = 1 << 20;

/// A layer group: a named folder of layers whose visibility and opacity
/// apply to every layer in it. Blending passes through the group.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupData {
    /// Above 0; layers in the group have it as [`LayerData::group`].
    pub id: u32,
    pub name: String,
    pub visible: bool,
    pub opacity: f32,
    /// Shown folded in a layer list.
    pub collapsed: bool,
}

impl GroupData {
    pub fn new(id: u32, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            visible: true,
            opacity: 1.0,
            collapsed: false,
        }
    }
}

/// One layer. `tiles` holds each painted tile as [`TILE_BYTES`] of
/// premultiplied RGBA8, row by row; tiles that are not there are empty.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerData {
    pub name: String,
    pub opacity: f32,
    pub visible: bool,
    pub blend: BlendMode,
    /// A clipping mask: shown only where the nearest unclipped layer below
    /// has paint.
    pub clipped: bool,
    /// Strokes keep see-through parts see-through.
    pub alpha_locked: bool,
    /// A layer mask on the layer right below: its paint hides that layer.
    /// Hidden means the mask is off.
    pub mask: bool,
    /// The group it is in; 0 is none.
    pub group: u32,
    pub tiles: BTreeMap<TileCoord, Vec<u8>>,
    /// The layer's own data: a stroke layer's strokes, as
    /// `mpaint_core::vector::encode` writes them (the tiles still hold the
    /// pixels), or an adjustment layer's colour change, as
    /// `mpaint_core::adjust::encode` writes it; `None` for a plain layer.
    pub strokes: Option<Vec<u8>>,
}

/// The largest stroke list a file may hold for one layer.
pub const MAX_STROKE_BYTES: usize = 64 << 20;

impl LayerData {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            opacity: 1.0,
            visible: true,
            blend: BlendMode::Normal,
            clipped: false,
            alpha_locked: false,
            mask: false,
            group: 0,
            tiles: BTreeMap::new(),
            strokes: None,
        }
    }

    /// The premultiplied pixel at `(x, y)`; transparent where unpainted.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let tc = TileCoord::new((x / TILE_SIZE) as i32, (y / TILE_SIZE) as i32);
        let i = (((y % TILE_SIZE) * TILE_SIZE + x % TILE_SIZE) * 4) as usize;
        self.tiles
            .get(&tc)
            .and_then(|t| t.get(i..i + 4))
            .and_then(|p| p.try_into().ok())
            .unwrap_or([0; 4])
    }
}

impl Document {
    pub fn new(width: u32, height: u32, background: Color) -> Self {
        Self {
            width,
            height,
            background,
            layers: vec![LayerData::new("Layer 1")],
            groups: Vec::new(),
            app_notes: String::new(),
        }
    }

    /// Tiles across and down.
    pub fn grid(&self) -> (u32, u32) {
        (
            self.width.div_ceil(TILE_SIZE),
            self.height.div_ceil(TILE_SIZE),
        )
    }

    /// Whether a tile lies on the canvas.
    pub fn on_canvas(&self, tc: TileCoord) -> bool {
        let (gw, gh) = self.grid();
        tc.x >= 0 && tc.y >= 0 && (tc.x as u32) < gw && (tc.y as u32) < gh
    }

    /// Checks sizes and counts; drops empty tiles and fixes odd values
    /// (opacity outside 0..1, NaN colours) instead of failing on them.
    pub fn validate(&mut self) -> Result<(), FormatError> {
        if self.width == 0 || self.height == 0 || self.width > MAX_SIDE || self.height > MAX_SIDE {
            return Err(invalid(format!(
                "canvas size {}x{} is outside 1..={MAX_SIDE}",
                self.width, self.height
            )));
        }
        if self.layers.len() > MAX_LAYERS {
            return Err(invalid(format!("more than {MAX_LAYERS} layers")));
        }
        self.background = self.background.sanitized();
        let (gw, gh) = self.grid();
        for layer in &mut self.layers {
            layer.opacity = if layer.opacity.is_finite() {
                layer.opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
            for (tc, t) in &layer.tiles {
                if tc.x < 0 || tc.y < 0 || tc.x as u32 >= gw || tc.y as u32 >= gh {
                    return Err(invalid(format!("tile {},{} is off the canvas", tc.x, tc.y)));
                }
                if t.len() != TILE_BYTES {
                    return Err(invalid("a tile has the wrong size"));
                }
            }
            layer.tiles.retain(|_, t| t.iter().any(|&b| b != 0));
        }
        // Groups: ids above 0 and unique, sane opacity; layers in a group
        // that isn't listed are in none.
        let mut seen = std::collections::BTreeSet::new();
        self.groups.retain(|g| g.id > 0 && seen.insert(g.id));
        self.groups.truncate(MAX_LAYERS);
        for g in &mut self.groups {
            g.opacity = if g.opacity.is_finite() {
                g.opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
            g.name = g.name.chars().take(256).collect();
        }
        for layer in &mut self.layers {
            if !seen.contains(&layer.group) {
                layer.group = 0;
            }
        }
        Ok(())
    }

    /// Builds a document from one straight-alpha RGBA8 image, for opening
    /// a PNG or JPEG as a new drawing.
    pub fn from_image(
        width: u32,
        height: u32,
        rgba: &[u8],
        background: Color,
    ) -> Result<Document, FormatError> {
        let mut doc = Document::new(width, height, background);
        if let Some(layer) = doc.layers.first_mut() {
            put_image(layer, width, height, rgba, width, height, 0, 0)?;
        }
        doc.validate()?;
        Ok(doc)
    }
}

/// Premultiplies `rgba` (straight RGBA8, `w` x `h`) and paints it into
/// `layer` with its top left at `(ox, oy)`, cut to a `cw` x `ch` canvas.
#[allow(clippy::too_many_arguments)]
pub(crate) fn put_image(
    layer: &mut LayerData,
    cw: u32,
    ch: u32,
    rgba: &[u8],
    w: u32,
    h: u32,
    ox: i64,
    oy: i64,
) -> Result<(), FormatError> {
    if rgba.len() as u64 != u64::from(w) * u64::from(h) * 4 {
        return Err(invalid("image data has the wrong size"));
    }
    let s = i64::from(TILE_SIZE);
    for (y, row) in rgba.chunks_exact(w as usize * 4).enumerate() {
        let cy = oy + y as i64;
        if cy < 0 || cy >= i64::from(ch) {
            continue;
        }
        for (x, &[r, g, b, a]) in row.as_chunks::<4>().0.iter().enumerate() {
            let cx = ox + x as i64;
            if cx < 0 || cx >= i64::from(cw) {
                continue;
            }
            if a == 0 {
                continue;
            }
            let pm = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
            let tc = TileCoord::new((cx / s) as i32, (cy / s) as i32);
            let tile = layer.tiles.entry(tc).or_insert_with(|| vec![0; TILE_BYTES]);
            let i = (((cy % s) * s + cx % s) * 4) as usize;
            if let Some(dst) = tile.get_mut(i..i + 4) {
                dst.copy_from_slice(&[pm(r), pm(g), pm(b), a]);
            }
        }
    }
    Ok(())
}

impl Document {
    /// A copy with each layer mask applied to the layer under it and the
    /// mask layers taken out, for files and apps that keep no masks.
    pub fn with_masks_applied(&self) -> Document {
        let mut out = self.clone();
        let mut i = 0;
        while i < out.layers.len() {
            if !out.layers.get(i).is_some_and(|l| l.mask) {
                i += 1;
                continue;
            }
            let mask = out.layers.remove(i);
            let owner = i.checked_sub(1).and_then(|j| out.layers.get_mut(j));
            if let (true, Some(owner)) = (mask.visible, owner)
                && !owner.mask
            {
                for (tc, tile) in &mut owner.tiles {
                    let Some(m) = mask.tiles.get(tc) else {
                        continue;
                    };
                    for (px, mp) in tile
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(m.as_chunks::<4>().0)
                    {
                        let keep = 255 - u16::from(mp[3]);
                        for v in px.iter_mut() {
                            *v = ((u16::from(*v) * keep + 127) / 255) as u8;
                        }
                    }
                }
                owner.tiles.retain(|_, t| t.iter().any(|&b| b != 0));
            }
        }
        out
    }
}
