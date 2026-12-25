//! Subtitle decoding, parsing, sidecar matching, ASS writing and libass rendering for Koma.
#![deny(unsafe_code)]
#![deny(missing_docs)]

mod colour;
mod error;
// FFI to libass is confined to this module (ADR-0019, ADR-0052).
#[allow(unsafe_code)]
mod ffi;
mod live;
mod markup;

pub mod ass_writer;
pub mod bitmap;
pub mod canvas;
pub mod cue;
pub mod fonts;
pub mod microdvd;
pub mod sidecar;
pub mod srt;
pub mod style;
pub mod text;
pub mod ttml;
pub mod webvtt;

pub use canvas::{MAX_CANVAS_SIDE, Rect, SubtitleCanvas};
pub use colour::{VideoColour, VideoMatrix, video_colour};
pub use error::ParseError;
pub use ffi::{
    AssMatrix, Change, FfiError, Frame, Image, ImageKind, Images, MAX_SCRIPT_BYTES, Margins,
    RendererConfig, Session, library_version,
};
