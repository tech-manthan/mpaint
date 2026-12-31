//! A canvas on the GPU: tiled layers, the stroke buffer and the display pass.

use std::collections::{BTreeMap, HashMap, HashSet};

use std::sync::Arc;

use mpaint_core::selection::Selection;
use mpaint_core::{BlendMode, Color, Dab, Point, Rect, TILE_SIZE, TileCoord, ViewTransform};

use crate::GpuError;
use crate::compositor::{Compositor, LayerPass, TileJob};
use crate::context::GpuContext;
use crate::pipelines::{
    LAYER_FORMAT, MergeUniform, Pipelines, ResampleUniform, STROKE_FORMAT, SmudgeUniform, TileDraw,
    TileUniform, ViewUniform,
};
use crate::pool::{Slot, TilePool};

/// Largest canvas side the engine accepts.
pub const MAX_CANVAS_SIDE: u32 = 16_384;

/// A growable GPU buffer that is rewritten every use.
struct GrowBuffer {
    label: &'static str,
    usage: wgpu::BufferUsages,
    buffer: wgpu::Buffer,
    /// Bumped when the buffer is replaced, so bind groups know to rebuild.
    generation: u64,
}

impl GrowBuffer {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        size: u64,
    ) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        });
        Self {
            label,
            usage,
            buffer,
            generation: 0,
        }
    }

    fn write(&mut self, ctx: &GpuContext, data: &[u8]) {
        let need = (data.len() as u64).max(16);
        if need > self.buffer.size() {
            let size = need.next_power_of_two();
            self.buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size,
                usage: self.usage,
                mapped_at_creation: false,
            });
            self.generation += 1;
        }
        if !data.is_empty() {
            ctx.queue.write_buffer(&self.buffer, 0, data);
        }
    }
}

/// A layer's stable id. Ids never change when layers move, and are never
/// reused within a canvas.
pub type LayerId = u64;

/// How a layer is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerProps {
    pub opacity: f32,
    pub visible: bool,
    pub blend: BlendMode,
    /// Shown only where the nearest unclipped layer below has paint (a
    /// clipping mask); hidden when that layer is.
    pub clipped: bool,
    /// Strokes only change paint that is already there; see-through parts
    /// stay see-through. Erasing still erases.
    pub alpha_locked: bool,
    /// A layer mask on the layer right below: its paint hides that layer
    /// where it is painted (and erasing brings it back). Not shown itself,
    /// except as a red overlay while a stroke is drawn on it. Hiding the
    /// mask turns it off.
    pub mask: bool,
    /// The group the layer is in; 0 is none. A group's visibility and
    /// opacity apply to its layers (see [`GpuCanvas::set_groups`]).
    pub group: u32,
}

impl Default for LayerProps {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            visible: true,
            blend: BlendMode::Normal,
            clipped: false,
            alpha_locked: false,
            mask: false,
            group: 0,
        }
    }
}

/// How a layer group is shown: applied on top of each of its layers' own
/// settings (groups pass blending through; they are not flattened first).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupShow {
    pub visible: bool,
    pub opacity: f32,
}

impl LayerProps {
    fn sanitized(mut self) -> Self {
        self.opacity = if self.opacity.is_finite() {
            self.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self
    }
}

/// A layer as listed for apps, bottom first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerInfo {
    pub id: LayerId,
    pub props: LayerProps,
    pub tiles: u32,
    /// The layer keeps strokes of its own beside its pixels (a stroke
    /// layer); see [`GpuCanvas::set_layer_data`].
    pub has_data: bool,
    /// An adjustment layer: its data is a colour change to everything
    /// below it (see `mpaint_core::adjust`).
    pub adjust: bool,
}

/// Data an app keeps with a layer beside its pixels, moved, copied and
/// undone with it. The canvas never reads it.
pub type LayerData = Arc<Vec<u8>>;

/// One layer's pixels read back from the GPU, for saving: each painted
/// tile as [`TILE_BYTES`] of premultiplied RGBA8, row by row.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerTiles {
    pub id: LayerId,
    pub props: LayerProps,
    pub tiles: Vec<(TileCoord, Vec<u8>)>,
    /// See [`GpuCanvas::set_layer_data`].
    pub data: Option<LayerData>,
}

/// Bytes in one layer tile.
pub const TILE_BYTES: usize = (TILE_SIZE * TILE_SIZE * 4) as usize;

/// Side of the scratch area a smudge dab is drawn from. Bounds the largest
/// smudge brush to about 500 px across.
const SMUDGE_WINDOW: u32 = 1024;

/// A layer tile a smudge or clone dab draws on: its slot, its uniform's
/// offset, and the dab's area in it (x, y, width, height).
type SmudgeTile = (Slot, u32, (u32, u32, u32, u32));

/// Tiles read back per GPU round trip (32 MB).
const READ_CHUNK: usize = 128;

/// One undo step. Applying an entry makes the change and turns the entry
/// into its own inverse, so undo and redo are the same operation.
enum HistoryEntry {
    /// For each tile changed, the other version of it (`None` = empty).
    Tiles {
        layer: LayerId,
        tiles: Vec<(TileCoord, Option<Slot>)>,
    },
    /// A layer added or removed: `stored` holds it while it is out of the
    /// canvas.
    Presence {
        index: usize,
        id: LayerId,
        stored: Option<GpuLayer>,
    },
    /// A layer moved; `to` becomes where it came from.
    Move { id: LayerId, to: usize },
    /// Properties changed; `props` holds the other version.
    Props { id: LayerId, props: LayerProps },
    /// The layer's own data changed; `data` holds the other version.
    Data {
        id: LayerId,
        data: Option<LayerData>,
    },
    /// Several entries made as one step, oldest first. Applying it applies
    /// them newest first and turns the list round.
    Group(Vec<HistoryEntry>),
}

impl HistoryEntry {
    fn tile_count(&self) -> usize {
        match self {
            HistoryEntry::Tiles { tiles, .. } => tiles.iter().filter(|(_, s)| s.is_some()).count(),
            HistoryEntry::Presence {
                stored: Some(l), ..
            } => l.tiles.len(),
            HistoryEntry::Group(list) => list.iter().map(HistoryEntry::tile_count).sum(),
            _ => 0,
        }
    }

    /// Whether this step holds layer `id` while it is out of the canvas.
    fn holds(&self, id: LayerId) -> bool {
        match self {
            HistoryEntry::Presence {
                id: i,
                stored: Some(_),
                ..
            } => *i == id,
            HistoryEntry::Group(list) => list.iter().any(|e| e.holds(id)),
            _ => false,
        }
    }
}

/// How an animation frame is shown: with this opacity (times the layer's
/// own) and onion-skin tint (rgb, amount).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameShow {
    pub opacity: f32,
    pub tint: [f32; 4],
}

/// Tiles of a layer as they were: `None` where it had none.
type TileVersions = Vec<(TileCoord, Option<Slot>)>;

/// A layer being moved, scaled or rotated: shown through `inverse` from a
/// full-canvas copy until it is applied or cancelled.
struct TransformState {
    layer: LayerId,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    /// Source to canvas.
    forward: ViewTransform,
    /// Canvas to source.
    inverse: ViewTransform,
    /// The layer's painted area in source pixels.
    content: Rect,
    /// A selection was lifted out of the layer: the source holds only the
    /// selected part, and the layer's tiles here were swapped for what is
    /// left behind. These are the tiles as they were, for undo or cancel.
    lifted: Option<TileVersions>,
}

struct GpuLayer {
    id: LayerId,
    tiles: HashMap<TileCoord, Slot>,
    props: LayerProps,
    data: Option<LayerData>,
}

/// Where the display pass draws.
pub enum RenderTarget {
    /// A platform surface (an Android `Surface`, a window). Presented after drawing.
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    /// A texture the platform already shows (an iOS `IOSurface`), or an offscreen one.
    Texture {
        texture: wgpu::Texture,
        view: wgpu::TextureView,
    },
}

impl RenderTarget {
    /// Configures a surface for drawing, preferring a non-sRGB format because
    /// MPaint's pixels are already gamma-encoded.
    pub fn surface(
        ctx: &GpuContext,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        let caps = surface.get_capabilities(&ctx.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.remove_srgb_suffix() == *f)
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| GpuError::Surface("the surface offers no formats".into()))?;
        let view_format = format.remove_srgb_suffix();
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: if view_format == format {
                vec![]
            } else {
                vec![view_format]
            },
        };
        surface.configure(&ctx.device, &config);
        Ok(RenderTarget::Surface { surface, config })
    }

    pub fn texture(texture: wgpu::Texture) -> Self {
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(texture.format().remove_srgb_suffix()),
            ..Default::default()
        });
        RenderTarget::Texture { texture, view }
    }

    pub fn size(&self) -> (u32, u32) {
        match self {
            RenderTarget::Surface { config, .. } => (config.width, config.height),
            RenderTarget::Texture { texture, .. } => (texture.width(), texture.height()),
        }
    }

    pub fn resize(&mut self, ctx: &GpuContext, width: u32, height: u32) {
        if let RenderTarget::Surface { surface, config } = self {
            config.width = width.max(1);
            config.height = height.max(1);
            surface.configure(&ctx.device, config);
        }
    }
}

/// Counters for benchmarks and the debug overlay.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuStats {
    /// Tiles rebuilt by the last frame's compositing, and passes it took.
    pub composited_tiles: u32,
    pub composite_passes: u32,
    /// Time the last surface frame waited to get a buffer from the display.
    pub acquire_ms: f32,
    pub undo_steps: u32,
    pub redo_steps: u32,
    /// Tiles held by undo history.
    pub history_tiles: u32,
    pub layer_tiles: u32,
    pub stroke_tiles: u32,
    pub gpu_bytes: u64,
    pub dabs_stamped: u64,
    pub frames: u64,
}

/// A canvas whose pixels live on the GPU.
pub struct GpuCanvas {
    width: u32,
    height: u32,
    background: Color,
    desk: Color,
    pixel_view: bool,
    pipelines: Pipelines,
    layer_pool: TilePool,
    stroke_pool: TilePool,
    layers: Vec<GpuLayer>,
    stroke: HashMap<TileCoord, Slot>,
    stroke_layer: Option<LayerId>,
    next_layer_id: LayerId,
    stroke_opacity: f32,
    /// Paper grain of the stroke in progress: strength and scale.
    stroke_grain: (f32, f32),
    /// The stroke in progress removes paint straight from the layer.
    erasing: bool,
    /// The stroke in progress drags paint around in the layer.
    smudging: bool,
    /// Where the last smudge dab was.
    smudge_prev: Option<[f32; 2]>,
    /// While cloning: how far from each dab, in whole pixels, its paint is
    /// copied from (dab minus source).
    clone_offset: Option<[i64; 2]>,
    /// Show the drawing repeated around itself, for seamless tiles.
    wrap: bool,
    transform: Option<TransformState>,
    /// An animation view: the frames shown instead of the visible layers.
    frames: Option<HashMap<LayerId, FrameShow>>,
    /// Layer groups by id.
    groups: HashMap<u32, GroupShow>,
    /// Scratch copy of the area under a smudge dab.
    smudge_window: Option<(wgpu::Texture, wgpu::TextureView)>,
    smudge_uniforms: GrowBuffer,
    /// Layer tiles as they were before the erase stroke touched them.
    erase_before: HashMap<TileCoord, Option<Slot>>,
    /// Stroke tiles drawn on by a preview, with a copy of each from before
    /// (`None` for tiles the preview made), so the preview can be taken off.
    preview: Vec<(TileCoord, Option<Slot>)>,
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    /// Undo steps ever pushed, for [`GpuCanvas::begin_batch`].
    pushed: u64,
    /// Old steps aren't dropped while a batch is being made.
    batching: bool,
    history_steps: usize,
    history_tile_budget: usize,
    /// Most bytes of layer and history tiles to keep; older undo steps go
    /// first when it is passed.
    memory_budget: u64,
    align: u64,
    dab_buf: GrowBuffer,
    tile_uniforms: GrowBuffer,
    merge_uniforms: GrowBuffer,
    draw_buf: GrowBuffer,
    view_uniform: wgpu::Buffer,
    view_bind_group: wgpu::BindGroup,
    stamp_bind_group: Option<((u64, u64, u64), wgpu::BindGroup)>,
    /// The picture tip of the stroke in progress as an R8 texture, or a
    /// 1 x 1 stand-in, and which tip it is.
    tip_view: wgpu::TextureView,
    tip: Option<Arc<mpaint_core::Tip>>,
    tip_generation: u64,
    /// Adjustment layers as last put together, and each one's table row.
    adjust_key: Vec<(LayerId, usize, u32, bool)>,
    adjust_index: HashMap<LayerId, u32>,
    /// The selection that limits painting, on the CPU and as an R8 texture
    /// the size of the canvas; `sel_view` is a 1 x 1 stand-in without one.
    selection: Option<Arc<Selection>>,
    sel_texture: Option<wgpu::Texture>,
    sel_view: wgpu::TextureView,
    sel_generation: u64,
    /// Paper grain for textured brushes.
    grain_view: wgpu::TextureView,
    display_page_groups: Vec<wgpu::BindGroup>,
    composite_pool: TilePool,
    composite: HashMap<TileCoord, Slot>,
    dirty: HashSet<TileCoord>,
    compositor: Compositor,
    stats: GpuStats,
}

impl GpuCanvas {
    pub fn new(
        ctx: &GpuContext,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<Self, GpuError> {
        let max =
            MAX_CANVAS_SIDE.min(ctx.device.limits().max_texture_dimension_2d.max(TILE_SIZE) * 8);
        if width == 0 || height == 0 || width > max || height > max {
            return Err(GpuError::CanvasSize(width, height, max));
        }
        let device = &ctx.device;
        let (gw, gh) = TileCoord::grid_size(width, height);
        let grid = gw * gh;
        let pipelines = Pipelines::new(device);
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(256);
        let view_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint view"),
            size: std::mem::size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mpaint view"),
            layout: &pipelines.view_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_uniform.as_entire_binding(),
            }],
        });
        let grain_view = grain_texture(ctx);
        let (_, sel_view) = mask_texture(ctx, 1, 1, &[255]);
        let mut canvas = Self {
            width,
            height,
            background: background.sanitized(),
            desk: Color::rgba(0.16, 0.16, 0.17, 1.0),
            pixel_view: false,
            layer_pool: TilePool::new("mpaint layer tiles", LAYER_FORMAT, grid * 64),
            stroke_pool: TilePool::new("mpaint stroke tiles", STROKE_FORMAT, grid),
            pipelines,
            layers: Vec::new(),
            stroke: HashMap::new(),
            stroke_layer: None,
            next_layer_id: 1,
            stroke_opacity: 1.0,
            stroke_grain: (0.0, 1.0),
            erasing: false,
            smudging: false,
            smudge_prev: None,
            clone_offset: None,
            wrap: false,
            transform: None,
            frames: None,
            groups: HashMap::new(),
            smudge_window: None,
            smudge_uniforms: GrowBuffer::new(
                device,
                "mpaint smudge uniforms",
                wgpu::BufferUsages::UNIFORM,
                align * 16,
            ),
            erase_before: HashMap::new(),
            preview: Vec::new(),
            undo: Vec::new(),
            pushed: 0,
            batching: false,
            redo: Vec::new(),
            history_steps: 100,
            // Enough for a few full-canvas changes, and never under 512
            // tiles (128 MB of RGBA8).
            history_tile_budget: (grid as usize * 4).max(512),
            memory_budget: u64::MAX,
            align,
            dab_buf: GrowBuffer::new(device, "mpaint dabs", wgpu::BufferUsages::VERTEX, 64 * 1024),
            tile_uniforms: GrowBuffer::new(
                device,
                "mpaint tile uniforms",
                wgpu::BufferUsages::UNIFORM,
                align * 16,
            ),
            merge_uniforms: GrowBuffer::new(
                device,
                "mpaint merge uniforms",
                wgpu::BufferUsages::UNIFORM,
                align * 16,
            ),
            draw_buf: GrowBuffer::new(
                device,
                "mpaint tile draws",
                wgpu::BufferUsages::VERTEX,
                64 * 1024,
            ),
            view_uniform,
            view_bind_group,
            stamp_bind_group: None,
            tip_view: mask_texture(ctx, 1, 1, &[255]).1,
            tip: None,
            tip_generation: 0,
            adjust_key: Vec::new(),
            adjust_index: HashMap::new(),
            selection: None,
            sel_texture: None,
            sel_view,
            sel_generation: 0,
            compositor: Compositor::new(device, align, &grain_view),
            grain_view,
            display_page_groups: Vec::new(),
            composite_pool: TilePool::new("mpaint composite tiles", LAYER_FORMAT, grid),
            composite: HashMap::new(),
            dirty: HashSet::new(),
            stats: GpuStats::default(),
        };
        // One page up front, so the display pass always has a texture to bind.
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint init"),
        });
        if let Some(slot) = canvas.layer_pool.alloc(device, &mut enc) {
            canvas.layer_pool.release(slot);
        }
        if let Some(slot) = canvas.composite_pool.alloc(device, &mut enc) {
            canvas.composite_pool.release(slot);
        }
        ctx.queue.submit([enc.finish()]);
        canvas.add_layer();
        Ok(canvas)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn background(&self) -> Color {
        self.background
    }

    pub fn set_desk_color(&mut self, c: Color) {
        self.desk = c.sanitized();
    }

    /// Shows every drawing pixel as a sharp square when zoomed in, for
    /// pixel art, rather than smoothing between them.
    pub fn set_pixel_view(&mut self, on: bool) {
        self.pixel_view = on;
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Layers bottom first.
    pub fn layers(&self) -> Vec<LayerInfo> {
        self.layers
            .iter()
            .map(|l| LayerInfo {
                id: l.id,
                props: l.props,
                tiles: l.tiles.len() as u32,
                has_data: l
                    .data
                    .as_ref()
                    .is_some_and(|d| mpaint_core::adjust::decode(d).is_none()),
                adjust: l
                    .data
                    .as_ref()
                    .is_some_and(|d| mpaint_core::adjust::decode(d).is_some()),
            })
            .collect()
    }

    pub fn index_of(&self, id: LayerId) -> Option<usize> {
        self.layers.iter().position(|l| l.id == id)
    }

    fn layer(&self, id: LayerId) -> Option<&GpuLayer> {
        self.layers.iter().find(|l| l.id == id)
    }

    fn layer_mut(&mut self, id: LayerId) -> Option<&mut GpuLayer> {
        self.layers.iter_mut().find(|l| l.id == id)
    }

    /// Adds an empty layer on top, not recorded in history, and returns its id.
    pub fn add_layer(&mut self) -> LayerId {
        let id = self.next_layer_id;
        self.next_layer_id += 1;
        self.layers.push(GpuLayer {
            id,
            tiles: HashMap::new(),
            props: LayerProps::default(),
            data: None,
        });
        id
    }

    /// Adds an empty layer with a caller-chosen id at `index` (clamped).
    /// Undoable. Fails if the id is taken or zero.
    pub fn insert_layer(&mut self, id: LayerId, index: usize) -> bool {
        if id == 0 || self.layer(id).is_some() || self.undo_redo_holds(id) {
            return false;
        }
        let index = index.min(self.layers.len());
        self.layers.insert(
            index,
            GpuLayer {
                id,
                tiles: HashMap::new(),
                props: LayerProps::default(),
                data: None,
            },
        );
        self.next_layer_id = self.next_layer_id.max(id + 1);
        self.push_history(HistoryEntry::Presence {
            index,
            id,
            stored: None,
        });
        true
    }

    /// Adds a copy of layer `source`, pixels and properties, with id `id`
    /// just above it. Undoable. Fails if the source is missing or the id is
    /// taken or zero.
    pub fn duplicate_layer(&mut self, ctx: &GpuContext, source: LayerId, id: LayerId) -> bool {
        self.cancel_stroke();
        let Some(index) = self.index_of(source) else {
            return false;
        };
        if !self.insert_layer(id, index + 1) {
            return false;
        }
        let props = self.layer(source).map(|l| l.props).unwrap_or_default();
        let data = self.layer_data(source);
        let coords: Vec<TileCoord> = self
            .layer(source)
            .map(|l| l.tiles.keys().copied().collect())
            .unwrap_or_default();
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut tiles = HashMap::new();
        for tc in coords {
            if let Some(copy) = self.snapshot_tile(&ctx.device, &mut enc, source, tc) {
                tiles.insert(tc, copy);
                self.dirty.insert(tc);
            }
        }
        ctx.queue.submit([enc.finish()]);
        if let Some(l) = self.layer_mut(id) {
            l.tiles = tiles;
            l.props = props;
            l.data = data;
        }
        true
    }

    /// Removes a layer. Undoable. The last layer can't be removed.
    pub fn remove_layer(&mut self, id: LayerId) -> bool {
        if self.layers.len() <= 1 {
            return false;
        }
        let Some(index) = self.index_of(id) else {
            return false;
        };
        if self.stroke_layer == Some(id) {
            self.cancel_stroke();
        }
        let mut entry = HistoryEntry::Presence {
            index,
            id,
            stored: None,
        };
        self.apply(&mut entry);
        self.push_history(entry);
        true
    }

    /// Moves a layer to `index` (clamped). Undoable.
    pub fn move_layer(&mut self, id: LayerId, index: usize) -> bool {
        let Some(from) = self.index_of(id) else {
            return false;
        };
        let to = index.min(self.layers.len() - 1);
        if from == to {
            return false;
        }
        let mut entry = HistoryEntry::Move { id, to };
        self.apply(&mut entry);
        self.push_history(entry);
        true
    }

    /// Changes opacity, visibility or blend mode. With `record`, the change
    /// is one undo step; leave it off while a slider is being dragged.
    pub fn set_layer_props(&mut self, id: LayerId, props: LayerProps, record: bool) -> bool {
        let props = props.sanitized();
        let Some(l) = self.layer_mut(id) else {
            return false;
        };
        if l.props == props {
            return false;
        }
        if record {
            let mut entry = HistoryEntry::Props { id, props };
            self.apply(&mut entry);
            self.push_history(entry);
        } else {
            l.props = props;
            self.mark_layer_dirty(id);
        }
        true
    }

    /// Records a props change made earlier without `record` (for example
    /// at the end of a slider drag): `before` is what to go back to.
    pub fn record_layer_props(&mut self, id: LayerId, before: LayerProps) {
        if self.layer(id).is_some_and(|l| l.props != before) {
            self.push_history(HistoryEntry::Props {
                id,
                props: before.sanitized(),
            });
        }
    }

    fn undo_redo_holds(&self, id: LayerId) -> bool {
        self.undo
            .iter()
            .chain(self.redo.iter())
            .any(|e| e.holds(id))
    }

    /// The data kept with a layer, if any.
    pub fn layer_data(&self, id: LayerId) -> Option<LayerData> {
        self.layer(id).and_then(|l| l.data.clone())
    }

    /// Replaces the data kept with a layer (`None` takes it away). With
    /// `record`, it is an undo step of its own. Returns false if there is no
    /// such layer.
    pub fn set_layer_data(&mut self, id: LayerId, data: Option<LayerData>, record: bool) -> bool {
        let Some(l) = self.layer_mut(id) else {
            return false;
        };
        let old = std::mem::replace(&mut l.data, data);
        if record {
            self.push_history(HistoryEntry::Data { id, data: old });
        }
        true
    }

    /// Makes the last `n` undo steps one step. Tile changes to the same
    /// layer next to each other are merged, keeping only the oldest version
    /// of each tile. Does nothing if there are fewer than 2 steps to join.
    pub fn join_history(&mut self, n: usize) {
        let n = n.min(self.undo.len());
        if n < 2 {
            return;
        }
        let start = self.undo.len() - n;
        let entries: Vec<HistoryEntry> = self.undo.drain(start..).collect();
        let mut out: Vec<HistoryEntry> = Vec::with_capacity(entries.len());
        let mut released = Vec::new();
        for e in entries {
            let e = match e {
                HistoryEntry::Group(list) => {
                    out.extend(list);
                    continue;
                }
                e => e,
            };
            if let (
                Some(HistoryEntry::Tiles {
                    layer: a,
                    tiles: older,
                }),
                HistoryEntry::Tiles { layer: b, .. },
            ) = (out.last_mut(), &e)
                && *a == *b
            {
                let mut have: HashSet<TileCoord> = older.iter().map(|(tc, _)| *tc).collect();
                let HistoryEntry::Tiles { tiles, .. } = e else {
                    continue;
                };
                for (tc, slot) in tiles {
                    if have.insert(tc) {
                        older.push((tc, slot));
                    } else {
                        // A version in between: the older entry keeps the
                        // one from before both.
                        released.extend(slot);
                    }
                }
                continue;
            }
            out.push(e);
        }
        for s in released {
            self.layer_pool.release(s);
        }
        if out.len() == 1 {
            self.undo.extend(out);
        } else {
            self.undo.push(HistoryEntry::Group(out));
        }
    }

    /// The number of undo steps kept now.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Empties a layer. Undoable: the tiles move into history.
    pub fn clear_layer(&mut self, layer: LayerId) {
        let Some(l) = self.layer_mut(layer) else {
            return;
        };
        if l.tiles.is_empty() {
            return;
        }
        let mut tiles: Vec<(TileCoord, Option<Slot>)> =
            l.tiles.drain().map(|(tc, slot)| (tc, Some(slot))).collect();
        tiles.sort_by_key(|(tc, _)| *tc);
        self.dirty.extend(tiles.iter().map(|(tc, _)| *tc));
        self.push_history(HistoryEntry::Tiles { layer, tiles });
    }

    pub fn stats(&self) -> GpuStats {
        GpuStats {
            undo_steps: self.undo.len() as u32,
            redo_steps: self.redo.len() as u32,
            history_tiles: self.history_tile_count() as u32,
            layer_tiles: self.layer_pool.used(),
            stroke_tiles: self.stroke_pool.used(),
            gpu_bytes: self.layer_pool.bytes() + self.stroke_pool.bytes(),
            ..self.stats
        }
    }

    fn canvas_rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width as f32, self.height as f32)
    }

    /// Starts a stroke on `layer`. A stroke already in progress is cancelled.
    pub fn begin_stroke(&mut self, layer: LayerId, opacity: f32) {
        self.cancel_stroke();
        if self.layer(layer).is_some() {
            self.stroke_layer = Some(layer);
            self.erasing = false;
            self.smudging = false;
            self.clone_offset = None;
            self.stroke_opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.stroke_grain = (0.0, 1.0);
            self.tip = None;
        }
    }

    /// Sets the paper grain for the stroke in progress: `strength` 0..=1
    /// and `scale` pixels per grain texel. Grain shows on the live stroke
    /// and is kept when it merges; see `mpaint_core::grain`.
    pub fn set_stroke_grain(&mut self, strength: f32, scale: f32) {
        let fix =
            |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.stroke_grain = (fix(strength, 0.0, 1.0, 0.0), fix(scale, 0.5, 16.0, 1.0));
        self.dirty.extend(self.stroke.keys().copied());
    }

    /// Sets a picture tip for the stroke in progress, or `None` for round.
    /// Strokes start round; set it after `begin_stroke` or `begin_erase`.
    pub fn set_stroke_tip(&mut self, ctx: &GpuContext, tip: Option<Arc<mpaint_core::Tip>>) {
        let same = match (&self.tip, &tip) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        };
        if same {
            return;
        }
        let max = ctx.device.limits().max_texture_dimension_2d;
        let tip = tip.filter(|t| t.width <= max && t.height <= max);
        self.tip_view = match &tip {
            Some(t) => mask_texture(ctx, t.width, t.height, &t.alpha).1,
            None => mask_texture(ctx, 1, 1, &[255]).1,
        };
        self.tip = tip;
        self.tip_generation += 1;
    }

    /// Starts an eraser stroke on `layer`: dabs remove paint straight from
    /// the layer as they land.
    pub fn begin_erase(&mut self, layer: LayerId) {
        self.cancel_stroke();
        if self.layer(layer).is_some() {
            self.stroke_layer = Some(layer);
            self.erasing = true;
            self.stroke_opacity = 1.0;
            self.stroke_grain = (0.0, 1.0);
            self.tip = None;
        }
    }

    /// Starts a smudge stroke on `layer`: each dab drags the paint under it
    /// along the stroke, mixing by its coverage times its alpha (the brush's
    /// flow and pressure). Works straight on the layer; undoable.
    pub fn begin_smudge(&mut self, layer: LayerId) {
        self.cancel_stroke();
        if self.layer(layer).is_some() {
            self.stroke_layer = Some(layer);
            self.erasing = false;
            self.smudging = true;
            self.smudge_prev = None;
            self.stroke_opacity = 1.0;
            self.stroke_grain = (0.0, 1.0);
            self.tip = None;
        }
    }

    /// Starts a clone stroke on `layer`: each dab copies the layer's paint
    /// from `offset` pixels away (rounded to whole pixels), mixing by its
    /// coverage times its alpha. Works straight on the layer; undoable.
    pub fn begin_clone(&mut self, layer: LayerId, offset: [f32; 2]) {
        self.begin_smudge(layer);
        if self.smudging && offset.iter().all(|v| v.is_finite()) {
            self.clone_offset = Some([offset[0].round() as i64, offset[1].round() as i64]);
        } else {
            self.cancel_stroke();
        }
    }

    /// Shows the drawing repeated on every side, so the edges of a tile can
    /// be checked and painted across.
    pub fn set_wrap(&mut self, on: bool) {
        self.wrap = on;
    }

    pub fn is_stroking(&self) -> bool {
        self.stroke_layer.is_some()
    }

    /// Drops the stroke in progress without merging it. An eraser stroke
    /// puts back what it removed.
    pub fn cancel_stroke(&mut self) {
        for (_, backup) in self.preview.drain(..) {
            if let Some(b) = backup {
                self.stroke_pool.release(b);
            }
        }
        self.dirty.extend(self.stroke.keys().copied());
        self.dirty.extend(self.erase_before.keys().copied());
        for (_, slot) in self.stroke.drain() {
            self.stroke_pool.release(slot);
        }
        if let Some(layer) = self.stroke_layer.take()
            && !self.erase_before.is_empty()
        {
            let tiles: Vec<_> = self.erase_before.drain().collect();
            let mut entry = HistoryEntry::Tiles { layer, tiles };
            self.apply(&mut entry);
            self.release_entry(entry);
        }
        self.erase_before.clear();
        self.erasing = false;
        self.smudging = false;
        self.clone_offset = None;
    }

    /// Stamps dabs into the stroke buffer. Returns how many tiles were touched.
    pub fn stamp(&mut self, ctx: &GpuContext, dabs: &[Dab]) -> usize {
        self.clear_preview(ctx);
        let n = self.stamp_dabs(ctx, dabs);
        self.stats.dabs_stamped += dabs.len() as u64;
        n
    }

    /// Shows `dabs` on the stroke in progress until the next change to it
    /// or [`GpuCanvas::clear_preview`]: for drawing a guess of where the pen
    /// is going. Only for a painting stroke; the eraser and smudge change the
    /// layer itself, so they get no preview. Returns how many tiles it drew on.
    pub fn stamp_preview(&mut self, ctx: &GpuContext, dabs: &[Dab]) -> usize {
        self.clear_preview(ctx);
        if self.stroke_layer.is_none() || self.erasing || self.smudging || dabs.is_empty() {
            return 0;
        }
        let canvas = self.canvas_rect();
        let mut touched: Vec<TileCoord> = dabs
            .iter()
            .flat_map(|d| TileCoord::covering(&d.bounds().intersect(&canvas)))
            .collect();
        touched.sort();
        touched.dedup();
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint preview keep"),
        });
        for tc in touched {
            let backup = match self.stroke.get(&tc).copied() {
                Some(src) => match self.stroke_pool.alloc(device, &mut enc) {
                    Some(dst) => {
                        Self::copy_slot(&self.stroke_pool, &mut enc, src, dst);
                        Some(dst)
                    }
                    // No room to keep a copy: leave this tile out.
                    None => continue,
                },
                None => None,
            };
            self.preview.push((tc, backup));
        }
        ctx.queue.submit([enc.finish()]);
        // Only stamp where the preview can be taken off again.
        let allowed: HashSet<TileCoord> = self.preview.iter().map(|(tc, _)| *tc).collect();
        let kept: Vec<Dab> = dabs
            .iter()
            .filter(|d| {
                TileCoord::covering(&d.bounds().intersect(&canvas)).all(|tc| allowed.contains(&tc))
            })
            .copied()
            .collect();
        self.stamp_dabs(ctx, &kept)
    }

    /// Takes the preview off the stroke, if one is shown.
    pub fn clear_preview(&mut self, ctx: &GpuContext) {
        if self.preview.is_empty() {
            return;
        }
        let mut enc = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mpaint preview off"),
            });
        for (tc, backup) in std::mem::take(&mut self.preview) {
            self.dirty.insert(tc);
            match backup {
                Some(b) => {
                    if let Some(dst) = self.stroke.get(&tc).copied() {
                        Self::copy_slot(&self.stroke_pool, &mut enc, b, dst);
                    }
                    self.stroke_pool.release(b);
                }
                None => {
                    if let Some(slot) = self.stroke.remove(&tc) {
                        self.stroke_pool.release(slot);
                    }
                }
            }
        }
        ctx.queue.submit([enc.finish()]);
    }

    /// Whether a preview is on the stroke.
    pub fn has_preview(&self) -> bool {
        !self.preview.is_empty()
    }

    fn copy_slot(pool: &TilePool, enc: &mut wgpu::CommandEncoder, src: Slot, dst: Slot) {
        let (Some(sp), Some(dp)) = (pool.page(src.page), pool.page(dst.page)) else {
            return;
        };
        enc.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &sp.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: src.layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &dp.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: dst.layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: TILE_SIZE,
                height: TILE_SIZE,
                depth_or_array_layers: 1,
            },
        );
    }

    fn stamp_dabs(&mut self, ctx: &GpuContext, dabs: &[Dab]) -> usize {
        if self.stroke_layer.is_none() || dabs.is_empty() {
            return 0;
        }
        if self.smudging {
            return self.smudge(ctx, dabs);
        }
        let canvas = self.canvas_rect();
        let mut per_tile: BTreeMap<TileCoord, Vec<Dab>> = BTreeMap::new();
        for d in dabs {
            let b = d.bounds().intersect(&canvas);
            for tc in TileCoord::covering(&b) {
                per_tile.entry(tc).or_default().push(*d);
            }
        }
        if per_tile.is_empty() {
            return 0;
        }
        self.dirty.extend(per_tile.keys().copied());
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint stamp"),
        });
        let mut dab_bytes: Vec<u8> = Vec::new();
        let mut uniforms: Vec<u8> = Vec::new();
        let mut jobs: Vec<(Slot, u32, std::ops::Range<u32>)> = Vec::new();
        let layer_id = self.stroke_layer.unwrap_or(0);
        for (tc, list) in &per_tile {
            let slot = if self.erasing {
                // Keep the tile as it was before this stroke, once.
                if !self.erase_before.contains_key(tc) {
                    let before = self.snapshot_tile(device, &mut enc, layer_id, *tc);
                    self.erase_before.insert(*tc, before);
                }
                match self.layer(layer_id).and_then(|l| l.tiles.get(tc)) {
                    Some(s) => *s,
                    // Nothing painted here, nothing to erase.
                    None => continue,
                }
            } else {
                match self.stroke.get(tc) {
                    Some(s) => *s,
                    None => match self.stroke_pool.alloc(device, &mut enc) {
                        Some(s) => {
                            self.stroke.insert(*tc, s);
                            s
                        }
                        None => {
                            log::warn!("mpaint-gpu: stroke tile pool full");
                            continue;
                        }
                    },
                }
            };
            let start = (dab_bytes.len() / std::mem::size_of::<Dab>()) as u32;
            dab_bytes.extend_from_slice(bytemuck::cast_slice(list));
            let end = start + list.len() as u32;
            let offset = uniforms.len() as u32;
            let (ox, oy) = tc.origin();
            let u = TileUniform {
                origin: [ox as f32, oy as f32],
                mask: [self.mask_on(), if self.tip.is_some() { 1.0 } else { 0.0 }],
            };
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            jobs.push((slot, offset, start..end));
        }
        self.dab_buf.write(ctx, &dab_bytes);
        self.tile_uniforms.write(ctx, &uniforms);
        let generation = (
            self.tile_uniforms.generation,
            self.sel_generation,
            self.tip_generation,
        );
        if self
            .stamp_bind_group
            .as_ref()
            .is_none_or(|(g, _)| *g != generation)
        {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint stamp"),
                layout: &self.pipelines.stamp_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.tile_uniforms.buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(std::mem::size_of::<TileUniform>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.sel_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.tip_view),
                    },
                ],
            });
            self.stamp_bind_group = Some((generation, bg));
        }
        let Some((_, stamp_bg)) = &self.stamp_bind_group else {
            return 0;
        };
        let (pool, pipeline) = if self.erasing {
            (&self.layer_pool, &self.pipelines.erase)
        } else {
            (&self.stroke_pool, &self.pipelines.stamp)
        };
        for (slot, offset, range) in &jobs {
            let Some(view) = pool.view(*slot) else {
                continue;
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint stamp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, stamp_bg, &[*offset]);
            pass.set_vertex_buffer(0, self.dab_buf.buffer.slice(..));
            pass.draw(0..4, range.clone());
        }
        ctx.queue.submit([enc.finish()]);
        jobs.len()
    }

    fn refresh_page_groups(&mut self, device: &wgpu::Device) {
        let make = |pool: &TilePool,
                    groups: &mut Vec<wgpu::BindGroup>,
                    layout: &wgpu::BindGroupLayout,
                    sampler: &wgpu::Sampler| {
            while groups.len() < pool.pages().len() {
                let Some(page) = pool.page(groups.len() as u32) else {
                    break;
                };
                groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mpaint page"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&page.array_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                }));
            }
        };
        make(
            &self.composite_pool,
            &mut self.display_page_groups,
            &self.pipelines.page_bgl,
            &self.pipelines.sampler,
        );
    }

    /// Merges the stroke into its layer and returns the tiles it changed.
    pub fn end_stroke(&mut self, ctx: &GpuContext) -> Vec<TileCoord> {
        self.clear_preview(ctx);
        let Some(layer_id) = self.stroke_layer.take() else {
            return Vec::new();
        };
        if self.erasing || self.smudging {
            self.erasing = false;
            self.smudging = false;
            self.clone_offset = None;
            let mut tiles: Vec<(TileCoord, Option<Slot>)> = self.erase_before.drain().collect();
            tiles.sort_by_key(|(tc, _)| *tc);
            let touched: Vec<TileCoord> = tiles.iter().map(|(tc, _)| *tc).collect();
            self.dirty.extend(touched.iter().copied());
            if !tiles.is_empty() {
                self.push_history(HistoryEntry::Tiles {
                    layer: layer_id,
                    tiles,
                });
            }
            return touched;
        }
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint merge"),
        });
        let mut stroke: Vec<(TileCoord, Slot)> = self.stroke.drain().collect();
        stroke.sort_by_key(|(tc, _)| *tc);
        let mut uniforms: Vec<u8> = Vec::new();
        let mut jobs: Vec<(Slot, Slot, u32)> = Vec::new();
        let mut touched = Vec::new();
        let mut before_tiles: Vec<(TileCoord, Option<Slot>)> = Vec::new();
        let locked = self
            .layers
            .iter()
            .find(|l| l.id == layer_id)
            .is_some_and(|l| l.props.alpha_locked);
        for (tc, src) in &stroke {
            // An alpha-locked layer has nothing to paint where it is empty.
            if locked
                && !self
                    .layers
                    .iter()
                    .any(|l| l.id == layer_id && l.tiles.contains_key(tc))
            {
                continue;
            }
            let before = self.snapshot_tile(device, &mut enc, layer_id, *tc);
            before_tiles.push((*tc, before));
            let Some(layer) = self.layers.iter_mut().find(|l| l.id == layer_id) else {
                break;
            };
            let dst = match layer.tiles.get(tc) {
                Some(s) => *s,
                None => match self.layer_pool.alloc(device, &mut enc) {
                    Some(s) => {
                        layer.tiles.insert(*tc, s);
                        s
                    }
                    None => {
                        log::warn!("mpaint-gpu: layer tile pool full");
                        continue;
                    }
                },
            };
            let offset = uniforms.len() as u32;
            let (ox, oy) = tc.origin();
            let u = MergeUniform {
                layer: [src.layer, ox as u32, oy as u32, 0],
                opacity: [
                    self.stroke_opacity,
                    self.stroke_grain.0,
                    self.stroke_grain.1,
                    0.0,
                ],
            };
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            jobs.push((*src, dst, offset));
            touched.push(*tc);
        }
        self.merge_uniforms.write(ctx, &uniforms);
        let mut page_groups: HashMap<u32, wgpu::BindGroup> = HashMap::new();
        for (src, dst, offset) in &jobs {
            let Some(page) = self.stroke_pool.page(src.page) else {
                continue;
            };
            let bg = page_groups.entry(src.page).or_insert_with(|| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mpaint merge"),
                    layout: &self.pipelines.merge_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&page.array_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &self.merge_uniforms.buffer,
                                offset: 0,
                                size: wgpu::BufferSize::new(
                                    std::mem::size_of::<MergeUniform>() as u64
                                ),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&self.grain_view),
                        },
                    ],
                })
            });
            let Some(view) = self.layer_pool.view(*dst) else {
                continue;
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint merge"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(if locked {
                &self.pipelines.merge_atop
            } else {
                &self.pipelines.merge
            });
            pass.set_bind_group(0, &*bg, &[*offset]);
            pass.draw(0..3, 0..1);
        }
        ctx.queue.submit([enc.finish()]);
        for (_, slot) in stroke {
            self.stroke_pool.release(slot);
        }
        self.dirty.extend(touched.iter().copied());
        if !before_tiles.is_empty() {
            self.push_history(HistoryEntry::Tiles {
                layer: layer_id,
                tiles: before_tiles,
            });
        }
        touched
    }

    /// Smudges dab by dab: each dab is drawn on its own from a fresh copy of
    /// the area under it, because it must see what the dab before it did.
    fn smudge(&mut self, ctx: &GpuContext, dabs: &[Dab]) -> usize {
        let device = &ctx.device;
        let layer_id = self.stroke_layer.unwrap_or(0);
        let mask_on = self.mask_on();
        let canvas = self.canvas_rect();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint smudge"),
        });
        if self.smudge_window.is_none() {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("mpaint smudge window"),
                size: wgpu::Extent3d {
                    width: SMUDGE_WINDOW,
                    height: SMUDGE_WINDOW,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: LAYER_FORMAT,
                usage: wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&Default::default());
            self.smudge_window = Some((texture, view));
        }
        // Plan every dab first: (dab index, window rect, tiles to draw).
        /// x, y, width, height inside a tile.
        type Scissor = (u32, u32, u32, u32);
        /// An area of the layer (canvas pixels) and where its top-left
        /// corner goes in the window.
        type Copy = ((i64, i64, i64, i64), (i64, i64));
        struct Step {
            dab: u32,
            /// The window's size.
            size: (i64, i64),
            copies: Vec<Copy>,
            /// Clear the window first: some of it gets no paint.
            clear: bool,
            /// Each tile drawn, its uniform, and the dab's area in it.
            tiles: Vec<(Slot, u32, Scissor)>,
        }
        let clone = self.clone_offset;
        let half = i64::from(SMUDGE_WINDOW / 2);
        let mut steps: Vec<Step> = Vec::new();
        let mut uniforms: Vec<u8> = Vec::new();
        for (i, d) in dabs.iter().enumerate() {
            let b = d.bounds().intersect(&canvas);
            let pad = 2.0;
            // Cloning: the window holds the dab's area on the left and the
            // area it copies from on the right, `half` pixels over, so the
            // shader's "behind" is always (-half, 0).
            if let Some([ox, oy]) = clone {
                if b.is_empty() {
                    continue;
                }
                let wx0 = (b.min.x - pad).floor().max(0.0) as i64;
                let wy0 = (b.min.y - pad).floor().max(0.0) as i64;
                let wx1 = (b.max.x + pad).ceil().min(canvas.max.x) as i64;
                let wy1 = (b.max.y + pad).ceil().min(canvas.max.y) as i64;
                if wx1 <= wx0 || wy1 <= wy0 {
                    continue;
                }
                if wx1 - wx0 > half || wy1 - wy0 > i64::from(SMUDGE_WINDOW) {
                    log::warn!("mpaint-gpu: clone dab too large, skipped");
                    continue;
                }
                let (cw, ch) = (canvas.max.x as i64, canvas.max.y as i64);
                let (sx0, sy0, sx1, sy1) = (wx0 - ox, wy0 - oy, wx1 - ox, wy1 - oy);
                let (cx0, cy0) = (sx0.clamp(0, cw), sy0.clamp(0, ch));
                let (cx1, cy1) = (sx1.clamp(0, cw), sy1.clamp(0, ch));
                let mut copies: Vec<Copy> = vec![((wx0, wy0, wx1, wy1), (0, 0))];
                if cx1 > cx0 && cy1 > cy0 {
                    copies.push(((cx0, cy0, cx1, cy1), (half + cx0 - sx0, cy0 - sy0)));
                }
                let tiles = self.smudge_tiles(
                    device,
                    &mut enc,
                    layer_id,
                    &b,
                    &mut uniforms,
                    SmudgeUniform {
                        origins: [0.0, 0.0, wx0 as f32, wy0 as f32],
                        delta_size: [
                            -(half as f32),
                            0.0,
                            (half + wx1 - wx0) as f32,
                            (wy1 - wy0) as f32,
                        ],
                        mask: [mask_on, 0.0, 0.0, 0.0],
                    },
                );
                steps.push(Step {
                    dab: i as u32,
                    size: (half + wx1 - wx0, wy1 - wy0),
                    copies,
                    clear: true,
                    tiles,
                });
                continue;
            }
            let prev = self.smudge_prev.replace([d.x, d.y]);
            let Some(prev) = prev else { continue };
            let delta = [d.x - prev[0], d.y - prev[1]];
            if delta[0].abs() < 1e-3 && delta[1].abs() < 1e-3 {
                continue;
            }
            if b.is_empty() {
                continue;
            }
            // The window holds the dab and the area it pulls from, plus a
            // pixel for the bilinear taps, cut to the canvas.
            let wx0 = (b.min.x.min(b.min.x - delta[0]) - pad).floor().max(0.0) as i64;
            let wy0 = (b.min.y.min(b.min.y - delta[1]) - pad).floor().max(0.0) as i64;
            let wx1 = (b.max.x.max(b.max.x - delta[0]) + pad)
                .ceil()
                .min(canvas.max.x) as i64;
            let wy1 = (b.max.y.max(b.max.y - delta[1]) + pad)
                .ceil()
                .min(canvas.max.y) as i64;
            if wx1 <= wx0 || wy1 <= wy0 {
                continue;
            }
            if wx1 - wx0 > i64::from(SMUDGE_WINDOW) || wy1 - wy0 > i64::from(SMUDGE_WINDOW) {
                log::warn!("mpaint-gpu: smudge dab too large, skipped");
                continue;
            }
            let tiles = self.smudge_tiles(
                device,
                &mut enc,
                layer_id,
                &b,
                &mut uniforms,
                SmudgeUniform {
                    origins: [0.0, 0.0, wx0 as f32, wy0 as f32],
                    delta_size: [delta[0], delta[1], (wx1 - wx0) as f32, (wy1 - wy0) as f32],
                    mask: [mask_on, 0.0, 0.0, 0.0],
                },
            );
            let window = (wx0, wy0, wx1, wy1);
            let rect = Rect::new(wx0 as f32, wy0 as f32, wx1 as f32, wy1 as f32);
            let layer = self.layers.iter().find(|l| l.id == layer_id);
            let clear = !TileCoord::covering(&rect)
                .all(|tc| layer.is_some_and(|l| l.tiles.contains_key(&tc)));
            steps.push(Step {
                dab: i as u32,
                size: (wx1 - wx0, wy1 - wy0),
                copies: vec![(window, (0, 0))],
                clear,
                tiles,
            });
        }
        if steps.is_empty() {
            ctx.queue.submit([enc.finish()]);
            return 0;
        }
        self.dab_buf.write(ctx, bytemuck::cast_slice(dabs));
        self.smudge_uniforms.write(ctx, &uniforms);
        let Some((window_tex, window_view)) = &self.smudge_window else {
            return 0;
        };
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mpaint smudge"),
            layout: &self.pipelines.smudge_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.smudge_uniforms.buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<SmudgeUniform>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(window_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.sel_view),
                },
            ],
        });
        let layer = self.layers.iter().find(|l| l.id == layer_id);
        let mut touched = 0;
        for step in &steps {
            let _ = step.size;
            // Copy the areas into the window; clear it first if some of it
            // gets no paint.
            if step.clear {
                let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mpaint smudge clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: window_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            for &((wx0, wy0, wx1, wy1), (dx, dy)) in &step.copies {
                let wrect = Rect::new(wx0 as f32, wy0 as f32, wx1 as f32, wy1 as f32);
                for tc in TileCoord::covering(&wrect) {
                    let Some(slot) = layer.and_then(|l| l.tiles.get(&tc)).copied() else {
                        continue;
                    };
                    let Some(page) = self.layer_pool.page(slot.page) else {
                        continue;
                    };
                    let (ox, oy) = tc.origin();
                    let s = i64::from(TILE_SIZE);
                    let x0 = wx0.max(ox);
                    let y0 = wy0.max(oy);
                    let x1 = wx1.min(ox + s);
                    let y1 = wy1.min(oy + s);
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    enc.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &page.texture,
                            mip_level: 0,
                            origin: wgpu::Origin3d {
                                x: (x0 - ox) as u32,
                                y: (y0 - oy) as u32,
                                z: slot.layer,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: window_tex,
                            mip_level: 0,
                            origin: wgpu::Origin3d {
                                x: (x0 - wx0 + dx) as u32,
                                y: (y0 - wy0 + dy) as u32,
                                z: 0,
                            },
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width: (x1 - x0) as u32,
                            height: (y1 - y0) as u32,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
            for (slot, offset, (sx, sy, sw, sh)) in &step.tiles {
                let Some(view) = self.layer_pool.view(*slot) else {
                    continue;
                };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mpaint smudge"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipelines.smudge);
                pass.set_scissor_rect(*sx, *sy, *sw, *sh);
                pass.set_bind_group(0, &bg, &[*offset]);
                pass.set_vertex_buffer(0, self.dab_buf.buffer.slice(..));
                pass.draw(0..4, step.dab..step.dab + 1);
                touched += 1;
            }
        }
        ctx.queue.submit([enc.finish()]);
        touched
    }

    /// Gets ready to draw a smudge or clone dab over `b`: keeps each layer
    /// tile as it was for undo, makes missing ones, and adds a uniform per
    /// tile (from `base`, with the tile's origin) to `uniforms`.
    fn smudge_tiles(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        layer_id: LayerId,
        b: &Rect,
        uniforms: &mut Vec<u8>,
        base: SmudgeUniform,
    ) -> Vec<SmudgeTile> {
        let mut tiles = Vec::new();
        for tc in TileCoord::covering(b) {
            if !self.erase_before.contains_key(&tc) {
                let before = self.snapshot_tile(device, enc, layer_id, tc);
                self.erase_before.insert(tc, before);
            }
            let existing = self.layer(layer_id).and_then(|l| l.tiles.get(&tc)).copied();
            let slot = match existing {
                Some(s) => s,
                None => match self.layer_pool.alloc(device, enc) {
                    Some(s) => {
                        if let Some(l) = self.layers.iter_mut().find(|l| l.id == layer_id) {
                            l.tiles.insert(tc, s);
                        }
                        s
                    }
                    None => {
                        log::warn!("mpaint-gpu: layer tile pool full");
                        continue;
                    }
                },
            };
            self.dirty.insert(tc);
            let (ox, oy) = tc.origin();
            let offset = uniforms.len() as u32;
            let mut u = base;
            u.origins[0] = ox as f32;
            u.origins[1] = oy as f32;
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            // Only the dab's pixels in this tile are drawn.
            let ts = i64::from(TILE_SIZE);
            let sx0 = (b.min.x.floor() as i64 - ox).clamp(0, ts);
            let sy0 = (b.min.y.floor() as i64 - oy).clamp(0, ts);
            let sx1 = (b.max.x.ceil() as i64 - ox).clamp(0, ts);
            let sy1 = (b.max.y.ceil() as i64 - oy).clamp(0, ts);
            if sx1 <= sx0 || sy1 <= sy0 {
                continue;
            }
            let scissor = (
                sx0 as u32,
                sy0 as u32,
                (sx1 - sx0) as u32,
                (sy1 - sy0) as u32,
            );
            tiles.push((slot, offset, scissor));
        }
        tiles
    }

    /// Copies a layer tile into a new slot, for history. `None` when the
    /// layer has no tile there.
    fn snapshot_tile(
        &mut self,
        device: &wgpu::Device,
        enc: &mut wgpu::CommandEncoder,
        layer: LayerId,
        tc: TileCoord,
    ) -> Option<Slot> {
        let src = *self.layer(layer)?.tiles.get(&tc)?;
        let dst = self.layer_pool.alloc(device, enc)?;
        let (Some(sp), Some(dp)) = (
            self.layer_pool.page(src.page),
            self.layer_pool.page(dst.page),
        ) else {
            self.layer_pool.release(dst);
            return None;
        };
        enc.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &sp.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: src.layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &dp.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: dst.layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: TILE_SIZE,
                height: TILE_SIZE,
                depth_or_array_layers: 1,
            },
        );
        Some(dst)
    }

    /// Applies an entry and turns it into its inverse.
    fn apply(&mut self, entry: &mut HistoryEntry) {
        if let HistoryEntry::Group(list) = entry {
            for e in list.iter_mut().rev() {
                self.apply(e);
            }
            list.reverse();
            return;
        }
        match entry {
            HistoryEntry::Tiles { tiles, .. } => self.dirty.extend(tiles.iter().map(|(tc, _)| *tc)),
            HistoryEntry::Presence { id, stored, .. } => match stored {
                Some(l) => self.dirty.extend(l.tiles.keys().copied()),
                None => self.mark_layer_dirty(*id),
            },
            HistoryEntry::Move { id, .. } | HistoryEntry::Props { id, .. } => {
                self.mark_layer_dirty(*id)
            }
            HistoryEntry::Data { .. } | HistoryEntry::Group(_) => {}
        }
        match entry {
            HistoryEntry::Tiles { layer, tiles } => {
                let Some(l) = self.layers.iter_mut().find(|l| l.id == *layer) else {
                    return;
                };
                for (tc, other) in tiles.iter_mut() {
                    let current = l.tiles.remove(tc);
                    if let Some(o) = other.take() {
                        l.tiles.insert(*tc, o);
                    }
                    *other = current;
                }
            }
            HistoryEntry::Presence { index, id, stored } => match stored.take() {
                Some(layer) => {
                    let at = (*index).min(self.layers.len());
                    self.layers.insert(at, layer);
                    *index = at;
                }
                None => {
                    if let Some(i) = self.layers.iter().position(|l| l.id == *id) {
                        *index = i;
                        *stored = Some(self.layers.remove(i));
                    }
                }
            },
            HistoryEntry::Move { id, to } => {
                if let Some(from) = self.layers.iter().position(|l| l.id == *id) {
                    let layer = self.layers.remove(from);
                    let at = (*to).min(self.layers.len());
                    self.layers.insert(at, layer);
                    *to = from;
                }
            }
            HistoryEntry::Props { id, props } => {
                if let Some(l) = self.layers.iter_mut().find(|l| l.id == *id) {
                    std::mem::swap(&mut l.props, props);
                }
            }
            HistoryEntry::Data { id, data } => {
                if let Some(l) = self.layers.iter_mut().find(|l| l.id == *id) {
                    std::mem::swap(&mut l.data, data);
                }
            }
            HistoryEntry::Group(_) => {}
        }
    }

    fn release_entry(&mut self, entry: HistoryEntry) {
        match entry {
            HistoryEntry::Tiles { tiles, .. } => {
                for (_, slot) in tiles {
                    if let Some(s) = slot {
                        self.layer_pool.release(s);
                    }
                }
            }
            HistoryEntry::Presence {
                stored: Some(layer),
                ..
            } => {
                for (_, s) in layer.tiles {
                    self.layer_pool.release(s);
                }
            }
            HistoryEntry::Group(list) => {
                for e in list {
                    self.release_entry(e);
                }
            }
            HistoryEntry::Presence { stored: None, .. }
            | HistoryEntry::Move { .. }
            | HistoryEntry::Props { .. }
            | HistoryEntry::Data { .. } => {}
        }
    }

    fn history_tile_count(&self) -> usize {
        self.undo
            .iter()
            .chain(self.redo.iter())
            .map(HistoryEntry::tile_count)
            .sum()
    }

    fn push_history(&mut self, entry: HistoryEntry) {
        let redo = std::mem::take(&mut self.redo);
        for e in redo {
            self.release_entry(e);
        }
        self.undo.push(entry);
        self.pushed += 1;
        if !self.batching {
            self.trim_history();
        }
    }

    /// Starts gathering the changes that follow into one undo step; pass
    /// the mark it returns to [`GpuCanvas::end_batch`]. Old steps are kept
    /// until then, so none of the batch is lost.
    pub fn begin_batch(&mut self) -> u64 {
        self.batching = true;
        self.pushed
    }

    /// Makes every step pushed since `mark` one step.
    pub fn end_batch(&mut self, mark: u64) {
        let n = self.pushed.saturating_sub(mark) as usize;
        self.join_history(n);
        self.batching = false;
        self.trim_history();
    }

    /// Whether any undo step was pushed since `mark`.
    pub fn pushed_since(&self, mark: u64) -> bool {
        self.pushed > mark
    }

    /// The layer being moved, scaled or turned, how, and whether only a
    /// selected part of it was lifted.
    pub fn transform_state(&self) -> Option<(LayerId, ViewTransform, bool)> {
        self.transform
            .as_ref()
            .map(|t| (t.layer, t.forward, t.lifted.is_some()))
    }

    fn trim_history(&mut self) {
        while self.undo.len() > self.history_steps
            || (self.undo.len() > 1
                && (self.history_tile_count() > self.history_tile_budget
                    || self.layer_pool.used_bytes() > self.memory_budget))
        {
            let old = self.undo.remove(0);
            self.release_entry(old);
        }
    }

    /// Caps the memory that layers and undo history may take. When the
    /// drawing passes it, the oldest undo steps are dropped (the last one is
    /// always kept); [`GpuCanvas::memory_used`] then shows whether the
    /// drawing itself is near the cap, so an app can warn before painting
    /// stops finding room.
    pub fn set_memory_budget(&mut self, bytes: u64) {
        self.memory_budget = bytes.max(16 << 20);
        self.trim_history();
    }

    /// Bytes held by layers, undo history and the stroke in progress, and
    /// the budget.
    pub fn memory_used(&self) -> (u64, u64) {
        (
            self.layer_pool.used_bytes() + self.stroke_pool.used_bytes(),
            self.memory_budget,
        )
    }

    /// Sets how many steps undo keeps, at most.
    pub fn set_history_limit(&mut self, steps: usize) {
        self.history_steps = steps.max(1);
        while self.undo.len() > self.history_steps {
            let old = self.undo.remove(0);
            self.release_entry(old);
        }
    }

    /// Undoes the last change. A stroke in progress is cancelled first.
    pub fn undo(&mut self) -> bool {
        self.cancel_stroke();
        let Some(mut e) = self.undo.pop() else {
            return false;
        };
        self.apply(&mut e);
        self.redo.push(e);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.cancel_stroke();
        let Some(mut e) = self.redo.pop() else {
            return false;
        };
        self.apply(&mut e);
        self.undo.push(e);
        true
    }

    fn mark_layer_dirty(&mut self, id: LayerId) {
        if let Some(l) = self.layers.iter().find(|l| l.id == id) {
            self.dirty.extend(l.tiles.keys().copied());
        }
    }

    /// Shows only these layers, each with an opacity and an onion-skin tint,
    /// instead of every visible layer (an animation's frames). Changes what
    /// is shown, not the layers; `None` shows the layers as they are.
    pub fn set_frames(&mut self, frames: Option<HashMap<LayerId, FrameShow>>) {
        if self.frames != frames {
            self.frames = frames;
            self.invalidate();
        }
    }

    /// Sets how each layer group is shown. Layers in a group that isn't
    /// listed show as if not grouped.
    pub fn set_groups(&mut self, groups: HashMap<u32, GroupShow>) {
        if self.groups != groups {
            self.groups = groups;
            self.invalidate();
        }
    }

    /// Whether a layer shows, and its opacity, with its group's settings.
    fn shown_with_group(&self, props: &LayerProps) -> (bool, f32) {
        match (props.group, self.groups.get(&props.group)) {
            (0, _) | (_, None) => (props.visible, props.opacity),
            (_, Some(g)) => (
                props.visible && g.visible,
                props.opacity * g.opacity.clamp(0.0, 1.0),
            ),
        }
    }

    /// Marks every tile of the canvas for recompositing.
    pub fn invalidate(&mut self) {
        let (gw, gh) = TileCoord::grid_size(self.width, self.height);
        for y in 0..gh as i32 {
            for x in 0..gw as i32 {
                self.dirty.insert(TileCoord::new(x, y));
            }
        }
    }

    /// The adjustment layers that show, in order, as (layer, data, opacity
    /// and order) keys; when these change, every tile is put together
    /// again with fresh look-up tables.
    fn refresh_adjustments(&mut self, ctx: &GpuContext) {
        let key: Vec<(LayerId, usize, u32, bool)> = self
            .layers
            .iter()
            .filter_map(|l| {
                let d = l.data.as_ref()?;
                d.starts_with(b"MPA1").then(|| {
                    let (shown, op) = self.shown_with_group(&l.props);
                    (l.id, Arc::as_ptr(d) as usize, op.to_bits(), shown)
                })
            })
            .collect();
        if key == self.adjust_key {
            return;
        }
        let had = !self.adjust_key.is_empty();
        self.adjust_key = key;
        self.adjust_index.clear();
        let mut atlas: Vec<u8> = Vec::new();
        for l in &self.layers {
            let Some(table) = l
                .data
                .as_ref()
                .and_then(|d| mpaint_core::adjust::decode(d))
                .and_then(|f| mpaint_core::adjust::lut(&f))
            else {
                continue;
            };
            self.adjust_index
                .insert(l.id, self.adjust_index.len() as u32);
            atlas.extend_from_slice(&table);
        }
        let n = mpaint_core::adjust::LUT_SIZE;
        let rows = (self.adjust_index.len() as u32).max(1) * n;
        if atlas.is_empty() {
            atlas = vec![0; (n * n * rows * 4) as usize];
        }
        let max = ctx.device.limits().max_texture_dimension_2d;
        if rows <= max {
            let view = rgba_texture(ctx, n * n, rows, &atlas);
            self.compositor.set_luts(&ctx.device, view);
        } else {
            self.adjust_index.clear();
        }
        if had || !self.adjust_index.is_empty() {
            self.invalidate();
        }
    }

    /// Rebuilds the composite of every dirty tile.
    fn update_composite(&mut self, ctx: &GpuContext, enc: &mut wgpu::CommandEncoder) {
        self.refresh_adjustments(ctx);
        if self.dirty.is_empty() {
            self.stats.composited_tiles = 0;
            self.stats.composite_passes = 0;
            return;
        }
        let mut dirty: Vec<TileCoord> = self.dirty.drain().collect();
        dirty.sort();
        let mut jobs = Vec::new();
        for tc in dirty {
            // Each layer's clip base: the nearest unclipped layer at or
            // below it, if that is shown. Clipped layers show only through
            // its paint in this tile.
            let mut base: Option<Option<Slot>> = None;
            let bases: Vec<Option<Option<Slot>>> = self
                .layers
                .iter()
                .map(|l| {
                    if !l.props.clipped && !l.props.mask {
                        let shown = match &self.frames {
                            Some(view) => view.contains_key(&l.id),
                            None => self.shown_with_group(&l.props).0,
                        };
                        base = shown.then(|| l.tiles.get(&tc).copied());
                    }
                    base
                })
                .collect();
            // Each layer's mask tile here: the mask layer right above it,
            // when that is on.
            let masks: Vec<Option<Slot>> = (0..self.layers.len())
                .map(|i| {
                    self.layers.get(i).filter(|l| !l.props.mask)?;
                    let m = self
                        .layers
                        .get(i + 1)
                        .filter(|m| m.props.mask && m.props.visible)?;
                    m.tiles.get(&tc).copied()
                })
                .collect();
            let passes: Vec<LayerPass> = self
                .layers
                .iter()
                .zip(bases)
                .zip(masks)
                .filter_map(|((l, base), mask)| {
                    // A mask shows only as a red overlay while it is painted on.
                    if l.props.mask {
                        let painting = self.stroke_layer == Some(l.id);
                        return painting.then_some((l, None, 0.5, [0.86, 0.15, 0.15, 1.0], None));
                    }
                    // An animation view shows only its frames, with their
                    // own opacity and tint, without changing the layers.
                    let (shown, opacity, tint) = match &self.frames {
                        Some(view) => match view.get(&l.id) {
                            Some(f) => (true, l.props.opacity * f.opacity, f.tint),
                            None => (false, 0.0, [0.0; 4]),
                        },
                        None => {
                            let (v, o) = self.shown_with_group(&l.props);
                            (v, o, [0.0; 4])
                        }
                    };
                    (shown && opacity > 0.0).then_some((l, base, opacity, tint, mask))
                })
                .filter_map(|(l, base, opacity, tint, mask)| {
                    let clip = if l.props.clipped && !l.props.mask {
                        // Hidden base, or no base paint here: nothing shows.
                        Some(base.flatten()?)
                    } else {
                        None
                    };
                    let layer = l.tiles.get(&tc).copied();
                    let stroke = if self.stroke_layer == Some(l.id) {
                        self.stroke
                            .get(&tc)
                            .map(|s| (*s, self.stroke_opacity, self.stroke_grain))
                    } else {
                        None
                    };
                    let xf = self.transform.as_ref().filter(|t| t.layer == l.id);
                    let transformed = xf.map(|t| {
                        let m = t.inverse;
                        [m.a, m.b, m.c, m.d, m.tx, m.ty]
                    });
                    let lifted = xf.is_some_and(|t| t.lifted.is_some());
                    let layer = if transformed.is_some() && !lifted {
                        None
                    } else {
                        layer
                    };
                    // An adjustment layer changes what is below it, everywhere.
                    if let Some(&i) = self.adjust_index.get(&l.id) {
                        return Some(LayerPass {
                            layer: None,
                            stroke: None,
                            mode: ADJUST_MODE + i,
                            opacity,
                            transformed: None,
                            lifted: false,
                            clip: None,
                            mask,
                            alpha_locked: false,
                            tint,
                        });
                    }
                    (layer.is_some() || stroke.is_some() || transformed.is_some()).then_some(
                        LayerPass {
                            layer,
                            stroke,
                            mode: l.props.blend.as_u32(),
                            opacity,
                            transformed,
                            lifted,
                            clip,
                            mask,
                            alpha_locked: l.props.alpha_locked,
                            tint,
                        },
                    )
                })
                .collect();
            if passes.is_empty() {
                if let Some(s) = self.composite.remove(&tc) {
                    self.composite_pool.release(s);
                }
                continue;
            }
            let target = match self.composite.get(&tc) {
                Some(s) => *s,
                None => match self.composite_pool.alloc(&ctx.device, enc) {
                    Some(s) => {
                        self.composite.insert(tc, s);
                        s
                    }
                    None => continue,
                },
            };
            let (ox, oy) = tc.origin();
            jobs.push(TileJob {
                target,
                origin: [ox as f32, oy as f32],
                passes,
            });
        }
        self.stats.composited_tiles = jobs.len() as u32;
        self.stats.composite_passes = jobs.iter().map(|j| j.passes.len() as u32).sum();
        let bg = self.background.premultiplied();
        self.compositor.run(
            ctx,
            enc,
            &jobs,
            &self.layer_pool,
            &self.stroke_pool,
            &self.composite_pool,
            bg,
        );
    }

    /// Draws the canvas into `view` (a `width` by `height` target) with the
    /// canvas-to-view transform.
    pub fn draw(
        &mut self,
        ctx: &GpuContext,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        transform: &ViewTransform,
    ) {
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint display"),
        });
        self.update_composite(ctx, &mut enc);
        self.refresh_page_groups(device);
        let u = ViewUniform {
            m: [transform.a, transform.b, transform.c, transform.d],
            t_size: [
                transform.tx,
                transform.ty,
                width.max(1) as f32,
                height.max(1) as f32,
            ],
        };
        ctx.queue
            .write_buffer(&self.view_uniform, 0, bytemuck::bytes_of(&u));

        // The background, then every composite tile, page by page.
        let mut batches: Vec<(u32, std::ops::Range<u32>)> = Vec::new();
        let mut draws: Vec<TileDraw> = vec![TileDraw {
            rect: [0.0, 0.0, self.width as f32, self.height as f32],
            params: [0.0, 1.0, 1.0, 0.0],
            uv: [1.0, 1.0, 0.0, 0.0],
            color: self.background.premultiplied(),
        }];
        batches.push((0, 0..1));
        let (w, h) = (self.width as f32, self.height as f32);
        let mut by_page: BTreeMap<u32, Vec<TileDraw>> = BTreeMap::new();
        for (tc, slot) in &self.composite {
            let r = tc.rect();
            by_page.entry(slot.page).or_default().push(
                TileDraw {
                    rect: [r.min.x, r.min.y, r.max.x, r.max.y],
                    params: [
                        slot.layer as f32,
                        1.0,
                        0.0,
                        f32::from(u8::from(self.pixel_view)),
                    ],
                    uv: [1.0, 1.0, 0.0, 0.0],
                    color: [0.0; 4],
                }
                .clipped(w, h),
            );
        }
        for (page, items) in by_page {
            let start = draws.len() as u32;
            draws.extend(items);
            batches.push((page, start..draws.len() as u32));
        }
        if self.wrap {
            // The drawing again on every side, so its edges can be checked.
            let mut wrapped = Vec::with_capacity(draws.len() * 9);
            let mut wrapped_batches = Vec::with_capacity(batches.len());
            for (page, range) in &batches {
                let start = wrapped.len() as u32;
                for oy in [-h, 0.0, h] {
                    for ox in [-w, 0.0, w] {
                        for d in draws
                            .get(range.start as usize..range.end as usize)
                            .unwrap_or(&[])
                        {
                            let mut d = *d;
                            d.rect = [
                                d.rect[0] + ox,
                                d.rect[1] + oy,
                                d.rect[2] + ox,
                                d.rect[3] + oy,
                            ];
                            wrapped.push(d);
                        }
                    }
                }
                wrapped_batches.push((*page, start..wrapped.len() as u32));
            }
            // The copies are shaded a little, so the drawing itself stands
            // out in the middle.
            let start = wrapped.len() as u32;
            for oy in [-h, 0.0, h] {
                for ox in [-w, 0.0, w] {
                    if ox == 0.0 && oy == 0.0 {
                        continue;
                    }
                    wrapped.push(TileDraw {
                        rect: [ox, oy, ox + w, oy + h],
                        params: [0.0, 1.0, 1.0, 0.0],
                        uv: [1.0, 1.0, 0.0, 0.0],
                        color: [0.0, 0.0, 0.0, 0.035],
                    });
                }
            }
            wrapped_batches.push((0, start..wrapped.len() as u32));
            draws = wrapped;
            batches = wrapped_batches;
        }
        self.draw_buf.write(ctx, bytemuck::cast_slice(&draws));
        let pipeline = self.pipelines.display(device, format).clone();
        {
            let d = self.desk;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint display"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(d.r),
                            g: f64::from(d.g),
                            b: f64::from(d.b),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &self.view_bind_group, &[]);
            pass.set_vertex_buffer(0, self.draw_buf.buffer.slice(..));
            for (page, range) in &batches {
                let Some(group) = self.display_page_groups.get(*page as usize) else {
                    continue;
                };
                pass.set_bind_group(1, group, &[]);
                pass.draw(0..4, range.clone());
            }
        }
        ctx.queue.submit([enc.finish()]);
        self.stats.frames += 1;
    }

    /// Draws into a render target and presents it if it is a surface.
    /// Returns `false` when the frame was skipped (surface not ready).
    pub fn present(
        &mut self,
        ctx: &GpuContext,
        target: &mut RenderTarget,
        transform: &ViewTransform,
    ) -> bool {
        match target {
            RenderTarget::Texture { texture, view } => {
                let (w, h) = (texture.width(), texture.height());
                let format = texture.format().remove_srgb_suffix();
                self.draw(ctx, view, format, w, h, transform);
                true
            }
            RenderTarget::Surface { surface, config } => {
                let asked = std::time::Instant::now();
                let acquired = surface.get_current_texture();
                self.stats.acquire_ms = asked.elapsed().as_secs_f32() * 1000.0;
                let frame = match acquired {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                        surface.configure(&ctx.device, config);
                        return false;
                    }
                    _ => return false,
                };
                let format = config.format.remove_srgb_suffix();
                let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    ..Default::default()
                });
                self.draw(ctx, &view, format, config.width, config.height, transform);
                ctx.queue.present(frame);
                true
            }
        }
    }

    /// Starts moving, scaling or rotating `layer`: until [`end_transform`],
    /// the layer is shown through [`set_transform`] from a copy. Returns
    /// false if the layer is missing or the canvas is bigger than the GPU
    /// can hold in one texture.
    ///
    /// [`end_transform`]: GpuCanvas::end_transform
    /// [`set_transform`]: GpuCanvas::set_transform
    pub fn begin_transform(&mut self, ctx: &GpuContext, layer: LayerId) -> bool {
        self.cancel_stroke();
        self.end_transform(ctx, false);
        let max = ctx.device.limits().max_texture_dimension_2d;
        let Some(l) = self.layer(layer) else {
            return false;
        };
        let lifting = self.selection.is_some();
        if self.width > max || self.height > max {
            log::warn!("mpaint-gpu: canvas too big to transform a layer on this GPU");
            return false;
        }
        let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mpaint transform source"),
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: LAYER_FORMAT,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        {
            // Start transparent: tiles not painted stay empty.
            let _clear = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint transform clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        let mut content = Rect::EMPTY;
        // With a selection the source gets only the lifted part, below.
        let copied: Vec<(&TileCoord, &Slot)> = if lifting {
            Vec::new()
        } else {
            l.tiles.iter().collect()
        };
        for (tc, slot) in copied {
            let Some(page) = self.layer_pool.page(slot.page) else {
                continue;
            };
            let (ox, oy) = tc.origin();
            let w = (i64::from(self.width) - ox).min(i64::from(TILE_SIZE));
            let h = (i64::from(self.height) - oy).min(i64::from(TILE_SIZE));
            if w <= 0 || h <= 0 {
                continue;
            }
            content = content.union(&tc.rect().intersect(&self.canvas_rect()));
            enc.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &page.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: slot.layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: ox as u32,
                        y: oy as u32,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: w as u32,
                    height: h as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        let lifted = match self.selection.clone() {
            None => {
                ctx.queue.submit([enc.finish()]);
                None
            }
            Some(sel) => {
                ctx.queue.submit([enc.finish()]);
                match self.lift(ctx, layer, &sel, &texture) {
                    Ok((lifted, area)) => {
                        content = area;
                        Some(lifted)
                    }
                    Err(e) => {
                        log::warn!("mpaint-gpu: could not lift the selection: {e}");
                        return false;
                    }
                }
            }
        };
        self.compositor
            .set_transform_source(&ctx.device, Some(&view));
        self.transform = Some(TransformState {
            layer,
            texture,
            view,
            forward: ViewTransform::IDENTITY,
            inverse: ViewTransform::IDENTITY,
            content,
            lifted,
        });
        self.invalidate();
        true
    }

    pub fn is_transforming(&self) -> bool {
        self.transform.is_some()
    }

    /// The layer being transformed, if any.
    pub fn transform_layer(&self) -> Option<LayerId> {
        self.transform.as_ref().map(|t| t.layer)
    }

    /// Sets the map from the layer as it was to where it is shown, in
    /// canvas pixels. Ignored when it can't be inverted (a zero scale).
    pub fn set_transform(&mut self, m: ViewTransform) {
        let Some(t) = self.transform.as_mut() else {
            return;
        };
        let Some(inv) = m.inverse() else {
            return;
        };
        t.forward = m;
        t.inverse = inv;
        self.invalidate();
    }

    /// Ends a transform. With `apply`, the layer is redrawn through it (one
    /// undo step); otherwise it goes back as it was. Returns whether the
    /// layer changed.
    pub fn end_transform(&mut self, ctx: &GpuContext, apply: bool) -> bool {
        let Some(t) = self.transform.take() else {
            return false;
        };
        self.compositor.set_transform_source(&ctx.device, None);
        self.invalidate();
        if let Some(before) = t.lifted.clone() {
            return self.put_down(ctx, t, before, apply);
        }
        if !apply || t.forward == ViewTransform::IDENTITY || self.layer(t.layer).is_none() {
            return false;
        }
        // Where the content lands, cut to the canvas.
        let corners = [
            Point::new(t.content.min.x, t.content.min.y),
            Point::new(t.content.max.x, t.content.min.y),
            Point::new(t.content.min.x, t.content.max.y),
            Point::new(t.content.max.x, t.content.max.y),
        ]
        .map(|p| t.forward.apply(p));
        let mut dest = Rect::EMPTY;
        for p in corners {
            dest = dest.union(&Rect::around(p, 1.5));
        }
        let dest = if t.content.is_empty() {
            Rect::EMPTY
        } else {
            dest.intersect(&self.canvas_rect())
        };
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&Default::default());
        // Every old tile goes to the undo step as it is; new tiles are drawn.
        let old: HashMap<TileCoord, Slot> = self
            .layers
            .iter_mut()
            .find(|l| l.id == t.layer)
            .map(|l| std::mem::take(&mut l.tiles))
            .unwrap_or_default();
        let mut new_tiles: HashMap<TileCoord, Slot> = HashMap::new();
        let mut uniforms: Vec<u8> = Vec::new();
        let mut jobs = Vec::new();
        for tc in TileCoord::covering(&dest) {
            let Some(slot) = self.layer_pool.alloc(device, &mut enc) else {
                log::warn!("mpaint-gpu: layer tile pool full");
                break;
            };
            new_tiles.insert(tc, slot);
            let (ox, oy) = tc.origin();
            let m = t.inverse;
            let u = ResampleUniform {
                origin: [ox as f32, oy as f32, 0.0, 0.0],
                m: [m.a, m.b, m.c, m.d],
                t: [m.tx, m.ty, 0.0, 0.0],
            };
            let offset = uniforms.len() as u32;
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            jobs.push((slot, offset));
        }
        if !uniforms.is_empty() {
            self.merge_uniforms.write(ctx, &uniforms);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint resample"),
                layout: &self.pipelines.resample_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.merge_uniforms.buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(
                                std::mem::size_of::<ResampleUniform>() as u64
                            ),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&t.view),
                    },
                ],
            });
            for (slot, offset) in &jobs {
                let Some(view) = self.layer_pool.view(*slot) else {
                    continue;
                };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mpaint resample"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipelines.resample);
                pass.set_bind_group(0, &bg, &[*offset]);
                pass.draw(0..3, 0..1);
            }
        }
        ctx.queue.submit([enc.finish()]);
        drop(t.texture);
        let mut coords: Vec<TileCoord> = old.keys().chain(new_tiles.keys()).copied().collect();
        coords.sort();
        coords.dedup();
        let tiles: Vec<(TileCoord, Option<Slot>)> = coords
            .iter()
            .map(|tc| (*tc, old.get(tc).copied()))
            .collect();
        if let Some(l) = self.layers.iter_mut().find(|l| l.id == t.layer) {
            l.tiles = new_tiles;
        }
        self.push_history(HistoryEntry::Tiles {
            layer: t.layer,
            tiles,
        });
        true
    }

    /// Lifts the selected part of `layer` into `source` (a cleared
    /// full-canvas texture) and leaves the rest in the layer, in new tiles.
    /// Returns the tiles as they were and the lifted area.
    fn lift(
        &mut self,
        ctx: &GpuContext,
        layer: LayerId,
        sel: &Selection,
        source: &wgpu::Texture,
    ) -> Result<(TileVersions, Rect), GpuError> {
        let Some(b) = sel.bounds() else {
            return Ok((Vec::new(), Rect::EMPTY));
        };
        let area = Rect::new(b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32);
        let existing: Vec<(TileCoord, Slot)> = TileCoord::covering(&area)
            .filter_map(|tc| {
                self.layer(layer)
                    .and_then(|l| l.tiles.get(&tc))
                    .map(|s| (tc, *s))
            })
            .collect();
        let slots: Vec<Slot> = existing.iter().map(|(_, s)| *s).collect();
        let data = self.read_slots(ctx, &slots)?;
        let ts = TILE_SIZE as usize;
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut before = Vec::new();
        let mut kept_writes = Vec::new();
        let mut lifted_writes = Vec::new();
        for ((tc, old), px) in existing.into_iter().zip(data) {
            let (ox, oy) = tc.origin();
            let mut kept = px.clone();
            let mut lifted = px;
            for (i, (k, l)) in kept
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(lifted.as_chunks_mut::<4>().0.iter_mut())
                .enumerate()
            {
                let s = u16::from(sel.at(ox + (i % ts) as i64, oy + (i / ts) as i64));
                for (kv, lv) in k.iter_mut().zip(l.iter_mut()) {
                    let v = u16::from(*lv);
                    *lv = ((v * s + 127) / 255) as u8;
                    *kv = ((v * (255 - s) + 127) / 255) as u8;
                }
            }
            let Some(slot) = self.layer_pool.alloc(&ctx.device, &mut enc) else {
                log::warn!("mpaint-gpu: layer tile pool full");
                break;
            };
            if let Some(l) = self.layers.iter_mut().find(|l| l.id == layer) {
                l.tiles.insert(tc, slot);
            }
            before.push((tc, Some(old)));
            kept_writes.push((slot, kept));
            lifted_writes.push((tc, lifted));
        }
        ctx.queue.submit([enc.finish()]);
        for (slot, data) in &kept_writes {
            self.write_tile(ctx, *slot, data);
        }
        for (tc, data) in &lifted_writes {
            let (ox, oy) = tc.origin();
            let w = (i64::from(self.width) - ox).min(TILE_SIZE as i64);
            let h = (i64::from(self.height) - oy).min(TILE_SIZE as i64);
            if w <= 0 || h <= 0 {
                continue;
            }
            ctx.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: source,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: ox as u32,
                        y: oy as u32,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(TILE_SIZE * 4),
                    rows_per_image: Some(TILE_SIZE),
                },
                wgpu::Extent3d {
                    width: w as u32,
                    height: h as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        for (tc, _) in &before {
            self.dirty.insert(*tc);
        }
        Ok((before, area))
    }

    /// Ends a transform of a lifted selection: draws the moved part over
    /// what was left (one undo step back to `before`), or puts the tiles
    /// back as they were. The selection moves with it.
    fn put_down(
        &mut self,
        ctx: &GpuContext,
        t: TransformState,
        before: TileVersions,
        apply: bool,
    ) -> bool {
        let moved = apply && t.forward != ViewTransform::IDENTITY && !t.content.is_empty();
        if !moved {
            // Back as it was: the old tiles return, the left-behind ones go.
            for (tc, old) in before {
                let Some(l) = self.layers.iter_mut().find(|l| l.id == t.layer) else {
                    break;
                };
                let now = match old {
                    Some(s) => l.tiles.insert(tc, s),
                    None => l.tiles.remove(&tc),
                };
                if let Some(s) = now {
                    self.layer_pool.release(s);
                }
                self.dirty.insert(tc);
            }
            return false;
        }
        let corners = [
            Point::new(t.content.min.x, t.content.min.y),
            Point::new(t.content.max.x, t.content.min.y),
            Point::new(t.content.min.x, t.content.max.y),
            Point::new(t.content.max.x, t.content.max.y),
        ]
        .map(|p| t.forward.apply(p));
        let mut dest = Rect::EMPTY;
        for p in corners {
            dest = dest.union(&Rect::around(p, 1.5));
        }
        let dest = dest.intersect(&self.canvas_rect());
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&Default::default());
        let mut history: HashMap<TileCoord, Option<Slot>> = before.into_iter().collect();
        let mut uniforms: Vec<u8> = Vec::new();
        let mut jobs = Vec::new();
        for tc in TileCoord::covering(&dest) {
            let current = self.layer(t.layer).and_then(|l| l.tiles.get(&tc)).copied();
            let target = match current {
                // Left behind by the lift: draw on it, history has the old one.
                Some(s) if history.contains_key(&tc) => s,
                // Untouched until now: keep a copy for undo, draw on it.
                Some(s) => {
                    let copy = self.snapshot_tile(device, &mut enc, t.layer, tc);
                    history.insert(tc, copy);
                    s
                }
                None => {
                    let Some(s) = self.layer_pool.alloc(device, &mut enc) else {
                        log::warn!("mpaint-gpu: layer tile pool full");
                        break;
                    };
                    if let Some(l) = self.layers.iter_mut().find(|l| l.id == t.layer) {
                        l.tiles.insert(tc, s);
                    }
                    history.entry(tc).or_insert(None);
                    s
                }
            };
            let (ox, oy) = tc.origin();
            let m = t.inverse;
            let u = ResampleUniform {
                origin: [ox as f32, oy as f32, 0.0, 0.0],
                m: [m.a, m.b, m.c, m.d],
                t: [m.tx, m.ty, 0.0, 0.0],
            };
            let offset = uniforms.len() as u32;
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            jobs.push((target, offset));
            self.dirty.insert(tc);
        }
        if !uniforms.is_empty() {
            self.merge_uniforms.write(ctx, &uniforms);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint resample over"),
                layout: &self.pipelines.resample_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.merge_uniforms.buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(
                                std::mem::size_of::<ResampleUniform>() as u64
                            ),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&t.view),
                    },
                ],
            });
            for (slot, offset) in &jobs {
                let Some(view) = self.layer_pool.view(*slot) else {
                    continue;
                };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mpaint resample over"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipelines.resample_over);
                pass.set_bind_group(0, &bg, &[*offset]);
                pass.draw(0..3, 0..1);
            }
        }
        ctx.queue.submit([enc.finish()]);
        let mut tiles: Vec<(TileCoord, Option<Slot>)> = history.into_iter().collect();
        tiles.sort_by_key(|(tc, _)| *tc);
        self.push_history(HistoryEntry::Tiles {
            layer: t.layer,
            tiles,
        });
        // The selection follows what was moved.
        if let Some(sel) = self.selection.clone() {
            let moved = transform_selection(&sel, &t.inverse);
            self.set_selection(ctx, Some(Arc::new(moved)));
        }
        true
    }

    /// Bucket fill on `layer` from canvas pixel (`x`, `y`) with `color`.
    /// The area is found in that layer alone, or in everything shown when
    /// `all_layers`, among pixels within `tolerance` (0 to 255 per channel)
    /// of the one tapped, grown by a pixel to tuck under soft line edges.
    /// Undoable. Returns whether anything was filled.
    #[allow(clippy::too_many_arguments)]
    pub fn fill(
        &mut self,
        ctx: &GpuContext,
        layer: LayerId,
        x: f32,
        y: f32,
        color: Color,
        tolerance: u8,
        all_layers: bool,
        gap: u32,
    ) -> Result<bool, GpuError> {
        self.cancel_stroke();
        if self.layer(layer).is_none() || !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
            return Ok(false);
        }
        let (w, h) = (self.width, self.height);
        let (px, py) = (x.floor() as u32, y.floor() as u32);
        if px >= w || py >= h {
            return Ok(false);
        }
        let ts = TILE_SIZE as usize;
        // The picture the area is found in.
        let source = if all_layers {
            self.read_pixels(ctx)?
        } else {
            let mut img = vec![0u8; w as usize * h as usize * 4];
            let tiles = self
                .read_layers(ctx)?
                .into_iter()
                .find(|l| l.id == layer)
                .map(|l| l.tiles)
                .unwrap_or_default();
            for (tc, data) in tiles {
                let (ox, oy) = (tc.x as usize * ts, tc.y as usize * ts);
                for row in 0..ts {
                    let cy = oy + row;
                    if cy >= h as usize || ox >= w as usize {
                        continue;
                    }
                    let n = ts.min(w as usize - ox) * 4;
                    let dst = (cy * w as usize + ox) * 4;
                    if let (Some(d), Some(s)) = (
                        img.get_mut(dst..dst + n),
                        data.get(row * ts * 4..row * ts * 4 + n),
                    ) {
                        d.copy_from_slice(s);
                    }
                }
            }
            img
        };
        let mut mask =
            mpaint_core::fill::flood_fill_closing(w, h, &source, (px, py), tolerance, 1, gap);
        if let Some(sel) = &self.selection {
            for (m, s) in mask.iter_mut().zip(sel.mask()) {
                *m = ((u16::from(*m) * u16::from(*s) + 127) / 255) as u8;
            }
        }
        // Tiles with something to fill.
        let (gw, gh) = TileCoord::grid_size(w, h);
        let mut touched = Vec::new();
        for ty in 0..gh {
            for tx in 0..gw {
                let (ox, oy) = (tx as usize * ts, ty as usize * ts);
                let any = (oy..(oy + ts).min(h as usize)).any(|yy| {
                    let a = yy * w as usize + ox;
                    let b = yy * w as usize + (ox + ts).min(w as usize);
                    mask.get(a..b).is_some_and(|r| r.iter().any(|v| *v != 0))
                });
                if any {
                    touched.push(TileCoord::new(tx as i32, ty as i32));
                }
            }
        }
        if touched.is_empty() {
            return Ok(false);
        }
        // The layer's own tiles there, to paint over.
        let existing: Vec<(TileCoord, Option<Slot>)> = touched
            .iter()
            .map(|tc| {
                (
                    *tc,
                    self.layer(layer).and_then(|l| l.tiles.get(tc)).copied(),
                )
            })
            .collect();
        // An alpha-locked layer is filled only where it has paint.
        let locked = self.layer(layer).is_some_and(|l| l.props.alpha_locked);
        let existing: Vec<(TileCoord, Option<Slot>)> = existing
            .into_iter()
            .filter(|(_, s)| !locked || s.is_some())
            .collect();
        if existing.is_empty() {
            return Ok(false);
        }
        let present: Vec<Slot> = existing.iter().filter_map(|(_, s)| *s).collect();
        let mut current = self.read_slots(ctx, &present)?.into_iter();
        let fill = color.sanitized().premultiplied();
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut before = Vec::new();
        let mut writes = Vec::new();
        for (tc, slot) in existing {
            let mut data = match slot {
                Some(_) => current.next().unwrap_or_else(|| vec![0; TILE_BYTES]),
                None => vec![0; TILE_BYTES],
            };
            let (ox, oy) = (tc.x as usize * ts, tc.y as usize * ts);
            for row in 0..ts {
                let cy = oy + row;
                if cy >= h as usize {
                    break;
                }
                for col in 0..ts.min(w as usize - ox) {
                    let amount = mask.get(cy * w as usize + ox + col).copied().unwrap_or(0);
                    if amount == 0 {
                        continue;
                    }
                    let a = f32::from(amount) / 255.0;
                    let i = (row * ts + col) * 4;
                    if let Some(p) = data.get_mut(i..i + 4) {
                        if locked {
                            // Source atop: colour changes, coverage stays.
                            let da = f32::from(p.get(3).copied().unwrap_or(0)) / 255.0;
                            let k = 1.0 - fill[3] * a;
                            for (c, v) in p.iter_mut().take(3).enumerate() {
                                let src = fill.get(c).copied().unwrap_or(0.0) * a * da;
                                *v = ((src + f32::from(*v) / 255.0 * k).clamp(0.0, 1.0) * 255.0)
                                    .round() as u8;
                            }
                            continue;
                        }
                        let k = 1.0 - fill[3] * a;
                        for (c, v) in p.iter_mut().enumerate() {
                            let src = fill.get(c).copied().unwrap_or(0.0) * a;
                            *v = ((src + f32::from(*v) / 255.0 * k).clamp(0.0, 1.0) * 255.0).round()
                                as u8;
                        }
                    }
                }
            }
            before.push((tc, self.snapshot_tile(&ctx.device, &mut enc, layer, tc)));
            let target = match slot {
                Some(s) => s,
                None => match self.layer_pool.alloc(&ctx.device, &mut enc) {
                    Some(s) => {
                        if let Some(l) = self.layers.iter_mut().find(|l| l.id == layer) {
                            l.tiles.insert(tc, s);
                        }
                        s
                    }
                    None => {
                        log::warn!("mpaint-gpu: layer tile pool full");
                        continue;
                    }
                },
            };
            writes.push((target, data));
            self.dirty.insert(tc);
        }
        // Snapshots and clears first, then the new pixels.
        ctx.queue.submit([enc.finish()]);
        for (slot, data) in &writes {
            self.write_tile(ctx, *slot, data);
        }
        self.push_history(HistoryEntry::Tiles {
            layer,
            tiles: before,
        });
        Ok(true)
    }

    fn mask_on(&self) -> f32 {
        if self.selection.is_some() { 1.0 } else { 0.0 }
    }

    /// The selection that limits painting, erasing, smudging, filling and
    /// clearing, if any.
    pub fn selection(&self) -> Option<&Arc<Selection>> {
        self.selection.as_ref()
    }

    /// Sets or drops the selection. Returns false (and drops it) when its
    /// size is not the canvas size or the GPU cannot hold a texture that big.
    /// Selections are not undo steps.
    pub fn set_selection(&mut self, ctx: &GpuContext, selection: Option<Arc<Selection>>) -> bool {
        self.sel_generation += 1;
        self.selection = None;
        self.sel_texture = None;
        let (_, dummy) = mask_texture(ctx, 1, 1, &[255]);
        self.sel_view = dummy;
        let Some(sel) = selection else {
            return true;
        };
        let max = ctx.device.limits().max_texture_dimension_2d;
        if sel.width() != self.width
            || sel.height() != self.height
            || self.width > max
            || self.height > max
        {
            return false;
        }
        let (texture, view) = mask_texture(ctx, self.width, self.height, sel.mask());
        self.sel_texture = Some(texture);
        self.sel_view = view;
        self.selection = Some(sel);
        true
    }

    /// Clears what is selected on `layer` (all of it without a selection),
    /// as one undo step. Returns true if anything was there.
    pub fn clear_selected(&mut self, ctx: &GpuContext, layer: LayerId) -> Result<bool, GpuError> {
        self.cancel_stroke();
        let Some(sel) = self.selection.clone() else {
            let had = self.layer(layer).is_some_and(|l| !l.tiles.is_empty());
            self.clear_layer(layer);
            return Ok(had);
        };
        let Some(b) = sel.bounds() else {
            return Ok(false);
        };
        let rect = Rect::new(b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32);
        let existing: Vec<(TileCoord, Slot)> = TileCoord::covering(&rect)
            .filter_map(|tc| {
                self.layer(layer)
                    .and_then(|l| l.tiles.get(&tc))
                    .map(|s| (tc, *s))
            })
            .collect();
        if existing.is_empty() {
            return Ok(false);
        }
        let slots: Vec<Slot> = existing.iter().map(|(_, s)| *s).collect();
        let current = self.read_slots(ctx, &slots)?;
        let ts = TILE_SIZE as usize;
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut before = Vec::new();
        let mut writes = Vec::new();
        for ((tc, slot), mut data) in existing.into_iter().zip(current) {
            let (ox, oy) = tc.origin();
            for (i, px) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = ox + (i % ts) as i64;
                let y = oy + (i / ts) as i64;
                let k = 255 - u16::from(sel.at(x, y));
                for v in px.iter_mut() {
                    *v = ((u16::from(*v) * k + 127) / 255) as u8;
                }
            }
            before.push((tc, self.snapshot_tile(&ctx.device, &mut enc, layer, tc)));
            writes.push((slot, data));
            self.dirty.insert(tc);
        }
        ctx.queue.submit([enc.finish()]);
        for (slot, data) in &writes {
            self.write_tile(ctx, *slot, data);
        }
        self.push_history(HistoryEntry::Tiles {
            layer,
            tiles: before,
        });
        Ok(true)
    }

    /// One layer's pixels as a whole-canvas premultiplied RGBA8 image.
    pub fn layer_image(&self, ctx: &GpuContext, layer: LayerId) -> Result<Vec<u8>, GpuError> {
        let (w, h) = (self.width as usize, self.height as usize);
        let ts = TILE_SIZE as usize;
        let mut img = vec![0u8; w * h * 4];
        let tiles = self
            .read_layers(ctx)?
            .into_iter()
            .find(|l| l.id == layer)
            .map(|l| l.tiles)
            .unwrap_or_default();
        for (tc, data) in tiles {
            let (ox, oy) = (tc.x as usize * ts, tc.y as usize * ts);
            if ox >= w {
                continue;
            }
            let n = ts.min(w - ox) * 4;
            for row in 0..ts {
                let cy = oy + row;
                if cy >= h {
                    break;
                }
                let dst = (cy * w + ox) * 4;
                if let (Some(d), Some(s)) = (
                    img.get_mut(dst..dst + n),
                    data.get(row * ts * 4..row * ts * 4 + n),
                ) {
                    d.copy_from_slice(s);
                }
            }
        }
        Ok(img)
    }

    /// The picture a magic wand or fill looks at: one layer, or everything
    /// shown.
    pub fn source_pixels(
        &mut self,
        ctx: &GpuContext,
        layer: LayerId,
        all_layers: bool,
    ) -> Result<Vec<u8>, GpuError> {
        if all_layers {
            self.read_pixels(ctx)
        } else {
            self.layer_image(ctx, layer)
        }
    }

    /// Changes a layer's pixels on the CPU: `edit` gets the whole layer as
    /// a premultiplied RGBA8 image and changes it in place. The change is
    /// kept only inside the selection, keeps the layer's alpha when it is
    /// alpha-locked, and is one undo step. Returns whether anything changed.
    pub fn edit_layer(
        &mut self,
        ctx: &GpuContext,
        layer: LayerId,
        edit: impl FnOnce(u32, u32, &mut [u8]) -> bool,
    ) -> Result<bool, GpuError> {
        self.cancel_stroke();
        let Some(locked) = self.layer(layer).map(|l| l.props.alpha_locked) else {
            return Ok(false);
        };
        let (w, h) = (self.width, self.height);
        let before_img = self.layer_image(ctx, layer)?;
        let mut img = before_img.clone();
        if !edit(w, h, &mut img) || img.len() != before_img.len() {
            return Ok(false);
        }
        let sel = self.selection.clone();
        {
            let (new, _) = img.as_chunks_mut::<4>();
            let (old, _) = before_img.as_chunks::<4>();
            for (i, (n, o)) in new.iter_mut().zip(old).enumerate() {
                let k = sel.as_ref().map(|s| s.mask().get(i).copied().unwrap_or(0));
                mask_pixel(k, locked, n, o);
            }
        }
        // Tiles that changed.
        let ts = TILE_SIZE as usize;
        let (wu, hu) = (w as usize, h as usize);
        let (gw, gh) = TileCoord::grid_size(w, h);
        let mut changed: Vec<(TileCoord, Vec<u8>)> = Vec::new();
        for ty in 0..gh {
            for tx in 0..gw {
                let (ox, oy) = (tx as usize * ts, ty as usize * ts);
                let n = ts.min(wu.saturating_sub(ox)) * 4;
                let mut differs = false;
                let mut any = false;
                let mut data = vec![0u8; TILE_BYTES];
                for row in 0..ts.min(hu.saturating_sub(oy)) {
                    let a = ((oy + row) * wu + ox) * 4;
                    let (Some(src), Some(old), Some(dst)) = (
                        img.get(a..a + n),
                        before_img.get(a..a + n),
                        data.get_mut(row * ts * 4..row * ts * 4 + n),
                    ) else {
                        continue;
                    };
                    differs |= src != old;
                    any |= src.iter().skip(3).step_by(4).any(|v| *v != 0);
                    dst.copy_from_slice(src);
                }
                let tc = TileCoord::new(tx as i32, ty as i32);
                let has = self.layer(layer).is_some_and(|l| l.tiles.contains_key(&tc));
                if differs && (any || has) {
                    changed.push((tc, data));
                }
            }
        }
        if changed.is_empty() {
            return Ok(false);
        }
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut before = Vec::new();
        let mut writes = Vec::new();
        for (tc, data) in changed {
            before.push((tc, self.snapshot_tile(&ctx.device, &mut enc, layer, tc)));
            let existing = self.layer(layer).and_then(|l| l.tiles.get(&tc)).copied();
            let target = match existing {
                Some(s) => s,
                None => match self.layer_pool.alloc(&ctx.device, &mut enc) {
                    Some(s) => {
                        if let Some(l) = self.layers.iter_mut().find(|l| l.id == layer) {
                            l.tiles.insert(tc, s);
                        }
                        s
                    }
                    None => {
                        log::warn!("mpaint-gpu: layer tile pool full");
                        continue;
                    }
                },
            };
            writes.push((target, data));
            self.dirty.insert(tc);
        }
        ctx.queue.submit([enc.finish()]);
        for (slot, data) in &writes {
            self.write_tile(ctx, *slot, data);
        }
        self.push_history(HistoryEntry::Tiles {
            layer,
            tiles: before,
        });
        Ok(true)
    }

    /// Shows `img` on `layer` inside `rect` without a history entry, kept
    /// inside the selection and the alpha lock as measured against `base`,
    /// the layer as it was before. For live previews such as liquify; put
    /// `base` back and use [`Self::edit_layer`] to keep the result.
    pub fn preview_layer(
        &mut self,
        ctx: &GpuContext,
        layer: LayerId,
        base: &[u8],
        img: &[u8],
        rect: (u32, u32, u32, u32),
    ) -> Result<bool, GpuError> {
        let Some(locked) = self.layer(layer).map(|l| l.props.alpha_locked) else {
            return Ok(false);
        };
        let (w, h) = (self.width, self.height);
        let len = w as usize * h as usize * 4;
        if base.len() != len || img.len() != len {
            return Ok(false);
        }
        let (x0, y0, x1, y1) = (rect.0.min(w), rect.1.min(h), rect.2.min(w), rect.3.min(h));
        if x0 >= x1 || y0 >= y1 {
            return Ok(false);
        }
        let ts = TILE_SIZE;
        let sel = self.selection.clone();
        let (wu, hu) = (w as usize, h as usize);
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut writes = Vec::new();
        for ty in y0 / ts..=(y1 - 1) / ts {
            for tx in x0 / ts..=(x1 - 1) / ts {
                let (ox, oy) = ((tx * ts) as usize, (ty * ts) as usize);
                let cols = (ts as usize).min(wu.saturating_sub(ox));
                let mut data = vec![0u8; TILE_BYTES];
                let mut any = false;
                for row in 0..(ts as usize).min(hu.saturating_sub(oy)) {
                    for col in 0..cols {
                        let i = (oy + row) * wu + ox + col;
                        let (Some(n), Some(o)) = (
                            img.get(i * 4..i * 4 + 4)
                                .and_then(|p| <[u8; 4]>::try_from(p).ok()),
                            base.get(i * 4..i * 4 + 4)
                                .and_then(|p| <[u8; 4]>::try_from(p).ok()),
                        ) else {
                            continue;
                        };
                        let mut n = n;
                        let k = sel.as_ref().map(|s| s.mask().get(i).copied().unwrap_or(0));
                        mask_pixel(k, locked, &mut n, &o);
                        any |= n[3] != 0;
                        let d = (row * ts as usize + col) * 4;
                        if let Some(dst) = data.get_mut(d..d + 4) {
                            dst.copy_from_slice(&n);
                        }
                    }
                }
                let tc = TileCoord::new(tx as i32, ty as i32);
                let existing = self.layer(layer).and_then(|l| l.tiles.get(&tc)).copied();
                let target = match existing {
                    Some(s) => s,
                    None if !any => continue,
                    None => match self.layer_pool.alloc(&ctx.device, &mut enc) {
                        Some(s) => {
                            if let Some(l) = self.layers.iter_mut().find(|l| l.id == layer) {
                                l.tiles.insert(tc, s);
                            }
                            s
                        }
                        None => continue,
                    },
                };
                writes.push((target, data));
                self.dirty.insert(tc);
            }
        }
        ctx.queue.submit([enc.finish()]);
        for (slot, data) in &writes {
            self.write_tile(ctx, *slot, data);
        }
        Ok(!writes.is_empty())
    }

    fn write_tile(&self, ctx: &GpuContext, slot: Slot, data: &[u8]) {
        if let Some(page) = self.layer_pool.page(slot.page) {
            ctx.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &page.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: slot.layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(TILE_SIZE * 4),
                    rows_per_image: Some(TILE_SIZE),
                },
                wgpu::Extent3d {
                    width: TILE_SIZE,
                    height: TILE_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// The colour shown at canvas pixel (`x`, `y`): every visible layer over
    /// the background, as straight RGBA8, for the eyedropper. A stroke in
    /// progress counts. Outside the canvas gives `None`.
    pub fn pick_color(
        &mut self,
        ctx: &GpuContext,
        x: f32,
        y: f32,
    ) -> Result<Option<[u8; 4]>, GpuError> {
        if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
            return Ok(None);
        }
        let (px, py) = (x.floor() as u32, y.floor() as u32);
        if px >= self.width || py >= self.height {
            return Ok(None);
        }
        let tc = TileCoord::new((px / TILE_SIZE) as i32, (py / TILE_SIZE) as i32);
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        self.update_composite(ctx, &mut enc);
        let Some(slot) = self.composite.get(&tc).copied() else {
            ctx.queue.submit([enc.finish()]);
            let bg = self.background.premultiplied();
            return Ok(Some(bg.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)));
        };
        let buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint pick"),
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        if let Some(page) = self.composite_pool.page(slot.page) {
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &page.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: px % TILE_SIZE,
                        y: py % TILE_SIZE,
                        z: slot.layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: Some(1),
                    },
                },
                wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
        }
        ctx.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        ctx.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let data = buffer
            .get_mapped_range(..)
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        // The composite is premultiplied over an opaque background.
        let px = data
            .get(..4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .unwrap_or([0; 4]);
        let a = px[3];
        if a == 0 || a == 255 {
            return Ok(Some(px));
        }
        let un = |c: u8| ((u16::from(c) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8;
        Ok(Some([un(px[0]), un(px[1]), un(px[2]), a]))
    }

    /// Reads every layer's tiles back, bottom layer first, for saving. A
    /// stroke in progress is not included. Tiles erased to nothing are left
    /// out.
    pub fn read_layers(&self, ctx: &GpuContext) -> Result<Vec<LayerTiles>, GpuError> {
        let mut jobs: Vec<(usize, TileCoord, Slot)> = Vec::new();
        for (li, l) in self.layers.iter().enumerate() {
            let mut coords: Vec<_> = l.tiles.iter().map(|(c, s)| (*c, *s)).collect();
            coords.sort_by_key(|(c, _)| (c.y, c.x));
            jobs.extend(coords.into_iter().map(|(c, s)| (li, c, s)));
        }
        let mut out: Vec<LayerTiles> = self
            .layers
            .iter()
            .map(|l| LayerTiles {
                id: l.id,
                props: l.props,
                tiles: Vec::new(),
                data: l.data.clone(),
            })
            .collect();
        for chunk in jobs.chunks(READ_CHUNK) {
            let slots: Vec<Slot> = chunk.iter().map(|(_, _, s)| *s).collect();
            let data = self.read_slots(ctx, &slots)?;
            for ((li, c, _), px) in chunk.iter().zip(data) {
                if px.iter().any(|&b| b != 0)
                    && let Some(l) = out.get_mut(*li)
                {
                    l.tiles.push((*c, px));
                }
            }
        }
        Ok(out)
    }

    fn read_slots(&self, ctx: &GpuContext, slots: &[Slot]) -> Result<Vec<Vec<u8>>, GpuError> {
        let tile = TILE_BYTES as u64;
        let buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint tile readback"),
            size: tile * slots.len().max(1) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        for (i, slot) in slots.iter().enumerate() {
            let Some(page) = self.layer_pool.page(slot.page) else {
                continue;
            };
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &page.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: slot.layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: i as u64 * tile,
                        bytes_per_row: Some(TILE_SIZE * 4),
                        rows_per_image: Some(TILE_SIZE),
                    },
                },
                wgpu::Extent3d {
                    width: TILE_SIZE,
                    height: TILE_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
        ctx.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        ctx.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let data = buffer
            .get_mapped_range(..)
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        Ok(data
            .as_chunks::<TILE_BYTES>()
            .0
            .iter()
            .take(slots.len())
            .map(|t| t.to_vec())
            .collect())
    }

    /// Replaces every layer with `layers` (bottom first), as when a file is
    /// opened, and forgets the undo history. Each tile is [`TILE_BYTES`] of
    /// premultiplied RGBA8; tiles of the wrong size or off the canvas are
    /// skipped. The ids given are ignored: returns the new layers' ids. With no layers given, the
    /// canvas gets one empty layer.
    pub fn load_layers(
        &mut self,
        ctx: &GpuContext,
        layers: Vec<LayerTiles>,
    ) -> Result<Vec<LayerId>, GpuError> {
        self.cancel_stroke();
        let history: Vec<HistoryEntry> = self.undo.drain(..).chain(self.redo.drain(..)).collect();
        for e in history {
            self.release_entry(e);
        }
        for l in std::mem::take(&mut self.layers) {
            for (_, s) in l.tiles {
                self.layer_pool.release(s);
            }
        }
        let (gw, gh) = TileCoord::grid_size(self.width, self.height);
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        let mut writes: Vec<(Slot, Vec<u8>)> = Vec::new();
        let mut ids = Vec::new();
        let mut failed = false;
        for LayerTiles {
            props, tiles, data, ..
        } in layers
        {
            let id = self.next_layer_id;
            self.next_layer_id += 1;
            let mut map = HashMap::new();
            for (c, px) in tiles {
                if c.x < 0
                    || c.y < 0
                    || c.x as u32 >= gw
                    || c.y as u32 >= gh
                    || px.len() != TILE_BYTES
                {
                    continue;
                }
                let Some(slot) = self.layer_pool.alloc(&ctx.device, &mut enc) else {
                    failed = true;
                    break;
                };
                if let Some(old) = map.insert(c, slot) {
                    self.layer_pool.release(old);
                }
                writes.push((slot, px));
            }
            self.layers.push(GpuLayer {
                id,
                tiles: map,
                props: props.sanitized(),
                data,
            });
            ids.push(id);
            if failed {
                break;
            }
        }
        // The clears recorded by alloc must land before the pixels.
        ctx.queue.submit([enc.finish()]);
        for (slot, px) in &writes {
            if let Some(page) = self.layer_pool.page(slot.page) {
                ctx.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &page.texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: slot.layer,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    px,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(TILE_SIZE * 4),
                        rows_per_image: Some(TILE_SIZE),
                    },
                    wgpu::Extent3d {
                        width: TILE_SIZE,
                        height: TILE_SIZE,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        if self.layers.is_empty() {
            ids.push(self.add_layer());
        }
        self.invalidate();
        if failed {
            return Err(GpuError::OutOfTiles);
        }
        Ok(ids)
    }

    /// Changes the background colour (not undoable; for opening files).
    pub fn set_background(&mut self, c: Color) {
        self.background = c.sanitized();
        self.invalidate();
    }

    /// Reads the whole canvas back as straight RGBA8, row by row. Slow; for
    /// tests, thumbnails and export.
    pub fn read_pixels(&mut self, ctx: &GpuContext) -> Result<Vec<u8>, GpuError> {
        let (w, h) = (self.width, self.height);
        self.read_view(ctx, w, h, &ViewTransform::IDENTITY)
    }

    /// The whole canvas scaled to fit `max_side` pixels on its longer side
    /// (never enlarged), as straight RGBA8, with its width and height. For
    /// thumbnails and timelapse frames.
    pub fn read_pixels_scaled(
        &mut self,
        ctx: &GpuContext,
        max_side: u32,
    ) -> Result<(Vec<u8>, u32, u32), GpuError> {
        let (cw, ch) = (self.width, self.height);
        let scale = (max_side.max(16) as f32 / cw.max(ch) as f32).min(1.0);
        let w = ((cw as f32 * scale).round() as u32).max(1);
        let h = ((ch as f32 * scale).round() as u32).max(1);
        let xf = ViewTransform::new(w as f32 / cw as f32, 0.0, 0.0, 0.0);
        let px = self.read_view(ctx, w, h, &xf)?;
        Ok((px, w, h))
    }

    /// Draws what the display pass would show in a `w` by `h` view through
    /// `view` (desk colour around the canvas included) and reads it back as
    /// RGBA8. For platforms that show frames from memory.
    pub fn render_pixels(
        &mut self,
        ctx: &GpuContext,
        w: u32,
        h: u32,
        view: &ViewTransform,
    ) -> Result<Vec<u8>, GpuError> {
        self.read_view_inner(ctx, w.max(1), h.max(1), view, false)
    }

    /// Draws the canvas through `xf` into a `w` by `h` image on the paper
    /// colour and reads it back.
    fn read_view(
        &mut self,
        ctx: &GpuContext,
        w: u32,
        h: u32,
        xf: &ViewTransform,
    ) -> Result<Vec<u8>, GpuError> {
        self.read_view_inner(ctx, w, h, xf, true)
    }

    fn read_view_inner(
        &mut self,
        ctx: &GpuContext,
        w: u32,
        h: u32,
        xf: &ViewTransform,
        paper_desk: bool,
    ) -> Result<Vec<u8>, GpuError> {
        let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mpaint readback"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: LAYER_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let desk = self.desk;
        if paper_desk {
            self.desk = self.background;
        }
        self.draw(ctx, &view, LAYER_FORMAT, w, h, xf);
        self.desk = desk;
        let row = u64::from(w) * 4;
        let padded = row.next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        let buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint readback"),
            size: padded * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        ctx.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        ctx.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let data = buffer
            .get_mapped_range(..)
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let mut out = Vec::with_capacity((row * u64::from(h)) as usize);
        for y in 0..h as usize {
            let start = y * padded as usize;
            if let Some(r) = data.get(start..start + row as usize) {
                out.extend_from_slice(r);
            }
        }
        Ok(out)
    }
}

/// Uploads the paper grain texture from mpaint-core.
/// A selection moved with a layer: each pixel reads the old mask at
/// `inverse` of its centre, bilinearly, 0 outside, as the layer is resampled.
fn transform_selection(sel: &Selection, inverse: &ViewTransform) -> Selection {
    let (w, h) = (sel.width(), sel.height());
    let mut mask = vec![0u8; w as usize * h as usize];
    let texel = |x: i64, y: i64| f32::from(sel.at(x, y));
    for (i, out) in mask.iter_mut().enumerate() {
        let (x, y) = ((i % w as usize) as f32 + 0.5, (i / w as usize) as f32 + 0.5);
        let p = inverse.apply(Point::new(x, y));
        let (qx, qy) = (p.x - 0.5, p.y - 0.5);
        let (ix, iy) = (qx.floor() as i64, qy.floor() as i64);
        let (fx, fy) = (qx - qx.floor(), qy - qy.floor());
        let top = texel(ix, iy) + (texel(ix + 1, iy) - texel(ix, iy)) * fx;
        let bottom = texel(ix, iy + 1) + (texel(ix + 1, iy + 1) - texel(ix, iy + 1)) * fx;
        *out = (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8;
    }
    Selection::from_mask(w, h, mask).unwrap_or_else(|| Selection::none(w, h))
}

/// An R8 texture holding a selection mask.
fn mask_texture(
    ctx: &GpuContext,
    width: u32,
    height: u32,
    data: &[u8],
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mpaint selection"),
        texture_binding_view_dimension: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    ctx.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&Default::default());
    (texture, view)
}

/// The compositor's blend mode number for an adjustment layer; its table's
/// row follows.
const ADJUST_MODE: u32 = 1000;

fn rgba_texture(ctx: &GpuContext, width: u32, height: u32, data: &[u8]) -> wgpu::TextureView {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mpaint adjustment tables"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    ctx.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    texture.create_view(&Default::default())
}

fn grain_texture(ctx: &GpuContext) -> wgpu::TextureView {
    use mpaint_core::grain::{GRAIN_SIZE, grain_texture as bytes};
    let size = wgpu::Extent3d {
        width: GRAIN_SIZE,
        height: GRAIN_SIZE,
        depth_or_array_layers: 1,
    };
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mpaint grain"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    ctx.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytes(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(GRAIN_SIZE),
            rows_per_image: Some(GRAIN_SIZE),
        },
        size,
    );
    texture.create_view(&Default::default())
}

impl TileDraw {
    /// Cuts a tile rect to the canvas edge and shrinks the UV range to match,
    /// so the last row and column of tiles never draw past the canvas.
    fn clipped(mut self, w: f32, h: f32) -> TileDraw {
        let s = TILE_SIZE as f32;
        let [x0, y0, x1, y1] = self.rect;
        let cx1 = x1.min(w);
        let cy1 = y1.min(h);
        self.rect = [x0, y0, cx1, cy1];
        self.uv = [
            ((cx1 - x0) / s).clamp(0.0, 1.0),
            ((cy1 - y0) / s).clamp(0.0, 1.0),
            0.0,
            0.0,
        ];
        self
    }
}

/// Keeps an edited pixel `n` inside a selection of strength `k` (none means
/// everywhere) and, when `locked`, inside the old pixel `o`'s coverage.
fn mask_pixel(k: Option<u8>, locked: bool, n: &mut [u8; 4], o: &[u8; 4]) {
    if let Some(k) = k {
        let k = u16::from(k);
        for (nv, ov) in n.iter_mut().zip(o) {
            let (nv16, ov16) = (u16::from(*nv), u16::from(*ov));
            *nv = ((nv16 * k + ov16 * (255 - k) + 127) / 255) as u8;
        }
    }
    if locked {
        let (na, oa) = (u16::from(n[3]), u16::from(o[3]));
        match std::num::NonZeroU16::new(na) {
            None => *n = *o,
            Some(nz) => {
                for v in n.iter_mut().take(3) {
                    *v = ((u16::from(*v) * oa + na / 2) / nz).min(oa) as u8;
                }
                n[3] = oa as u8;
            }
        }
    }
}
