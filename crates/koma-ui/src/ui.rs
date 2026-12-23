//! Generated Slint bindings for `ui/app.slint`, or in this crate's own tests for `tests/test-window.slint`, whose
//! `AppWindow` is the same window with elements to test.
//!
//! In a module of its own because Slint's generated code contains `#[allow(unsafe_code)]` and does not follow Koma's
//! lints (ADR-0059).
#![allow(
    unsafe_code,
    missing_docs,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo
)]

#[cfg(not(test))]
include!(concat!(env!("OUT_DIR"), "/app.rs"));
#[cfg(test)]
include!(concat!(env!("OUT_DIR"), "/test-window.rs"));
