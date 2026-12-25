//! macOS media-control adapter stub (ADR-0061).
//!
//! Native `MPNowPlayingInfoCenter` integration waits for development access to the macOS machine.

use super::{CommandHandler, MediaBackend, MediaControlsError};

pub(crate) fn start(
    _on_command: CommandHandler,
) -> Result<Box<dyn MediaBackend>, MediaControlsError> {
    Err(MediaControlsError::Unsupported)
}
