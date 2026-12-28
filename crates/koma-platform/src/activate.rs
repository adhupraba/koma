//! Single-instance activation hand-over: a second launch raises the running window and optionally
//! passes it a file to open (step 11 design §4.5, §9 decision 10).
//!
//! Linux uses `org.freedesktop.Application` over Koma's existing `zbus 5` dependency and
//! `xdg_activation_v1` for Wayland focus raising (V-118). Windows and macOS return
//! [`HandoverError::Unsupported`] until native adapters are built and tested on those machines.
// ADR-0019: `linux::wayland_shim` is the sole submodule allowed to contain `unsafe`.
#![deny(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};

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

/// D-Bus object path for `org.freedesktop.Application` (ADR-0023).
pub const APP_OBJECT_PATH: &str = "/io/github/adhupraba/koma";

/// Request sent by a second launch to the running Koma instance.
#[derive(Clone, PartialEq, Eq)]
pub struct Activation {
    /// Absolute file path to open, if the second launch passed one.
    pub file: Option<PathBuf>,
    /// Wayland/X11 activation token (`XDG_ACTIVATION_TOKEN` or `DESKTOP_STARTUP_ID`), if present.
    pub token: Option<String>,
}

/// Written by hand so file paths and activation tokens never appear in logs or panic output (ADR-0028).
impl fmt::Debug for Activation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Activation")
            .field("has_file", &self.file.is_some())
            .field("has_token", &self.token.is_some())
            .finish()
    }
}

/// Errors returned by [`notify_running`] and [`ActivationServer::start`].
///
/// Messages are static and never contain file paths, URIs, tokens, or OS error text (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum HandoverError {
    /// This operating system's native hand-over adapter is not implemented yet.
    #[error("single-instance hand-over is not supported on this platform yet")]
    Unsupported,
    /// The running instance could not be reached or the activation server could not start.
    #[error("could not reach the running Koma instance")]
    Unavailable,
}

/// Reads the activation token from the process environment (`XDG_ACTIVATION_TOKEN`, then `DESKTOP_STARTUP_ID`).
#[must_use]
pub fn launch_activation_token() -> Option<String> {
    let xdg = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    let startup_id = std::env::var("DESKTOP_STARTUP_ID").ok();
    pick_activation_token(xdg.as_deref(), startup_id.as_deref())
}

/// Picks the first non-empty activation token, trimming surrounding whitespace.
#[must_use]
pub fn pick_activation_token(xdg: Option<&str>, startup_id: Option<&str>) -> Option<String> {
    [xdg, startup_id]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|token| !token.is_empty())
        .map(str::to_owned)
}

/// Resolves a launch file path against `cwd` when relative; leaves absolute paths unchanged.
#[must_use]
pub fn resolve_launch_path(file: &Path, cwd: Option<&Path>) -> PathBuf {
    if file.is_absolute() {
        return file.to_path_buf();
    }
    match cwd {
        Some(dir) => dir.join(file),
        None => file.to_path_buf(),
    }
}

/// Encodes an absolute path as a `file://` URI.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn encode_file_uri(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if matches!(
            byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/'
        ) {
            uri.push(char::from(byte));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[usize::from(byte >> 4)]));
            uri.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    uri
}

/// Decodes a `file://` URI back into a local path, rejecting foreign hosts and embedded NUL bytes.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = match rest.strip_prefix("localhost") {
        Some(after) if after.starts_with('/') => after,
        None if rest.starts_with('/') => rest,
        _ => return None,
    };
    let mut bytes = Vec::with_capacity(path_part.len());
    let mut raw = path_part.as_bytes().iter().copied();
    while let Some(byte) = raw.next() {
        let decoded = if byte == b'%' {
            let high = hex_digit(raw.next()?)?;
            let low = hex_digit(raw.next()?)?;
            (high << 4) | low
        } else {
            byte
        };
        if decoded == 0 {
            return None;
        }
        bytes.push(decoded);
    }
    bytes_to_path(bytes)
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(unix)]
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
#[allow(clippy::unnecessary_wraps)] // matches the fallible non-Unix UTF-8 conversion signature
fn bytes_to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(not(unix))]
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn bytes_to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    let text = String::from_utf8(bytes).ok()?;
    Some(PathBuf::from(text))
}

/// Notifies an already-running Koma instance over OS IPC to raise its window and optionally open `file`.
///
/// # Errors
/// Returns [`HandoverError::Unsupported`] on platforms without an adapter, or
/// [`HandoverError::Unavailable`] when the running instance cannot be reached.
pub fn notify_running(file: Option<&Path>, token: Option<&str>) -> Result<(), HandoverError> {
    platform::notify_running(file, token)
}

/// Background listener for incoming second-launch activations; stops and joins its thread on drop.
pub struct ActivationServer {
    _inner: platform::Server,
}

impl fmt::Debug for ActivationServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivationServer").finish_non_exhaustive()
    }
}

impl ActivationServer {
    /// Starts listening for second-launch activations and invokes `handler` on a worker thread.
    ///
    /// # Errors
    /// Returns [`HandoverError::Unsupported`] on platforms without an adapter, or
    /// [`HandoverError::Unavailable`] when the OS IPC name cannot be claimed or the thread fails to start.
    pub fn start(handler: impl Fn(Activation) + Send + 'static) -> Result<Self, HandoverError> {
        platform::start_server(Box::new(handler)).map(|inner| Self { _inner: inner })
    }
}

/// Activates an existing Wayland window surface with an `xdg_activation_v1` token (Linux Wayland only).
///
/// Returns `true` when the activation request was sent and flushed, or `false` on non-Wayland handles,
/// empty tokens, missing protocol support, or compositor errors.
#[cfg(target_os = "linux")]
#[must_use]
pub fn activate_wayland_surface(
    display: raw_window_handle::RawDisplayHandle,
    window: raw_window_handle::RawWindowHandle,
    token: &str,
) -> bool {
    platform::activate_wayland_surface(display, window, token)
}

#[cfg(test)]
mod tests;
