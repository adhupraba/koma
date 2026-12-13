//! Koma's domain types and traits: the vocabulary the other crates share. No IO, no threads, no Koma dependency
//! (ADR-0019).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

#[cfg(any(test, feature = "fakes"))]
pub mod fakes;
pub mod location;
pub mod media;
pub mod playable;
pub mod playback;
pub mod source;
pub mod time;

pub use location::{SourceId, VPath, VPathError};
pub use media::{
    ChannelPosition, ChromaLocation, Chromaticity, ColourDescription, ColourMatrix,
    ColourPrimaries, ColourRange, ColourTransfer, ContentLight, HdrMetadata, MasteringDisplay,
    PixelFormat,
};
pub use playable::{Chapter, Located, Playable, PlayableError, Segment, Track, TrackId, TrackKind};
pub use playback::{Command, PlaybackError, PlayerEvent, PlayerState, Speed, gain};
pub use source::{Interrupt, RandomAccess, SourceError};
pub use time::{MediaTime, TimeBase};
