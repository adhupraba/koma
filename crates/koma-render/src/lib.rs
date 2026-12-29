//! Koma's video renderer: turns decoded frames into the picture on screen with correct colour, scaling and tone
//! mapping (step 5 design). Every decision is a pure function, so the GPU output can be tested against it (ADR-0045).
// ADR-0019 / ADR-0049: `interop` is the sole module allowed to contain `unsafe` for wgpu-hal/Vulkan interop.
#![deny(unsafe_code)]
#![deny(missing_docs)]

pub use wgpu;

pub mod ambient;
mod artwork;
mod blur;
pub mod colour;
mod device_select;
pub mod frame;
pub mod glass;
#[allow(unsafe_code)] // ADR-0019 / ADR-0049: wgpu-hal device setup and zero-copy surface import
pub mod interop;
pub mod layout;
pub mod peak;
mod pool;
mod readback;
pub mod renderer;
pub mod staging;
mod stats;
mod subtitle_staging;
mod subtitles;
#[cfg(test)]
mod testing;
mod textures;
pub mod tonemap;
pub mod transfer;
pub(crate) mod uniforms;

pub use artwork::StagedPicture;
pub use glass::glass_size;
pub use interop::{HwDecodeCap, SharedGpu, open_device};
pub use renderer::{Encoding, FrameTiming, Glass, Output, Renderer, Scaler, TIMESTAMP_COUNT};
pub use staging::{Slot, Staging};
pub use subtitle_staging::{SubtitleSlot, SubtitleStaging};
pub use subtitles::SubtitleImage;
