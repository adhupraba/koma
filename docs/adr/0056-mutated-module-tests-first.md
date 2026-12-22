# ADR-0056: Run the mutated module's tests first

- **Status:** Accepted (2026-12-23, owner approval to merge CI work)
- **Date:** 2026-12-23
- **Proposed by:** Claude · **Approval:** the owner approved merging CI work, 2026-12-23
- **Builds on:** [ADR-0054](0054-cargo-test-with-fail-fast-for-every-mutant.md)
- **Related:** [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md), [testing strategy](../testing/strategy.md),
  [xtask README](../../xtask/README.md)

## Context
With `--fail-fast` a test binary stops at its first failing test, but libtest runs tests in the order of their names.
A mutant whose catching tests sort late first pays for every slow test before them. In CI on Windows, 26
`koma-render` mutants took 32 minutes against a budget of 900 s per shard. Most mutants are caught by the tests of
the module they are in, and libtest has no option to run some tests first.

## Decision
- The test runner of ADR-0054 starts a test binary twice: with the filter `<module>::tests::`, and, only if that
  passes, with `--skip <module>::tests::`. A failure in either run is the binary's failure, with the same handling of
  libtest's summary and of a binary that ends without one.
- libtest applies a filter and `--skip` the same way, as a part of the full test name, so every test is in exactly one
  of the two runs. A run that no test matches passes, and the other then holds all tests.
- The module is that of the `.rs` file under the package's `src` that was written last. cargo-mutants restores a
  file before it mutates the next, so this is the mutated file. A file that declares no `tests` module counts for its
  closest parent module that does.
- There is one run, as before, when the module is the crate root (`tests::` is part of every test name), when no
  module is found, and when the arguments are not exactly the gate's (a filter of the caller's own would break the
  split).
- A wrong guess, as in the baseline run or in an integration test binary, only costs time.

## The rule this needs
Every `tests` module must pass on its own, and all other tests must pass without it. A test that relies on state left
by a test of another module would fail in one of the two runs, and every mutant of that module would count as caught:
the baseline runs only the module of one file. Such a test is a defect.

Checked on Linux, 2026-12-23: each of the 117 combinations of test binary and test module in the workspace passed on
its own, and the rest of its binary passed without it.

## Measurements
Linux, 16 threads, AMD GPU, 2026-12-23: the 50 mutants of `koma-render`'s `subtitles.rs` (from the branch that adds
it), with cargo-mutants `--in-place`, before and after. Both runs had the same 47 caught and 3 unviable mutants.

| | Test phase, all mutants | Test phase per caught mutant |
|---|---|---|
| One run in name order | 26.0 s | 0.55 s |
| Mutated module first | 9.3 s | 0.20 s |

Not measured: Windows and macOS.

## Consequences
- A mutant that its own module catches no longer waits for the rest of the suite.
- A mutant that only other modules catch, and each passing baseline, start the binary twice; a GPU test binary then
  creates its device twice.
- A mutant's log shows two test summaries for a binary that passes.

## Alternatives considered
- **A list of slow or early tests, or renaming tests:** has to be kept by hand and goes stale.
- **One process per test (cargo-nextest) with a priority:** ADR-0054 moved away from nextest for its start-up cost.
- **`--exact` with a list of test names:** needs a third process to list the tests and long command lines.
