//! Choosing a local folder through the operating system's dialog (step 11, Task 22, D27).
//!
//! Linux speaks to `org.freedesktop.portal.FileChooser` over Koma's existing `zbus 5` dependency.
//! Windows and macOS return [`PickError::Unsupported`] until native adapters are built and tested on
//! those machines.
#![forbid(unsafe_code)]

use std::path::PathBuf;

use thiserror::Error;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(target_os = "windows")]
use windows as platform;

/// Whether this platform can open a folder dialog today.
pub const CAN_PICK_FOLDERS: bool = cfg!(target_os = "linux");

/// Errors returned by [`pick_folder`].
///
/// Messages are static and never contain paths, URIs, or OS error text (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PickError {
    /// This operating system's native folder dialog is not implemented yet.
    #[error("choosing a folder is not supported on this platform yet")]
    Unsupported,
    /// The folder dialog service could not be reached, timed out, or returned an unusable answer.
    #[error("folder dialog service is unavailable")]
    Unavailable,
}

/// Shows the operating system's folder dialog and waits for the user to choose a folder or cancel.
///
/// Returns `Ok(None)` when the user cancels. Performs blocking IPC and waits for user input, so it
/// must not be called on the interface thread. Paths and URIs are never logged or put in errors
/// (ADR-0028).
///
/// # Errors
/// Returns [`PickError::Unsupported`] on platforms without a native adapter, or
/// [`PickError::Unavailable`] if the dialog service cannot be reached, fails, or returns an
/// invalid response.
pub fn pick_folder(title: &str) -> Result<Option<PathBuf>, PickError> {
    platform::pick(title)
}

#[cfg(test)]
mod tests;
