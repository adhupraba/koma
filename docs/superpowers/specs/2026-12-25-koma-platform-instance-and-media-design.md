# `koma-platform` Single-Instance Guard and Media Controls Design

- **Date:** 2026-12-25
- **Related:** [ADR-0013](../../adr/0013-input-model-and-focus.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0023](../../adr/0023-release-signing-readiness.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0061](../../adr/0061-mutants-of-other-systems-left-out.md)
- **Status:** Accepted (implemented in Phase 1 Step 10-2)

## 1. Goal

Add two `koma-platform` capabilities required before Step 11 (`koma-app` integration):

1. A cross-platform **single-instance guard** (`InstanceLock`) held before `koma-app` opens `user.db` and `library.db`.
2. **OS media keys and now-playing integration** (`MediaControls`) using MPRIS2 over Koma's existing `zbus 5` dependency on Linux, with explicit `Unsupported` stubs on Windows and macOS until those machines are available.

## 2. Single-instance guard (`koma_platform::instance`)

- `LOCK_FILE_NAME = "koma.lock"`.
- `InstanceLock::acquire(dir: &Path) -> Result<InstanceLock, InstanceError>` creates `dir` if missing, opens `<dir>/koma.lock`, and acquires an exclusive non-blocking OS lock via `std::fs::File::try_lock()` (stable since Rust 1.89; zero new dependencies, zero `unsafe`).
- `InstanceError::{AlreadyRunning, Io(io::ErrorKind)}` uses static messages and never embeds directory paths, file names, or raw OS error strings (ADR-0028).
- `InstanceLock` implements a redacted `Debug` (omits path and file descriptor) and releases the lock automatically on drop or process exit.

## 3. OS media keys and now-playing (`koma_platform::media`, closes V-38)

### Evaluation of `souvlaki 0.9.3` (checked 2026-12-25)

Inspection of `souvlaki 0.9.3` (`MIT`) crate source showed three blockers for Koma's quality and panic-free rules:

- Linux `use_zbus` backend calls `.unwrap()` on the D-Bus service loop inside a background thread (panicking when no session bus is running) and `.unwrap()` on `duration.as_micros().try_into()`.
- Windows backend calls `config.hwnd.expect(...)`.
- macOS backend depends on legacy `objc 0.2.7` rather than `objc2` (already in the workspace tree through Slint/winit).

Koma therefore implements MPRIS2 directly on its existing `zbus 5` dependency on Linux (zero new crates, zero panics, 100% tested over an in-process fake D-Bus socket pair). Native Windows SMTC and macOS `MPNowPlayingInfoCenter` return `Err(MediaControlsError::Unsupported)` until development resumes on those machines (matching Step 7 tasks 18 and 19).

### Public API

- Constants: `MPRIS_BUS_NAME = "org.mpris.MediaPlayer2.io.github.adhupraba.koma"`, `MPRIS_OBJECT_PATH = "/org/mpris/MediaPlayer2"`, `DISPLAY_NAME = "Koma"`.
- `PlaybackStatus::{Stopped, Playing, Paused}`.
- `NowPlaying` (`title`, `subtitle`, `album`, `art_url`, `duration`) with custom redacted `Debug` (ADR-0028: booleans and duration only, never titles or URLs).
- `MediaCommand::{Play, Pause, TogglePlayPause, Stop, Next, Previous, SeekRelative(i64), SeekAbsolute(Duration), Raise, Quit}`.
- `MediaControlsError::{Unsupported, Unavailable, Disconnected}` with static redacted messages.
- `MediaControls`: `start(on_command)`, `set_playback(status)`, `set_metadata(&NowPlaying)`, `set_position(Duration)`, redacted `Debug`, and clean thread shutdown on drop.

## 4. Invariants

- `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]` remain enabled across `koma-platform`.
- Per-OS modules live in `media/linux.rs`, `media/windows.rs`, and `media/macos.rs` behind matching `cfg(target_os = ...)` attributes per ADR-0061 (`cargo xtask check-os-files`).
- `art_url` accepts only `file://` or `https://` with a non-empty remainder and no ASCII control characters.
- Durations and positions saturate at `i64::MAX` microseconds; negative MPRIS `SetPosition` requests are ignored.
- Redundant `set_playback` and `set_metadata` calls are skipped to avoid unnecessary D-Bus `PropertiesChanged` signals.
- Unit tests never register a real MPRIS name on the developer's desktop D-Bus session.
