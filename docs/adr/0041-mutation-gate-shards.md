# ADR-0041: Mutation gate split in two shards in CI

- **Status:** Accepted (owner, 2026-12-13); superseded in part by [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md) (2026-12-17) and [ADR-0067](0067-weekly-mutation-run-in-six-shards.md) (2026-12-28)
- **Date:** 2026-12-13
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-13
- **Related:** refines [ADR-0008](0008-testing-and-coverage.md) (the time budget of the mutation gate) and
  [ADR-0030](0030-supply-chain-and-release-engineering.md) (CI); [ADR-0011](0011-trunk-based-development.md) (required checks);
  [testing strategy](../testing/strategy.md)

## Context
The mutation gate tests the mutants of a change's diff and fails when the run takes longer than 600 s
(`MUTATION_BUDGET`, a **[Call]** of the owner), meaning the change should be split. The GitHub-hosted Windows and
macOS runners are the slowest:

| Pull request | Mutants | Linux | Windows | macOS |
|---|---|---|---|---|
| #31 (closed) | 265 | | 915 s | 830 s |
| #32 | 110 | 164 s | 253 s | 344 s |

At about 3 s per mutant on macOS, the budget holds about 190 mutants, so plan 4b had to be split into seven pull
requests, each waiting for a CI round of its own.

Options considered (2026-12-13):
- **More cargo-mutants jobs on one runner** (`--jobs`): rejected. CI shares one `CARGO_TARGET_DIR` between the
  earlier gates and cargo-mutants' scratch tree, which saved minutes of baseline build on macOS. Parallel jobs would
  wait for each other's lock on that folder, and a job could test the build of another job's mutant. Without the
  shared folder the baseline build comes back, and the runners have only three or four cores.
- **A higher budget:** rejected; the owner keeps 600 s.
- **Shards in separate jobs** (`cargo mutants --shard k/n`): chosen.

## Decision
- `cargo xtask ci` and the new `cargo xtask mutants` (the mutation gate alone) take `--shard k/n`, counted from 0,
  and pass it to cargo-mutants with `--sharding round-robin`, so the slow mutants of one crate spread over both shards.
  An empty shard passes. Without `--shard`, all mutants of the diff run, as before; that is how the gate runs locally.
  A change sized for CI may exceed the budget locally on a slower machine; then `cargo xtask ci --shard 0/2` followed by
  `cargo xtask mutants --shard 1/2` passes the gate as well.
- `ci.yml` runs two jobs per OS: `gate / <os>` runs `cargo xtask ci --shard 0/2`, and `mutants / <os>` runs
  `cargo xtask mutants --shard 1/2`. Both start when the pull request is pushed.
- The budget of 600 s holds for each shard, so a change may have about twice as many mutants as before.
- The ruleset "main protection" requires `mutants / linux`, `mutants / windows` and `mutants / macos` as well.
- The weekly `cargo xtask mutants-full` is not sharded.

## Consequences
- A pull request starts nine jobs instead of six, three of them on macOS. The Free plan runs at most 5 macOS jobs at
  once ([GitHub Actions limits](https://docs.github.com/en/actions/reference/limits), checked 2026-12-13), so one pull
  request at a time does not queue; two pushed together may. The last 41 macOS jobs of `ci` and `package` waited
  3 s (median) to 10 s for a runner (job created to started, measured 2026-12-13).
- The `mutants` job repeats the setup (toolchain, caches, FFmpeg restore) and builds the baseline without the earlier
  gates' output, so a small change costs more runner time and saves no time. With a cold dependency cache (a change to
  `Cargo.lock`), that baseline build compiles every dependency inside the shard's budget, so such a change holds fewer
  mutants. Only the `gate` job saves the dependency cache, because both jobs of an OS share its key.
- Fewer, larger pull requests: plan 4b's remaining parts may be grouped again.
