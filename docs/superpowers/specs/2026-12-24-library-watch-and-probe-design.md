# Library folder watching, FFmpeg probe adapter, and scan benchmark (step 8-8)

- **Status:** Accepted for phase 1 step 8-8 (2026-12-24).
- **Roadmap:** phase 1 step 8 (final sub-step: 8-8).
- **Builds on:** [library jobs design](2026-12-24-library-jobs-design.md), [library scanner design](2026-12-24-library-scanner-design.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md).

> **Note, 2026-12-29:** step 11, pull request 7b, replaced `WatchBatcher`, `drain_batch`, `recv_batch` and the event
> channel with `WatchPlan` and `WatchInbox`, and `scan_folder` with `scan_folders`
> ([plan of pull request 7](../plans/2026-12-29-phase1-step11-7-sources-and-scans.md), D12 and D13).

## 1. Goal

Close phase 1 step 8 by connecting the existing scanner, job runner, and local source to:

1. A real `koma_core::MediaProbe` adapter in `koma-ffmpeg` (`FfmpegProbe`).
2. A debounced local folder watcher in `koma-library` (`watch`) using `notify` 9.0.1.
3. A developer CLI and benchmark example (`crates/koma-ffmpeg/examples/scan.rs`) measuring scan, parse, fingerprint, and probe throughput against the 20 files/s budget on local SSD (`docs/testing/performance.md`).

## 2. `koma_ffmpeg::FfmpegProbe`

`FfmpegProbe` is a zero-sized unit struct implementing `koma_core::MediaProbe`:

- Checks `interrupt.is_triggered()` before opening and returns `ProbeError::Source(SourceError::Interrupted)`.
- Calls `koma_ffmpeg::init()` to verify runtime versions and silence FFmpeg logging.
- Opens the file through `MediaSource::open(path, interrupt.clone())` and `Demuxer::open(stream, interrupt.clone())`.
- Selects the first `StreamKind::Video(video)` stream whose `disposition.attached_pic` is `false` (cover art is skipped).
- Maps `MediaInfo` to `ProbeInfo`:
  - `duration`: container duration, falling back to the primary video stream's duration.
  - `width`, `height`: from the primary video stream.
  - `video_codec`: primary video stream codec name when non-empty.
  - `hdr`: `ColourTransfer::Pq` → `HdrKind::Hdr10`, `ColourTransfer::Hlg` → `HdrKind::Hlg`, otherwise `HdrKind::Sdr`.
  - `details_json`: `None` (richer stream/chapter details wait for UI consumers in step 9/11).
- Maps `FfmpegError` safely (ADR-0028): `Source` and `Interrupted` become `ProbeError::Source(_)`; all other errors become `ProbeError::Unreadable(err.to_string())`, which carries no paths or titles. (Follow-up note: `ProbeError` currently has only `Source` and `Unreadable`, so `OutOfMemory` and `VersionMismatch` are treated as terminal until a retryable variant is added.)

## 3. `koma_library::watch`

Uses `notify = "9.0.1"` (`CC0-1.0`, verified on crates.io 2026-12-24; unconditional dependency `xxhash-rust` `BSL-1.0` approved via [ADR-0064](../../adr/0064-bsl-1-0-for-xxhash-rust.md)).

### Linux inotify limits and lost-event handling
Checked on the Linux development host (2026-12-24):
- `/proc/sys/fs/inotify/max_user_watches`: `65536`
- `/proc/sys/fs/inotify/max_user_instances`: `128`
- `/proc/sys/fs/inotify/max_queued_events`: `16384`

When the OS watcher drops events or reports an error:
- `event.need_rescan()` (e.g. `IN_Q_OVERFLOW`), `EventKind::Other`, or any `notify::Error` on the event stream schedules `WatchAction::FullRescan`.
- `notify::ErrorKind::MaxFilesWatch` maps to `WatchError::WatchLimitReached`; `PathNotFound` maps to `WatchError::PathNotFound`; all other errors map to `WatchError::Failed(...)`. `notify::Error` is never formatted verbatim, so OS paths never enter error messages or logs (ADR-0028).

### Event filtering, parent extraction, and collapsing
- `EventKind::Access(AccessKind::Close(AccessMode::Write))` is treated as a mutating event; all other `EventKind::Access(_)` events are ignored so fingerprinting and probing cannot trigger a scan loop.
- `FolderWatcher` configures `notify::Config` with `with_follow_symlinks(false)` and `with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE)` so Linux `inotify` never installs `IN_OPEN` watches or follows symlinked trees outside the source root.
- `EventKind::Access(AccessKind::Close(AccessMode::Write))`, `Create(_)`, `Modify(_)`, `Remove(_)`, and `Any`:
  - Empty path list, paths outside `root`, paths equal to `root`, non-normal/non-UTF-8 relative components, or changes directly inside the source root schedule `WatchAction::FullRescan`.
  - Any path containing an ignored folder component (`scan::is_ignored_folder`) is skipped.
  - Otherwise the parent folder is converted to a `VPath`, checked against excluded `SourceFolder` entries (`leaves_out`), and added to the batch.
- When taking a batch, `FullRescan` wins over individual folders. Otherwise folders are sorted and nested descendants are collapsed into their kept ancestor via `VPath::is_in`.
- `drain_batch` waits in short slices (at most 25 ms) so `Interrupt` stops promptly, extends the bounded `debounce` window (default 500 ms) only when a new folder enters the batch or `FullRescan` is triggered (avoiding starvation during long copies), treats overflowing durations as unbounded waits, preserves already-received events in `batcher` on mid-debounce interrupt, and returns `Option<WatchAction>`.

## 4. Example and measurement

`crates/koma-ffmpeg/examples/scan.rs` supports:
- `<folder> [--list] [--watch]`: scans a folder read-only into a temporary database, prints summary counts (plus `{kind:?}: {title} ({year})` for films and shows, up to 1,000 per kind, with `--list`), and optionally watches for changes.
- `--bench [count]`: writes `count` (default 200) synthetic media files copied from `crates/koma-ffmpeg/tests/media/` into a temporary folder tree and runs 3 timed passes reporting scan+parse and full scan+fingerprint+probe throughput in files/s.

## 5. Privacy and errors

No real media file names or user folder paths may enter the repository, tests, PRs, comments, or committed logs (ADR-0028, owner decision 4 on 2026-12-24).
