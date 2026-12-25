# `koma-platform` Sleep Inhibition and File-Manager Reveal Design

- **Date:** 2026-12-25
- **Related:** [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0061](../../adr/0061-mutants-of-other-systems-left-out.md)
- **Status:** Accepted (implemented in Phase 1 Step 10-3)

## 1. Goal

Add the two remaining Phase 1 `koma-platform` capabilities:

1. **Sleep inhibition** (`koma_platform::sleep`) to keep the display and system awake during active playback, using the XDG Desktop Portal Inhibit interface over Koma's existing `zbus 5` dependency on Linux (works on GNOME, KDE, and inside Flatpak).
2. **File-manager reveal** (`koma_platform::reveal`) to open the user's file manager with a media file selected, using `org.freedesktop.FileManager1` over Koma's existing `zbus 5` dependency on Linux.

Windows and macOS return explicit `Unsupported` errors until development resumes on those machines (matching Step 7 tasks 18 and 19 and Step 10-2).

## 2. Sleep Inhibition (`koma_platform::sleep`)

### Public API

- `SleepError::{InvalidReason, Unsupported, Unavailable}` with static redacted messages (ADR-0028).
- `SleepInhibit`: RAII guard with redacted `Debug` that releases the inhibition on `Drop`.
- `SleepInhibit::acquire(reason: &str) -> Result<Self, SleepError>`:
  - Rejects empty, whitespace-only, or control-character reasons with `SleepError::InvalidReason`.
  - Delegates to the platform module and wraps the result through `from_guard_result` so both `Ok` and `Err` paths stay covered on every OS.
  - Performs bounded OS IPC and must not run on the UI thread (same for dropping `SleepInhibit`).

### Linux Backend (`sleep/linux.rs`)

- Specification: [XDG Desktop Portal Inhibit](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Inhibit.html) (checked 2026-12-25).
- Calls `org.freedesktop.portal.Desktop` at `/org/freedesktop/portal/desktop`, interface `org.freedesktop.portal.Inhibit`, method `Inhibit("", 12, { "reason": reason })`, where `12 = 4 (Suspend) | 8 (Idle)`.
- Stores the returned `OwnedObjectPath` request handle with the `zbus::Connection`.
- On `Drop`, calls `org.freedesktop.portal.Request.Close()` on that request handle with a bounded timeout (`2 s`; acquire uses `5 s`). Never panics. Dropping the dedicated `zbus::Connection` also closes the socket so the portal releases the inhibition automatically even if `Close()` fails or times out.
- Uses `Value::from(reason)` so option map construction is infallible.

### Windows and macOS (`sleep/windows.rs`, `sleep/macos.rs`)

- Return `Err(SleepError::Unsupported)` until native `SetThreadExecutionState` / `IOPMAssertionCreateWithName` adapters are built and tested on those machines.

## 3. File-Manager Reveal (`koma_platform::reveal`)

### Public API

- `RevealError::{InvalidPath, NotFound, Unsupported, Unavailable}` with static redacted messages that never embed file paths, URIs, or OS error text (ADR-0028).
- `reveal_in_file_manager(path: &Path) -> Result<(), RevealError>`:
  - Validates that `path` is absolute and contains no NUL byte (`path.as_os_str().as_encoded_bytes().contains(&0)`).
  - Checks existence via `std::fs::symlink_metadata`, mapping `NotFound` to `RevealError::NotFound` and all other I/O errors to `RevealError::Unavailable`.
  - Delegates directly to the platform module. Performs bounded OS IPC and must not run on the UI thread.

### Linux Backend (`reveal/linux.rs`)

- Specification: [FreeDesktop File Manager D-Bus interface](https://www.freedesktop.org/wiki/Specifications/file-manager-interface/) (checked 2026-12-25).
- Encodes the path as a `file://` URI using RFC 3986 unreserved bytes plus `/` (`A-Za-z0-9-._~/`); all other bytes (including spaces, `#`, `?`, `%`, UTF-8, and arbitrary non-UTF-8 Unix bytes) are percent-encoded as uppercase `%XX`.
- Calls `org.freedesktop.FileManager1` at `/org/freedesktop/FileManager1`, method `ShowItems(&[uri], "")` with a `5 s` bounded timeout.
- Never logs the path, URI, or raw OS error text.
- Note for Step 11 Flatpak packaging: unlike `org.freedesktop.portal.*`, calling `org.freedesktop.FileManager1` inside Flatpak requires `--talk-name=org.freedesktop.FileManager1` in `packaging/flatpak/io.github.adhupraba.koma.yml` once `finish-args:` are added.

### Windows and macOS (`reveal/windows.rs`, `reveal/macos.rs`)

- Return `Err(RevealError::Unsupported)` until native Explorer (`SHOpenFolderAndSelectItems`) and Finder (`NSWorkspace`) adapters are built and tested on those machines.

## 4. Invariants and Testing

- `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]` remain enabled across `koma-platform`.
- Zero new Cargo dependencies and zero new coverage exclusions.
- All OS-gated code lives strictly inside `{linux,windows,macos}.rs` (ADR-0061, `cargo xtask check-os-files`).
- Cross-platform unit tests cover validation rules, error messages, redacted `Debug`, and `Drop` behavior (via a fake guard).
- Linux tests run an in-process fake D-Bus server over `UnixStream::pair()` covering happy paths, D-Bus errors, invalid replies, and timeouts, plus isolated subprocess tests pointing `DBUS_SESSION_BUS_ADDRESS` at a nonexistent socket.
