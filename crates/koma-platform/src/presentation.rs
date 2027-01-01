//! When each frame of a window was shown, from Wayland's `presentation-time` protocol (V-26). Only a program that
//! measures frames asks; Linux only.

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::{Presentations, Presented};
