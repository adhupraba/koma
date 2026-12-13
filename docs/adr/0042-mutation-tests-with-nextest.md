# ADR-0042: Mutants' tests run with cargo-nextest, stopping at the first failure

- **Status:** Accepted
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
- `cargo test` runs the doc tests of the mutated crate for every mutant: 18.6 s instead of 0.3 s for `koma-audio`,
  2.6 s instead of 0.2 s for `koma-core`, 1.9 s instead of 0.2 s for `xtask`. The gate already runs them once.

Options measured on the 123 mutants of #35 (each run caught 103 mutants and found 20 unviable):

| Test runner | Wall time | Test phase |
|---|---|---|
| `cargo test` (before) | 392 s | 260 s |
| `cargo test --all-targets` (no doc tests) | 394 s | 258 s |
| cargo-nextest, default profile | 291 s | 173 s |
| cargo-nextest, `mutants` profile (chosen) | 185 s | 31 s |

A cargo profile without debug information saved no build time (134 s against 135 s), and leaving out the examples
saved under 0.1 s per mutant; neither was kept.

## Decision
- `.cargo/mutants.toml` sets `test_tool = "nextest"` and passes `--profile mutants` to it.
- The `mutants` profile in `.config/nextest.toml` stops at the first failing test and stops the tests still running
  (`fail-fast = { max-fail = 1, terminate = "immediate" }`), and stops a test still running after 3 s
  (`slow-timeout = { period = "1s", terminate-after = 3 }`), which then counts as failed. The slowest test takes
  about 0.65 s on Linux. The tests keep their 5 s limits, so ordinary runs stay patient on slow machines.
- CI installs cargo-nextest 0.9.136 (Apache-2.0 or MIT) next to cargo-mutants, in `ci.yml` and `scheduled.yml`.
  It is a development tool, not a dependency of Koma.
- The slowest tests were shortened where that keeps what they check: `silence_keeps_the_clock_going` uses 3 s of
  silence instead of 30 s (0.62 s to 0.08 s), and `the_threads_wake_each_other` plays the last 0.2 s of its clip
  instead of 0.5 s (0.55 s to 0.26 s). A full mutation run of `koma-player` (696 mutants) caught the same mutants
  before and after.

## Consequences
- The mutation gate takes about half the time, so a pull request may hold about twice as many mutants again.
- Doc tests no longer kill mutants. A mutant that only a doc test would kill is reported as missed, and a unit test
  has to cover that behaviour.
- A test that a busy runner slows past 3 s fails: in the baseline that fails the gate visibly; in a mutant's run it
  would count that mutant as caught. The margin is about five times the slowest test.
- Contributors install one more tool (`CONTRIBUTING.md`).
