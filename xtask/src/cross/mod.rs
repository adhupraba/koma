//! Checks for Windows and macOS on a Linux machine
//! ([ADR-0069](../../../docs/adr/0069-local-windows-and-macos-checks.md)).

pub mod env;
pub mod gaps;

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
