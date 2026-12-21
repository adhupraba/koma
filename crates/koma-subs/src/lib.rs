//! Subtitle decoding, parsing, sidecar matching and ASS writing for Koma.
#![deny(unsafe_code)]
#![deny(missing_docs)]

mod error;
mod markup;

pub mod ass_writer;
pub mod cue;
pub mod fonts;
pub mod microdvd;
pub mod sidecar;
pub mod srt;
pub mod style;
pub mod text;
pub mod ttml;
pub mod webvtt;

pub use error::ParseError;
