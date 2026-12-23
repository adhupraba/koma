# ADR-0061: Mutants of code for other systems are left out

- **Status:** Accepted
- **Date:** 2026-12-23
- **Proposed by:** Claude · **Approval:** Claude, with the project owner's delegation, 2026-12-23
- **Refines:** [ADR-0008](0008-testing-and-coverage.md)
- **Related:** [ADR-0019](0019-workspace-and-crate-boundaries.md), [testing strategy](../testing/strategy.md)

## Context
`koma-platform` has whole modules that only one system compiles. cargo-mutants does not understand conditional
compilation such as `#[cfg(target_os = "linux")]` and reports the mutants of other systems' functions as missed
([its documentation](https://mutants.rs/limitations.html), read 2026-12-23). The gate would therefore fail on Windows for
every change to a Linux module. Until now both variants in `koma-platform` stood in one function, which does not work for a module whose
dependencies exist on one system only.

## Decision
- A source file that only one system compiles is named `linux.rs`, `macos.rs` or `windows.rs`.
- The mutation gate and the weekly full run leave out the files with the names of the other two systems. On its own
  system each file is mutated as before.
- `cargo xtask check-os-files`, part of `cargo xtask ci`, fails when a file with one of these names is not declared as
  a module directly below the matching `#[cfg(target_os = "…")]`.
- Coverage needs no rule: it measures only what is compiled (ADR-0008).

## Consequences
- Each file must be tested on its own system in CI. The gate on pull requests does that for `linux.rs` and
  `windows.rs`, but only for what a change touches.
- The weekly full run (`cargo xtask mutants-full` in `scheduled.yml`) runs on Ubuntu only, so `windows.rs` and
  `macos.rs` get no full run: a mutant that a later change to other code or tests lets through is not found there.
- While macOS is off in CI, a `macos.rs` is mutated nowhere. The catch-up run that turning macOS on again needs
  ([progress](../progress.md#in-flight)) must include every `macos.rs`.
- A file with one of these names must not hold code that other systems compile too: its mutants would be tested on one
  system only. `check-os-files` finds a declaration without the `cfg`; it does not follow `#[path]`. One correct declaration of a file is enough for it, and it skips files at the repository root.

## Alternatives considered
- **Compile the module for tests on every system:** the Windows build would need a D-Bus library for tests of code that
  never runs there.
- **`#[mutants::skip]`:** skips the mutants on every system, also where they can be tested.
- **The coverage exclusions table:** excludes a file everywhere, and only logic-free files may be in it.
