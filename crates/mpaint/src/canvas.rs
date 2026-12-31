//! A canvas and its render thread.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use mpaint_core::selection::Selection;
use mpaint_core::{
    Assist, Brush, Color, Edit, Filter, Guides, Liquify, LiquifyMode, PenSample, PixelRect, Shape,
    StrokeBuilder, StrokeOptions, Symmetry, VectorEdit, VectorStroke, ViewTransform, WetPaint,
    vector,
};
use std::collections::HashMap;
use std::path::Path;

use mpaint_format::{Document, FormatError, GroupData, LayerData};
use mpaint_gpu::{
    FrameShow, GpuCanvas, GpuContext, GroupShow, LayerId, LayerInfo, LayerProps, LayerTiles,
    RenderTarget,
};

use crate::Error;
use crate::timelapse::Recorder;

/// How far ahead of the pen a painting stroke is guessed by default, in
/// milliseconds: about one frame at 60 Hz, less than the usual time from pen
/// to screen, so the guess rarely overshoots. See [`Canvas::set_prediction`].
pub const DEFAULT_PREDICTION_MS: f32 = 12.0;

/// Size and background of a new canvas.
#[derive(Clone, Copy, Debug)]
pub struct CanvasSpec {
    pub width: u32,
    pub height: u32,
    pub background: Color,
}

impl CanvasSpec {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            background: Color::WHITE,
        }
    }

    pub fn background(mut self, c: Color) -> Self {
        self.background = c;
        self
    }
}

/// Where a canvas is shown.
pub enum Target {
    /// A platform surface: an Android `Surface`, a window.
    Surface {
        surface: mpaint_gpu::wgpu::Surface<'static>,
        width: u32,
        height: u32,
    },
    /// A ring of textures the platform shows in turn, such as iOS
    /// `IOSurface`s. After each frame the callback gets the index drawn.
    Textures(Vec<mpaint_gpu::wgpu::Texture>),
    /// Frames in memory, for platforms that show a pixel buffer (Linux and
    /// Windows desktops): after each frame, [`Canvas::copy_pixels`] gives
    /// the latest one, RGBA8, and the callback gets index 0.
    Pixels { width: u32, height: u32 },
}

/// Called on the render thread after a frame is finished, with the index of
/// the texture drawn (always 0 for a surface).
pub type FrameCallback = Box<dyn Fn(u32) + Send + Sync>;

/// Numbers for benchmarks and the debug overlay.
#[derive(Clone, Copy, Debug, Default)]
pub struct CanvasStats {
    pub frames: u64,
    pub dabs: u64,
    /// Time from samples reaching the engine to their frame being finished,
    /// averaged over recent frames. It does not include the platform's input
    /// delay or the display's scan-out.
    pub input_to_frame_ms: f32,
    pub input_to_frame_max_ms: f32,
    pub frame_ms: f32,
    pub layer_tiles: u32,
    pub gpu_bytes: u64,
    pub undo_steps: u32,
    pub redo_steps: u32,
    /// Goes up whenever the layer list or a layer's properties change.
    pub layers_revision: u64,
    /// Time the last frame waited for the display to free a buffer. Part of
    /// input-to-frame; on a 60 Hz screen it can reach about 16 ms.
    pub wait_ms: f32,
    /// Bytes held by layers, undo history and the stroke in progress.
    pub memory_bytes: u64,
    /// The cap set with [`Canvas::set_memory_budget`]; `u64::MAX` when none.
    pub memory_budget: u64,
    /// Timelapse frames on disk in the folder being recorded to; 0 when not
    /// recording.
    pub timelapse_frames: u32,
}

impl CanvasStats {
    /// True when the drawing uses nine tenths of its memory budget or more,
    /// so only the last few undo steps are kept.
    pub fn memory_tight(&self) -> bool {
        self.memory_budget > 0
            && self.memory_budget != u64::MAX
            && self.memory_bytes >= self.memory_budget / 10 * 9
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StrokeMode {
    Paint,
    Erase,
    Smudge,
    /// Copies paint from this many whole pixels away (dab minus source).
    Clone(i32, i32),
    /// Wet paint that keeps moving and dries (see `mpaint_core::wet`), with
    /// this much water in percent.
    Wet(u8),
}

impl StrokeMode {
    /// Smudge and clone dabs read the layer as they go, so they get no
    /// mirrored or wrapped copies.
    fn reads_layer(self) -> bool {
        matches!(
            self,
            StrokeMode::Smudge | StrokeMode::Clone(..) | StrokeMode::Wet(_)
        )
    }
}

enum Command {
    SetBrush(Box<Brush>),
    SetTip(Option<Arc<mpaint_core::Tip>>),
    SetColor(Color),
    BeginStroke(LayerId, StrokeMode),
    AddLayer(LayerId, usize),
    DuplicateLayer(LayerId, LayerId),
    SetBackground(Color),
    RemoveLayer(LayerId),
    MoveLayer(LayerId, usize),
    SetLayerProps(LayerId, LayerProps, bool),
    RecordLayerProps(LayerId, LayerProps),
    Undo,
    Redo,
    SetHistoryLimit(usize),
    Samples(Vec<PenSample>, Instant),
    EndStroke,
    CancelStroke,
    ClearLayer(LayerId),
    AttachTarget(Target),
    DetachTarget(Sender<()>),
    SetView(ViewTransform),
    ResizeTarget(u32, u32),
    SetDesk(Color),
    SetPixelView(bool),
    SetPrediction(f32),
    SetMemoryBudget(u64),
    SnapShape(Sender<u32>),
    SetSymmetry(Symmetry),
    SetWrap(bool),
    SetGuides(Guides),
    Timelapse(
        Option<(std::path::PathBuf, u32)>,
        Sender<Result<u32, Error>>,
    ),
    Redraw,
    SetFrames(Option<HashMap<LayerId, FrameShow>>),
    Sync(Sender<()>),
    Snapshot(Sender<Result<Vec<u8>, Error>>),
    ReadLayers(Sender<Result<Vec<LayerTiles>, Error>>),
    Pick(f32, f32, Sender<Result<Option<Color>, Error>>),
    Fill(LayerId, f32, f32, u8, bool),
    Edit(LayerId, Box<Edit>),
    SetGroups(HashMap<u32, GroupShow>),
    LiquifyBegin(LayerId, Sender<bool>),
    Liquify(LiquifyMove),
    LiquifyWarp(Box<mpaint_core::Warp>),
    LiquifyEnd(bool),
    BeginTransform(LayerId),
    SetTransform(ViewTransform),
    EndTransform(bool),
    Select(SelectOp),
    ClearSelected(LayerId),
    StrokeLayer(LayerId, bool, Sender<bool>),
    SetFillGap(u32),
    Adjust(LayerId, Option<Box<Filter>>, bool),
    EditStrokes(LayerId, Box<VectorEdit>),
    Shutdown,
}

fn group_shows(groups: &[GroupData]) -> HashMap<u32, GroupShow> {
    groups
        .iter()
        .map(|g| {
            (
                g.id,
                GroupShow {
                    visible: g.visible,
                    opacity: g.opacity,
                },
            )
        })
        .collect()
}

/// One liquify brush move, in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiquifyMove {
    pub x: f32,
    pub y: f32,
    /// How far the brush moved since the last move.
    pub dx: f32,
    pub dy: f32,
    pub radius: f32,
    /// 0 to 1.
    pub strength: f32,
    pub mode: LiquifyMode,
}

impl From<SelectMode> for mpaint_core::selection::CombineMode {
    fn from(m: SelectMode) -> Self {
        match m {
            SelectMode::Replace => Self::Replace,
            SelectMode::Add => Self::Add,
            SelectMode::Subtract => Self::Subtract,
        }
    }
}

/// How a new lasso combines with the selection already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SelectMode {
    /// The lasso becomes the selection.
    #[default]
    Replace,
    /// The lasso is added to it.
    Add,
    /// The lasso is taken away from it.
    Subtract,
}

#[derive(Debug)]
enum SelectOp {
    Set(Option<Arc<Selection>>),
    Lasso(Vec<[f32; 2]>, SelectMode),
    Wand {
        layer: LayerId,
        x: f32,
        y: f32,
        tolerance: u8,
        all_layers: bool,
        mode: SelectMode,
        /// Every matching pixel, not only those joined to the one tapped.
        anywhere: bool,
    },
    Feather(f32),
    All,
    Invert,
}

struct Shared {
    stats: Mutex<CanvasStats>,
    layers: Mutex<Vec<LayerInfo>>,
    on_frame: Mutex<Option<Arc<FrameCallback>>>,
    names: Mutex<HashMap<LayerId, String>>,
    selection: Mutex<Option<Arc<Selection>>>,
    /// The latest frame of a [`Target::Pixels`] target: RGBA8, width, height.
    pixels: Mutex<(Vec<u8>, u32, u32)>,
    /// Layer groups.
    groups: Mutex<Vec<GroupData>>,
    /// The app's notes, kept with the drawing.
    app_notes: Mutex<String>,
    /// Each stroke layer's strokes, encoded, as of the last command.
    strokes: Mutex<HashMap<LayerId, Arc<Vec<u8>>>>,
}

/// A canvas. Cheap calls that queue work for the canvas's render thread.
pub struct Canvas {
    tx: Sender<Command>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    size: (u32, u32),
    /// The paper colour, as last set.
    background: Mutex<Color>,
    next_layer: AtomicU64,
}

impl Canvas {
    pub(crate) fn spawn(
        ctx: Arc<GpuContext>,
        spec: CanvasSpec,
        doc: Option<Document>,
    ) -> Result<Canvas, Error> {
        // Made here so size errors reach the caller.
        let mut gpu = GpuCanvas::new(&ctx, spec.width, spec.height, spec.background)?;
        let mut names = HashMap::new();
        let mut groups = Vec::new();
        let mut app_notes = String::new();
        if let Some(mut doc) = doc {
            groups = std::mem::take(&mut doc.groups);
            app_notes = std::mem::take(&mut doc.app_notes);
            gpu.set_groups(group_shows(&groups));
            let (w, h) = (doc.width, doc.height);
            if (w, h) != (spec.width, spec.height) {
                return Err(Error::SizeMismatch(spec.width, spec.height, w, h));
            }
            let (tiles, layer_names): (Vec<LayerTiles>, Vec<String>) = doc
                .layers
                .into_iter()
                .map(|l| {
                    (
                        LayerTiles {
                            id: 0,
                            props: LayerProps {
                                opacity: l.opacity,
                                visible: l.visible,
                                blend: l.blend,
                                clipped: l.clipped,
                                alpha_locked: l.alpha_locked,
                                mask: l.mask,
                                group: l.group,
                            },
                            tiles: l.tiles.into_iter().collect(),
                            data: l.strokes.map(Arc::new),
                        },
                        l.name,
                    )
                })
                .unzip();
            let ids = gpu.load_layers(&ctx, tiles)?;
            names.extend(ids.into_iter().zip(layer_names));
        }
        let (tx, rx) = crossbeam_channel::unbounded();
        let shared = Arc::new(Shared {
            stats: Mutex::new(CanvasStats::default()),
            layers: Mutex::new(gpu.layers()),
            on_frame: Mutex::new(None),
            names: Mutex::new(names),
            selection: Mutex::new(None),
            pixels: Mutex::new((Vec::new(), 0, 0)),
            groups: Mutex::new(groups),
            app_notes: Mutex::new(app_notes),
            strokes: Mutex::new(HashMap::new()),
        });
        let next_layer = AtomicU64::new(gpu.layers().iter().map(|l| l.id).max().unwrap_or(0) + 1);
        let worker = Worker {
            ctx,
            gpu,
            rx,
            shared: Arc::clone(&shared),
            brush: Brush::default(),
            color: Color::BLACK,
            stroke: None,
            target: None,
            ring_index: 0,
            view: ViewTransform::IDENTITY,
            dirty: false,
            pending_inputs: Vec::new(),
            predict_ms: DEFAULT_PREDICTION_MS,
            stroke_mode: None,
            stroke_samples: Vec::new(),
            stroke_fed: Vec::new(),
            loosened: None,
            shape: None,
            symmetry: Symmetry::default(),
            wrap: false,
            timelapse: None,
            frame_due: false,
            liquify: None,
            wet: None,
            fill_gap: 0,
            tip: None,
            guides: Guides::default(),
            assist: None,
            pixels: None,
            pending_dabs: Vec::new(),
            latencies: Vec::new(),
        };
        let thread = std::thread::Builder::new()
            .name("mpaint-canvas".into())
            .spawn(move || worker.run())
            .map_err(|e| Error::Thread(e.to_string()))?;
        Ok(Canvas {
            tx,
            shared,
            thread: Some(thread),
            size: (spec.width, spec.height),
            background: Mutex::new(spec.background.sanitized()),
            next_layer,
        })
    }

    fn send(&self, c: Command) {
        // A send only fails after shutdown, when there is nothing left to do.
        let _ = self.tx.send(c);
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn set_brush(&self, brush: Brush) {
        self.send(Command::SetBrush(Box::new(brush.sanitized())));
    }

    /// Gives this and every later brush a picture tip, until set back to
    /// `None` for round. A brush given with its own tip keeps that one.
    pub fn set_brush_tip(&self, tip: Option<mpaint_core::Tip>) {
        self.send(Command::SetTip(tip.map(Arc::new)));
    }

    pub fn set_color(&self, color: Color) {
        self.send(Command::SetColor(color.sanitized()));
    }

    /// Layers bottom first, as of the last command the render thread
    /// finished. Changes show `CanvasStats::layers_revision` going up.
    pub fn layers(&self) -> Vec<LayerInfo> {
        self.shared
            .layers
            .lock()
            .map(|l| l.clone())
            .unwrap_or_default()
    }

    /// Adds an empty layer at `index` (bottom is 0; clamped) and returns its
    /// id at once. Undoable.
    pub fn add_layer(&self, index: usize) -> LayerId {
        let id = self.next_layer.fetch_add(1, Ordering::Relaxed);
        self.send(Command::AddLayer(id, index));
        id
    }

    /// Adds a copy of a layer, with its pixels, properties and name (plus
    /// " copy"), just above it, and returns the copy's id at once. Undoable.
    pub fn duplicate_layer(&self, layer: LayerId) -> LayerId {
        let id = self.next_layer.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut names) = self.shared.names.lock() {
            let name = names
                .get(&layer)
                .cloned()
                .unwrap_or_else(|| format!("Layer {layer}"));
            names.insert(id, format!("{name} copy"));
        }
        self.send(Command::DuplicateLayer(layer, id));
        id
    }

    /// The paper colour under every layer.
    pub fn background(&self) -> Color {
        self.background.lock().map(|c| *c).unwrap_or(Color::WHITE)
    }

    /// Changes the paper colour (not an undo step). It is saved with the
    /// drawing.
    pub fn set_background(&self, c: Color) {
        let c = c.sanitized();
        if let Ok(mut b) = self.background.lock() {
            *b = c;
        }
        self.send(Command::SetBackground(c));
    }

    /// Removes a layer. Undoable. The last layer stays.
    pub fn remove_layer(&self, id: LayerId) {
        self.send(Command::RemoveLayer(id));
    }

    /// Moves a layer to `index` (bottom is 0). Undoable.
    pub fn move_layer(&self, id: LayerId, index: usize) {
        self.send(Command::MoveLayer(id, index));
    }

    /// Changes opacity, visibility or blend mode. With `record` the change is
    /// an undo step; while a slider moves, send `record = false` and call
    /// [`Canvas::record_layer_props`] with the old values when it stops.
    pub fn set_layer_props(&self, id: LayerId, props: LayerProps, record: bool) {
        self.send(Command::SetLayerProps(id, props, record));
    }

    pub fn record_layer_props(&self, id: LayerId, before: LayerProps) {
        self.send(Command::RecordLayerProps(id, before));
    }

    /// Starts a stroke on a layer. Any stroke in progress is cancelled.
    pub fn begin_stroke(&self, layer: LayerId) {
        self.send(Command::BeginStroke(layer, StrokeMode::Paint));
    }

    /// Starts an eraser stroke on a layer, using the current brush's shape.
    pub fn begin_erase(&self, layer: LayerId) {
        self.send(Command::BeginStroke(layer, StrokeMode::Erase));
    }

    /// Starts a smudge stroke on a layer: the current brush's shape drags
    /// the paint under it along the stroke. Its flow and pressure set how
    /// strongly. Undoable.
    pub fn begin_smudge(&self, layer: LayerId) {
        self.send(Command::BeginStroke(layer, StrokeMode::Smudge));
    }

    /// Starts a clone stroke on a layer: the current brush's shape copies
    /// the layer's paint from `offset` pixels away (dab position minus
    /// source, rounded to whole pixels), by its flow and pressure. Undoable.
    /// Starts a wet paint stroke: the paint keeps spreading, runs to its
    /// edges and dries over a few seconds after it goes down, and strokes
    /// made while it is wet mix with it. `wetness` (0 to 1) is how much
    /// water the brush carries. All paint put down while the layer is wet
    /// becomes one undo step once it dries (or at once, when anything else
    /// is done to the drawing). Not on stroke layers.
    pub fn begin_wet(&self, layer: LayerId, wetness: f32) {
        let w = if wetness.is_finite() {
            wetness.clamp(0.05, 1.0)
        } else {
            0.7
        };
        self.send(Command::BeginStroke(
            layer,
            StrokeMode::Wet((w * 100.0) as u8),
        ));
    }

    pub fn begin_clone(&self, layer: LayerId, offset: [f32; 2]) {
        let fix = |v: f32| {
            if v.is_finite() {
                v.round().clamp(-1e6, 1e6) as i32
            } else {
                0
            }
        };
        self.send(Command::BeginStroke(
            layer,
            StrokeMode::Clone(fix(offset[0]), fix(offset[1])),
        ));
    }

    /// Wrap-around: strokes that leave one edge come back in at the other,
    /// and the view shows the drawing repeated on every side, for seamless
    /// patterns and textures.
    pub fn set_wrap(&self, on: bool) {
        self.send(Command::SetWrap(on));
    }

    /// Undoes the last change. A stroke in progress is cancelled.
    pub fn undo(&self) {
        self.send(Command::Undo);
    }

    pub fn redo(&self) {
        self.send(Command::Redo);
    }

    /// How many undo steps to keep (at least 1). History is also capped by
    /// memory.
    pub fn set_history_limit(&self, steps: usize) {
        self.send(Command::SetHistoryLimit(steps));
    }

    /// How far ahead of the pen, in milliseconds, to draw a guess of where
    /// a painting stroke is going (0 turns it off, at most 50). The guess is
    /// only shown, and the next samples replace it. Default
    /// [`DEFAULT_PREDICTION_MS`].
    pub fn set_prediction(&self, ms: f32) {
        self.send(Command::SetPrediction(ms));
    }

    /// Repeats every following stroke mirrored or turned round a centre
    /// (see [`Symmetry`]). Painting and erasing repeat; smudging doesn't.
    pub fn set_symmetry(&self, symmetry: Symmetry) {
        self.send(Command::SetSymmetry(symmetry));
    }

    /// Shows nothing itself (apps draw the guide lines), but with
    /// `assist` on, each following stroke runs straight along the guide
    /// direction it starts closest to: grid lines, isometric lines, or
    /// lines to a vanishing point.
    pub fn set_guides(&self, guides: Guides) {
        self.send(Command::SetGuides(guides));
    }

    /// Records a timelapse: after each finished change (a stroke, a fill,
    /// an undo...) a picture of the canvas, at most `max_side` pixels on its
    /// longer side, is written to `dir` as `frame_000000.jpg` and on, after
    /// any frames already there, so one folder per drawing keeps growing
    /// across sessions. Frames are written on a thread of their own; if
    /// the disk falls behind, a frame is skipped rather than drawing
    /// waiting. Returns the number of frames in the folder.
    pub fn start_timelapse(
        &self,
        dir: impl Into<std::path::PathBuf>,
        max_side: u32,
    ) -> Result<u32, Error> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::Timelapse(Some((dir.into(), max_side)), tx));
        rx.recv().map_err(|_| Error::CanvasGone)?
    }

    /// Stops recording once the frames already taken are on disk. Returns
    /// how many frames the folder holds.
    pub fn stop_timelapse(&self) -> Result<u32, Error> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::Timelapse(None, tx));
        rx.recv().map_err(|_| Error::CanvasGone)?
    }

    /// QuickShape: turns the stroke in progress into the line, ellipse or
    /// box it looks like, drawn with the same brush, and returns which (see
    /// [`mpaint_core::Shape::kind`]; 0 when it looks like free drawing and
    /// stays as it is). Call it when the pen holds still before lifting.
    /// A snapped line keeps following the pen until it lifts.
    pub fn snap_shape(&self) -> u32 {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::SnapShape(tx));
        rx.recv_timeout(Duration::from_secs(2)).unwrap_or(0)
    }

    /// Caps the memory, in bytes, that layers and undo history may take
    /// (at least 16 MiB). Past it, the oldest undo steps are dropped; see
    /// [`CanvasStats::memory_tight`].
    pub fn set_memory_budget(&self, bytes: u64) {
        self.send(Command::SetMemoryBudget(bytes));
    }

    /// Adds samples, in canvas pixels, to the stroke in progress.
    pub fn push_samples(&self, samples: Vec<PenSample>) {
        if !samples.is_empty() {
            self.send(Command::Samples(samples, Instant::now()));
        }
    }

    pub fn end_stroke(&self) {
        self.send(Command::EndStroke);
    }

    pub fn cancel_stroke(&self) {
        self.send(Command::CancelStroke);
    }

    pub fn clear_layer(&self, layer: LayerId) {
        self.send(Command::ClearLayer(layer));
    }

    /// Shows the canvas on a target. Replaces any earlier target.
    pub fn attach(&self, target: Target) {
        self.send(Command::AttachTarget(target));
    }

    /// Stops drawing to the target and waits until the render thread has let
    /// go of it, so the platform can free it safely.
    pub fn detach(&self) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::DetachTarget(tx));
        let _ = rx.recv_timeout(Duration::from_secs(2));
    }

    /// Sets the canvas-to-target transform in target pixels.
    pub fn set_view(&self, view: ViewTransform) {
        if view.is_valid() {
            self.send(Command::SetView(view));
        }
    }

    /// Tells a surface target its new size in pixels.
    pub fn resize_target(&self, width: u32, height: u32) {
        self.send(Command::ResizeTarget(width, height));
    }

    /// Colour around the canvas.
    pub fn set_desk_color(&self, color: Color) {
        self.send(Command::SetDesk(color));
    }

    pub fn redraw(&self) {
        self.send(Command::Redraw);
    }

    /// Shows every drawing pixel as a sharp square when zoomed in, for pixel
    /// art. Only the screen changes.
    pub fn set_pixel_view(&self, on: bool) {
        self.send(Command::SetPixelView(on));
    }

    /// Copies the latest frame of a [`Target::Pixels`] target into `dst`
    /// (RGBA8, row by row) and returns its size, or None if there is no
    /// frame or `dst` is too small.
    pub fn copy_pixels(&self, dst: &mut [u8]) -> Option<(u32, u32)> {
        let p = self.shared.pixels.lock().ok()?;
        let (px, w, h) = &*p;
        if px.is_empty() {
            return None;
        }
        dst.get_mut(..px.len())?.copy_from_slice(px);
        Some((*w, *h))
    }

    /// Size of the latest pixel frame, (0, 0) if none.
    pub fn pixels_size(&self) -> (u32, u32) {
        self.shared
            .pixels
            .lock()
            .map(|p| (p.1, p.2))
            .unwrap_or((0, 0))
    }

    /// Called after every finished frame, on the render thread.
    pub fn on_frame(&self, callback: Option<FrameCallback>) {
        if let Ok(mut f) = self.shared.on_frame.lock() {
            *f = callback.map(Arc::new);
        }
    }

    pub fn stats(&self) -> CanvasStats {
        self.shared.stats.lock().map(|s| *s).unwrap_or_default()
    }

    /// A layer's name. Layers that were never named are called "Layer"
    /// and their id.
    pub fn layer_name(&self, id: LayerId) -> String {
        self.shared
            .names
            .lock()
            .ok()
            .and_then(|n| n.get(&id).cloned())
            .unwrap_or_else(|| format!("Layer {id}"))
    }

    /// Renames a layer (not undoable). Names are cut to 256 characters.
    pub fn set_layer_name(&self, id: LayerId, name: &str) {
        let name: String = name.chars().filter(|c| !c.is_control()).take(256).collect();
        if let Ok(mut n) = self.shared.names.lock() {
            n.insert(id, name);
        }
        if let Ok(mut s) = self.shared.stats.lock() {
            s.layers_revision += 1;
        }
    }

    /// The drawing as a [`Document`], waiting for queued work first. A
    /// stroke still in progress is left out. Reads every tile back from the
    /// GPU, so it takes a moment on big canvases.
    pub fn document(&self) -> Result<Document, Error> {
        Ok(self.document_with_ids()?.0)
    }

    /// The drawing, and each layer's id in the same order.
    fn document_with_ids(&self) -> Result<(Document, Vec<LayerId>), Error> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::ReadLayers(tx));
        let layers = rx.recv().map_err(|_| Error::CanvasGone)??;
        let ids = layers.iter().map(|l| l.id).collect();
        let doc = Document {
            width: self.size.0,
            height: self.size.1,
            groups: self.groups(),
            app_notes: self.app_notes(),
            background: self.background(),
            layers: layers
                .into_iter()
                .map(|l| LayerData {
                    name: self.layer_name(l.id),
                    opacity: l.props.opacity,
                    visible: l.props.visible,
                    blend: l.props.blend,
                    clipped: l.props.clipped,
                    alpha_locked: l.props.alpha_locked,
                    mask: l.props.mask,
                    group: l.props.group,
                    tiles: l.tiles.into_iter().collect(),
                    strokes: l.data.map(|d| d.as_ref().clone()),
                })
                .collect(),
        };
        Ok((doc, ids))
    }

    /// Shows only these layers (an animation's frames), each with an
    /// opacity and an onion-skin tint, instead of the visible layers; the
    /// layers themselves don't change. `None` shows them as they are.
    pub fn set_frames(&self, frames: Option<&[(LayerId, FrameShow)]>) {
        self.send(Command::SetFrames(
            frames.map(|f| f.iter().copied().collect()),
        ));
    }

    /// Saves an animation whose frames are the layers `frames`, in play
    /// order, each shown alone over the background with the layers in
    /// `always`, at most `max_side` pixels across. By the path's ending:
    /// `.gif` a looping GIF and `.png` or `.apng` a looping animated PNG at
    /// `fps`, `.zip` numbered PNGs, `.pdf` one page per frame; any other
    /// path is a folder that gets `frame_000000.jpg` and on, for a video
    /// encoder. Returns the files written. Call it off the UI thread.
    pub fn export_animation(
        &self,
        path: impl AsRef<Path>,
        frames: &[LayerId],
        always: &[LayerId],
        fps: f32,
        max_side: u32,
    ) -> Result<Vec<std::path::PathBuf>, Error> {
        let path = path.as_ref();
        let (doc, ids) = self.document_with_ids()?;
        let index = |id: &LayerId| ids.iter().position(|i| i == id);
        let frame_idx: Vec<usize> = frames.iter().filter_map(index).collect();
        let always_idx: Vec<usize> = always.iter().filter_map(index).collect();
        let pictures = mpaint_format::animation_frames(&doc, &frame_idx, &always_idx, max_side);
        if pictures.is_empty() {
            return Err(FormatError::Invalid("no frames".into()).into());
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        let bytes = match ext.as_deref() {
            Some("gif") => mpaint_format::encode_gif(&pictures, fps)?,
            Some("png" | "apng") => mpaint_format::encode_apng(&pictures, fps)?,
            Some("zip") => mpaint_format::encode_png_frames_zip(&pictures)?,
            Some("pdf") => mpaint_format::encode_pdf(&pictures, 300)?,
            _ => return Ok(mpaint_format::write_jpeg_frames(path, &pictures)?),
        };
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, path)?;
        Ok(vec![path.to_path_buf()])
    }

    /// Writes every layer as its own full-size, see-through PNG, all in one
    /// zip at `path`, bottom layer first and named by place and name.
    pub fn export_layers(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        let path = path.as_ref();
        let bytes = mpaint_format::encode_layers_zip(&self.document()?)?;
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, path)?;
        Ok(())
    }

    /// Writes an `.svg` or a `.pdf` with sharp lines: stroke layers become
    /// outlines that stay crisp at any size, other layers go in as
    /// pictures. With `transparent`, the background colour is left out.
    pub fn export_vector(&self, path: impl AsRef<Path>, transparent: bool) -> Result<(), Error> {
        let path = path.as_ref();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if ext != "svg" && ext != "pdf" {
            return Err(Error::UnknownFileType(path.display().to_string()));
        }
        let doc = self.document()?;
        let bytes = if ext == "svg" {
            mpaint_format::encode_svg(&doc, transparent)?
        } else {
            mpaint_format::encode_vector_pdf(&doc, transparent, 300)?
        };
        let mut part = path.as_os_str().to_owned();
        part.push(".part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, path)?;
        Ok(())
    }

    /// Saves the drawing by the path's extension: `.mpaint`, `.ora`, `.psd`,
    /// `.png`, `.jpg`, `.tif` or `.pdf` (the last two at 300 dots per inch). The render thread is busy only while tiles are read back;
    /// compressing and writing happen on the calling thread, so call this
    /// off the UI thread.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        self.save_with(path, false)
    }

    /// Like [`Canvas::save`]; with `transparent`, a PNG leaves out the
    /// background colour.
    pub fn save_with(&self, path: impl AsRef<Path>, transparent: bool) -> Result<(), Error> {
        let path = path.as_ref();
        // Check the name before the slow read-back.
        mpaint_format::FileKind::from_path(path)
            .ok_or_else(|| Error::UnknownFileType(path.display().to_string()))?;
        crate::write_document(&self.document()?, path, transparent)
    }

    /// Starts moving, scaling or rotating a layer. Until
    /// [`Canvas::end_transform`] the layer is shown through
    /// [`Canvas::set_transform`]. Any other change to the drawing applies
    /// the transform first; undo cancels it.
    pub fn begin_transform(&self, layer: LayerId) {
        self.send(Command::BeginTransform(layer));
    }

    /// The map from the layer as it was to where it is shown, in canvas
    /// pixels.
    pub fn set_transform(&self, m: ViewTransform) {
        self.send(Command::SetTransform(m));
    }

    /// Applies the transform (one undo step) or, with `apply` false, puts
    /// the layer back as it was.
    pub fn end_transform(&self, apply: bool) {
        self.send(Command::EndTransform(apply));
    }

    /// Selects the area inside a closed outline of canvas points, or adds it
    /// to or takes it from the selection. While something is selected,
    /// painting, erasing, smudging, filling and [`Canvas::clear_selected`]
    /// work only inside it, and a transform moves only what is selected.
    /// Selections are not undo steps.
    pub fn select_lasso(&self, points: &[[f32; 2]], mode: SelectMode) {
        self.send(Command::Select(SelectOp::Lasso(points.to_vec(), mode)));
    }

    /// Selects the area around (`x`, `y`) whose colour is within
    /// `tolerance` of it, on `layer` or on everything shown.
    pub fn select_wand(
        &self,
        layer: LayerId,
        x: f32,
        y: f32,
        tolerance: u8,
        all_layers: bool,
        mode: SelectMode,
    ) {
        self.send(Command::Select(SelectOp::Wand {
            layer,
            x,
            y,
            tolerance,
            all_layers,
            mode,
            anywhere: false,
        }));
    }

    /// Selects every pixel of the colour at (x, y), wherever it is, within
    /// `tolerance` (0 to 255), with a soft edge.
    pub fn select_color_range(
        &self,
        layer: LayerId,
        x: f32,
        y: f32,
        tolerance: u8,
        all_layers: bool,
        mode: SelectMode,
    ) {
        self.send(Command::Select(SelectOp::Wand {
            layer,
            x,
            y,
            tolerance,
            all_layers,
            mode,
            anywhere: true,
        }));
    }

    /// Lets a fill close gaps in the lines up to this many pixels wide, so
    /// it doesn't run out of a shape whose outline doesn't quite meet. 0
    /// (the default) is an ordinary fill.
    pub fn set_fill_gap(&self, pixels: u32) {
        self.send(Command::SetFillGap(pixels.min(32)));
    }

    /// Softens the selection's edge over about `radius` pixels.
    pub fn feather_selection(&self, radius: f32) {
        self.send(Command::Select(SelectOp::Feather(radius)));
    }

    /// Applies an adjustment or filter, a gradient or a picture to a layer,
    /// inside the selection if there is one. One undo step.
    pub fn edit(&self, layer: LayerId, edit: Edit) {
        self.send(Command::Edit(layer, Box::new(edit)));
    }

    /// Starts warping `layer` with the liquify brush. Returns false when the
    /// layer doesn't exist. Moves show at once; [`Canvas::liquify_end`]
    /// keeps them as one undo step or puts the layer back.
    pub fn liquify_begin(&self, layer: LayerId) -> bool {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::LiquifyBegin(layer, tx));
        rx.recv().unwrap_or(false)
    }

    /// One liquify brush move.
    pub fn liquify(&self, m: LiquifyMove) {
        self.send(Command::Liquify(m));
    }

    /// Replaces the liquify so far with a whole-layer warp: a mesh or pins
    /// (see [`mpaint_core::Warp`]), measured from the layer as it was when
    /// the liquify started. Send it again as the points move.
    pub fn liquify_warp(&self, warp: mpaint_core::Warp) {
        self.send(Command::LiquifyWarp(Box::new(warp)));
    }

    /// Ends the liquify: `keep` makes it one undo step, otherwise the layer
    /// goes back to how it was.
    pub fn liquify_end(&self, keep: bool) {
        self.send(Command::LiquifyEnd(keep));
    }

    /// The app's own notes kept with the drawing (JSON text, or empty).
    /// Makes `layer` a stroke layer (`on`): its strokes are kept, to be
    /// moved, reshaped, recoloured or deleted later with
    /// [`Canvas::edit_strokes`]. Only an empty layer can become one. Off
    /// keeps the pixels and forgets the strokes. Undoable. Returns whether
    /// the layer is now as asked.
    pub fn set_stroke_layer(&self, layer: LayerId, on: bool) -> bool {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::StrokeLayer(layer, on, tx));
        rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false)
    }

    /// Makes an empty `layer` an adjustment layer that changes the colours
    /// of everything below it with `filter` (a colour filter: hue, curves,
    /// levels, a gradient map and the like), or changes its adjustment.
    /// `None` makes it a plain layer again. Shown at once and changeable
    /// later without touching any paint. With `record` it is an undo step;
    /// send the steps of a slider without it, then the last one with it.
    pub fn set_adjustment(&self, layer: LayerId, filter: Option<Filter>, record: bool) {
        self.send(Command::Adjust(layer, filter.map(Box::new), record));
    }

    /// Adds an adjustment layer at `index` and returns its id.
    pub fn add_adjustment_layer(&self, index: usize, filter: Filter) -> LayerId {
        let id = self.add_layer(index);
        self.set_adjustment(id, Some(filter), false);
        id
    }

    /// An adjustment layer's colour change, once the commands sent so far
    /// are done; `None` for any other layer.
    pub fn adjustment(&self, layer: LayerId) -> Option<Filter> {
        self.sync();
        self.shared
            .strokes
            .lock()
            .ok()
            .and_then(|m| m.get(&layer).cloned())
            .and_then(|d| mpaint_core::adjust::decode(&d))
    }

    /// Whether `layer` is a stroke layer.
    pub fn is_stroke_layer(&self, layer: LayerId) -> bool {
        self.layers().iter().any(|l| l.id == layer && l.has_data)
    }

    /// A stroke layer's strokes, bottom first, once the commands sent so
    /// far are done. Empty for a plain layer.
    pub fn strokes(&self, layer: LayerId) -> Vec<VectorStroke> {
        self.sync();
        self.shared
            .strokes
            .lock()
            .ok()
            .and_then(|m| m.get(&layer).cloned())
            .and_then(|d| vector::decode(&d))
            .unwrap_or_default()
    }

    /// Changes some strokes of a stroke layer and draws the layer again,
    /// as one undo step.
    pub fn edit_strokes(&self, layer: LayerId, edit: VectorEdit) {
        self.send(Command::EditStrokes(layer, Box::new(edit)));
    }

    pub fn app_notes(&self) -> String {
        self.shared
            .app_notes
            .lock()
            .map(|n| n.clone())
            .unwrap_or_default()
    }

    /// Replaces the app's notes, saved with the drawing in `.mpaint` files.
    /// Longer than [`mpaint_format::MAX_APP_NOTES`] bytes, they're dropped.
    pub fn set_app_notes(&self, notes: &str) {
        let notes = if notes.len() <= mpaint_format::MAX_APP_NOTES {
            notes.to_owned()
        } else {
            log::warn!("mpaint: app notes too long, not kept");
            String::new()
        };
        if let Ok(mut n) = self.shared.app_notes.lock() {
            *n = notes;
        }
    }

    /// The layer groups. Layers say which they are in by
    /// [`LayerProps::group`].
    pub fn groups(&self) -> Vec<GroupData> {
        self.shared
            .groups
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Replaces the layer groups: names, visibility, opacity and whether
    /// they are folded. Not an undo step; which group a layer is in is a
    /// layer setting and is undoable.
    pub fn set_groups(&self, groups: Vec<GroupData>) {
        let mut doc = Document::new(1, 1, Color::WHITE);
        doc.groups = groups;
        // The same checks as a file gets.
        let groups = match doc.validate() {
            Ok(()) => doc.groups,
            Err(_) => return,
        };
        self.send(Command::SetGroups(group_shows(&groups)));
        if let Ok(mut g) = self.shared.groups.lock() {
            *g = groups;
        }
    }

    /// Shorthand for [`Canvas::edit`] with a filter.
    pub fn apply_filter(&self, layer: LayerId, filter: Filter) {
        self.edit(layer, Edit::Filter(filter));
    }

    /// Waits until every command sent before it has been handled, so
    /// [`Canvas::selection`] and [`Canvas::layers`] are up to date.
    pub fn sync(&self) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::Sync(tx));
        let _ = rx.recv();
    }

    pub fn select_all(&self) {
        self.send(Command::Select(SelectOp::All));
    }

    /// Selects what was not selected (everything when nothing was).
    pub fn invert_selection(&self) {
        self.send(Command::Select(SelectOp::Invert));
    }

    /// Drops the selection: everything can be painted again.
    pub fn deselect(&self) {
        self.send(Command::Select(SelectOp::Set(None)));
    }

    /// Sets the selection directly. Ignored when its size is not the
    /// canvas size.
    pub fn set_selection(&self, selection: Option<Selection>) {
        self.send(Command::Select(SelectOp::Set(selection.map(Arc::new))));
    }

    /// The selection, as of the last command the render thread finished.
    pub fn selection(&self) -> Option<Arc<Selection>> {
        self.shared.selection.lock().ok().and_then(|s| s.clone())
    }

    /// Clears what is selected on `layer`, or all of it with no selection.
    /// Undoable.
    pub fn clear_selected(&self, layer: LayerId) {
        self.send(Command::ClearSelected(layer));
    }

    /// Bucket fill on `layer` at canvas position (`x`, `y`) with the current
    /// colour. The area is found in that layer, or in everything shown when
    /// `all_layers`, among colours within `tolerance` (0 to 255) of the
    /// tapped one. Undoable. Slow on big canvases (it reads them back).
    pub fn fill(&self, layer: LayerId, x: f32, y: f32, tolerance: u8, all_layers: bool) {
        self.send(Command::Fill(layer, x, y, tolerance, all_layers));
    }

    /// The colour shown at canvas position (`x`, `y`), for an eyedropper:
    /// all visible layers over the background. `None` outside the canvas.
    /// Waits for queued work first.
    pub fn pick_color(&self, x: f32, y: f32) -> Result<Option<Color>, Error> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::Pick(x, y, tx));
        rx.recv().map_err(|_| Error::CanvasGone)?
    }

    /// The whole canvas as straight RGBA8, waiting for queued work first.
    pub fn snapshot(&self) -> Result<Vec<u8>, Error> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Command::Snapshot(tx));
        rx.recv().map_err(|_| Error::CanvasGone)?
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Worker {
    ctx: Arc<GpuContext>,
    gpu: GpuCanvas,
    rx: Receiver<Command>,
    shared: Arc<Shared>,
    brush: Brush,
    color: Color,
    stroke: Option<StrokeBuilder>,
    target: Option<(RenderTarget, Vec<RenderTarget>)>,
    ring_index: usize,
    view: ViewTransform,
    dirty: bool,
    pending_inputs: Vec<Instant>,
    pending_dabs: Vec<mpaint_core::Dab>,
    latencies: Vec<f32>,
    /// How far ahead of the pen to draw a guess, in milliseconds; 0 is off.
    predict_ms: f32,
    /// The stroke in progress: its layer and kind, and its raw samples.
    stroke_mode: Option<(LayerId, StrokeMode)>,
    stroke_samples: Vec<PenSample>,
    /// The samples given to the brush so far (after guides), kept for a
    /// stroke layer.
    stroke_fed: Vec<PenSample>,
    /// On a stroke layer, the selection and alpha lock are set aside while
    /// a stroke is drawn, as they are when it is drawn again: the layer,
    /// its selection and its properties as they were.
    loosened: Option<(LayerId, Option<Arc<Selection>>, Option<LayerProps>)>,
    /// The shape the stroke snapped to, and the pressure it is drawn with.
    shape: Option<(Shape, f32)>,
    symmetry: Symmetry,
    wrap: bool,
    timelapse: Option<Recorder>,
    guides: Guides,
    /// Keeps the stroke in progress on a guide line.
    assist: Option<Assist>,
    /// The size of a [`Target::Pixels`] target.
    pixels: Option<(u32, u32)>,
    /// The picture changed since the last timelapse frame.
    frame_due: bool,
    /// A liquify in progress: its layer, the warp and the part not yet shown.
    liquify: Option<(LayerId, Liquify, Option<PixelRect>)>,
    /// Wet paint still moving: its layer, the paint and when it last moved.
    wet: Option<(LayerId, WetPaint, Instant)>,
    /// Gaps in lines a fill closes, in pixels.
    fill_gap: u32,
    /// The picture tip every brush gets, from `set_brush_tip`.
    tip: Option<Arc<mpaint_core::Tip>>,
}

impl Worker {
    fn run(mut self) {
        loop {
            // Wait for work. If the last frame couldn't be shown (the surface
            // wasn't ready), only wait a moment and try again, so a frame is
            // never held back until the next input.
            let first = if (self.dirty && self.target.is_some()) || self.wet.is_some() {
                let wait = if self.dirty { 4 } else { 30 };
                match self.rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(c) => Some(c),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => None,
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match self.rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            if let Some(first) = first
                && !self.handle(first)
            {
                return;
            }
            // Take everything already queued before drawing, so a burst of
            // samples becomes one stamp and one frame.
            while let Ok(next) = self.rx.try_recv() {
                if !self.handle(next) {
                    return;
                }
            }
            self.flush_dabs();
            self.flush_liquify();
            self.step_wet();
            if self.dirty {
                self.show_prediction();
                self.render();
            }
            self.timelapse_frame();
            self.publish_counters();
        }
    }

    /// Lets wet paint move on, shows what changed, and keeps it once dry.
    fn step_wet(&mut self) {
        let Some((layer, wet, last)) = &mut self.wet else {
            return;
        };
        let now = Instant::now();
        let dt = now.duration_since(*last).as_secs_f32();
        *last = now;
        let layer = *layer;
        if let Some(r) = wet.step(dt) {
            match self.gpu.preview_layer(
                &self.ctx,
                layer,
                wet.original(),
                wet.image(),
                (r.x0, r.y0, r.x1, r.y1),
            ) {
                Ok(changed) => self.dirty |= changed,
                Err(e) => log::warn!("mpaint: wet paint preview failed: {e}"),
            }
        }
        let painting = matches!(self.stroke_mode, Some((_, StrokeMode::Wet(_))));
        if !wet.is_wet() && !painting {
            self.end_wet();
        }
    }

    /// Dries wet paint at once and keeps it as one undo step.
    fn end_wet(&mut self) {
        let Some((layer, mut wet, _)) = self.wet.take() else {
            return;
        };
        if let Some(r) = wet.dry() {
            let _ = r;
        }
        if !wet.is_changed() {
            return;
        }
        let all = (0, 0, wet.width(), wet.height());
        // Back to the original without history, then the paint as one edit.
        if let Err(e) =
            self.gpu
                .preview_layer(&self.ctx, layer, wet.original(), wet.original(), all)
        {
            log::warn!("mpaint: wet paint reset failed: {e}");
        }
        let image = wet.image().to_vec();
        if let Err(e) = self.gpu.edit_layer(&self.ctx, layer, move |_, _, img| {
            if img.len() != image.len() {
                return false;
            }
            img.copy_from_slice(&image);
            true
        }) {
            log::warn!("mpaint: wet paint not kept: {e}");
        }
        self.dirty = true;
        self.frame_due = true;
    }

    /// Shows the part of a liquify changed since the last frame.
    fn flush_liquify(&mut self) {
        let Some((layer, l, pending)) = &mut self.liquify else {
            return;
        };
        let Some(r) = pending.take() else {
            return;
        };
        match self.gpu.preview_layer(
            &self.ctx,
            *layer,
            l.original(),
            l.image(),
            (r.x0, r.y0, r.x1, r.y1),
        ) {
            Ok(changed) => self.dirty |= changed,
            Err(e) => log::warn!("mpaint: liquify preview failed: {e}"),
        }
    }

    /// Ends a liquify in progress: keeps it as one undo step or puts the
    /// layer back as it was.
    fn end_liquify(&mut self, keep: bool) {
        let Some((layer, l, _)) = self.liquify.take() else {
            return;
        };
        if !l.is_changed() {
            return;
        }
        let all = (0, 0, l.width(), l.height());
        // Back to the original without history, then the warp as one edit.
        if let Err(e) = self
            .gpu
            .preview_layer(&self.ctx, layer, l.original(), l.original(), all)
        {
            log::warn!("mpaint: liquify reset failed: {e}");
        }
        self.dirty = true;
        if keep {
            let warped = l.image().to_vec();
            if self.gpu.layer_data(layer).is_some() {
                let mark = self.gpu.begin_batch();
                self.keep_liquify(layer, warped);
                if self.gpu.pushed_since(mark) {
                    self.gpu.set_layer_data(layer, None, true);
                }
                self.gpu.end_batch(mark);
                return;
            }
            self.keep_liquify(layer, warped);
        }
    }

    fn keep_liquify(&mut self, layer: LayerId, warped: Vec<u8>) {
        {
            if let Err(e) = self.gpu.edit_layer(&self.ctx, layer, move |_, _, img| {
                if img.len() != warped.len() {
                    return false;
                }
                img.copy_from_slice(&warped);
                true
            }) {
                log::warn!("mpaint: liquify not kept: {e}");
            }
        }
    }

    /// Draws a frame into memory for a [`Target::Pixels`] target.
    fn render_pixels(&mut self, w: u32, h: u32) {
        let started = Instant::now();
        let px = match self.gpu.render_pixels(&self.ctx, w, h, &self.view) {
            Ok(px) => px,
            Err(e) => {
                log::warn!("mpaint: frame not read back: {e}");
                return;
            }
        };
        if let Ok(mut p) = self.shared.pixels.lock() {
            *p = (px, w, h);
        }
        self.dirty = false;
        let done = Instant::now();
        for at in self.pending_inputs.drain(..) {
            self.latencies
                .push(done.duration_since(at).as_secs_f32() * 1000.0);
        }
        if self.latencies.len() > 120 {
            let cut = self.latencies.len() - 120;
            self.latencies.drain(..cut);
        }
        if let Ok(mut s) = self.shared.stats.lock() {
            s.frames += 1;
            s.frame_ms = done.duration_since(started).as_secs_f32() * 1000.0;
            if !self.latencies.is_empty() {
                s.input_to_frame_ms =
                    self.latencies.iter().sum::<f32>() / self.latencies.len() as f32;
                s.input_to_frame_max_ms = self.latencies.iter().copied().fold(0.0, f32::max);
            }
        }
        let cb = self.shared.on_frame.lock().ok().and_then(|f| f.clone());
        if let Some(cb) = cb {
            cb(0);
        }
    }

    /// Takes a timelapse frame once a change is finished: not mid-stroke or
    /// mid-transform, so no frame shows half a stroke.
    fn timelapse_frame(&mut self) {
        if !self.frame_due || self.stroke_mode.is_some() || self.gpu.is_transforming() {
            return;
        }
        let Some(max_side) = self.timelapse.as_ref().map(|r| r.max_side) else {
            self.frame_due = false;
            return;
        };
        self.frame_due = false;
        match self.gpu.read_pixels_scaled(&self.ctx, max_side) {
            Ok((px, w, h)) => {
                if let Some(r) = &mut self.timelapse {
                    r.offer(px, w, h);
                }
            }
            Err(e) => log::warn!("mpaint: timelapse frame not read: {e}"),
        }
    }

    /// Stamps the dabs gathered from queued samples in one GPU submission.
    fn flush_dabs(&mut self) {
        if !self.pending_dabs.is_empty() {
            let dabs = std::mem::take(&mut self.pending_dabs);
            let dabs = self.mirrored(dabs);
            if let Some((_, StrokeMode::Wet(w))) = self.stroke_mode {
                self.paint_wet(&dabs, w);
                return;
            }
            self.gpu.stamp(&self.ctx, &dabs);
            self.dirty = true;
        }
    }

    fn paint_wet(&mut self, dabs: &[mpaint_core::Dab], wetness: u8) {
        if let Some((_, wet, _)) = &mut self.wet {
            wet.paint(dabs, f32::from(wetness) / 100.0);
            self.dirty = true;
        }
    }

    /// The dabs with their symmetric copies. Smudge gets none: each smudge
    /// dab carries paint from the one before it.
    fn mirrored(&self, dabs: Vec<mpaint_core::Dab>) -> Vec<mpaint_core::Dab> {
        self.copies(dabs, self.stroke_mode.map(|(_, m)| m))
    }

    /// The dabs with their symmetric and wrapped-around copies, unless the
    /// stroke reads the layer as it goes.
    fn copies(
        &self,
        dabs: Vec<mpaint_core::Dab>,
        mode: Option<StrokeMode>,
    ) -> Vec<mpaint_core::Dab> {
        if mode.is_some_and(|m| matches!(m, StrokeMode::Smudge | StrokeMode::Clone(..))) {
            return dabs;
        }
        let dabs = if self.symmetry.is_off() {
            dabs
        } else {
            self.symmetry.apply(&dabs)
        };
        if self.wrap {
            let (w, h) = self.gpu.size();
            mpaint_core::wrap_around(&dabs, w as f32, h as f32)
        } else {
            dabs
        }
    }

    /// Starts a stroke on the GPU and its dab builder.
    fn start_stroke(&mut self, layer: LayerId, mode: StrokeMode) {
        self.stroke = None;
        self.assist = Assist::new(self.guides);
        let erase = matches!(
            mode,
            StrokeMode::Erase | StrokeMode::Smudge | StrokeMode::Clone(..)
        );
        if let StrokeMode::Wet(_) = mode {
            if self.wet.as_ref().is_some_and(|(l, _, _)| *l != layer) {
                self.end_wet();
            }
            if self.wet.is_none() {
                let (w, h) = self.gpu.size();
                let started = self
                    .gpu
                    .layer_image(&self.ctx, layer)
                    .ok()
                    .and_then(|img| WetPaint::new(w, h, img));
                self.wet = started.map(|p| (layer, p, Instant::now()));
            }
            self.stroke = self.wet.is_some().then(|| {
                StrokeBuilder::new(
                    self.brush.clone(),
                    StrokeOptions {
                        color: self.color,
                        ..Default::default()
                    },
                )
            });
            return;
        }
        match mode {
            StrokeMode::Erase => {
                self.gpu.begin_erase(layer);
                self.gpu.set_stroke_tip(&self.ctx, self.brush.tip.clone());
            }
            StrokeMode::Smudge => self.gpu.begin_smudge(layer),
            StrokeMode::Clone(dx, dy) => self.gpu.begin_clone(layer, [dx as f32, dy as f32]),
            StrokeMode::Wet(_) => {}
            StrokeMode::Paint => {
                self.gpu.begin_stroke(layer, self.brush.opacity);
                self.gpu
                    .set_stroke_grain(self.brush.grain, self.brush.grain_scale);
                self.gpu.set_stroke_tip(&self.ctx, self.brush.tip.clone());
            }
        }
        self.stroke = self.gpu.is_stroking().then(|| {
            StrokeBuilder::new(
                self.brush.clone(),
                StrokeOptions {
                    color: if erase { Color::BLACK } else { self.color },
                    ..Default::default()
                },
            )
        });
        self.dirty = true;
    }

    /// Turns the stroke so far into the shape it was meant to be, if any,
    /// and returns the shape's kind (0 for none). See `mpaint_core::shape`.
    fn snap_shape(&mut self) -> u32 {
        if matches!(self.stroke_mode, Some((_, StrokeMode::Wet(_)))) {
            return 0;
        }
        if self.shape.is_some() || self.stroke.is_none() {
            return self.shape.map_or(0, |(s, _)| s.kind());
        }
        let points: Vec<_> = self.stroke_samples.iter().map(PenSample::point).collect();
        let Some(shape) = mpaint_core::shape::fit(&points) else {
            return 0;
        };
        let n = self.stroke_samples.len().max(1) as f32;
        let pressure = self.stroke_samples.iter().map(|s| s.pressure).sum::<f32>() / n;
        self.pending_dabs.clear();
        self.shape = Some((shape, pressure.clamp(0.05, 1.0)));
        self.draw_shape();
        shape.kind()
    }

    /// Draws the snapped shape afresh in place of the stroke so far.
    fn draw_shape(&mut self) {
        let (Some((layer, mode)), Some((shape, pressure))) = (self.stroke_mode, self.shape) else {
            return;
        };
        self.start_stroke(layer, mode);
        let step = (self.brush.radius * 0.25).clamp(0.5, 8.0);
        if let Some(b) = self.stroke.as_mut() {
            let dabs = b.push(&shape.samples(pressure, step));
            self.pending_dabs.clear();
            let dabs = self.mirrored(dabs);
            self.gpu.stamp(&self.ctx, &dabs);
        }
        self.dirty = true;
    }

    /// Draws a guess of the next few milliseconds of the stroke, to come off
    /// again with the next command.
    fn show_prediction(&mut self) {
        if self.predict_ms <= 0.0
            || self.shape.is_some()
            || matches!(self.stroke_mode, Some((_, StrokeMode::Wet(_))))
        {
            return;
        }
        let Some(b) = self.stroke.as_ref() else {
            return;
        };
        // At most about 48 screen pixels ahead, whatever the zoom.
        let max_px = 48.0 / self.view.scale().max(0.05);
        let dabs = b.preview(self.predict_ms, max_px);
        let dabs = self.mirrored(dabs);
        self.gpu.stamp_preview(&self.ctx, &dabs);
    }

    fn is_adjust(&self, layer: LayerId) -> bool {
        self.gpu
            .layer_data(layer)
            .is_some_and(|d| mpaint_core::adjust::decode(&d).is_some())
    }

    /// A stroke layer's strokes; `None` for a plain layer.
    fn strokes_of(&self, layer: LayerId) -> Option<Vec<VectorStroke>> {
        self.gpu.layer_data(layer).and_then(|d| vector::decode(&d))
    }

    /// Sets a stroke layer's selection and alpha lock aside for a stroke.
    fn loosen(&mut self, layer: LayerId) {
        self.restore_loosened();
        if self.gpu.layer_data(layer).is_none() {
            return;
        }
        let sel = self.gpu.selection().cloned();
        if sel.is_some() {
            self.gpu.set_selection(&self.ctx, None);
        }
        let props = self
            .gpu
            .layers()
            .into_iter()
            .find(|l| l.id == layer)
            .map(|l| l.props)
            .filter(|p| p.alpha_locked);
        if let Some(p) = props {
            self.gpu.set_layer_props(
                layer,
                LayerProps {
                    alpha_locked: false,
                    ..p
                },
                false,
            );
        }
        self.loosened = Some((layer, sel, props));
    }

    fn restore_loosened(&mut self) {
        if let Some((layer, sel, props)) = self.loosened.take() {
            if sel.is_some() {
                self.gpu.set_selection(&self.ctx, sel);
            }
            if let Some(p) = props {
                self.gpu.set_layer_props(layer, p, false);
            }
        }
    }

    /// Draws one kept stroke as a stroke of its own.
    fn draw_kept_stroke(&mut self, layer: LayerId, s: &VectorStroke) {
        if s.erase {
            self.gpu.begin_erase(layer);
        } else {
            self.gpu.begin_stroke(layer, s.brush.opacity);
            self.gpu
                .set_stroke_grain(s.brush.grain, s.brush.grain_scale);
        }
        self.gpu.set_stroke_tip(&self.ctx, s.brush.tip.clone());
        if !self.gpu.is_stroking() {
            return;
        }
        let mut b = StrokeBuilder::new(
            s.brush.clone(),
            StrokeOptions {
                color: if s.erase { Color::BLACK } else { s.color },
                ..Default::default()
            },
        );
        let mut dabs = b.push(&s.samples);
        dabs.extend(b.finish());
        let dabs = if s.symmetry.is_off() {
            dabs
        } else {
            s.symmetry.apply(&dabs)
        };
        let dabs = if s.wrap {
            let (w, h) = self.gpu.size();
            mpaint_core::wrap_around(&dabs, w as f32, h as f32)
        } else {
            dabs
        };
        self.gpu.stamp(&self.ctx, &dabs);
        self.gpu.end_stroke(&self.ctx);
    }

    /// Draws a stroke layer again from `strokes` and keeps them, as one
    /// undo step.
    fn redraw_strokes(&mut self, layer: LayerId, strokes: &[VectorStroke]) {
        self.stroke = None;
        self.stroke_mode = None;
        self.gpu.cancel_stroke();
        let mark = self.gpu.begin_batch();
        self.loosen(layer);
        self.gpu.clear_layer(layer);
        for s in strokes {
            self.draw_kept_stroke(layer, s);
        }
        self.restore_loosened();
        self.gpu
            .set_layer_data(layer, Some(Arc::new(vector::encode(strokes))), true);
        self.gpu.end_batch(mark);
        self.dirty = true;
    }

    /// Runs a change to a layer's pixels. A stroke layer it changes stops
    /// keeping strokes (they could no longer draw what is there), in the
    /// same undo step; a cleared one keeps an empty list.
    fn pixel_edit(&mut self, layer: LayerId, cleared: bool, f: impl FnOnce(&mut Self)) {
        // An adjustment layer has no paint to change.
        if self.is_adjust(layer) {
            return;
        }
        if self.gpu.layer_data(layer).is_none() {
            f(self);
            return;
        }
        let mark = self.gpu.begin_batch();
        f(self);
        if self.gpu.pushed_since(mark) {
            let data = cleared.then(|| Arc::new(vector::encode(&[])));
            self.gpu.set_layer_data(layer, data, true);
        }
        self.gpu.end_batch(mark);
    }

    /// Ends a move, scale or turn. On a stroke layer an applied one moves
    /// the strokes themselves (all of them, or those mostly inside the
    /// selection when only that was lifted), so they stay crisp.
    fn finish_transform(&mut self, apply: bool) {
        if apply
            && let Some((layer, m, lifted)) = self.gpu.transform_state()
            && let Some(mut list) = self.strokes_of(layer)
        {
            let sel = self.gpu.selection().cloned();
            self.gpu.end_transform(&self.ctx, false);
            let ids: Vec<usize> = list
                .iter()
                .enumerate()
                .filter(|(_, s)| match (&sel, lifted) {
                    (Some(sel), true) => {
                        let inside = s
                            .samples
                            .iter()
                            .filter(|p| sel.amount(p.x, p.y) > 0.5)
                            .count();
                        inside * 2 >= s.samples.len().max(1)
                    }
                    _ => true,
                })
                .map(|(i, _)| i)
                .collect();
            if vector::apply(&mut list, &VectorEdit::Transform { ids, m, size: true }) {
                self.redraw_strokes(layer, &list);
            }
            self.dirty = true;
            return;
        }
        self.gpu.end_transform(&self.ctx, apply);
    }

    fn publish_counters(&self) {
        let layers = self.gpu.layers();
        let mut changed = false;
        if let Ok(mut l) = self.shared.layers.lock()
            && *l != layers
        {
            *l = layers;
            changed = true;
        }
        if let Ok(mut m) = self.shared.strokes.lock() {
            m.clear();
            for l in self.gpu.layers().iter().filter(|l| l.has_data || l.adjust) {
                if let Some(d) = self.gpu.layer_data(l.id) {
                    m.insert(l.id, d);
                }
            }
        }
        let gs = self.gpu.stats();
        if let Ok(mut s) = self.shared.stats.lock() {
            s.dabs = gs.dabs_stamped;
            s.layer_tiles = gs.layer_tiles;
            s.gpu_bytes = gs.gpu_bytes;
            s.undo_steps = gs.undo_steps;
            s.redo_steps = gs.redo_steps;
            (s.memory_bytes, s.memory_budget) = self.gpu.memory_used();
            s.timelapse_frames = self.timelapse.as_ref().map_or(0, Recorder::written);
            if changed {
                s.layers_revision += 1;
            }
        }
    }

    fn publish_selection(&self) {
        if let Ok(mut s) = self.shared.selection.lock() {
            *s = self.gpu.selection().cloned();
        }
    }

    /// Returns false on shutdown.
    fn handle(&mut self, c: Command) -> bool {
        // Reads see the liquify as it is shown, and callers waiting on one
        // see the layer list and selection as they are now.
        if matches!(
            c,
            Command::Snapshot(_) | Command::ReadLayers(_) | Command::Pick(..) | Command::Sync(_)
        ) {
            self.flush_liquify();
            self.publish_counters();
            self.publish_selection();
        }
        // Anything else that changes pixels keeps a liquify in progress first.
        if self.liquify.is_some()
            && matches!(
                c,
                Command::BeginStroke(..)
                    | Command::Undo
                    | Command::Redo
                    | Command::Fill(..)
                    | Command::Edit(..)
                    | Command::BeginTransform(_)
                    | Command::ClearLayer(_)
                    | Command::RemoveLayer(_)
                    | Command::ClearSelected(_)
            )
        {
            self.end_liquify(true);
        }
        // Wet paint dries at once (and is kept) before anything else
        // changes the drawing; another wet stroke on the same layer mixes in.
        if self.wet.is_some() {
            let wet_layer = self.wet.as_ref().map(|(l, _, _)| *l);
            let keep_wet = match &c {
                Command::BeginStroke(l, StrokeMode::Wet(_)) => Some(*l) == wet_layer,
                Command::Samples(..)
                | Command::EndStroke
                | Command::SetBrush(_)
                | Command::SetTip(_)
                | Command::SetColor(_)
                | Command::SetView(_)
                | Command::ResizeTarget(..)
                | Command::Redraw
                | Command::Sync(_)
                | Command::Snapshot(_)
                | Command::ReadLayers(_)
                | Command::Pick(..)
                | Command::SetDesk(_)
                | Command::SetPrediction(_)
                | Command::SetSymmetry(_)
                | Command::SetGuides(_)
                | Command::SetFrames(_)
                | Command::SetGroups(_)
                | Command::AttachTarget(_)
                | Command::DetachTarget(_)
                | Command::SetMemoryBudget(_)
                | Command::SetHistoryLimit(_)
                | Command::SetFillGap(_)
                | Command::Adjust(..)
                | Command::Timelapse(..) => true,
                _ => false,
            };
            if !keep_wet {
                self.end_wet();
            }
        }
        // The change before a new stroke gets its frame before the stroke
        // starts, even when both arrive in one batch.
        if matches!(c, Command::BeginStroke(..) | Command::BeginTransform(_)) {
            self.timelapse_frame();
        }
        if matches!(
            c,
            Command::EndStroke
                | Command::Undo
                | Command::Redo
                | Command::ClearLayer(_)
                | Command::Fill(..)
                | Command::Edit(..)
                | Command::LiquifyEnd(true)
                | Command::EndTransform(true)
                | Command::ClearSelected(_)
                | Command::SetBackground(_)
                | Command::SetLayerProps(_, _, true)
                | Command::RecordLayerProps(..)
                | Command::RemoveLayer(_)
                | Command::MoveLayer(..)
                | Command::DuplicateLayer(..)
        ) {
            // Two changes in one batch still get a frame each.
            self.timelapse_frame();
            self.frame_due = true;
        }
        // A guess shown last frame never outlives the next command.
        if self.gpu.has_preview() {
            self.gpu.clear_preview(&self.ctx);
            self.dirty = true;
        }
        if self.gpu.is_transforming() {
            match c {
                // Undo while transforming cancels the transform.
                Command::Undo => {
                    self.gpu.end_transform(&self.ctx, false);
                    self.dirty = true;
                    self.publish_counters();
                    return true;
                }
                // Anything else that changes or reads the drawing applies it.
                Command::BeginStroke(..)
                | Command::Samples(..)
                | Command::EndStroke
                | Command::Redo
                | Command::AddLayer(..)
                | Command::DuplicateLayer(..)
                | Command::RemoveLayer(..)
                | Command::MoveLayer(..)
                | Command::SetLayerProps(..)
                | Command::RecordLayerProps(..)
                | Command::ClearLayer(..)
                | Command::Fill(..)
                | Command::Select(..)
                | Command::ClearSelected(..)
                | Command::ReadLayers(..)
                | Command::StrokeLayer(..)
                | Command::EditStrokes(..) => {
                    self.finish_transform(true);
                    self.publish_selection();
                    self.dirty = true;
                }
                _ => {}
            }
        }
        // Anything but more samples must see the stroke's dabs already on
        // the canvas.
        if !matches!(c, Command::Samples(..)) {
            self.flush_dabs();
        }
        match c {
            Command::SetBrush(b) => {
                self.brush = *b;
                if self.brush.tip.is_none() {
                    self.brush.tip = self.tip.clone();
                }
            }
            Command::SetTip(t) => {
                self.brush.tip = t.clone();
                self.tip = t;
            }
            Command::SetColor(c) => self.color = c,
            Command::BeginStroke(layer, mode) => {
                self.stroke_fed.clear();
                // A stroke layer keeps only strokes it can draw again, and
                // an adjustment layer takes no paint.
                if (mode.reads_layer() && self.gpu.layer_data(layer).is_some())
                    || self.is_adjust(layer)
                {
                    self.stroke = None;
                    self.stroke_mode = None;
                    return true;
                }
                self.loosen(layer);
                self.start_stroke(layer, mode);
                self.stroke_mode = self.stroke.is_some().then_some((layer, mode));
                self.stroke_samples.clear();
                self.shape = None;
            }
            Command::SnapShape(reply) => {
                let kind = self.snap_shape();
                let _ = reply.send(kind);
            }
            Command::Undo => {
                self.stroke = None;
                self.dirty |= self.gpu.undo();
            }
            Command::Redo => {
                self.stroke = None;
                self.dirty |= self.gpu.redo();
            }
            Command::SetHistoryLimit(n) => self.gpu.set_history_limit(n),
            Command::AddLayer(id, index) => self.dirty |= self.gpu.insert_layer(id, index),
            Command::SetBackground(c) => {
                self.gpu.set_background(c);
                self.dirty = true;
            }
            Command::DuplicateLayer(source, id) => {
                self.stroke = None;
                self.dirty |= self.gpu.duplicate_layer(&self.ctx, source, id);
            }
            Command::RemoveLayer(id) => {
                if self.gpu.remove_layer(id) {
                    self.stroke = self.stroke.take().filter(|_| self.gpu.is_stroking());
                    self.dirty = true;
                }
            }
            Command::MoveLayer(id, index) => self.dirty |= self.gpu.move_layer(id, index),
            Command::SetLayerProps(id, props, record) => {
                self.dirty |= self.gpu.set_layer_props(id, props, record)
            }
            Command::RecordLayerProps(id, before) => self.gpu.record_layer_props(id, before),
            Command::Samples(samples, at) => {
                if self.stroke.is_some() {
                    self.stroke_samples
                        .extend(samples.iter().copied().filter(PenSample::is_valid));
                    self.pending_inputs.push(at);
                    if let Some((shape, pressure)) = self.shape {
                        // A snapped line follows the pen; other shapes stay.
                        if let Some(last) = samples.iter().rev().find(|s| s.is_valid())
                            && matches!(shape, Shape::Line { .. })
                        {
                            self.shape = Some((shape.with_end(last.point()), pressure));
                            self.draw_shape();
                        }
                    } else if let Some(b) = self.stroke.as_mut() {
                        let snapped;
                        let samples = match self.assist.as_mut() {
                            Some(a) => {
                                snapped = a.push(&samples);
                                &snapped
                            }
                            None => &samples,
                        };
                        self.stroke_fed
                            .extend(samples.iter().copied().filter(PenSample::is_valid));
                        self.pending_dabs.extend(b.push(samples));
                    }
                }
            }
            Command::EndStroke => {
                let current = self.stroke_mode.take();
                let mode = current.map(|(_, m)| m);
                self.stroke_samples.clear();
                let shape = self.shape.take();
                let mut fed = std::mem::take(&mut self.stroke_fed);
                if let Some(mut b) = self.stroke.take() {
                    let mark = self.gpu.begin_batch();
                    let mut dabs = match self.assist.take() {
                        Some(mut a) => {
                            let tail = a.finish();
                            fed.extend(tail.iter().copied().filter(PenSample::is_valid));
                            b.push(&tail)
                        }
                        None => Vec::new(),
                    };
                    dabs.extend(b.finish());
                    let dabs = self.copies(dabs, mode);
                    if let Some(StrokeMode::Wet(w)) = mode {
                        // The paint goes on moving; it is kept once dry.
                        self.paint_wet(&dabs, w);
                        self.gpu.end_batch(mark);
                        self.restore_loosened();
                        return true;
                    }
                    self.gpu.stamp(&self.ctx, &dabs);
                    self.gpu.end_stroke(&self.ctx);
                    if let Some((layer, m @ (StrokeMode::Paint | StrokeMode::Erase))) = current
                        && self.gpu.pushed_since(mark)
                        && let Some(mut list) = self.strokes_of(layer)
                    {
                        if let Some((sh, pressure)) = shape {
                            let step = (self.brush.radius * 0.25).clamp(0.5, 8.0);
                            fed = sh.samples(pressure, step);
                        }
                        list.push(VectorStroke {
                            brush: self.brush.clone(),
                            color: self.color,
                            erase: m == StrokeMode::Erase,
                            symmetry: self.symmetry,
                            wrap: self.wrap,
                            samples: fed,
                        });
                        self.gpu
                            .set_layer_data(layer, Some(Arc::new(vector::encode(&list))), true);
                    }
                    self.gpu.end_batch(mark);
                    self.dirty = true;
                }
                self.restore_loosened();
            }
            Command::CancelStroke => {
                self.stroke_fed.clear();
                self.restore_loosened();
                self.stroke = None;
                self.stroke_mode = None;
                self.shape = None;
                self.gpu.cancel_stroke();
                self.dirty = true;
            }
            Command::ClearLayer(l) => {
                self.pixel_edit(l, true, |w| w.gpu.clear_layer(l));
                self.dirty = true;
            }
            Command::SetFillGap(g) => self.fill_gap = g,
            Command::Adjust(layer, filter, record) => {
                if self.gpu.layer_data(layer).is_none() || self.is_adjust(layer) {
                    let empty = self
                        .gpu
                        .layers()
                        .iter()
                        .any(|l| l.id == layer && l.tiles == 0);
                    let data = match (&filter, empty || self.is_adjust(layer)) {
                        (Some(f), true) => mpaint_core::adjust::encode(f).map(Arc::new),
                        _ => None,
                    };
                    if filter.is_none() || data.is_some() {
                        self.gpu.set_layer_data(layer, data, record);
                        self.dirty = true;
                    }
                }
                self.publish_counters();
            }
            Command::StrokeLayer(layer, on, reply) => {
                self.stroke = None;
                let info = self.gpu.layers().into_iter().find(|l| l.id == layer);
                let ok = match info {
                    None => false,
                    Some(l) if l.has_data == on => true,
                    Some(l) if on && l.tiles > 0 => false,
                    Some(_) => {
                        let data = on.then(|| Arc::new(vector::encode(&[])));
                        self.gpu.set_layer_data(layer, data, true)
                    }
                };
                // The caller sees the layer list as it is now.
                self.publish_counters();
                let _ = reply.send(ok);
            }
            Command::EditStrokes(layer, edit) => {
                if let Some(mut list) = self.strokes_of(layer)
                    && vector::apply(&mut list, &edit)
                {
                    self.redraw_strokes(layer, &list);
                }
            }
            Command::AttachTarget(t) => {
                self.pixels = None;
                self.target = match t {
                    Target::Surface {
                        surface,
                        width,
                        height,
                    } => match RenderTarget::surface(&self.ctx, surface, width, height) {
                        Ok(rt) => Some((rt, Vec::new())),
                        Err(e) => {
                            log::error!("mpaint: cannot use surface: {e}");
                            None
                        }
                    },
                    Target::Pixels { width, height } => {
                        self.pixels = Some((width.max(1), height.max(1)));
                        None
                    }
                    Target::Textures(mut list) => {
                        if list.is_empty() {
                            None
                        } else {
                            let first = RenderTarget::texture(list.remove(0));
                            Some((first, list.into_iter().map(RenderTarget::texture).collect()))
                        }
                    }
                };
                self.ring_index = 0;
                self.dirty = true;
            }
            Command::DetachTarget(ack) => {
                self.target = None;
                self.pixels = None;
                // Make sure no submitted work still uses the target.
                let _ = self.ctx.device.poll(mpaint_gpu::wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                });
                let _ = ack.send(());
            }
            Command::SetView(v) => {
                self.view = v;
                self.dirty = true;
            }
            Command::ResizeTarget(w, h) => {
                if let Some(p) = self.pixels.as_mut() {
                    *p = (w.max(1), h.max(1));
                    self.dirty = true;
                }
                if let Some((t, _)) = self.target.as_mut() {
                    t.resize(&self.ctx, w, h);
                    self.dirty = true;
                }
            }
            Command::SetMemoryBudget(bytes) => self.gpu.set_memory_budget(bytes),
            Command::SetSymmetry(sym) => self.symmetry = sym,
            Command::SetWrap(on) => {
                self.wrap = on;
                self.gpu.set_wrap(on);
                self.dirty = true;
            }
            Command::SetGuides(g) => self.guides = g,
            Command::Timelapse(spec, reply) => {
                // A change queued just before this still gets its frame.
                self.timelapse_frame();
                // Stopping, or moving to another folder, finishes the old one.
                let old = self.timelapse.take().map(|r| {
                    let n = r.next_index();
                    drop(r);
                    n
                });
                let result = match spec {
                    Some((dir, max_side)) => match Recorder::start(dir, max_side) {
                        Ok(r) => {
                            let n = r.written();
                            self.timelapse = Some(r);
                            // The picture as it is now opens a new folder.
                            self.frame_due = n == 0;
                            Ok(n)
                        }
                        Err(e) => Err(Error::Io(e)),
                    },
                    None => Ok(old.unwrap_or(0)),
                };
                let _ = reply.send(result);
            }
            Command::SetPrediction(ms) => {
                self.predict_ms = if ms.is_finite() {
                    ms.clamp(0.0, 50.0)
                } else {
                    0.0
                };
            }
            Command::SetDesk(c) => {
                self.gpu.set_desk_color(c);
                self.dirty = true;
            }
            Command::SetPixelView(on) => {
                self.gpu.set_pixel_view(on);
                self.dirty = true;
            }
            Command::Redraw => self.dirty = true,
            Command::Snapshot(reply) => {
                // Everything queued before the snapshot is visible in layers()
                // and stats() once it returns.
                self.publish_counters();
                let _ = reply.send(self.gpu.read_pixels(&self.ctx).map_err(Error::from));
            }
            Command::BeginTransform(layer) => {
                self.stroke = None;
                if !self.is_adjust(layer) {
                    self.dirty |= self.gpu.begin_transform(&self.ctx, layer);
                }
            }
            Command::SetTransform(m) => {
                self.gpu.set_transform(m);
                self.dirty = true;
            }
            Command::EndTransform(apply) => {
                self.finish_transform(apply);
                self.publish_selection();
                self.dirty = true;
            }
            Command::Select(op) => {
                self.stroke = None;
                let (w, h) = self.gpu.size();
                let now = self.gpu.selection().cloned();
                let next = match op {
                    SelectOp::Set(s) => s,
                    SelectOp::All => Some(Arc::new(Selection::all(w, h))),
                    SelectOp::Invert => {
                        let mut s = now.map_or_else(|| Selection::none(w, h), |s| (*s).clone());
                        s.invert();
                        Some(Arc::new(s))
                    }
                    SelectOp::Lasso(points, mode) => {
                        let lasso = Selection::lasso(w, h, &points);
                        Selection::combine(now.as_deref(), lasso, mode.into()).map(Arc::new)
                    }
                    SelectOp::Wand {
                        layer,
                        x,
                        y,
                        tolerance,
                        all_layers,
                        mode,
                        anywhere,
                    } => {
                        let inside = x.is_finite()
                            && y.is_finite()
                            && x >= 0.0
                            && y >= 0.0
                            && (x as u32) < w
                            && (y as u32) < h;
                        match self.gpu.source_pixels(&self.ctx, layer, all_layers) {
                            Ok(px) if inside => {
                                let mask = if anywhere {
                                    mpaint_core::fill::color_range(
                                        w, h, &px, x as u32, y as u32, tolerance,
                                    )
                                } else {
                                    mpaint_core::fill::flood_fill(
                                        w, h, &px, x as u32, y as u32, tolerance, 0,
                                    )
                                };
                                match Selection::from_mask(w, h, mask) {
                                    Some(wand) => {
                                        Selection::combine(now.as_deref(), wand, mode.into())
                                            .map(Arc::new)
                                    }
                                    None => now,
                                }
                            }
                            Ok(_) => now,
                            Err(e) => {
                                log::warn!("mpaint: magic wand failed: {e}");
                                now
                            }
                        }
                    }
                    SelectOp::Feather(radius) => now.map(|s| {
                        let mut s = (*s).clone();
                        s.feather(radius);
                        Arc::new(s)
                    }),
                };
                // An empty selection selects nothing at all; drop it instead
                // of blocking every brush.
                let next = next.filter(|s| !s.is_empty());
                if !self.gpu.set_selection(&self.ctx, next) {
                    log::warn!("mpaint: selection does not fit this canvas");
                }
                self.publish_selection();
            }
            Command::ClearSelected(layer) => {
                self.stroke = None;
                self.pixel_edit(layer, false, |w| {
                    match w.gpu.clear_selected(&w.ctx, layer) {
                        Ok(changed) => w.dirty |= changed,
                        Err(e) => log::warn!("mpaint: clear failed: {e}"),
                    }
                });
            }
            Command::Fill(layer, x, y, tolerance, all) => {
                self.stroke = None;
                let color = self.color;
                let gap = self.fill_gap;
                self.pixel_edit(layer, false, |w| {
                    match w.gpu.fill(&w.ctx, layer, x, y, color, tolerance, all, gap) {
                        Ok(changed) => w.dirty |= changed,
                        Err(e) => log::warn!("mpaint: fill failed: {e}"),
                    }
                });
            }
            Command::Edit(layer, edit) => {
                self.stroke = None;
                self.pixel_edit(layer, false, |w| {
                    match w
                        .gpu
                        .edit_layer(&w.ctx, layer, |iw, ih, img| edit.apply(iw, ih, img))
                    {
                        Ok(changed) => w.dirty |= changed,
                        Err(e) => log::warn!("mpaint: edit failed: {e}"),
                    }
                });
            }
            Command::LiquifyBegin(layer, reply) => {
                self.stroke = None;
                self.end_liquify(false);
                let (w, h) = self.gpu.size();
                let exists = self.gpu.layers().iter().any(|l| l.id == layer);
                let started = if exists {
                    self.gpu
                        .layer_image(&self.ctx, layer)
                        .ok()
                        .and_then(|img| Liquify::new(w, h, img))
                } else {
                    None
                };
                let ok = started.is_some();
                if let Some(l) = started {
                    self.liquify = Some((layer, l, None));
                }
                let _ = reply.send(ok);
            }
            Command::Liquify(m) => {
                if let Some((_, l, pending)) = &mut self.liquify
                    && let Some(r) = l.apply(m.x, m.y, m.dx, m.dy, m.radius, m.strength, m.mode)
                {
                    *pending = Some(match *pending {
                        None => r,
                        Some(p) => PixelRect {
                            x0: p.x0.min(r.x0),
                            y0: p.y0.min(r.y0),
                            x1: p.x1.max(r.x1),
                            y1: p.y1.max(r.y1),
                        },
                    });
                }
            }
            Command::LiquifyWarp(warp) => {
                if let Some((_, l, pending)) = &mut self.liquify {
                    *pending = Some(l.set_warp(&warp));
                }
            }
            Command::LiquifyEnd(keep) => self.end_liquify(keep),
            Command::SetGroups(groups) => {
                self.gpu.set_groups(groups);
                self.dirty = true;
            }
            Command::SetFrames(frames) => {
                self.gpu.set_frames(frames);
                self.dirty = true;
            }
            Command::Sync(reply) => {
                let _ = reply.send(());
            }
            Command::Pick(x, y, reply) => {
                let picked = self
                    .gpu
                    .pick_color(&self.ctx, x, y)
                    .map(|c| c.map(|[r, g, b, a]| Color::from_rgba8(r, g, b, a)))
                    .map_err(Error::from);
                let _ = reply.send(picked);
            }
            Command::ReadLayers(reply) => {
                self.publish_counters();
                let _ = reply.send(self.gpu.read_layers(&self.ctx).map_err(Error::from));
            }
            Command::Shutdown => return false,
        }
        true
    }

    fn render(&mut self) {
        if let Some((w, h)) = self.pixels {
            self.render_pixels(w, h);
            return;
        }
        let Some((first, rest)) = self.target.as_mut() else {
            // Nothing to show on; keep the inputs so latency is measured on the
            // next real frame only.
            self.pending_inputs.clear();
            self.dirty = false;
            return;
        };
        let started = Instant::now();
        let ring_len = rest.len() + 1;
        let index = self.ring_index % ring_len;
        let target = if index == 0 {
            Some(first)
        } else {
            rest.get_mut(index - 1)
        };
        let Some(target) = target else { return };
        let is_texture = matches!(target, RenderTarget::Texture { .. });
        if !self.gpu.present(&self.ctx, target, &self.view) {
            // Surface not ready; try again on the next command.
            return;
        }
        if is_texture {
            // The platform reads the texture on its own GPU queue, so the
            // frame must be complete before it is handed over.
            let _ = self.ctx.device.poll(mpaint_gpu::wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            });
        }
        self.dirty = false;
        self.ring_index = (index + 1) % ring_len;
        let done = Instant::now();
        for at in self.pending_inputs.drain(..) {
            self.latencies
                .push(done.duration_since(at).as_secs_f32() * 1000.0);
        }
        if self.latencies.len() > 120 {
            let cut = self.latencies.len() - 120;
            self.latencies.drain(..cut);
        }
        if let Ok(mut s) = self.shared.stats.lock() {
            s.frames += 1;
            s.frame_ms = done.duration_since(started).as_secs_f32() * 1000.0;
            s.wait_ms = self.gpu.stats().acquire_ms;
            if !self.latencies.is_empty() {
                s.input_to_frame_ms =
                    self.latencies.iter().sum::<f32>() / self.latencies.len() as f32;
                s.input_to_frame_max_ms = self.latencies.iter().copied().fold(0.0, f32::max);
            }
        }
        let cb = self.shared.on_frame.lock().ok().and_then(|f| f.clone());
        if let Some(cb) = cb {
            cb(index as u32);
        }
    }
}
