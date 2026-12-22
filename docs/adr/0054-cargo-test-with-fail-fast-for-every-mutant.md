# ADR-0054: cargo test with fail-fast for every mutant

- **Status:** Proposed (2026-12-22)
- **Date:** 2026-12-22
- **Proposed by:** Claude · **Approval:** pending; the project owner asked for faster tests in CI on 2026-12-22
- **Supersedes in part:** [ADR-0042](0042-mutation-tests-with-nextest.md) (cargo-nextest for mutants) and
  [ADR-0053](0053-cargo-test-for-fast-mutation-suites.md) (two test-runner groups)
- **Related:** [ADR-0008](0008-testing-and-coverage.md), [ADR-0043](0043-mutation-gate-checks-unviable-builds.md),
  [ADR-0045](0045-gpu-code-tested-against-a-reference.md), [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md),
  [testing strategy](../testing/strategy.md), [xtask README](../../xtask/README.md)

## Context
The 900 s budget of a mutation shard keeps forcing changes to be split. cargo-nextest starts one process per test, so
for every mutant each test pays process startup, loading of the FFmpeg libraries and, in `koma-render`, a new GPU
device ([ADR-0045](0045-gpu-code-tested-against-a-reference.md)). [ADR-0053](0053-cargo-test-for-fast-mutation-suites.md)
moved only four crates to `cargo test`, because the other crates need to stop at the first failing test, and a diff
that touched both groups paid two baselines.

libtest stops at the first failing test with `--fail-fast`, an unstable flag: Rust 1.95.0 accepts it with
`-Z unstable-options` when `RUSTC_BOOTSTRAP` is set in the environment of the test process (checked 2026-12-22).

Two facts found while trying it (Linux, AMD GPU, 2026-12-22):
- With `--fail-fast` libtest returns while other tests are still running. A `koma-render` test binary with a failing
  test then often crashed with a segmentation fault or abort while exiting, and sometimes hung there. cargo-mutants
  reported such a hang as a timeout, which fails the gate although a test had failed. In the first sample of 148
  `koma-render` mutants this happened once.
- libtest prints its summary before it returns, so the result is known before the process exits.

## Decision
- `.cargo/mutants.toml` sets `test_tool = "cargo"` with `--tests` for the whole workspace.
  `.cargo/mutants-cargo.toml` and `.config/nextest.toml` are removed, and `xtask` runs one cargo-mutants invocation for
  a diff or a full run.
- `xtask` ends the cargo-mutants arguments with `-- -- -Zunstable-options --fail-fast`.
- `xtask` sets `CARGO_TARGET_<TRIPLE>_RUNNER` to a copy of itself (`cargo xtask test-runner`), which sets
  `RUSTC_BOOTSTRAP=1` for the test binary only. cargo, rustc and build scripts never see the variable.
- The runner passes the binary's output through and kills it at the line that starts with `test result: FAILED.`, and
  reports failure. A binary without that line ends by itself and keeps its own exit status.
- The shards, the 900 s budget, the baseline run, the unviable-mutant check and the in-place mode stay as they are.

## Measurements
Local, Linux, 16 threads, other builds running on the machine, 2026-12-22. Each row is one shard of the crate's
mutants (`--sharding round-robin`), run once with cargo-nextest (ADR-0042 settings) and once with this decision. The
sets of caught, missed, timed-out and unviable mutants were identical.

| Shard | Mutants | Test phase per caught mutant | Build and test per caught mutant | Whole run |
|---|---|---|---|---|
| `koma-player` 0/4 | 194 | 0.73 to 0.31 s | 2.32 to 1.43 s | 448 to 283 s |
| `koma-render` 0/6 | 148 | 0.90 to 0.30 s | 2.06 to 1.07 s | 319 to 174 s |
| `koma-render` 1/6 | 147 | 0.84 to 0.34 s | 1.95 to 1.22 s | 297 to 194 s |
| `koma-audio` 0/4 | 154 | 0.55 to 0.17 s | 1.63 to 0.87 s | 279 to 155 s |
| `koma-ffmpeg` 0/4 | 133 | 0.72 to 0.23 s | 1.87 to 0.96 s | 249 to 131 s |

The whole run includes the copy of the tree and the cold baseline build.

Not measured: Windows and macOS (CI shows them), the full set of each crate, and `koma-ui`, `koma-viewer` and
`koma-app`, whose mutants also move from nextest to `cargo test`.

## Consequences
- One baseline per shard. Per caught mutant the test phase took less than half as long in the samples.
- Tests of one binary now share a process, as they already do under the coverage gate on every OS. A mutant could be
  caught or missed through state one test leaves for another; none differed in the samples.
- The gate relies on an unstable libtest flag and on libtest's summary line. The toolchain is pinned
  ([ADR-0030](0030-supply-chain-and-release-engineering.md)); a toolchain update that changes either shows at once: a
  rejected flag fails the baseline, and a changed line brings back exit crashes and hangs.
- Plain `cargo mutants` still works, without fail-fast.
- cargo-nextest is no longer needed by the gate. CI and `CONTRIBUTING.md` can stop installing it.
- A GPU test binary shares its device among its tests under mutants too.

## Alternatives considered
- **Keep cargo-nextest for the GPU crates:** no exit hang, but those crates have the slowest tests under nextest.
- **cargo test without fail-fast:** no unstable flag and no hang, but every mutant runs the whole suite, and timed
  tests of `koma-player` wait for their 5 s limits ([ADR-0042](0042-mutation-tests-with-nextest.md)).
- **`/usr/bin/env` as the runner:** macOS removes `DYLD_LIBRARY_PATH` from system programs, Windows has no `env`, and it
  cannot end a hanging binary.
- **`RUSTC_BOOTSTRAP` for the whole cargo run or in cargo's `[env]` table:** build scripts would see it and dependencies
  could turn on nightly features.
