# ADR-0067: Weekly mutation run in six shards

- **Status:** Accepted (2026-12-28)
- **Date:** 2026-12-28
- **Proposed by:** Claude · **Approval:** Claude, under the owner's delegation of 2026-12-28
- **Supersedes in part:** [ADR-0041](0041-mutation-gate-shards.md) (the weekly run is not sharded) and
  [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md) (`mutants-full` remaining unsharded)
- **Related:** [ADR-0030](0030-supply-chain-and-release-engineering.md) (the weekly schedule),
  [ADR-0054](0054-cargo-test-with-fail-fast-for-every-mutant.md) (the 180-minute limit),
  [ADR-0055](0055-shared-test-build.md) (the per-crate check), [testing strategy](../testing/strategy.md)

## Context
The `mutants` job of `scheduled.yml` ran `cargo xtask mutants-full` as one job with a limit of 180 minutes, one mutant
at a time. The workspace outgrew it (GitHub Actions job logs, checked 2026-12-28):

| Run | Mutants | Unmutated baseline (build + test) | Result |
|---|---|---|---|
| 2026-12-20 | 3537 | 166 s + 8 s | Passed; the mutants took 6856 s after the baseline |
| 2026-12-27 | 9062 | 180 s + 17 s | Cancelled at 180 minutes |

At the rate of 2026-12-20 (1.9 s per mutant), 9062 mutants need almost five hours.

## Decision
- `cargo xtask mutants-full` takes `--shard <k/n>` (counted from 0) and passes it to cargo-mutants with
  `--sharding round-robin`, as `ci` and `mutants` do. Without it, it tests the whole workspace.
- The weekly `mutants` job is a matrix of six shards, `0/6` to `5/6`, each on its own Ubuntu runner with the limit of
  180 minutes. `fail-fast` is off, so a failing shard does not cancel the others.
- Only shard 0 runs the step that checks each crate on its own ([ADR-0055](0055-shared-test-build.md)).
- Nothing else changes: the run stays weekly, on Ubuntu only, without a time budget and without a diff, and every shard
  checks the logs of its unviable and caught mutants.

## Consequences
- A shard holds about 1510 of 9062 mutants, about 49 minutes at the rate of 2026-12-20. The test suite has grown since
  (the baseline tests took 17 s instead of 8 s), so the real time per mutant is likely higher. Not measured; the first
  scheduled run shows it.
- One run uses six runners and builds six baselines.
- The missed and timed-out mutants of a run are spread over the logs of six jobs.
- If shard 0 fails the per-crate check, its mutants do not run; the other shards still do.
- The number of shards is fixed in `scheduled.yml` and has to be raised as the workspace grows.

## Alternatives considered
- **A longer limit for one job:** almost five hours today and growing, and a failure near the end costs the whole run.
- **`cargo mutants --jobs`:** rejected by [ADR-0041](0041-mutation-gate-shards.md), because parallel workers contend
  on the shared target folder.
