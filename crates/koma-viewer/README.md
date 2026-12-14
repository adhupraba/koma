# koma-viewer

Development video viewer window for phase 1 step 5a ([ADR-0046](../../docs/adr/0046-development-viewer-crate.md)): a
bare Slint window (`Skia` on `wgpu`) that plays one local file with sound, renders frames through `koma-render`, and
answers a minimal set of keys. No package format builds it, and step 11 removes it when the player moves into `koma-app`.

## Usage
```
eval "$(cargo xtask ffmpeg env)"
cargo run --release -p koma-viewer -- <file> [--measure <seconds>]
```
- Without a file argument, exits with code `2`.
- `Space` toggles play/pause; `Left` and `Right` scrub by ±10 s while held and send an exact seek on release; `Escape`
  or closing the window stops playback and exits.
- `--measure <seconds>` records UI-thread wall time and per-pass GPU timestamps (when supported by the adapter) for the
  given duration and logs p50/p99 summaries via `tracing`.

## Structure
- `src/viewer.rs` — pure view-model (`Viewer`, `Key`, `Action`, `warmup_skip`, `tail_percentile`): key-to-command logic,
  seek target accumulation and clamping, initial window sizing (80 % of work area at display aspect ratio), monitor
  refresh timing, redraw decision, render-error deduplication, and measurement percentile maths. Unit-tested with 100 %
  coverage and mutation testing.
- `src/ui.rs`, `src/gpu.rs`, `src/window.rs`, `src/main.rs`, `build.rs` — generated Slint bindings and humble wiring
  files listed in [coverage-exclusions.md](../../docs/testing/coverage-exclusions.md).
- `ui/viewer.slint` — bare `Window` with one full-bleed `Image` and `FocusScope`; holds no colour, length or duration
  literals ([ADR-0007](../../docs/adr/0007-centralised-theme-tokens.md)).

## Invariants
- Zero `unsafe` in Koma's own code: `#![deny(unsafe_code)]` at the crate root and `#![forbid(unsafe_code)]` on every
  Koma-authored module (`viewer`, `gpu`, `window`, `build.rs`), with `#[allow(unsafe_code)]` isolated to `src/ui.rs`
  (`slint::include_modules!()`) because Slint 1.19.1's `ItemTreeVTable_static!` macro emits `#[allow(unsafe_code)]`
  (checked 2026-12-14; [ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)).
- `gpu.rs` selects the OS-native wgpu backend compiled into `i-slint-renderer-skia` (`DX12` on Windows, `METAL` on
  macOS, `VULKAN` on Linux/Unix).
- Uses `anyhow` as the temporary binary stand-in for `koma-app` until step 11 removes `koma-viewer` ([ADR-0046](../../docs/adr/0046-development-viewer-crate.md)).
- Logs never contain file paths or user data beyond the window title ([ADR-0028](../../docs/adr/0028-diagnostics-without-telemetry.md)).
- Video textures (`Rgba8Unorm`) are recreated only when the window's physical size changes and imported into Slint once
  per texture; a zero-sized or minimised window skips drawing without panicking.

## How to test
- `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-viewer` runs all unit tests of `viewer.rs`.
