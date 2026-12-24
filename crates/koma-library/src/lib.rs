//! Koma's library: what the files of a source are. So far it holds the file name parser ([`name`]) and
//! the scoring of search results ([`score`]).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod name;
pub mod score;
mod title;
