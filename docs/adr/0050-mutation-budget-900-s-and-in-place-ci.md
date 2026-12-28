# ADR-0050: Mutation gate budget of 900 s and in-place CI mutation runs

- **Status:** Accepted (2026-12-17); superseded in part by [ADR-0067](0067-weekly-mutation-run-in-six-shards.md) (2026-12-28)
- **Date:** 2026-12-17
- **Proposed by:** project owner · **Approval:** project owner, 2026-12-17
- **Supersedes in part:** [ADR-0041](0041-mutation-gate-shards.md) (the 600 s per-shard budget and copy-mode CI runs)
- **Related:** refines [ADR-0008](0008-testing-and-coverage.md) (testing and coverage), [ADR-0030](0030-supply-chain-and-release-engineering.md)
  (CI), [ADR-0042](0042-mutation-tests-with-nextest.md) (mutants' tests run with cargo-nextest), [ADR-0043](0043-mutation-gate-checks-unviable-builds.md)
  (unviable mutants are checked), [testing strategy](../testing/strategy.md)

## Context
[ADR-0041](0041-mutation-gate-shards.md) split the mutation gate into two CI shards per OS and set a
600 s budget for each shard (`MUTATION_BUDGET`). Tests that ran near that limit showed that a large part
of the macOS shard time was spent rebuilding the baseline before any mutant ran:

| Pull request | Diff mutants | Shard baseline build + test | Shard total | Result |
|---|---|---|---|---|
| #53 | 71 | 118 s + 12 s (gate), 128 s + 9 s (mutants) | 485.2 s, 501.2 s | Passed |
| #55 | 93 | 297 s + 22 s (gate), 354 s + 34 s (mutants) | 725.7 s, 835.4 s | Failed the 600 s budget |

cargo-mutants 27.1.0 copies the tree to a scratch directory by default. Cargo fingerprints the workspace
path, so artifacts restored from the shared `target/` folder do not match when the crate is built in the
scratch directory, and the workspace's crates are compiled again for the baseline. The `--in-place` option
in cargo-mutants 27.1.0 runs directly in the workspace instead of making that copy (`BuildDir::in_place`,
checked in cargo-mutants 27.1.0 source on 2026-12-17). It applies each mutant in place, runs cargo, and
restores the original source after every scenario (`Mutant::revert` in `lab.rs`, also on a cargo error).
`--in-place` conflicts with `--jobs` and the copy options, so it runs one scenario at a time, as the current
unsplit runs already do.

The owner raised the per-shard budget to 900 s (15 minutes) and asked for the CI mutation runs to use
this in-place mode. `Swatinem/rust-cache`'s `cache-workspace-crates` setting is left unchanged for now;
its effect must be measured after the in-place change before deciding whether to enable it.

## Decision
- Raise `MUTATION_BUDGET` to 900 s (15 minutes) for each mutation shard, and update the documented
  budget and over-budget tests.
- Add an explicit `--in-place` flag to `cargo xtask ci` and `cargo xtask mutants`. It is off by default
  (copy mode) for safety on a developer machine. `.github/workflows/ci.yml` passes `--in-place` in both
  the `gate` and `mutants` jobs, where the checkout is disposable.
- Keep cargo-mutants' workspace, `--output .`, `--in-diff`, `--shard`, `--sharding round-robin`,
  exclusions and unviable-mutant checks as they are. Keep the baseline run and nextest settings.
- Keep the other decisions of [ADR-0041](0041-mutation-gate-shards.md): two shards per OS, `gate`
  running shard `0/2`, `mutants` running `1/2`, an empty shard passing, local runs without `--shard`
  testing the whole diff, the required `mutants` checks, and `mutants-full` remaining unsharded. Do not
  reintroduce `cargo mutants --jobs > 1` with the shared target folder, which ADR-0041 rejected because
  parallel workers contend on the target directory.
- Record baseline build/test time, per-mutant time and shard totals on the first CI runs using the new
  mode, and revisit V-86 ("why cargo-mutants' baseline build is slow on macOS") from that evidence.
  Change `cache-workspace-crates` only if measurements show it helps without an unacceptable cache size
  or restore time.

## Consequences
- A pull request can carry more mutants per shard, so closely related work needs fewer split pull requests.
- In-place runs temporarily edit tracked source files in the checkout. A normal run, including a cargo
  failure, restores each file, but a forced cancellation or process kill can leave a checkout mutated;
  this is acceptable only in CI's throwaway checkout. Local runs keep copy mode by default.
- Because cargo runs in the real workspace, restored `target/` artifacts keep their fingerprints. The
  last mutant's build still remains in the target folder after the run, so no cargo build or test may
  follow the mutation gate in the same job.
- The mutation gate's wall-clock time should fall mainly through a cheaper baseline; per-mutant test time
  is otherwise unchanged. The first runs with this mode will measure the actual gain and settle V-86.
