//! Building FFmpeg from pinned sources (spec: 2026-12-09-koma-ffmpeg-step3-design.md).

pub mod build;
pub mod env;
pub mod pins;
pub mod recipe;

pub use build::build;
pub use env::{environment, ready, render};
pub use pins::{Archive, PINS_PATH, Pins, parse_pins, stamp};
