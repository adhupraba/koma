# ADR-0072: A late artwork worker does not keep the databases open

- **Status:** Accepted (2026-12-29)
- **Date:** 2026-12-29
- **Proposed by:** Claude · **Approval:** Claude, under the project owner's delegation of 2026-12-28; not a choice the
  owner made
- **Supersedes in part:** [ADR-0066](0066-named-threads-instead-of-tokio.md) (only the rule that a worker that could not
  be joined keeps the databases and the lock, for the artwork workers)
- **Extended by:** [ADR-0074](0074-late-watch-threads-do-not-keep-the-databases-open.md) (2026-12-30: the same for the
  watch threads)
- **Related:** [step 11 design](../superpowers/specs/2026-12-28-step11-app-integration-design.md),
  [plan of pull request 6](../superpowers/plans/2026-12-29-phase1-step11-6-artwork-service.md) (D18)

## Context

ADR-0066 says that a worker that could not be joined may still write. So the databases are not closed, the session
marker stays and the lock is held until the process ends. The next start then reports that the last run was cut short.

The two artwork workers (`koma-art-1`, `koma-art-2`) never touch a database. They read the folder of the picture store,
decode and scale, put the pixels into upload memory, and drop what the GPU has finished with. What else they call only
sends a message: a frame is asked for, and an item without its picture is named.

One load can take longer than the 500 ms that shutdown waits: 695 ms for the largest WebP that is accepted, measured
on 2026-12-29 ([performance](../testing/performance.md#artwork-service-of-step-11-pull-request-6a-2026-12-29)).
Decoding alone takes about 470 ms of it and cannot be interrupted.

## Decision

- A late artwork worker is only logged, by its name. The databases close, the session marker is removed, the lock is
  released and the exit code is a success.
- The start-up worker and the artwork workers share the 500 ms of stage 3. Only the start-up worker decides what happens
  to the databases, the marker and the lock.
- A late artwork worker may still read the picture folder, or remove an expired or broken file there, while a new Koma
  runs. `DiskCache` allows that, because a missing file is a normal case.
- The rule of ADR-0066 stays for every worker that can write to a database.

## Consequences

- A slow picture does not throw away the opened databases without closing them, and the next start does not report a
  crash that was none.
- What an artwork worker is given to call must stay this harmless. Pull request 7 makes "an item is without its picture"
  queue a job: it sends a message to a thread that may write and does not hold the databases itself.
- The process ends while such a worker may still run. The system ends it.
- Until then a late worker also keeps the GPU device alive, which its upload memory comes from.

## Alternatives considered

- **Keep the rule of ADR-0066 for all workers:** simple, and wrong about what these workers can do.
- **Wait for the artwork workers without a limit:** a picture on a slow disk would hold the end until the watchdog ends
  the process, which is worse than a late thread.
- **Interrupt inside the decoder:** the decoders take no interrupt.
