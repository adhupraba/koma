# ADR-0031: Concurrency and lifecycle

- **Status:** Accepted; superseded in part by [ADR-0066](0066-named-threads-instead-of-tokio.md) (2026-12-28)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md) (frame hand-off), [ADR-0025](0025-video-and-ui-composition.md), [ADR-0028](0028-diagnostics-without-telemetry.md)

## Context
Koma runs a Slint event loop, a Tokio runtime and playback threads with a real-time audio callback; a phase-2
HDR surface may add a video presenter ([ADR-0025](0025-video-and-ui-composition.md)). Hangs on stop or seek over a stalled network source, lost resume positions and
panics crossing C callbacks are among the most visible failures of a media player. None of this was specified.

## Decision
- **Threads.** UI (Slint event loop) · Tokio multi-thread runtime for IO · its blocking pool for SQLite and
  artwork decoding · demux · video decode · audio decode · real-time audio callback. In phase 1 the video is drawn on the UI
  thread in Slint's before-rendering notifier ([ADR-0025](0025-video-and-ui-composition.md)). The UI thread never
  blocks and never does IO.
- **Tokio to Slint.** Results reach the UI thread through `slint::invoke_from_event_loop` or
  `Weak::upgrade_in_event_loop` (`i-slint-core-1.19.1/api.rs:1243, 1302`). Each view-model coalesces bursts: workers
  write into a pending snapshot and schedule at most one UI update until the UI thread has applied it **[Call]**.
  `slint::Image` is not `Send` (`i-slint-core-1.19.1/graphics/image.rs:981-999`): workers decode into a
  `SharedPixelBuffer` and the UI thread wraps it.
- **Slint to Tokio.** UI callbacks only send `Command`s over a channel; small UI-local futures may use
  `slint::spawn_local` (`slint-1.19.1/lib.rs:362`).
- **Cancellation.** Every view-scoped job (artwork, metadata, probe, search) carries the view's generation number;
  leaving the view aborts its tasks, and results with a stale generation are dropped. Long jobs (scans) stop at
  item boundaries and resume from the persistent job queue.
- **Interrupting blocking reads.** `RandomAccess::read_at` returns within a bounded time (5 s **[Call]**) or as
  soon as its stream's interrupt flag is set; the player sets the flag on stop, seek and close. FFmpeg's
  `AVFormatContext.interrupt_callback` (`AVIOInterruptCB`, `libavformat/avio.h`) reads the same flag, so blocking
  FFmpeg calls return. Tests use a fake `RandomAccess` that blocks forever: stop and seek must complete within
  100 ms **[Call]**.
- **Resume position.** Saved every 10 s while playing **[Call]** and on pause, seek, stop, end of title and quit,
  written to `user.db` on the blocking pool ([ADR-0027](0027-data-lifecycle.md)).
- **Shutdown order.** (1) stop accepting commands; (2) the player saves the resume position, sets interrupt flags,
  stops the audio stream and joins its threads; (3) Tokio tasks are cancelled and the job queue is persisted;
  (4) pending database writes are flushed, the WAL is checkpointed and connections close; (5) GPU resources are
  released, then the window; (6) exit. If shutdown takes longer than 3 s **[Call]**, the
  process exits anyway; steps 2 and 4 have already saved what matters.
- **Panics.** Release builds unwind **[Call]**. A panic on a worker or playback thread is caught at the thread's
  entry and becomes an error (the player enters its Error state; a job fails and is retried or reported). A panic
  on the UI thread writes a crash report and exits ([ADR-0028](0028-diagnostics-without-telemetry.md)).
- **FFI boundaries.** Every `extern "C"` callback Koma gives to C code (AVIO read and seek, the interrupt callback,
  libass message callbacks) runs its body inside `std::panic::catch_unwind` and returns an error code instead of
  unwinding: since Rust 1.81, "the non-unwind ABIs (e.g., `"C"`) will now abort on uncaught unwinds" (Rust 1.81.0
  release announcement, 2024-09-05). The audio callback cannot panic by construction (no allocation, no locks, no
  `unwrap`) and also has a `catch_unwind` backstop that outputs silence.
- **Frame hand-off** between `koma-ffmpeg`, `koma-player` and `koma-render` follows the contract in
  [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md).

## Consequences
- Stop, seek and quit stay responsive on stalled network sources.
- The coalescer, cancellation, shutdown sequence and interrupt logic are pure code with fakes, covered by the
  normal gates.

## Alternatives considered
- **`panic = "abort"` in release builds:** smaller binaries, but one bug in a background job would kill playback.
  Rejected.
- **Async demuxing:** FFmpeg's AVIO callbacks are synchronous; blocking reads with interrupts are the simpler fit.
