//! The logic of Koma's interface: what the shell does, apart from drawing it. It names no Slint type, so it is tested
//! without a window; `koma-ui` connects it to the Slint files and re-exports these modules (ADR-0075).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod chrome;
pub mod data;
pub mod focus;
pub mod input;
pub mod nav;
pub mod overlay;
pub mod pages;
pub mod restore;
pub mod scroll;
pub mod shell;
pub mod strings;
