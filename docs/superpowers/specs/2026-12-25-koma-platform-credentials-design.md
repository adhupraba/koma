# `koma-platform` Credentials Design

- **Date:** 2026-12-25
- **Related:** [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0023](../../adr/0023-release-signing-readiness.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0029](../../adr/0029-network-tls-and-credentials.md), [ADR-0061](../../adr/0061-mutants-of-other-systems-left-out.md)
- **Status:** Implementing (Phase 1 Step 10-1)

## 1. Goal

Provide cross-platform secret storage in `koma-platform` for passwords, tokens, and user API keys under Koma's fixed app identifier (`io.github.adhupraba.koma`, ADR-0023), falling back cleanly to an in-memory session-only store when no OS credential store is available (ADR-0029).

## 2. Crate selection

Per ADR-0029, Koma uses the `keyring` 4.2.0 ecosystem (`MIT OR Apache-2.0`), depending directly on `keyring-core` 1.1.0 and only the active platform's native store crate (instead of pulling `keyring`'s wrapper crate):

- Linux: `zbus-secret-service-keyring-store` `1.0.1` (`features = ["crypto-rust"]`, uses `zbus` 5 matching `koma-platform` and Slint).
- Windows: `windows-native-keyring-store` `1.1.0` (uses `windows-sys` 0.61.2 matching the workspace).
- macOS: `apple-native-keyring-store` `1.0.3` (`features = ["keychain"]`).

Flatpak Secret portal access remains tracked as **V-42** in `docs/verify-register.md`.

## 3. Public API (`koma_platform::credentials`, re-exported at crate root)

- `SERVICE_ID: &str = "io.github.adhupraba.koma"`.
- `StorageMode::{Persistent, SessionOnly}`.
- `CredentialError`: `InvalidKey`, `InvalidSecret`, `Rejected`, `TooLong`, `Unavailable`, `Backend` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `thiserror::Error`). Error messages are static strings and never contain keys, secrets, or OS error details (ADR-0028).
- `CredentialStore`:
  - `open() -> Self`: tries the OS store constructor; on failure logs only the static `CredentialError` variant and falls back to `SessionOnly` (callers inspect `mode()` to inform the user per ADR-0029). On Linux this synchronously connects to D-Bus Secret Service, so call it off the UI thread; on Windows and macOS native constructors return `Ok` lazily and unavailability surfaces on the first `set`, `get`, or `delete`.
  - `session_only() -> Self`: creates an explicit in-memory `SessionOnly` store.
  - `mode(&self) -> StorageMode`.
  - `set(&self, key: &str, secret: &str) -> Result<(), CredentialError>`: rejects empty, whitespace-only, or NUL-containing keys (`InvalidKey`) and empty secrets (`InvalidSecret`).
  - `get(&self, key: &str) -> Result<Option<String>, CredentialError>`: rejects empty, whitespace-only, or NUL-containing keys; maps `NoEntry` to `Ok(None)`.
  - `delete(&self, key: &str) -> Result<bool, CredentialError>`: rejects empty, whitespace-only, or NUL-containing keys; maps `Ok(())` to `Ok(true)` and `NoEntry` to `Ok(false)`.
  - `Debug` prints only `service` and `mode` (redacted per ADR-0028).

## 4. Invariants

- Never writes secrets to disk in plain text.
- Database rows store only the key string, never the secret.
- `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]` remain enabled for the whole crate.
- Each per-OS constructor (`linux::credential_store`, `windows::credential_store`, `macos::credential_store`) lives in the matching OS file per ADR-0061 (`cargo xtask check-os-files`) and contains no branching so unit tests cover 100% of every line regardless of whether a host keyring daemon is running.
- Unit tests for `open()` inspect only `mode()` and never create or delete entries in the host OS keyring.
