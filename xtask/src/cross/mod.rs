//! Checks for Windows and macOS on a Linux machine
//! ([ADR-0069](../../../docs/adr/0069-local-windows-and-macos-checks.md)).

pub mod env;
pub mod gaps;
pub mod run;
pub mod setup;

use crate::tools::HostOs;

/// The folder of everything the cross commands need; worktrees that link `.ffmpeg` share it.
pub const DIR: &str = ".ffmpeg/cross";

/// The Windows target.
pub const WINDOWS_TARGET: &str = "x86_64-pc-windows-msvc";

/// The macOS target.
pub const MACOS_TARGET: &str = "aarch64-apple-darwin";

/// The Wine prefix, so that the user's own is never used.
const PREFIX: &str = ".ffmpeg/cross/wine";

/// The build of FFmpeg and libass for Windows that CI made.
const FFMPEG: &str = ".ffmpeg/cross/ffmpeg";

/// cargo-xwin's cache, which holds Microsoft's SDK and C runtime.
const XWIN: &str = ".ffmpeg/cross/xwin";

/// Says why the cross commands cannot run on `os`.
fn linux_only(os: HostOs) -> Result<(), String> {
    if os == HostOs::Linux {
        Ok(())
    } else {
        Err("runs on Linux only; on this system `cargo xtask ci` does the job".to_owned())
    }
}
