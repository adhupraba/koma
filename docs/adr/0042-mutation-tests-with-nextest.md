# ADR-0042: Mutants' tests run with cargo-nextest, stopping at the first failure

- **Status:** Accepted (owner, 2026-12-13); superseded in part by [ADR-0053](0053-cargo-test-for-fast-mutation-suites.md) (2026-12-21); to be superseded in part by [ADR-0054](0054-cargo-test-with-fail-fast-for-every-mutant.md) (Proposed, 2026-12-22)
- **Date:** 2026-12-13
- **Proposed by:** Claude · **Approval:** project owner asked for faster tests and mutation runs, 2026-12-13
- **Related:** refines [ADR-0008](0008-testing-and-coverage.md) (the mutation gate); builds on
  [ADR-0041](0041-mutation-gate-shards.md) (shards); [testing strategy](../testing/strategy.md)

## Context
Even split in two shards, the mutation gate of pull request #35 (123 mutants) took 532 s of its 600 s budget on
Windows. A local run of the same mutants (Linux, 16 threads, 2026-12-13) took 392 s: 131 s building and 260 s
testing, although the whole workspace's tests run in about 1 s. Measured causes:
- `cargo test` runs every test of a crate even after one has failed. A mutant that stops a thread from waking makes
  several tests wait for their 5 s limit (`LONG`) before they fail, and all of them run to the end.
- For every mutant, `cargo test` also builds the mutated crate as a plain library for its doc tests (the workspace
  has none yet) and runs them: 18.6 s instead of 0.3 s for `koma-audio`, whose library is optimised, 2.6 s instead
  of 0.2 s for `koma-core`, 1.9 s instead of 0.2 s for `xtask`. The gate already runs the doc tests once.

Options measured on the 123 mutants of #35 (each run caught 103 mutants and found 20 unviable):

| Test runner | Wall time | Test phase |
|---|---|---|
| `cargo test` (before) | 392 s | 260 s |
| `cargo test --all-targets` (no doc tests) | 394 s | 258 s |
| cargo-nextest, default profile | 291 s | 173 s |
| cargo-nextest, stopping at the first failure and stopping tests after 3 s | 185 s | 31 s |

The 3 s limit per test was dropped after review (see below); 5 mutants relied on it, which costs about 12 s more
here. A cargo profile without debug information saved no build time (134 s against 135 s), so it was not kept.
Building no examples per mutant saved little on 16 threads, but 8 % on three (259 s to 238 s, `taskset -c 0-2`),
which is what the runners have.

On CI (throwaway draft #36, the same 123 mutants, with the 3 s limit and with examples, 2026-12-13), the mutation
time per shard (`gate` / `mutants`):

| OS | `cargo test` (#35) | cargo-nextest |
|---|---|---|
| Linux | 314 s / 336 s | 190 s / 181 s |
| Windows | 532 s / 412 s | 376 s / 356 s |
| macOS | 472 s / 346 s | 517 s / 336 s |

macOS gains least: starting a test process there takes about 14 ms against 2.5 ms on Linux (the FFmpeg libraries are
loaded for each test), so a full run of `koma-player`'s tests takes 2.8 s with nextest and 1.4 s with `cargo test`.
The macOS runner of that `gate` shard was also slower (baseline build 115 s against 66 s), so the totals are within
the runners' spread. Measured directly on macOS runners, the test phase per mutant was 2.1 to 2.7 s with nextest and
3.0 to 3.6 s with `cargo test` without doc tests, whose two shards took 616 s and 635 s. More nextest threads than
cores saved about 10 % of the test phase on macOS but load the tests that use real threads; not kept.

## Decision
- `.cargo/mutants.toml` sets `test_tool = "nextest"` and passes `--profile mutants` to it.
- The `mutants` profile in `.config/nextest.toml` stops at the first failing test and stops the tests still running
  (`fail-fast = { max-fail = 1, terminate = "immediate" }`).
- There is no time limit per test. A limit below the tests' own 5 s waits would count a mutant as caught when it only
  makes a test slow, for example by letting a thread find its work at the next 1 s check instead of being woken; and
  a mutant that makes a loop endless would no longer time out and fail the gate, as ADR-0008 wants.
- cargo-mutants builds and tests only libraries, binaries and tests (`--tests`), not the examples; the gate's clippy
  still builds them. `cargo mutants --check`, which the gate does not use, then fails, because it passes `--tests`
  itself. `--test '*'` instead fails in every crate without integration tests, where all mutants then count as
  unviable and the gate passes: a full run found 2113 of 2230 mutants unviable that way (2026-12-13).
- CI installs cargo-nextest 0.9.136 (Apache-2.0 or MIT) next to cargo-mutants, in `ci.yml` and `scheduled.yml`.
  It is a development tool, not a dependency of Koma.
- The slowest tests were shortened where that keeps what they check: `silence_keeps_the_clock_going` plays 6 s of
  silence instead of 60 s (0.62 s to 0.06 s), and `the_threads_wake_each_other` plays the last 0.3 s of its clip
  instead of 0.5 s (0.55 s to 0.33 s), still more pictures than the queue holds. A full mutation run of
  `koma-player` (696 mutants) caught the same 610 mutants before and after.

## Consequences
- The mutation gate takes 40 to 46 % less time on Linux and 14 to 29 % less on Windows. On macOS, which now sets the
  limit, the test phase is about 0.9 s per mutant shorter and the build about 8 % shorter, so a pull request may hold
  somewhat more mutants than before, not twice as many.
- Doc tests no longer kill mutants. A mutant that only a doc test would kill is reported as missed, and a unit test
  has to cover that behaviour.
- Each test runs in its own process, so a mutant caught only through state that one test leaves for another is
  missed. A full run of the workspace with these settings (Linux, 2026-12-13, 35 min) tested 2231 mutants: 1995
  caught, 208 unviable, 28 missed. 27 of those are in files the gate does not mutate (coverage exclusions); the last
  one, in `koma-audio`'s `Published::store`, was caught only when a race test happened to overlap, and that test now
  starts its writer once the reader runs.
- Contributors install one more tool (`CONTRIBUTING.md`).
