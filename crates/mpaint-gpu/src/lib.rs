//! # mpaint-gpu
//!
//! The GPU renderer, on wgpu (Metal, Vulkan, DirectX 12 or OpenGL ES).
//!
//! * Layers are stored as 256 by 256 tiles in a shared pool of texture arrays,
//!   allocated only where something has been painted.
//! * The stroke in progress paints into a half-float stroke buffer, so many
//!   faint dabs don't band, and merges into its layer when the pen lifts.
//! * The display pass draws the canvas with zoom and rotation straight into
//!   whatever texture the platform shows, with no per-frame copy.
//!
//! The dab coverage maths is shared with `mpaint-cpu` through `mpaint-core`,
//! and tests check that both renderers paint the same pixels.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod canvas;
mod compositor;
mod context;
mod pipelines;
mod pool;

pub use canvas::{
    FrameShow, GpuCanvas, GpuStats, GroupShow, LayerId, LayerInfo, LayerProps, LayerTiles,
    RenderTarget, TILE_BYTES,
};
pub use context::{GpuContext, GpuOptions};
pub use wgpu;

/// Errors from the GPU renderer.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    #[error("no suitable GPU adapter: {0}")]
    NoAdapter(String),
    #[error("could not create the GPU device: {0}")]
    Device(String),
    #[error("surface error: {0}")]
    Surface(String),
    #[error("readback failed: {0}")]
    Readback(String),
    #[error("canvas size {0}x{1} is not supported (max {2})")]
    CanvasSize(u32, u32, u32),
    #[error("out of GPU memory for tiles")]
    OutOfTiles,
}
