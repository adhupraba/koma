//! Koma's interface in the Marquee design. The Slint files in `ui/` draw it: theme tokens (ADR-0007), components and
//! overlays. The modules here decide what the shell does and name no Slint type, so they are tested without a window;
//! only `bind` connects them to the generated code in `ui`.
#![deny(unsafe_code)] // not `forbid`: Slint's generated code in `ui` allows it (ADR-0059)
#![deny(missing_docs)]

pub mod bind;
pub mod chrome;
pub mod confirm;
pub mod data;
pub mod files;
pub mod focus;
pub mod input;
mod names;
pub mod nav;
pub mod notice;
pub mod overlay;
pub mod pages;
pub mod restore;
pub mod scroll;
pub mod shell;
pub mod strings;
#[allow(unsafe_code)] // Slint's generated code (ADR-0059)
pub mod ui;
