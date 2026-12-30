# ADR-0076: Fair mutex for the `library.db` writer

- **Status:** Accepted (2026-12-30)
- **Date:** 2026-12-30
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Refines:** [ADR-0027](0027-data-lifecycle.md) and [ADR-0066](0066-named-threads-instead-of-tokio.md) (sharing of the
  `library.db` writing connection across `koma-scan`, `koma-jobs` and `koma-store`)
- **Related:** [ADR-0031](0031-concurrency-and-lifecycle.md),
  [performance](../testing/performance.md#set_playing-lock-contention-2026-12-30),
  [plan of pull request 7](../superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md)

## Context

`koma-scan` (scans, clean-up steps, `retry_source`), `koma-jobs` (job picks and batches) and `koma-store` (`set_playing`)
share one writing connection to `library.db` (`Databases::library`). `UserDb` and `Databases::reader` have their own
locks and connections.

Pre-7h measurement on Linux (50,000-file library, 500 `set_playing` calls 20 ms apart; limits: p99 ≤ 100 ms,
longest ≤ 250 ms) showed severe starvation under `std::sync::Mutex`:

- **Load A (none):** p50 0.031 ms, p99 0.198 ms, max 0.228 ms (5-run earlier: median p50 0.051 ms, worst p99 0.228 ms,
  worst max 0.456 ms) — pass.
- **Load B (clean-up of 10,000 removed files, 50 steps of 200):** p50 0.043 ms, p99 0.181 ms, max **2,985.939 ms** —
  fail. `set_playing` waited through all 50 consecutive clean-up steps.
- **Load C (50,000 episode matches, no network):** p50 0.072 ms, p99 **260.869 ms**, max **508.392 ms** — fail.
- **Load D (B + C + scan batches of 64):** call 0 starved for more than 2m55s (cancelled) — fail.

On Linux, `std::sync::Mutex` allows the thread that just unlocked to re-acquire the lock before a waking waiter runs, so
back-to-back writers can starve `set_playing` arbitrarily long.

## Decision

1. Guard `Databases::library` with `parking_lot::FairMutex<LibraryConn>` (`parking_lot 0.12.5`, MIT/Apache-2.0, already
   in `Cargo.lock` via `wgpu`, zero new transitive dependencies and no extra feature flags).
2. `FairMutex` enforces strict FIFO hand-off to waiting threads. Because a panicked writer's SQLite transaction rolls
   back on drop and `parking_lot::FairMutex` does not poison, the lock stays usable after a caught worker panic, matching
   the existing `sqlite::lock` invariant.
3. Keep `UserDb` and `Databases::reader` on `std::sync::Mutex` (neither experiences back-to-back multi-thread write
   starvation from `koma-scan` and `koma-jobs`).

## Measurements

After switching to `parking_lot::FairMutex` (5 runs × 500 `set_playing` calls, 20 ms apart, Linux release build,
50,000 files; limits: p99 ≤ 100 ms, longest ≤ 250 ms):

- **Load A (none):** median p50 0.050 ms, worst p99 0.180 ms, worst max 0.490 ms — **pass**.
- **Load B (clean-up 10k, 50 steps of 200):** median p50 0.059 ms, worst p99 39.463 ms, worst max **71.217 ms** —
  **pass** (42× lower max than `std::sync::Mutex`).
- **Load C (50k episode matches, no network):** median p50 0.169 ms, worst p99 **9.422 ms**, worst max **12.349 ms** —
  **pass** (28× lower p99, 41× lower max).
- **Load D (B + C + scan batches of 64):** median p50 2.927 ms, worst p99 **56.231 ms**, worst max **77.017 ms** —
  **pass** (all three background workers progressed steadily: 50 clean-up steps, 952–1,111 matches, 1,897–2,221 scan
  batches per run).

Native Windows confirmation waits for the Windows PC (`x86_64-pc-windows-gnu` release build failed without the
`cross-setup` `dlltool` path, and Wine maps locks onto Linux futexes).

## Consequences

- `set_playing` waits at most one hold per writer already queued ahead of it, removing starvation across `koma-scan`,
  `koma-jobs` and `koma-store`.
- Strict FIFO hand-off adds negligible overhead compared to SQLite transactions that take milliseconds.
- `koma-db` gains one direct dependency (`parking_lot 0.12.5`, already resolved in `Cargo.lock` via `wgpu`); `koma-db`
  keeps `#![forbid(unsafe_code)]`.

## Alternatives considered

- **`parking_lot::Mutex` (eventual fairness):** yields every ~0.5 ms on average and after holds > 1 ms, which still
  allows occasional barge-in bursts under three contending threads; `FairMutex` guarantees strict queue order with
  negligible cost relative to SQLite I/O.
- **Smaller `CLEAN_UP_BATCH` alone:** does not stop `std::sync::Mutex` barge-in across consecutive steps or Load C/D.
- **A separate connection for `set_playing`:** `set_playing` exists to capture the playing item inside the writer lock so
  job batches and clean-up observe it atomically with `begin_batch` (ADR-0066, `jobs.rs`).
