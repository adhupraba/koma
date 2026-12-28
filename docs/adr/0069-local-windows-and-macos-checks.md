# ADR-0069: Local Windows and macOS checks with Wine and cargo-zigbuild

- **Status:** Accepted (2026-12-28)
- **Date:** 2026-12-28
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-28
- **Related:** [design](../superpowers/specs/2026-12-28-local-os-checks-design.md),
  [ADR-0008](0008-testing-and-coverage.md), [ADR-0054](0054-cargo-test-with-fail-fast-for-every-mutant.md),
  [ADR-0061](0061-mutants-of-other-systems-left-out.md), [testing strategy](../testing/strategy.md)

## Context
Half of the failed CI runs of late December 2026 failed on Windows only, and macOS is off in CI. Development happens on
Linux, so each such failure is found after a push and a long wait.

## Decision
- `cargo xtask windows` builds for `x86_64-pc-windows-msvc` with `cargo-xwin` and runs clippy, the tests, the doc tests and the
  mutants of the diff, the tests under Wine.
- `cargo xtask macos` runs clippy for `aarch64-apple-darwin` with `cargo-zigbuild`, without Apple's SDK.
- `cargo xtask cross-setup` prepares both. It downloads Microsoft's SDK only with `--accept-microsoft-license`.
- CI uploads the FFmpeg it builds for Windows, and the setup takes it only from runs of this repository.
- These commands are an early warning and not a gate: `cargo xtask ci` and the required CI checks stay as they are.

## Consequences
- Compile errors, lints, most test failures and most missed mutants of Windows are found before a push. Tried on two broken
  commits of 2026-12-28: the same two clippy errors and the same two missed mutants as in CI.
- Not found: failures of the GPU tests on WARP, of installers, and of what Wine does not do like Windows. The tests Wine
  cannot run are listed with reasons in `xtask/src/cross/gaps.rs`; the list has to be kept.
- macOS code is compiled and linted again, but not tested.
- A developer needs Wine, LLVM, Zig and about 3 GB of disk, besides the build output for each target.
- Microsoft's SDK, Wine and the other tools are used for development only and never shipped.

## Alternatives considered
See [section 7 of the design](../superpowers/specs/2026-12-28-local-os-checks-design.md#7-not-chosen).
