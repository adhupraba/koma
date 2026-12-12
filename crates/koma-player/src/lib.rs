//! Koma's playback engine (ADR-0012, ADR-0031): it opens, plays, pauses and seeks, and names the picture to show.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod resolve;
#[cfg(test)]
mod test_media;

pub use resolve::playable;
