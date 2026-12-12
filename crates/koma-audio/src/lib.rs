//! Koma's sound output: decoded samples in, sound on the device out (ADR-0014, ADR-0037, ADR-0040).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod clock;
mod cpal_output;
pub mod device;
mod error;
pub mod layout;
mod limiter;
mod mix;
mod num;
mod render;
pub mod resample;
mod shared;
mod tempo;
mod writer;

pub use koma_core::Speed;

pub use clock::{ClockReader, Position};
pub use cpal_output::CpalBackend;
pub use device::{Backend, Stream};
pub use error::{AudioError, OutputError};
pub use limiter::Limiter;
pub use mix::Mixer;
pub use render::Renderer;
pub use resample::Resampler;
pub use shared::Controls;
pub use tempo::Tempo;
pub use writer::{DeviceFormat, Writer, pipe};
