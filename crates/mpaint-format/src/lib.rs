//! Files for MPaint.
//!
//! - The `.mpaint` project file: a zip any developer can read, with a
//!   `manifest.json`, each painted tile as LZ4-compressed premultiplied RGBA,
//!   and PNG previews. See [`save_project`] and [`load_project`].
//! - OpenRaster (`.ora`), so drawings move to and from Krita, MyPaint and
//!   other apps: [`save_openraster`] and [`load_openraster`].
//! - Photoshop (`.psd`) export with layers: [`save_psd`].
//! - Animations, one layer per frame: [`animation_frames`], [`encode_gif`]
//!   and [`write_jpeg_frames`].
//! - Flattened PNG and JPEG export: [`flatten`], [`encode_png`],
//!   [`encode_jpeg`].
//!
//! Everything works on a [`Document`] in plain memory, so this crate needs
//! no GPU. Readers check every size, count and name before trusting it,
//! because files come from anywhere.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

mod animation;
mod brushes;
mod document;
mod export;
mod flatten;
pub mod icc;
mod ora;
mod project;
mod psd;
mod psd_read;
mod vector_export;

pub use animation::{AnimationFrame, animation_frames, encode_gif, write_jpeg_frames};
pub use brushes::{
    IMPORT_TIP_SIDE, ImportedBrush, import_brushes, read_abr, read_procreate, tip_from_picture,
};
pub use document::{
    Document, GroupData, LayerData, MAX_APP_NOTES, MAX_LAYERS, MAX_SIDE, MAX_STROKE_BYTES,
    TILE_BYTES,
};
pub use export::{encode_apng, encode_layers_zip, encode_pdf, encode_png_frames_zip, encode_tiff};
pub use flatten::{encode_jpeg, encode_png, flatten, thumbnail};
pub use ora::{load_openraster, save_openraster};
pub use project::{PROJECT_VERSION, load_project, save_project};
pub use psd::save_psd;
pub use psd_read::load_psd;
pub use vector_export::{encode_svg, encode_vector_pdf};

/// Why a file could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a readable zip: {0}")]
    Zip(String),
    #[error("the file is damaged or not supported: {0}")]
    Invalid(String),
    #[error("made by a newer version of MPaint (file version {0})")]
    TooNew(u32),
    #[error("image error: {0}")]
    Image(String),
}

impl From<zip::result::ZipError> for FormatError {
    fn from(e: zip::result::ZipError) -> Self {
        match e {
            zip::result::ZipError::Io(e) => FormatError::Io(e),
            e => FormatError::Zip(e.to_string()),
        }
    }
}

impl From<image::ImageError> for FormatError {
    fn from(e: image::ImageError) -> Self {
        FormatError::Image(e.to_string())
    }
}

pub(crate) fn invalid(msg: impl Into<String>) -> FormatError {
    FormatError::Invalid(msg.into())
}

/// Which kind of file a name points to, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Project,
    OpenRaster,
    Png,
    Jpeg,
    /// Photoshop: saved with layers, opened with layers (`.psd` and `.psb`).
    Psd,
    /// TIFF for print, saved flattened (`.tif`, `.tiff`); not opened.
    Tiff,
    /// PDF for print, one page, saved flattened; not opened.
    Pdf,
}

impl FileKind {
    pub fn from_path(path: &std::path::Path) -> Option<FileKind> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "mpaint" => Some(FileKind::Project),
            "ora" => Some(FileKind::OpenRaster),
            "png" => Some(FileKind::Png),
            "jpg" | "jpeg" => Some(FileKind::Jpeg),
            "psd" | "psb" => Some(FileKind::Psd),
            "tif" | "tiff" => Some(FileKind::Tiff),
            "pdf" => Some(FileKind::Pdf),
            _ => None,
        }
    }
}
