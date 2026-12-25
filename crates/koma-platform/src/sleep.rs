//! Operating system sleep inhibition during playback.
//!
//! Linux uses the XDG Desktop Portal Inhibit interface over Koma's existing `zbus 5` dependency
//! (works on GNOME, KDE, and inside Flatpak). Windows and macOS return
//! [`SleepError::Unsupported`] until native adapters are built and tested on those machines.

use std::fmt;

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

/// Errors returned by [`SleepInhibit::acquire`].
///
/// Messages are static and never contain reasons, media titles, or OS error text (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum SleepError {
    /// The provided inhibition reason was empty, whitespace-only, or contained a control character.
    #[error("sleep inhibition reason is empty or invalid")]
    InvalidReason,
    /// This operating system's native sleep-inhibition adapter is not implemented yet.
    #[error("operating system sleep inhibition is not supported on this platform yet")]
    Unsupported,
    /// The operating system sleep-inhibition service could not be reached or rejected the request.
    #[error("operating system sleep inhibition is unavailable")]
    Unavailable,
}

pub(crate) trait SleepGuard: Send {
    fn release(&mut self);
}

/// Active sleep-inhibition guard released automatically when dropped.
///
/// Both [`SleepInhibit::acquire`] and dropping this value perform bounded operating system IPC and
/// must not run on the UI thread.
pub struct SleepInhibit {
    guard: Box<dyn SleepGuard>,
}

impl fmt::Debug for SleepInhibit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SleepInhibit").finish_non_exhaustive()
    }
}

impl Drop for SleepInhibit {
    fn drop(&mut self) {
        self.guard.release();
    }
}

impl SleepInhibit {
    /// Acquires a sleep and display-idle inhibition guard with the given user-visible `reason`.
    ///
    /// Performs bounded operating system IPC and must not be called on the UI thread.
    ///
    /// # Errors
    /// Returns [`SleepError::InvalidReason`] if `reason` is empty, whitespace-only, or contains a
    /// control character; [`SleepError::Unsupported`] on platforms without a native adapter; or
    /// [`SleepError::Unavailable`] if the service is missing, times out, or fails.
    pub fn acquire(reason: &str) -> Result<Self, SleepError> {
        validate_reason(reason)?;
        Self::from_guard_result(platform::acquire(reason))
    }

    pub(crate) fn from_guard_result(
        result: Result<Box<dyn SleepGuard>, SleepError>,
    ) -> Result<Self, SleepError> {
        result.map(|guard| Self { guard })
    }
}

fn validate_reason(reason: &str) -> Result<(), SleepError> {
    if reason.trim().is_empty() || reason.chars().any(char::is_control) {
        return Err(SleepError::InvalidReason);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
