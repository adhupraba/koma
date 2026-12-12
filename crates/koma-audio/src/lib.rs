//! Koma's sound output: decoded samples in, sound on the device out (ADR-0014, ADR-0037, ADR-0040).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

// The writer, which joins these three, follows in the next change.
#[cfg_attr(not(test), expect(dead_code))]
mod clock;
mod error;
pub mod layout;
mod limiter;
mod mix;
mod num;
#[cfg_attr(not(test), expect(dead_code))]
mod render;
pub mod resample;
#[cfg_attr(not(test), expect(dead_code))]
mod shared;
mod tempo;

pub use clock::{ClockReader, Position};
pub use error::AudioError;
pub use limiter::Limiter;
pub use mix::Mixer;
pub use render::Renderer;
pub use resample::Resampler;
pub use shared::Controls;
pub use tempo::{Speed, Tempo};
