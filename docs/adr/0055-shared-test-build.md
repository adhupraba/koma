# ADR-0055: Test builds share dependency features and use lighter profiles

- **Status:** Proposed
- **Date:** 2026-12-23
- **Proposed by:** Claude · **Approval:** pending; the owner asked for faster CI tests on 2026-12-22
- **Refines:** [ADR-0019](0019-workspace-and-crate-boundaries.md) (one more crate, without code)
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0042](0042-mutation-tests-with-nextest.md),
  [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md), [`koma-features`](../../crates/koma-features/README.md)

## Context
cargo-mutants builds with `--package`, while clippy, coverage and the doc tests build `--workspace`. Cargo resolves
features for what is selected, so a `--package` build found much of the workspace build unusable and compiled third-party
crates again, in every mutation baseline and again for the first mutant of a package. Counted on Linux from a finished
`cargo test --workspace --no-run` (2026-12-23, 4 cores):

| `cargo test -p <crate> --tests --no-run` | Before: crates compiled, time | After: third-party crates, time |
|---|---|---|
| `koma-player` | 63, 49 s | none, 0.3 s |
| `koma-render` | 31, 37 s | none, 6.5 s |
| `koma-audio` | 42, 31 s | none, 18 s |
| `koma-subs` | 18, 6.1 s | none, 3.2 s |
| `koma-core` | 14, 4.2 s | none, 1.4 s |

Two things differ between the builds. Features: a crate has more of them when another workspace member asks for them.
Sharing: a crate that the workspace uses both in a program and in a build script is compiled once, with `-C lto=off`;
where only the build script needs it, the flag is absent and the result is another one (Cargo 1.95.0).

## Decision
- A crate without code, `koma-features`, lists the third-party crates that differ, with the workspace's feature set, per
  operating system. Every workspace crate has it as a **dev-dependency**, so test builds unify and release builds do not.
  It may hold only crates and versions that the workspace already uses.
- Third-party crates are built without debug information (`[profile.dev.package."*"]`).
- `naga`, `wgpu-core`, `wgpu-hal` and `koma-render` are built with `opt-level = 1`, for the GPU tests.

Measured on Linux (4 cores, 2026-12-22 and 2026-12-23):

| Change | Effect |
|---|---|
| No debug information for dependencies | cold test build 172 s to 142 s; `target/` 4.9 GB to 3.5 GB, compressed 976 MB to 674 MB |
| `opt-level = 1` | `koma-render` suite on lavapipe 2.6 s to 1.4 s, instrumented 2.9 s to 1.75 s; 118 sampled mutants: the same ones caught, 1.71 s to 1.61 s each; cold build about 6 s longer |

Windows and macOS are not measured; CI shows the effect there.

## Consequences
- A change of dependencies can bring the difference back. Nothing checks this; only time is lost, and the crate's README
  says how to find it. After a major version bump an old entry would build both versions.
- A cold `cargo test -p` of a small crate compiles more than before (`koma-core`: 5 s to 12 s).
- A `--package` test build no longer shows that a crate relies on a feature that only another crate asks for. The
  workspace build never did; the package jobs still build the program without dev-dependencies.
- Backtraces name dependency functions without file and line.
- The program's dependency graph is unchanged: the units of `cargo build --release -p koma-app` are the same before and
  after for the three targets.

## Alternatives considered
- **Cargo's `-Z feature-unification`:** rejected; unstable, and it would need `RUSTC_BOOTSTRAP` for every build.
- **cargo-hakari:** the same technique with a generator. Not adopted to avoid another tool while a short list will do;
  worth reconsidering if the list often goes stale.
- **A normal dependency instead of a dev-dependency:** rejected; the program would gain features.
- **`--workspace` builds for mutants:** rejected; every mutant would run or at least check more than its package.
