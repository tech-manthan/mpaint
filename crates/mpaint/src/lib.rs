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

pub use canvas::{Canvas, CanvasSpec, CanvasStats, FrameCallback, Target};
pub use mpaint_core::{
    BlendMode, Brush, BrushPreset, Color, Dab, PenSample, Point, PointerKind, PressureCurve, Rect,
    ViewTransform,
};
pub use mpaint_gpu::{GpuOptions, LayerId, LayerInfo, LayerProps, wgpu};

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
        Canvas::spawn(Arc::clone(&self.ctx), spec)
    }
}
