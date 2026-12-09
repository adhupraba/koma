//! Building FFmpeg from pinned sources (spec: 2026-12-09-koma-ffmpeg-step3-design.md).

pub mod pins;

pub use pins::{Archive, PINS_PATH, Pins, parse_pins, stamp};
