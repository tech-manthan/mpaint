//! # mpaint-core
//!
//! The platform-free heart of MPaint: pen samples, stroke smoothing, the brush
//! model, dab generation, tile geometry and the blend mode list.
//!
//! Nothing here touches a GPU, a window or a file system, so it runs in unit
//! tests, on servers and in WebAssembly. Both renderers (`mpaint-cpu` and
//! `mpaint-gpu`) take their brush maths from this crate, which is how a brush
//! looks the same on either.
//!
//! MPaint is a separate project from MyPaint.

#![forbid(unsafe_code)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

pub mod adjust;
pub mod blend;
pub mod brush;
pub mod color;
pub mod dab;
pub mod fill;
pub mod filter;
pub mod geom;
pub mod grain;
pub mod guide;
pub mod input;
pub mod liquify;
pub mod predict;
pub mod selection;
pub mod shape;
pub mod smoothing;
pub mod stroke;
pub mod symmetry;
pub mod tile;
pub mod vector;
pub mod view;
pub mod wet;

pub use blend::BlendMode;
pub use brush::{Brush, BrushCategory, BrushPreset, PressureCurve};
pub use color::Color;
pub use dab::{Dab, DabGenerator, Tip};
pub use filter::{Edit, Filter, Gradient, GradientKind, Picture};
pub use geom::{Point, Rect};
pub use guide::{Assist, GuideKind, Guides};
pub use input::{PenSample, PointerKind};
pub use liquify::{Liquify, LiquifyMode, PixelRect, Warp};
pub use predict::Predictor;
pub use shape::Shape;
pub use smoothing::Smoother;
pub use stroke::{StrokeBuilder, StrokeOptions};
pub use symmetry::{Symmetry, SymmetryKind, wrap_around};
pub use tile::{TILE_SIZE, TileCoord};
pub use vector::{VectorEdit, VectorStroke};
pub use view::ViewTransform;
pub use wet::WetPaint;
