//! # MPaint
//!
//! An open-source painting engine: GPU brushes and tiled layers, for apps on
//! phones, tablets and computers. MPaint is a separate project from MyPaint.
//!
//! ```no_run
//! use mpaint::{Engine, EngineConfig, CanvasSpec, Brush, BrushPreset, Color, PenSample};
//!
//! let engine = Engine::new(EngineConfig::default())?;
//! let canvas = engine.new_canvas(CanvasSpec::new(2048, 2048).background(Color::WHITE))?;
//! canvas.set_brush(Brush::preset(BrushPreset::Ink));
//! let layer = canvas.layers()[0].id;
//! canvas.begin_stroke(layer);
//! canvas.push_samples(vec![PenSample::new(10.0, 10.0, 0.5), PenSample::new(200.0, 80.0, 1.0)]);
//! canvas.end_stroke();
//! let rgba = canvas.snapshot()?;
//! # Ok::<(), mpaint::Error>(())
//! ```
//!
//! Every call returns at once: work is queued for the canvas's render thread,
//! which paints, draws and presents. Nothing panics on bad input; bad samples
//! are dropped and bad values are clamped.

mod canvas;
mod timelapse;

pub use canvas::{
    Canvas, CanvasSpec, CanvasStats, DEFAULT_PREDICTION_MS, FrameCallback, LiquifyMove, SelectMode,
    Target,
};
pub use mpaint_core::adjust;
pub use mpaint_core::selection::{CombineMode, Selection, SelectionBounds};
pub use mpaint_core::{
    BlendMode, Brush, BrushPreset, Color, Dab, Edit, Filter, Gradient, GradientKind, GuideKind,
    Guides, LiquifyMode, PenSample, Picture, Point, PointerKind, PressureCurve, Rect, Shape,
    Symmetry, SymmetryKind, Tip, VectorEdit, VectorStroke, ViewTransform, Warp, vector,
};
pub use mpaint_format::{self as format, Document, FileKind, FormatError, GroupData, LayerData};
pub use mpaint_gpu::{FrameShow, GpuOptions, LayerId, LayerInfo, LayerProps, wgpu};
pub use timelapse::{frame_name, timelapse_frames};

use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use mpaint_gpu::GpuContext;

/// Errors from the engine.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Gpu(#[from] mpaint_gpu::GpuError),
    #[error("the canvas thread has stopped")]
    CanvasGone,
    #[error("could not start the canvas thread: {0}")]
    Thread(String),
    #[error(transparent)]
    File(#[from] FormatError),
    #[error("unknown file type: {0}")]
    UnknownFileType(String),
    #[error("canvas size {0}x{1} does not match the drawing ({2}x{3})")]
    SizeMismatch(u32, u32, u32, u32),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Engine settings.
#[derive(Clone, Debug, Default)]
pub struct EngineConfig {
    pub gpu: GpuOptions,
}

/// One GPU device shared by any number of canvases.
#[derive(Clone)]
pub struct Engine {
    ctx: Arc<GpuContext>,
}

impl Engine {
    /// Opens the GPU. Picks Metal, Vulkan, DirectX 12 or OpenGL ES.
    pub fn new(config: EngineConfig) -> Result<Engine, Error> {
        Ok(Engine {
            ctx: Arc::new(GpuContext::new(&config.gpu)?),
        })
    }

    /// The GPU in use, for logs and bug reports.
    pub fn adapter_name(&self) -> String {
        self.ctx.adapter_name()
    }

    /// The wgpu objects, for platform code that creates surfaces or wraps
    /// native textures.
    pub fn gpu(&self) -> &GpuContext {
        &self.ctx
    }

    pub fn new_canvas(&self, spec: CanvasSpec) -> Result<Canvas, Error> {
        Canvas::spawn(Arc::clone(&self.ctx), spec, None)
    }

    /// A canvas showing `doc`, with a fresh undo history.
    pub fn open_document(&self, doc: Document) -> Result<Canvas, Error> {
        let spec = CanvasSpec::new(doc.width, doc.height).background(doc.background);
        Canvas::spawn(Arc::clone(&self.ctx), spec, Some(doc))
    }

    /// Opens a drawing: an `.mpaint` project, an OpenRaster `.ora`, a
    /// Photoshop `.psd` or `.psb` with its layers, or a PNG or JPEG as a
    /// one-layer drawing. Slow for big files; call it off
    /// the UI thread.
    pub fn open(&self, path: impl AsRef<Path>) -> Result<Canvas, Error> {
        self.open_document(read_document(path.as_ref())?)
    }
}

/// Reads a drawing from a file, by its extension. See [`Engine::open`].
pub fn read_document(path: &Path) -> Result<Document, Error> {
    let kind = FileKind::from_path(path)
        .ok_or_else(|| Error::UnknownFileType(path.display().to_string()))?;
    let file = std::io::BufReader::new(std::fs::File::open(path).map_err(FormatError::from)?);
    Ok(match kind {
        FileKind::Project => mpaint_format::load_project(file)?,
        FileKind::OpenRaster => mpaint_format::load_openraster(file)?,
        FileKind::Psd => mpaint_format::load_psd(file)?,
        FileKind::Tiff | FileKind::Pdf => {
            return Err(Error::UnknownFileType(path.display().to_string()));
        }
        FileKind::Png | FileKind::Jpeg => {
            let mut reader = image::ImageReader::new(file)
                .with_guessed_format()
                .map_err(FormatError::from)?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(mpaint_format::MAX_SIDE);
            limits.max_image_height = Some(mpaint_format::MAX_SIDE);
            limits.max_alloc = Some(2 << 30);
            reader.limits(limits);
            let img = reader.decode().map_err(FormatError::from)?.to_rgba8();
            Document::from_image(img.width(), img.height(), img.as_raw(), Color::WHITE)?
        }
    })
}

/// Writes `doc` to a file, by its extension, through a temporary file so a
/// crash never leaves half a file behind. PNG and JPEG get the flattened
/// picture (PNG see-through where unpainted when `transparent`).
pub fn write_document(doc: &Document, path: &Path, transparent: bool) -> Result<(), Error> {
    let kind = FileKind::from_path(path)
        .ok_or_else(|| Error::UnknownFileType(path.display().to_string()))?;
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(".partial");
    let tmp = std::path::PathBuf::from(tmp_name);
    let result = (|| -> Result<(), Error> {
        let mut file =
            std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(FormatError::from)?);
        match kind {
            FileKind::Project => mpaint_format::save_project(doc, &mut file)?,
            FileKind::OpenRaster => mpaint_format::save_openraster(doc, &mut file)?,
            FileKind::Psd => mpaint_format::save_psd(doc, &mut file)?,
            FileKind::Png => {
                let px = mpaint_format::flatten(doc, transparent);
                file.write_all(&mpaint_format::encode_png(doc.width, doc.height, &px)?)
                    .map_err(FormatError::from)?;
            }
            FileKind::Tiff => {
                let px = mpaint_format::flatten(doc, transparent);
                file.write_all(&mpaint_format::encode_tiff(
                    doc.width, doc.height, &px, 300,
                )?)
                .map_err(FormatError::from)?;
            }
            FileKind::Pdf => {
                let page = mpaint_format::AnimationFrame {
                    width: doc.width,
                    height: doc.height,
                    rgba: mpaint_format::flatten(doc, false),
                };
                file.write_all(&mpaint_format::encode_pdf(&[page], 300)?)
                    .map_err(FormatError::from)?;
            }
            FileKind::Jpeg => {
                let px = mpaint_format::flatten(doc, false);
                file.write_all(&mpaint_format::encode_jpeg(doc.width, doc.height, &px, 92)?)
                    .map_err(FormatError::from)?;
            }
        }
        let file = file
            .into_inner()
            .map_err(|e| FormatError::from(e.into_error()))?;
        file.sync_all().map_err(FormatError::from)?;
        std::fs::rename(&tmp, path).map_err(FormatError::from)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
