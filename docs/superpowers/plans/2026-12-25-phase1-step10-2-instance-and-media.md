# Phase 1 Step 10-2: Single-Instance Guard and Media Controls

- **Spec:** [2026-12-25-koma-platform-instance-and-media-design.md](../specs/2026-12-25-koma-platform-instance-and-media-design.md)
- **Branch:** `feat/platform-instance-and-media`
- **Date:** 2026-12-25

## Tasks

1. Implement `crates/koma-platform/src/instance.rs` and `instance/tests.rs` using `std::fs::File::try_lock()` with redacted errors and `Debug`.
2. Implement `crates/koma-platform/src/media.rs` with public types, sanitization, deduplication, and `media/tests.rs`.
3. Implement `crates/koma-platform/src/media/windows.rs` and `macos.rs` returning `Err(MediaControlsError::Unsupported)` (ADR-0061).
4. Implement `crates/koma-platform/src/media/linux.rs` MPRIS2 service over `zbus 5` with in-process fake D-Bus socket-pair tests and an isolated child-process smoke test for `MediaControls::start`.
5. Re-export the new API from `crates/koma-platform/src/lib.rs`.
6. Update `crates/koma-platform/README.md`, close **V-38** in `docs/verify-register.md`, and update `docs/progress.md`.
7. Run serialized `cargo xtask ci --base origin/main` (100% coverage, 0 missed mutants, clean `check-os-files`/`check-docs`/`deny`), complete ADR-0036 independent review, open PR, wait for 7/7 CI, and squash-merge.
