//! # mpaint-ffi
//!
//! The C API of MPaint. Every function is safe to call with null pointers and
//! bad values: it then does nothing and returns a zero or false result. No
//! panic ever crosses the boundary.
//!
//! The header is `include/mpaint.h`.

#![allow(clippy::missing_safety_doc)]

#[cfg(target_os = "android")]
mod android;
mod api;
#[cfg(target_vendor = "apple")]
mod apple;

pub use api::*;
