//! Koma's domain types and traits: the vocabulary the other crates share. No IO, no threads, no Koma dependency
//! (ADR-0019).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod location;
pub mod playable;
pub mod time;

pub use location::{SourceId, VPath, VPathError};
pub use playable::{Chapter, Located, Playable, PlayableError, Segment, Track, TrackId, TrackKind};
pub use time::{MediaTime, TimeBase};
