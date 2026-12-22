# ADR-0055: Test builds share dependency features and use lighter profiles

- **Status:** Accepted (2026-12-23, owner approval of the merge)
- **Date:** 2026-12-23
- **Proposed by:** Claude · **Approval:** the project owner approved merging this work, 2026-12-23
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
  operating system. Every workspace crate has it as a **dev-dependency**, so test builds unify and the program and its
  packages gain no features. It is the one Koma dependency that `koma-core` may have (ADR-0019), and holds only crates and
  versions that the workspace already uses.
- `cargo xtask check-features`, part of `cargo xtask ci`, fails when an entry's version is one that no other package in
  `Cargo.lock` depends on, as after a dependency upgrade or removal.
- The weekly workflow runs `cargo check -p` for each crate by itself.
- Third-party crates are built without debug information (`[profile.dev.package."*"]`).
- `naga`, `wgpu-core`, `wgpu-hal` and `koma-render` are built with `opt-level = 1`, for the GPU tests.

Measured on Linux (4 cores, 2026-12-22 and 2026-12-23):

| Change | Effect |
|---|---|
| No debug information for dependencies | cold test build 172 s to 142 s; `target/` 4.9 GB to 3.5 GB, compressed 976 MB to 674 MB |
| `opt-level = 1` | `koma-render` suite on lavapipe 2.6 s to 1.4 s, instrumented 2.9 s to 1.75 s; 118 sampled mutants: the same ones caught, 1.71 s to 1.61 s each; cold build about 6 s longer |

Windows and macOS are not measured; CI shows the effect there.

## Consequences
- **No longer noticed:** a test build of one crate, as for every mutant and mutation baseline, now succeeds when the
  crate or its tests use a third-party feature that none of their manifests asks for. Clippy, coverage and the doc tests
  build the whole workspace and never showed it, and the package jobs build `koma-app` only. The weekly per-crate
  `cargo check` shows it for libraries and programs on Linux; nothing shows it for tests, or for code of Windows and
  macOS only, until such a crate is built alone without `koma-features`.
- A missing entry or a changed feature set can bring the rebuilds back. Nothing checks this; only time is lost, and the
  crate's README says how to find it.
- A cold `cargo test -p` of a small crate compiles more than before (`koma-core`: 5 s to 12 s).
- Backtraces name dependency functions without file and line.
- The units of `cargo build --release -p koma-app` are the same before and after for the three targets. Examples are
  built with dev-dependencies, so `cargo run --release --example` now uses the unified features
  ([performance](../testing/performance.md)).

## Alternatives considered
- **Cargo's `-Z feature-unification`:** rejected; unstable, and it would need `RUSTC_BOOTSTRAP` for every build.
- **cargo-hakari:** the same technique with a generator. Not adopted to avoid another tool while a short list will do;
  worth reconsidering if the list often goes stale.
- **A normal dependency instead of a dev-dependency:** rejected; the program would gain features.
- **`--workspace` builds for mutants:** rejected; every mutant would run or at least check more than its package.
