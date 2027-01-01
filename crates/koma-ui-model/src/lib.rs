//! The logic of Koma's interface: what the shell does, apart from drawing it. It names no Slint type, so it is tested
//! without a window; `koma-ui` connects it to the Slint files and re-exports these modules (ADR-0075).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod add_files;
pub mod chrome;
pub mod confirm;
pub mod data;
pub mod files;
pub mod focus;
pub mod input;
pub mod library;
pub mod names;
pub mod nav;
pub mod notice;
pub mod overlay;
pub mod pages;
pub mod player;
pub mod restore;
pub mod scroll;
pub mod settings;
pub mod shell;
pub mod strings;
pub mod titles;
