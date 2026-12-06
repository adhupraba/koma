//! Koma's domain types and traits: the vocabulary the other crates share. No IO, no threads, no Koma dependency
//! (ADR-0019).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod time;

pub use time::{MediaTime, TimeBase};
