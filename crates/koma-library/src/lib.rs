//! Koma's library: what the files of a source are. It holds the file name parser ([`name`]),
//! the scoring of search results ([`score`]), content fingerprinting ([`fingerprint`]),
//! the source scanner ([`scan`]), the background job runner ([`jobs`]), and folder watching ([`watch`]).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

// The jobs use it from the next commit.
#[allow(dead_code)]
mod beside;
pub mod fingerprint;
pub mod jobs;
pub mod local;
pub mod name;
pub mod scan;
pub mod score;
mod title;
pub mod watch;
