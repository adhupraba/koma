//! Operating system media keys and now-playing controls (ADR-0013).
//!
//! Linux exposes MPRIS2 directly over Koma's existing `zbus 5` dependency. Windows and macOS return
//! [`MediaControlsError::Unsupported`] until native SMTC and `MPNowPlayingInfoCenter` adapters are
//! tested on those machines.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// MPRIS2 well-known D-Bus name used on Linux (ADR-0023).
pub const MPRIS_BUS_NAME: &str = "org.mpris.MediaPlayer2.io.github.adhupraba.koma";
/// MPRIS2 D-Bus object path used on Linux.
pub const MPRIS_OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
/// User-visible player name published to the operating system.
pub const DISPLAY_NAME: &str = "Koma";

/// Playback state reported to the operating system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackStatus {
    /// Nothing is loaded or playback has stopped.
    #[default]
    Stopped,
    /// Media is actively playing.
    Playing,
    /// Media is loaded and paused.
    Paused,
}

/// Now-playing metadata published to the operating system.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct NowPlaying {
    /// Primary title (for example film or episode title).
    pub title: Option<String>,
    /// Secondary line (for example director, show title, or artist).
    pub subtitle: Option<String>,
    /// Collection, series, or album name.
    pub album: Option<String>,
    /// Artwork URL (`file://` or `https://` only; other schemes are dropped).
    pub art_url: Option<String>,
    /// Total duration, clamped to `i64::MAX` microseconds.
    pub duration: Option<Duration>,
}

impl fmt::Debug for NowPlaying {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NowPlaying")
            .field("has_title", &self.title.is_some())
            .field("has_subtitle", &self.subtitle.is_some())
            .field("has_album", &self.album.is_some())
            .field("has_art_url", &self.art_url.is_some())
            .field("duration", &self.duration)
            .finish_non_exhaustive()
    }
}

/// Validated metadata stored and forwarded to the OS backend.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct SanitizedNowPlaying {
    pub(crate) title: Option<String>,
    pub(crate) subtitle: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) art_url: Option<String>,
    pub(crate) duration_us: Option<i64>,
}

impl SanitizedNowPlaying {
    pub(crate) fn from_public(metadata: &NowPlaying) -> Self {
        Self {
            title: metadata.title.clone(),
            subtitle: metadata.subtitle.clone(),
            album: metadata.album.clone(),
            art_url: metadata.art_url.as_deref().and_then(sanitize_art_url),
            duration_us: metadata.duration.map(duration_to_micros),
        }
    }
}

/// Commands received from operating system media keys or now-playing controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand {
    /// Start or resume playback.
    Play,
    /// Pause playback.
    Pause,
    /// Toggle between playing and paused.
    TogglePlayPause,
    /// Stop playback.
    Stop,
    /// Skip to the next item.
    Next,
    /// Return to the previous item.
    Previous,
    /// Seek relative to the current position in microseconds (may be negative).
    SeekRelative(i64),
    /// Seek to an absolute position from the start of the item.
    SeekAbsolute(Duration),
    /// Raise Koma's window to the foreground.
    Raise,
    /// Request Koma to quit cleanly.
    Quit,
}

/// Errors returned by [`MediaControls`].
///
/// Messages are static and never contain titles, URLs, or OS error text (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum MediaControlsError {
    /// This operating system's native media-control adapter is not implemented yet.
    #[error("operating system media controls are not supported on this platform yet")]
    Unsupported,
    /// The operating system media-control service could not be reached or claimed.
    #[error("operating system media controls are unavailable")]
    Unavailable,
    /// The background media-control service has stopped or disconnected.
    #[error("operating system media controls disconnected")]
    Disconnected,
}

pub(crate) type CommandHandler = Arc<dyn Fn(MediaCommand) + Send + Sync>;

pub(crate) trait MediaBackend: Send {
    fn set_playback(&mut self, status: PlaybackStatus) -> Result<(), MediaControlsError>;
    fn set_metadata(&mut self, metadata: &SanitizedNowPlaying) -> Result<(), MediaControlsError>;
    fn set_position(&mut self, position_us: i64) -> Result<(), MediaControlsError>;
}

/// Handle to operating system media controls and now-playing integration.
pub struct MediaControls {
    backend: Box<dyn MediaBackend>,
    status: PlaybackStatus,
    metadata: Option<SanitizedNowPlaying>,
}

impl fmt::Debug for MediaControls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaControls")
            .field("status", &self.status)
            .field("has_metadata", &self.metadata.is_some())
            .finish_non_exhaustive()
    }
}

impl MediaControls {
    /// Starts operating system media controls, invoking `on_command` when the OS sends a control
    /// event.
    ///
    /// On Linux this connects synchronously to the session D-Bus and claims [`MPRIS_BUS_NAME`], so
    /// call it off the UI thread. `on_command` runs synchronously on the `"media-controls"` thread,
    /// so do not block or drop [`MediaControls`] inside it. On Windows and macOS this returns
    /// [`MediaControlsError::Unsupported`].
    ///
    /// # Errors
    /// Returns [`MediaControlsError::Unsupported`] on unimplemented platforms or
    /// [`MediaControlsError::Unavailable`] when the OS media-control service cannot be claimed.
    pub fn start(
        on_command: impl Fn(MediaCommand) + Send + Sync + 'static,
    ) -> Result<Self, MediaControlsError> {
        let handler: CommandHandler = Arc::new(on_command);
        #[cfg(target_os = "linux")]
        let backend = linux::start(handler);
        #[cfg(target_os = "windows")]
        let backend = windows::start(handler);
        #[cfg(target_os = "macos")]
        let backend = macos::start(handler);
        Self::from_backend_result(backend)
    }

    pub(crate) fn from_backend_result(
        result: Result<Box<dyn MediaBackend>, MediaControlsError>,
    ) -> Result<Self, MediaControlsError> {
        result.map(Self::with_backend)
    }

    pub(crate) fn with_backend(backend: Box<dyn MediaBackend>) -> Self {
        Self {
            backend,
            status: PlaybackStatus::Stopped,
            metadata: None,
        }
    }

    /// Updates the reported playback state, skipping redundant updates.
    ///
    /// # Errors
    /// Returns [`MediaControlsError::Disconnected`] if the OS service stopped.
    pub fn set_playback(&mut self, status: PlaybackStatus) -> Result<(), MediaControlsError> {
        if self.status == status {
            return Ok(());
        }
        self.backend.set_playback(status)?;
        self.status = status;
        Ok(())
    }

    /// Updates the reported now-playing metadata, sanitizing `art_url` and skipping redundant
    /// updates.
    ///
    /// # Errors
    /// Returns [`MediaControlsError::Disconnected`] if the OS service stopped.
    pub fn set_metadata(&mut self, metadata: &NowPlaying) -> Result<(), MediaControlsError> {
        let sanitized = SanitizedNowPlaying::from_public(metadata);
        if self.metadata.as_ref() == Some(&sanitized) {
            return Ok(());
        }
        self.backend.set_metadata(&sanitized)?;
        self.metadata = Some(sanitized);
        Ok(())
    }

    /// Updates the cached playback position, clamped to `i64::MAX` microseconds.
    ///
    /// # Errors
    /// Returns [`MediaControlsError::Disconnected`] if the OS service stopped.
    pub fn set_position(&mut self, position: Duration) -> Result<(), MediaControlsError> {
        self.backend.set_position(duration_to_micros(position))
    }
}

pub(crate) fn duration_to_micros(duration: Duration) -> i64 {
    i64::try_from(duration.as_micros()).unwrap_or(i64::MAX)
}

pub(crate) fn sanitize_art_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.chars().any(char::is_control) {
        return None;
    }
    let tail = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("https://"))?;
    if tail.is_empty() {
        return None;
    }
    Some(trimmed.to_owned())
}

#[cfg(test)]
mod tests;
