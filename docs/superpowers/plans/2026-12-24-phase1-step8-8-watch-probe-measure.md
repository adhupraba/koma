# Phase 1 step 8-8: folder watching, FFmpeg probe adapter, and scan benchmark

Spec: [2026-12-24-library-watch-and-probe-design.md](../specs/2026-12-24-library-watch-and-probe-design.md).
Branch: `feat/library-watch-and-probe` from `main` (`0f4f59f`).

## Tasks

1. **Add `koma_ffmpeg::FfmpegProbe`**
   - Implement `koma_core::MediaProbe` in `crates/koma-ffmpeg/src/media_probe.rs` using `Demuxer::open` and `MediaInfo`, skipping `attached_pic`, mapping `ColourTransfer::{Pq, Hlg}` to `HdrKind`, falling back from container duration to primary video stream duration, and mapping errors safely (ADR-0028).
   - Export `FfmpegProbe` from `crates/koma-ffmpeg/src/lib.rs`.
   - Unit and integration tests covering every mapping branch, error variant, committed `test_media` clips (`hevc10-features.mkv`, `hdr10-meta.mkv`, `hlg.mkv`), corrupt bytes, missing file, and pre-triggered interrupt.

2. **Add `notify` 9.0.1 and `koma_library::watch`**
   - Add `notify = "9.0.1"` (`CC0-1.0`) to `crates/koma-library/Cargo.toml`; verify `cargo xtask check-features` and `cargo deny check` (update `koma-features` if resolved features change).
   - Implement `DEFAULT_DEBOUNCE`, `WatchError`, `WatchAction`, `WatchBatcher`, `drain_batch`, and `FolderWatcher` in `crates/koma-library/src/watch.rs`.
   - Unit tests for error redaction, rescan flags/errors, access filtering, root/outside/ignored/excluded path rules, ancestor collapsing, debouncing/interruption, builder failure, missing root, and one real-OS `TempDir` create event.

3. **Add `crates/koma-ffmpeg/examples/scan.rs`, benchmark, and read-only trial**
   - Add `koma-db`, `koma-library`, `koma-sources`, and `tempfile` to `crates/koma-ffmpeg/Cargo.toml` `[dev-dependencies]`.
   - Support `<folder> [--list] [--watch]` and `--bench [count]`.
   - Run `--bench 200` in release mode and record results in `docs/testing/performance.md`.
   - Run read-only trial on `~/Videos` (if present) without recording any real file names anywhere.

4. **Docs, gate, review, PR, CI, and merge**
   - Update `crates/{koma-ffmpeg,koma-library}/README.md`, `docs/architecture/overview.md`, `docs/testing/performance.md`, `docs/progress.md`, and `docs/roadmap.md`.
   - Stage new `.rs` files, format, run `cargo xtask ci --base origin/main` under the build lock and memory scope.
   - Run independent whole-branch adversarial review (ADR-0036), fix findings, re-verify gate, open PR #138, wait for all 7 active CI checks, and squash-merge into `main`.
