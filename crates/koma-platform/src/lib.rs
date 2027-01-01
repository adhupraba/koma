//! Koma's operating system integration that neither Slint nor winit provides (ADR-0019): desktop settings on Linux
//! (ADR-0016, ADR-0020), cross-platform OS credential storage with session-only fallback (ADR-0029), a single-instance
//! process lock and second-launch activation hand-over, the folders of the application, native error dialogs, OS media
//! keys / now-playing controls (ADR-0013), sleep inhibition, file-manager reveal, folder dialogs, and the times at which
//! frames were shown.
// ADR-0019: only the two `wayland_shim` modules, of `activate` and of `presentation`, may contain `unsafe`, both for
// foreign Wayland handles.
#![deny(unsafe_code)]
#![deny(missing_docs)]

pub mod activate;
pub mod alert;
pub mod credentials;
pub mod dirs;
pub mod instance;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub mod media;
pub mod pick_folder;
pub mod presentation;
pub mod reveal;
pub mod sleep;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use activate::activate_wayland_surface;
pub use activate::{
    APP_OBJECT_PATH, Activation, ActivationServer, HandoverError, launch_activation_token,
    notify_running, resolve_launch_path,
};
pub use alert::{AlertError, show_error};

pub use credentials::{CredentialError, CredentialStore, SERVICE_ID, StorageMode};
pub use dirs::{AppDirs, DirsError, create_private};
pub use instance::{InstanceError, InstanceLock, LOCK_FILE_NAME};
pub use media::{
    DISPLAY_NAME, MPRIS_BUS_NAME, MPRIS_OBJECT_PATH, MediaCommand, MediaControls,
    MediaControlsError, NowPlaying, PlaybackStatus,
};
pub use pick_folder::{CAN_PICK_FOLDERS, PickError, pick_folder};
#[cfg(target_os = "linux")]
pub use presentation::{Presentations, Presented};
pub use reveal::{RevealError, reveal_in_file_manager};
pub use sleep::{SleepError, SleepInhibit};
