# ADR-0053: cargo test for fast crates in the mutation gate

- **Status:** Accepted (2026-12-21); to be superseded in part by [ADR-0054](0054-cargo-test-with-fail-fast-for-every-mutant.md) (Proposed, 2026-12-22)
- **Date:** 2026-12-21
- **Proposed by:** Claude · **Approval:** project owner asked for the mutation-test optimisation on 2026-12-21
- **Supersedes in part:** [ADR-0042](0042-mutation-tests-with-nextest.md) (nextest for every mutated crate)
- **Related:** [ADR-0008](0008-testing-and-coverage.md), [ADR-0041](0041-mutation-gate-shards.md),
  [ADR-0043](0043-mutation-gate-checks-unviable-builds.md), [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md),
  [testing strategy](../testing/strategy.md), [xtask README](../../xtask/README.md)

## Context
Pull request #80 (TTML parser) added 283 mutants in `crates/koma-subs/src/ttml.rs`. Both macOS mutation shards
failed their 15-minute budgets on 2026-12-21 (CI run 50815808983):

| Job | Mutants | Baseline | Mutants run | Total | Result |
|---|---|---|---|---|---|
| `gate / macos` (shard 0/2) | 142 | 94 s build + 6 s test | 17 min | 1040.7 s | over 900 s |
| `mutants / macos` (shard 1/2) | 141 | 104 s build + 7 s test | 16 min | 980.6 s | over 900 s |

The cost was not the test bodies. The same 198 `koma-subs` tests took 0.56 s in the macOS coverage gate under
`cargo test`, while the unmutated baseline took 6 to 7 s under cargo-nextest's `mutants` profile. cargo-nextest
starts one process per test, and process startup is expensive on macOS ([ADR-0042](0042-mutation-tests-with-nextest.md)
measured about 14 ms per test); `koma-subs` has grown to 198 small tests. cargo-mutants also invokes nextest once
for every mutant, so that overhead is paid on both the build and test phases of all 142 mutants.

A local measurement on Linux (16 threads, 2026-12-21) compared the same 32 `ttml::parse_percent` mutants:

| Test runner | Build per mutant | Test per mutant | Total per mutant |
|---|---|---|---|
| cargo-nextest (`mutants` profile) | 0.880 s | 0.494 s | 1.374 s |
| `cargo test --tests` | 0.583 s | 0.359 s | 0.942 s |

The whole suite also ran faster under `cargo test` for the other pure, wait-free suites: `koma-core` 0.138 s
against 0.427 s, `koma-sources` 0.118 s against 0.415 s, `koma-subs` 0.355 s against 0.666 s, and `xtask` 0.185 s
against 0.612 s. Stable Rust 1.95.0 has no `--fail-fast` for `cargo test` (`--fail-fast` is accepted only on the
nightly compiler with `-Z unstable-options`, checked 2026-12-21), so `cargo test` runs the whole crate suite for
every mutant. That is cheap for these four suites because none has multi-second waits or thread races, but it is not
acceptable globally: `koma-player` and `koma-audio` depend on nextest's fail-fast and immediate termination for
their timed thread tests ([ADR-0042](0042-mutation-tests-with-nextest.md)). One test needed tightening for this:
`attribute_limit_scan_rejects_massive_attribute_counts_quickly` now calls the linear `check_attribute_count` pre-scan
directly instead of `parse`, so a mutant that disables the pre-scan fails at once rather than entering roxmltree's
pairwise duplicate-attribute check for 17.9 s on Linux; the `parse` integration is still covered by the over-limit
tests in `attribute_count_limit_is_enforced`.

## Decision
- `.cargo/mutants.toml` remains the default cargo-mutants configuration: cargo-nextest with the `mutants` profile and
  its stop-at-first-failure and terminate settings.
- Add `.cargo/mutants-cargo.toml`, which selects `test_tool = "cargo"` with `--tests` for the four fast crates
  `crates/koma-core/`, `crates/koma-sources/`, `crates/koma-subs/` and `xtask/`.
- `xtask` reads the diff's Rust file paths and runs up to two cargo-mutants invocations:
  - fast-crate files run with `--config .cargo/mutants-cargo.toml` and
    `--file '{crates/koma-core,crates/koma-sources,crates/koma-subs,xtask}/**'`;
  - when other Rust files also change, a second invocation uses the default nextest config and excludes that glob.
  Both invocations use the same shard, `--sharding round-robin` and `--in-place`; the unviable-mutant checks run for
  each invocation, and their elapsed times are summed against `MUTATION_BUDGET`. `mutants-full` runs the same two
  groups without a budget.
- Keep the two shards, the 900 s budget, the unviable-mutant check, the in-place mode and the nextest installation
  unchanged. No tests or mutations are excluded, weakened or skipped.

## Consequences
- Diff mutation runs for the four fast crates use one process per test binary instead of one process per test, and
  cargo-mutants starts cargo directly instead of through nextest. This removes the dominant per-mutant overhead that
  made PR #80's macOS shards exceed 900 s; the PR #80 CI run records the measured improvement. The Linux local
  measurement above shows about 31 % less time per mutant.
- Mixed diffs run two cargo-mutants baselines one after the other, so both baselines count toward their shard budget;
  each shard still receives one of every two mutants of each group. `mutants-full` similarly pays two baselines, which
  is acceptable for the weekly job. Each invocation removes `mutants.out`, so only the last group's outcomes remain
  after a mixed or full run.
- Adding another crate to `CARGO_TEST_DIRS` requires measuring its suite and confirming that it has no multi-second
  waits or thread-race tests that need nextest's fail-fast and termination.
- Contributors still need cargo-nextest for the remaining crates; `cargo test` is part of the pinned toolchain.

## Alternatives considered
- **Raise the budget or add more shards:** rejected. Both the 900 s budget and two shards are owner calls, extra
  shards add CI jobs, and neither removes the per-mutant cost that was repeatedly forcing PR splits.
- **Use cargo test for the whole workspace:** rejected. It loses nextest's stop-at-first-failure and immediate
  termination for the timed thread tests in `koma-player` and `koma-audio`, which ADR-0042 measured as a regression.
- **Increase nextest test threads:** rejected. ADR-0042 measured only about a 10 % test-phase saving on macOS, and
  the one-process-per-test startup remains.
- **Merge many `#[test]` functions into fewer tests:** rejected. It loses the per-behaviour test names and failure
  granularity across the parser suites and is a large invasive change.
- **Exclude TTML tests or split PR #80 again:** rejected. It weakens the mutation gate or continues the repeated PR
  splitting the owner asked to stop.
