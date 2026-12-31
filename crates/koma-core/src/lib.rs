//! Koma's domain types and traits: the vocabulary the other crates share. No IO, no threads, no Koma dependency
//! (ADR-0019).
#![deny(unsafe_code)]
#![deny(missing_docs)]

pub mod details;
#[cfg(any(test, feature = "fakes"))]
pub mod fakes;
// ADR-0049: `pub unsafe fn` seal constructors only; zero unsafe operations.
#[allow(unsafe_code)]
pub mod hw;
pub mod item;
pub mod jobs;
pub mod library;
pub mod location;
pub mod media;
pub mod playable;
pub mod playback;
pub mod redact;
pub mod source;
pub mod source_state;
pub mod subtitle;
pub mod time;

pub use details::{
    CLOCK_TOLERANCE, Details, DetailsRequest, DetailsSource, KEEP_DETAILS_FOR, NfoHint, Picture,
    PictureError, PictureStore, REFRESH_DETAILS_AFTER, REFRESH_INCOMPLETE_AFTER,
};
pub use item::{ItemKey, ItemState, Progress, TmdbId};
pub use jobs::{
    DetailsItem, FileProbe, HdrKind, Job, JobId, JobKind, JobStore, JobTarget, JobWrite,
    LONGEST_WAIT, MatchItem, MatchItemKind, MatchState, MediaProbe, ProbeError, ProbeInfo, Saved,
    SearchCandidate, SearchError, SearchKind, TitleSearch, job_priority,
};
pub use library::{
    BesideFile, Card, CardKind, Credit, CreditRole, FileId, FileStat, Genre, ItemDetails, ItemFile,
    ItemId, ItemKind, ItemMetadata, LibraryCounts, LibraryFile, LibraryStore, LibraryWrite,
    SearchHits, StoreError, TitleKind, TitleOrder, TitleQuery,
};
pub use location::{Source, SourceFolder, SourceId, VPath, VPathError};
pub use media::{
    ChannelPosition, ChromaLocation, Chromaticity, ColourDescription, ColourMatrix,
    ColourPrimaries, ColourRange, ColourTransfer, ContentLight, HdrMetadata, MasteringDisplay,
    PixelFormat,
};
pub use playable::{
    Chapter, Located, Playable, PlayableError, Segment, Track, TrackId, TrackKind, TrackSource,
};
pub use playback::{Command, PlaybackError, PlayerEvent, PlayerState, Speed, gain};
pub use redact::{Redacted, short_hash};
pub use source::{Entry, EntryKind, Interrupt, MediaSource, RandomAccess, SourceError};
pub use source_state::{RootLook, ScanNow, SourceNow, SourceState, SourcesNow};
pub use subtitle::{SubtitleBackground, SubtitleColour, SubtitleSize, TextStyle};
pub use time::{MediaTime, TimeBase};
