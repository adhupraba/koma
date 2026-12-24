//! Koma's media sources: where media files are read from (ADR-0026). Each source joins a `VPath` onto its own
//! root safely for the system it runs on.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod local;

pub use local::{
    Entry, EntryKind, FileStat, LocalFile, LocalSource, check_windows_component, read_retrying,
};
