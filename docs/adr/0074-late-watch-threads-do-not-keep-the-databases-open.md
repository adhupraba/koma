# ADR-0074: Late watch threads do not keep the databases open

- **Status:** Accepted (2026-12-30)
- **Date:** 2026-12-30
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Supersedes in part:** [ADR-0066](0066-named-threads-instead-of-tokio.md): the rule that a worker that could not be
  joined keeps the databases and the lock, for the watch threads; and that the store worker is joined in stage 3, after
  the other workers
- **Extends:** [ADR-0072](0072-a-late-artwork-worker-does-not-keep-the-databases-open.md): the same exception, for the
  watch threads. It also refines its sentence "Only the start-up worker decides what happens to the databases, the
  marker and the lock": since `koma-store` holds the databases too, a clone that is left decides as well
- **Related:** [ADR-0026](0026-security-model.md), [ADR-0031](0031-concurrency-and-lifecycle.md),
  [step 11 design](../superpowers/specs/2026-12-28-step11-app-integration-design.md),
  [plan of pull request 7](../superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md)

## Context

A look, a listing or a watch call on a dead network drive can hang in the system, and no thread can be stopped from
outside. ADR-0066 keeps the databases, the session marker and the lock for every late worker, so one dead drive would
make each end look like a crash. ADR-0072 made the exception for the artwork workers.

## Decision

1. A watch thread holds no database, only its inbox, the states of the sources and the updates for the interface. What it
   finds, others store.
2. A late watch thread is logged by the number of its source and keeps nothing open: the databases are closed, the
   session marker goes and the lock is released.
3. Only these hold the databases (an `Arc`): the result of the start, `koma-store`, and later `koma-scan` and
   `koma-jobs`. They are the ones that can write. If the start-up worker, a scan or a job is late, the run ends as
   ADR-0066 says for a late worker.
4. After the join, taking the databases back out of the `Arc` is the proof. A clone that is left counts as a late
   worker, also when every thread was joined.
5. `koma-store` ends in stage 2, before the other workers are joined and without a limit, because what the user changed
   must be saved. If it hangs, the watchdog ends the process: the session marker stays and the system frees the lock.
   The 500 ms of stage 3 are shared in this order: start-up, scan and jobs, artwork, watch.
6. Koma does not go on without `koma-store`. When the thread cannot be started, the databases are closed and the start
   fails: no page would get data, and nothing that the user changes would be saved.

## Consequences

- Quitting with a dead drive is quick and clean. The thread dies with the process; it can write nothing.
- A new holder of the databases needs a change of this list.
- The watch, scan and job threads come with later parts of the plan. The rule is written first because the ownership is
  built now.

## Alternatives considered

- **A `Weak` reference to the databases in the watch threads:** an upgrade during the end would keep them open at random.
- **A process for each source:** far more than the problem needs.
- **Wait longer:** a dead mount can hang for minutes.
- **Go on without `koma-store` and log it:** the window would open, stay empty and forget every change.
