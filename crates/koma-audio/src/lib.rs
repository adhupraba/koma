//! Koma's sound output: decoded samples in, sound on the device out (ADR-0014, ADR-0037, ADR-0040).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod error;
pub mod layout;
mod mix;
pub mod resample;

pub use error::AudioError;
pub use mix::Mixer;
pub use resample::Resampler;
