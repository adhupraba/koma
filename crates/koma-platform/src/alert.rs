//! Native modal error message box shown when Koma cannot open a window (ADR-0028, docs/platforms.md).
//!
//! Callers pass static text with no file paths, titles, or personal data. Windows and macOS return
//! [`AlertError::Unsupported`] until native adapters are built and tested on those machines.
#![forbid(unsafe_code)]

use std::io;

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

/// A candidate external command used on Linux to display an error message box.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DialogCommand {
    pub(crate) program: &'static str,
    pub(crate) args: Vec<String>,
}

/// Ordered Linux dialog fallback commands: `zenity`, `kdialog`, then `xmessage`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
#[must_use]
pub(crate) fn linux_dialog_commands(title: &str, body: &str) -> [DialogCommand; 3] {
    [
        DialogCommand {
            program: "zenity",
            args: vec![
                "--error".to_owned(),
                "--no-markup".to_owned(),
                "--title".to_owned(),
                title.to_owned(),
                "--text".to_owned(),
                body.to_owned(),
            ],
        },
        DialogCommand {
            program: "kdialog",
            args: vec![
                "--title".to_owned(),
                title.to_owned(),
                "--error".to_owned(),
                body.to_owned(),
            ],
        },
        DialogCommand {
            program: "xmessage",
            args: vec!["-center".to_owned(), format!("{title}: {body}")],
        },
    ]
}

/// Tries each dialog command in order and stops at the first one that ran (`Ok(true)`).
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn try_dialog_commands(
    commands: &[DialogCommand],
    run: &mut dyn FnMut(&str, &[String]) -> io::Result<bool>,
) -> bool {
    for command in commands {
        if matches!(run(command.program, &command.args), Ok(true)) {
            return true;
        }
    }
    false
}

/// Errors returned by [`show_error`].
///
/// Messages are static and never contain dialog text or OS error text (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum AlertError {
    /// This operating system's native error dialog adapter is not implemented yet.
    #[error("native error dialogs are not supported on this platform yet")]
    Unsupported,
    /// No native error dialog tool could be run.
    #[error("no native error dialog is available")]
    Unavailable,
}

/// Shows a native modal error message box.
///
/// # Errors
/// Returns [`AlertError::Unsupported`] on platforms without an adapter, or
/// [`AlertError::Unavailable`] when no dialog binary could be run.
pub fn show_error(title: &str, body: &str) -> Result<(), AlertError> {
    platform::show_error(title, body)
}

#[cfg(test)]
mod tests;
