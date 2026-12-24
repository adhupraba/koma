//! Koma's library: what the files of a source are. It holds the file name parser ([`name`]),
//! the scoring of search results ([`score`]), and the source scanner ([`scan`]).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod name;
pub mod scan;
pub mod score;
mod title;
