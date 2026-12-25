//! Revealing a media file in the operating system's file manager.
//!
//! Linux uses `org.freedesktop.FileManager1` over Koma's existing `zbus 5` dependency. Windows and
//! macOS return [`RevealError::Unsupported`] until native adapters are built and tested on those
//! machines.

use std::io;
use std::path::Path;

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

/// Errors returned by [`reveal_in_file_manager`].
///
/// Messages are static and never contain file paths, URIs, or OS error text (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum RevealError {
    /// The path was relative or contained an embedded NUL byte.
    #[error("path to reveal must be absolute and valid")]
    InvalidPath,
    /// The target path does not exist.
    #[error("path to reveal does not exist")]
    NotFound,
    /// This operating system's native file-manager adapter is not implemented yet.
    #[error("revealing files in the file manager is not supported on this platform yet")]
    Unsupported,
    /// The file-manager service could not be reached, timed out, or failed.
    #[error("file manager reveal service is unavailable")]
    Unavailable,
}

/// Opens the operating system's file manager with `path` selected.
///
/// Performs filesystem metadata lookup and bounded operating system IPC, so it must not be called
/// on the UI thread. File paths and URIs are never included in errors or logs (ADR-0028).
///
/// # Errors
/// Returns [`RevealError::InvalidPath`] if `path` is relative or contains a NUL byte,
/// [`RevealError::NotFound`] if `path` does not exist, [`RevealError::Unsupported`] on platforms
/// without a native adapter, or [`RevealError::Unavailable`] if metadata lookup or the OS service
/// fails.
pub fn reveal_in_file_manager(path: &Path) -> Result<(), RevealError> {
    validate_path(path)?;
    platform::reveal(path)
}

fn validate_path(path: &Path) -> Result<(), RevealError> {
    if !path.is_absolute() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(RevealError::InvalidPath);
    }
    std::fs::symlink_metadata(path)
        .map(|_| ())
        .map_err(|err| map_metadata_error(err.kind()))
}

fn map_metadata_error(kind: io::ErrorKind) -> RevealError {
    match kind {
        io::ErrorKind::NotFound => RevealError::NotFound,
        _ => RevealError::Unavailable,
    }
}

#[cfg(test)]
mod tests;
