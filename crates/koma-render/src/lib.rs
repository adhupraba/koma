//! Koma's video renderer: turns decoded frames into the picture on screen with correct colour, scaling and tone
//! mapping (step 5 design). Every decision is a pure function, so the GPU output can be tested against it (ADR-0045).
// ADR-0019: the hardware interop module of step 5b will be the one exception, with a justified `allow`.
#![deny(unsafe_code)]
#![deny(missing_docs)]

pub mod colour;
pub mod frame;
pub mod layout;
pub mod renderer;
#[cfg(test)]
mod testing;
mod textures;
pub mod tonemap;
pub mod transfer;
#[allow(dead_code)] // Task 9–11 GPU passes (PR 5a-3) are the first non-test callers.
pub(crate) mod uniforms;

pub use renderer::{Encoding, Output, Renderer, Scaler};
