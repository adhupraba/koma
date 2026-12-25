# Phase 1 Step 10-1: `koma-platform` Credentials

- **Spec:** [2026-12-25-koma-platform-credentials-design.md](../specs/2026-12-25-koma-platform-credentials-design.md)
- **Branch:** `feat/platform-credentials`
- **Date:** 2026-12-25

## Tasks

1. Add `keyring-core 1.1.0`, `thiserror 2`, and per-OS native store crates (`zbus-secret-service-keyring-store 1`, `windows-native-keyring-store 1`, `apple-native-keyring-store 1`) to `crates/koma-platform/Cargo.toml`.
2. Verify `cargo deny check` and `cargo xtask check-features` (updating `crates/koma-features/Cargo.toml` if needed per ADR-0055).
3. Add thin per-OS `credential_store()` helpers in `linux.rs`, `windows.rs`, and `macos.rs` (ADR-0061).
4. Implement `credentials.rs` with `SERVICE_ID`, `StorageMode`, `CredentialError`, `CredentialStore`, session-only fallback, redacted `Debug`, and input validation.
5. Add unit tests covering session-only CRUD, validation, redaction, persistent CRUD via a `keyring_core::CredentialStoreApi` fake, every `keyring_core::Error` mapping, fallback on store init error, and a non-mutating `CredentialStore::open()` smoke test.
6. Update `crates/koma-platform/README.md` and `docs/progress.md`.
7. Run serialized `cargo xtask ci --base origin/main` (100% coverage, 0 missed mutants, clean deny/features/os-files), complete ADR-0036 independent review, open PR, wait for 7/7 CI, and squash-merge.
