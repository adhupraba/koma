//! Koma's operating system integration that neither Slint nor winit provides (ADR-0019). So far only the desktop
//! settings on Linux: the order of the window buttons (ADR-0020) and reduced motion (ADR-0016).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

#[cfg(target_os = "linux")]
pub mod linux;
