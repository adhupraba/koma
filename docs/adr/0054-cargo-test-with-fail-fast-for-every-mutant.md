# ADR-0054: cargo test with fail-fast for every mutant

- **Status:** Proposed (2026-12-22)
- **Date:** 2026-12-22
- **Proposed by:** Claude · **Approval:** pending: the project owner accepts it by approving the merge of the pull request
  that carries it (the owner asked for faster tests in CI on 2026-12-22)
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
- A binary that fails without that line ends by itself, and the runner adds a line that gives its exit status.
- After a run that passed, `xtask` reads the log of every caught mutant and fails the gate unless one of its lines
  starts with `test result: FAILED.` or is the runner's line, as ADR-0043 does for unviable mutants. It also fails when
  an unviable mutant's log shows a linker failure.
- The shards, the 900 s budget, the baseline run, the unviable-mutant check and the in-place mode stay as they are.
  The weekly full run may take 180 minutes instead of 120.

## Exit crashes and infrastructure failures
- A binary that reported a failure is killed, so what would have happened while it exited does not matter.
- A binary that crashes before its summary (a mutant's segmentation fault or abort) counts as caught; its exit status is
  in the log. A binary that passes and then crashes or hangs while exiting fails the baseline or shows as caught or
  timed out, as with plain `cargo test`.
- When cargo cannot run a test binary or the runner, the log has neither line and the gate fails.
- A failure that lets a binary start and end unsuccessfully only during the run, such as the machine running out of
  memory, still counts as caught: its log cannot tell it from a mutant's crash. A lasting one fails the baseline first.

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
  ([ADR-0030](0030-supply-chain-and-release-engineering.md)), so both change only with a toolchain update. Such an
  update must be checked: a rejected flag fails the baseline, but a changed summary line passes it and brings back exit
  crashes, which still count as caught, and hangs, which fail the gate as timeouts.
- Plain `cargo mutants` still works, without fail-fast.
- cargo-nextest is no longer needed; CI stops installing it.
- A GPU test binary shares its device among its tests under mutants too, unlike what
  [ADR-0045](0045-gpu-code-tested-against-a-reference.md) says about one process per test.

## Alternatives considered
- **Keep cargo-nextest for the GPU crates:** no exit hang, but those crates have the slowest tests under nextest.
- **cargo test without fail-fast:** no unstable flag and no hang, but every mutant runs the whole suite, and timed
  tests of `koma-player` wait for their 5 s limits ([ADR-0042](0042-mutation-tests-with-nextest.md)).
- **`/usr/bin/env` as the runner:** macOS removes `DYLD_LIBRARY_PATH` from system programs, Windows has no `env`, and it
  cannot end a hanging binary.
- **`RUSTC_BOOTSTRAP` for the whole cargo run or in cargo's `[env]` table:** build scripts would see it and dependencies
  could turn on nightly features.
