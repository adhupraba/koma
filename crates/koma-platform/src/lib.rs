//! Koma's operating system integration that neither Slint nor winit provides (ADR-0019): desktop settings on Linux
//! (ADR-0016, ADR-0020), cross-platform OS credential storage with session-only fallback (ADR-0029), a single-instance
//! process lock, the folders of the application, OS media keys / now-playing controls (ADR-0013), sleep inhibition, and
//! file-manager reveal.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod credentials;
pub mod dirs;
pub mod instance;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub mod media;
pub mod reveal;
pub mod sleep;
#[cfg(target_os = "windows")]
mod windows;

pub use credentials::{CredentialError, CredentialStore, SERVICE_ID, StorageMode};
pub use dirs::{AppDirs, DirsError, create_private};
pub use instance::{InstanceError, InstanceLock, LOCK_FILE_NAME};
pub use media::{
    DISPLAY_NAME, MPRIS_BUS_NAME, MPRIS_OBJECT_PATH, MediaCommand, MediaControls,
    MediaControlsError, NowPlaying, PlaybackStatus,
};
pub use reveal::{RevealError, reveal_in_file_manager};
pub use sleep::{SleepError, SleepInhibit};
