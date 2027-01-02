# ADR-0078: Local mutation runs build without debug information

- **Status:** Accepted (2027-01-02)
- **Date:** 2027-01-02
- **Proposed by:** Claude · **Approval:** Claude under the owner's delegation of the choice (2027-01-02); the owner
  asked for less disk churn with mutation testing kept local
- **Related:** refines [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md) and
  [ADR-0069](0069-local-windows-and-macos-checks.md), [testing strategy](../testing/strategy.md)

## Context

Agentic development runs the mutation gate many times a day on one developer machine, and its builds write far more
to the disk than anything else in the gate. Measured on Linux on 2027-01-02 (16 threads, cargo-mutants 27.1.0,
Rust 1.95.0) for 44 `koma-app` mutants, as sectors written to the encrypted root volume. Every run had the same
outcome: 39 caught, 5 unviable.

| Mode | Settings | Written | Time |
|---|---|---|---|
| Copy (local) | as before | 74.1 GB | 295 s |
| Copy (local) | no debug information | 14.2 GB | 239 s |
| Copy (local) | no debug information, no incremental data | 3.7 GB | 339 s |
| In place, warm `target/` | as before | 70.0 GB | 202 s |
| In place, warm `target/` | `line-tables-only` | 27.9 GB | 171 s |
| In place, warm `target/` | no debug information | 14.1 GB | 165 s |
| In place, warm `target/` | no debug information, no incremental data | 2.0 GB | 285 s |

One run per row. Running in place saves time but hardly any writing.

## Decision

- Local mutation runs (`ci` and `mutants` without `--in-place`, and the mutants of `windows`) set
  `CARGO_PROFILE_DEV_DEBUG=0` for their child processes.
- They stay in copy mode and keep incremental builds.
- CI, which passes `--in-place`, and `mutants-full` are unchanged.

## Alternatives considered

- **Also `CARGO_INCREMENTAL=0`:** rejected. It writes the least (3.7 GB) but took 42 % longer than the chosen setting on this diff (339 s against 239 s), and
  [ADR-0075](0075-interface-logic-without-slint.md) measured `koma-ui` mutants at 15.5 s without incremental builds
  against 5.8 s with them, which could put a change that fits CI over the local budget.
- **In place in a dedicated worktree:** rejected. It saves time but hardly any writing, and needs a second `target/`.
- **`line-tables-only`:** writes about twice as much as no debug information (in-place measurement).
- ADR-0075 rejected less debug information for its small gain in speed; this decision is about disk writes.

## Consequences

- A local run writes about a fifth as much (14.2 GB instead of 74.1 GB on the measured diff) and was 56 s faster.
- Backtraces in a mutant's log have no file and line; panic and assertion messages keep theirs. To debug a
  failure, run the test outside the gate.
- The gates before mutants (clippy, coverage, doc tests) keep their settings.
