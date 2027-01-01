//! Koma's interface in the Marquee design. The Slint files in `ui/` draw it: theme tokens (ADR-0007), components and
//! overlays. The modules of `koma-ui-model`, re-exported here, decide what the shell does and name no Slint type
//! (ADR-0075); only `bind` connects them to the generated code in `ui`.
#![deny(unsafe_code)] // not `forbid`: Slint's generated code in `ui` allows it (ADR-0059)
#![deny(missing_docs)]

pub mod bind;
#[allow(unsafe_code)] // Slint's generated code (ADR-0059)
pub mod ui;

pub use koma_ui_model::{
    add_files, chrome, confirm, data, files, focus, input, library, names, nav, notice, overlay,
    pages, player, restore, scroll, settings, shell, strings, titles,
};
