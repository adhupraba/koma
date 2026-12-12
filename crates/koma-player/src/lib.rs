//! Koma's playback engine (ADR-0012, ADR-0031): it opens, plays, pauses and seeks, and names the picture to show.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

// The threads, which join these to the outside, follow in the next changes.
#[cfg_attr(not(test), expect(dead_code))]
mod audio;
#[cfg_attr(not(test), expect(dead_code))]
mod clock;
#[cfg_attr(not(test), expect(dead_code))]
mod core;
mod decode;
#[cfg_attr(not(test), expect(dead_code))]
mod demux;
#[cfg_attr(not(test), expect(dead_code))]
mod frames;
#[cfg_attr(not(test), expect(dead_code))]
mod packets;
mod resolve;
#[cfg(test)]
mod test_media;
#[cfg_attr(not(test), expect(dead_code))]
mod video;
#[cfg_attr(not(test), expect(dead_code))]
mod worker;

pub use resolve::playable;
