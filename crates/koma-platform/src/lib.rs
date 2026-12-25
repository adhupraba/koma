//! Koma's operating system integration that neither Slint nor winit provides (ADR-0019): desktop settings on Linux
//! (ADR-0016, ADR-0020) and cross-platform OS credential storage with session-only fallback (ADR-0029).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod credentials;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub use credentials::{CredentialError, CredentialStore, SERVICE_ID, StorageMode};
