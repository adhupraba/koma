# Phase 1 Step 10-3 — `koma-platform` Sleep Inhibition and File-Manager Reveal

- **Spec:** [2026-12-25-koma-platform-sleep-and-reveal-design.md](../specs/2026-12-25-koma-platform-sleep-and-reveal-design.md)
- **Branch:** `feat/platform-sleep-and-reveal`

## Tasks

1. Add `crates/koma-platform/src/sleep.rs` with `SleepError`, `SleepGuard`, `SleepInhibit`, redacted `Debug`, reason validation, and `from_guard_result`.
2. Add `crates/koma-platform/src/sleep/{linux,windows,macos,tests}.rs`:
   - Linux calls `org.freedesktop.portal.Inhibit.Inhibit("", 12, {"reason": reason})` and releases via `org.freedesktop.portal.Request.Close()` on drop with bounded timeouts.
   - Windows and macOS return `Err(SleepError::Unsupported)`.
   - Fake D-Bus tests cover happy path, bus error, D-Bus error reply, invalid reply body, acquire/close timeouts, and isolated missing-bus subprocess.
3. Add `crates/koma-platform/src/reveal.rs` with `RevealError`, `validate_path`, `map_metadata_error`, and `reveal_in_file_manager`.
4. Add `crates/koma-platform/src/reveal/{linux,windows,macos,tests}.rs`:
   - Linux encodes `file://` URIs safely (RFC 3986 unreserved + `/`, uppercase `%XX`) and calls `org.freedesktop.FileManager1.ShowItems(&[uri], "")` with a bounded timeout.
   - Windows and macOS return `Err(RevealError::Unsupported)`.
   - Fake D-Bus tests cover exact URI encoding, happy path, bus error, D-Bus error reply, timeout, and isolated missing-bus subprocess.
5. Re-export `reveal` and `sleep` items from `crates/koma-platform/src/lib.rs`, update `crates/koma-platform/README.md` and `docs/progress.md`.
6. Stage new `.rs` files and run `cargo xtask ci --base origin/main` (100.00% coverage, doctests, zero missed/timed-out mutants).
7. Independent adversarial review (ADR-0036), fix findings, push PR, pass all 7 CI checks, squash-merge, sync, update ledger.
