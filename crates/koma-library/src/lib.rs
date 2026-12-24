//! Koma's library: what the files of a source are. It holds the file name parser ([`name`]),
//! the scoring of search results ([`score`]), content fingerprinting ([`fingerprint`]),
//! the source scanner ([`scan`]), and the background job runner ([`jobs`]).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod fingerprint;
pub mod jobs;
pub mod name;
pub mod scan;
pub mod score;
mod title;
