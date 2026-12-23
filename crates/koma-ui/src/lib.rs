//! Koma's interface in the Marquee design. The Slint files in `ui/` hold the theme tokens (ADR-0007). The modules here
//! decide what the shell does and name no Slint type, so they are tested without a window.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod chrome;
pub mod focus;
pub mod input;
pub mod nav;
pub mod overlay;
pub mod shell;
pub mod strings;
