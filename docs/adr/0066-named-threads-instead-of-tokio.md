# ADR-0066: Named threads and channels instead of Tokio, and the shutdown order

- **Status:** Accepted (2026-12-28)
- **Date:** 2026-12-28
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28 ("check and merge it yourself"); not a choice
  the owner made
- **Supersedes in part:** [ADR-0031](0031-concurrency-and-lifecycle.md) (the Tokio runtime and its bridges to Slint, and the shutdown
  order) and [ADR-0027](0027-data-lifecycle.md) (only where the integrity check runs: "on the blocking pool")
- **Superseded in part by:** [ADR-0072](0072-a-late-artwork-worker-does-not-keep-the-databases-open.md) (2026-12-29: a
  late artwork worker does not keep the databases and the lock) and by
  [ADR-0074](0074-late-watch-threads-do-not-keep-the-databases-open.md) (2026-12-30: neither does a late watch thread,
  and the store worker is joined in stage 2)
- **Related:** [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md), [ADR-0025](0025-video-and-ui-composition.md),
  [ADR-0028](0028-diagnostics-without-telemetry.md),
  [ADR-0065](0065-ureq-rustls-and-ring-for-koma-net.md),
  [step 11 design](../superpowers/specs/2026-12-28-step11-app-integration-design.md)

## Context
[ADR-0031](0031-concurrency-and-lifecycle.md) was written on 2026-12-01, before any crate existed. It planned a Tokio runtime for network,
database, artwork and scans, and a shutdown that closes the databases before the GPU resources. The code that step 11 has to connect turned
out differently (read on 2026-12-28):

- Everything that waits is blocking: `koma-net` uses `ureq` ([ADR-0065](0065-ureq-rustls-and-ring-for-koma-net.md)), and `koma-db`,
  `koma-library` (scans, jobs, folder watching), `koma-metadata` and `koma-artwork` offer blocking calls that stop through
  `koma_core::Interrupt`. No crate has an `async` interface that needs Tokio.
- Tokio is in no `Cargo.toml`. `Cargo.lock` names it only through `wasm-bindgen-futures`, which no desktop build compiles.
- `koma-player` and `koma-platform` already run named standard threads, with channels and `catch_unwind` in the player.
- The number of things that wait at the same time is small and known: one database, one job at a time, a few pictures, a watcher per local source.
- The renderer can hold textures imported from FFmpeg's frame pool after a film closes. They must be gone before the `Player` frees that pool.
  `koma-viewer` drops its renderer first; ADR-0031 names no order between the two.

## Decision
- **No Tokio in the program.** Work that waits or computes runs on standard threads with a name, started through `std::thread::Builder`.
  Each thread has one owner that can stop and join it. The list is in the
  [step 11 design](../superpowers/specs/2026-12-28-step11-app-integration-design.md#42-threads). The integrity check of ADR-0027 still runs after the first frame, now on
  a worker thread of `koma-app`.
- **From the interface to a worker.** A callback of Slint only sends a message and never waits. Commands go through a `std::sync::mpsc` channel
  and are done in order. Requests that a newer one replaces, such as the pictures of the visible cards, go into a slot that holds only the
  latest one.
- **From a worker to the interface.** As in ADR-0031: `slint::invoke_from_event_loop`, at most one pending update per view-model, and no `slint::Image` off the
  UI thread. Artwork is no longer handed over as a `SharedPixelBuffer`; the step 11 design says how it is uploaded.
- **Cancellation.** Each request carries the generation of its view. A new generation triggers the `Interrupt` of the running request, requests that wait with an old
  one are dropped, and so are late results.
- **Panics.** Every worker catches a panic at its entry, reports it as an error of the job and goes on with the next one (ADR-0031, unchanged).
- **Shutdown order.** Each stage begins after the one before it has ended, failed or panicked:
  1. start the watchdog; refuse new commands; trigger the `Interrupt` of every worker except the store worker and the log, which then start nothing new; answer an open start-up question with Quit. From here on the playback session also ignores
     what the player reports;
  2. give the last reported position to the store worker as its last request and **wait until it answers that it is saved or could not be saved**; a closed channel counts as an answer. Then send `Stop` to the player;
  3. join the workers except the log, for at most 500 ms together **[Call]**; join the store worker without that limit;
  4. clear the Slint images that show textures of Koma, drop the renderer, then wait for the GPU (`device.poll` with `wait_indefinitely`);
  5. drop the `Player`, then wait for the GPU again;
  6. close the databases, which empties their write-ahead logs;
  7. drop the window, then the GPU queue, device and instance;
  8. remove the session marker, end the log and release the single-instance lock.
- **The last position is not lost to a time limit.** The store worker does its requests in order, so its answer in stage 2 also means that every earlier change of the user is done. A failed save is logged and the shutdown goes on. Only the watchdog bounds this wait. `user.db`
  is written with `synchronous=FULL`: when the call returns, the change is on the disk. The position goes through the store worker and is not written past it, because an older position that still waits there would replace it.
- **The other workers are interrupted before that wait, not after it.** The connections of `koma-db` are behind mutexes that all threads share, so the store worker can have to wait for a batch of a scan or a job.
- **Quitting during the start.** The databases are opened on a worker, which can be waiting for the answer to the restore question. Only the interface could give it, and the interface waits in stage 3. So stage 1 gives the answer Quit, also to a question that comes
  after it. While the databases are not open there is nothing to save, and stage 2 only stops the player.
- **A close request runs stages 1 to 3 while the event loop still runs,** in the handler that every way to quit uses, and only then ends the loop. Stage 4 runs in Slint's `RenderingTeardown`, the rest after the loop has returned, as in `koma-viewer`.
  When the loop ends in another way, what has not run yet runs then. Each stage runs once.
- **A worker that could not be joined keeps the databases and the lock.** It may still write. So the databases are not closed and the lock is not released: both stay until the process ends, which frees the lock. A new Koma can
  therefore never open the files beside an old worker.
- **Watchdog.** A thread named `koma-watchdog`, started at the beginning of stage 1, ends the process after 3 s **[Call]** (the limit of ADR-0031). It is never disarmed: it also covers the C exit handlers that run after `main`
  returns. It calls `std::process::abort`, not `exit`.

Everything else in ADR-0031 stays: the playback threads, interruptible reads, when the resume position is saved, the panic policy, the FFI
boundaries and the frame hand-off.

## Consequences
- One model of threads in all crates, a smaller dependency tree, and stack traces and logs that name the thread.
- A worker blocked in a system call that ignores `Interrupt`, such as a listing on a dead network mount, cannot be stopped. Shutdown stops waiting for it after its limit and the end
  of the process ends it.
- The `Player` waits for up to 2.1 s when it is dropped (100 ms for its threads and 2 s for those that use the GPU). With the 500 ms for the workers that leaves
  about 400 ms of the 3 s for the rest. In the worst case the databases are not closed. That costs only the reading of the write-ahead log at the next start, because the user's changes were written in stage 2.
- The last position is lost only when it cannot be written (a full disk, for example), when that takes longer than the 3 s, or when the process is killed. Then the position saved up to 10 s before counts (ADR-0031).
- The interface does not react during stages 1 to 3: normally a few milliseconds, at worst the time of the disk plus 500 ms.
- `abort` ends the process at once, but the operating system sees a crash (`SIGABRT`, on Windows a fail-fast exception): it may write a core dump or show its own crash message. Koma's panic hook does not run, so Koma reports no crash; the session
  marker, if it is still there, only says that the last run was cut short. This is accepted, because it happens only when Koma hangs at its end.
- A protocol client that exists only for Tokio (a candidate for SMB, spike S6) would need its own small runtime inside its adapter, or another client. Spike S6 has to
  weigh this; it would not change the threads of `koma-app`.
- Many requests at once, such as a cast server in phase 4, may need another decision.

## Alternatives considered
- **Tokio as planned:** every call would go through `spawn_blocking`, which is a thread pool with an extra runtime around it, and which cannot stop a call either. Rejected.
- **A smaller async runtime** (`async-io` is there through `zbus`): the same objection; the libraries are blocking.
- **A thread pool such as `rayon` for all work:** made for computing. One slow network read would hold a place that artwork needs. Two threads for artwork are simpler.
- **Keep the order of ADR-0031 (databases before GPU resources):** possible, because after stage 2 nothing of the player needs the databases. But emptying a long log can take a while, and that time
  would be missing for the threads that still use the GPU. An end while they run can crash in a driver, whereas an unclosed database costs nothing **[Call]**. That the renderer goes before the `Player` is needed in both orders.
- **Write the position on the UI thread in stage 2:** no message, but an older position that still waits in the store worker's queue would then be written after it.
- **`std::process::exit` in the watchdog:** the exit code would be ours and no crash would be seen, but it runs the C exit handlers of drivers and libraries, which can be what hangs. `_exit` skips them without a crash, but needs `unsafe` code, which
  `koma-app` does not have ([ADR-0019](0019-workspace-and-crate-boundaries.md)).
- **Release the lock although a worker still runs:** the next start would not have to wait, but two processes could write the same library.
- **Evict the imported textures when the frame pool is freed,** so that the order would not matter: it needs a signal from FFmpeg's pool to the renderer and
  protects against nothing else. It stays possible if playback without a restart of the renderer needs it.
