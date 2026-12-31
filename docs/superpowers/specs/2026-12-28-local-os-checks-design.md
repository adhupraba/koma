# Local Windows and macOS checks: design

- **Date:** 2026-12-28
- **Status:** approved by the owner on 2026-12-28 (Wine and `cargo-zigbuild`, without a virtual machine and without Darling)
- **Related:** [ADR-0069](../../adr/0069-local-windows-and-macos-checks.md), [plan](../plans/2026-12-28-local-os-checks.md),
  [testing strategy](../../testing/strategy.md), [ADR-0054](../../adr/0054-cargo-test-with-fail-fast-for-every-mutant.md),
  [ADR-0061](../../adr/0061-mutants-of-other-systems-left-out.md)

## 1. Why
Of the last 100 CI runs (read 2026-12-28), 20 failed, 10 of them on Windows only. Each costs a push and a wait of up to
half an hour. macOS is off in CI, so nothing checks that code at all. The owner wants these failures found on the Linux
development machine, before a push.

## 2. What was tried (2026-12-28, Ubuntu 26.04, Wine 10.0, Ryzen 7 7840HS)
| Check | Result | Time |
|---|---|---|
| Windows clippy, whole workspace | clean on `main`; on `0dfa188` the same two errors as CI | 58 s cold |
| Windows tests without `koma-render`, with coverage | 2,637 passed, 16 left out | 86 s |
| Windows doc tests | 2 passed | 14 s |
| Windows mutants of two files at `3735538` | the same two missed mutants as CI | 53 s |
| macOS clippy (`aarch64-apple-darwin`), whole workspace | clean; finds a planted error in a `macos.rs` | 33 s |

The finished commands on the same machine (2026-12-28): setup 40 s; `windows` on this change 390 s (2,712 tests, 109 mutants, none
missed); `macos` 20 s. A planted type error, a failing test and an untested function for Windows, and a type error in a `macos.rs`,
were each found at the expected step.

## 3. Commands
All three run on Linux only and say so elsewhere (on Windows and macOS `cargo xtask ci` does the job).

### `cargo xtask cross-setup --accept-microsoft-license`
Prepares `.ffmpeg/cross/` (ignored by git, and shared between worktrees that link `.ffmpeg`):
1. Names every missing program at once, each with how to install it: `wine`, `wineboot`, `clang-cl`, `lld-link`, `llvm-lib`,
   `zig`, `gh`, `rustup`, `cargo-xwin`, `cargo-zigbuild`.
2. Without the flag it prints where Microsoft's licence is and stops: `cargo-xwin` downloads the Windows SDK and C runtime
   without asking. With it, the two Rust targets are added.
3. `xwin/`: `cargo xwin cache xwin` for x86_64, once.
4. `wine/`: a Wine prefix of its own, never the user's `~/.wine`.
5. `ffmpeg/`: the Windows FFmpeg and libass build that CI made, when its stamp differs from `xtask/ffmpeg.toml`.

### `cargo xtask windows [--base <rev>]`
Stops at the first failure: clippy, tests, doc tests, mutants on the diff against `<rev>` (default `HEAD`). The arguments
are those of `cargo xtask ci`. It refuses to start when the setup is missing or FFmpeg is stale.

### `cargo xtask macos`
`cargo-zigbuild clippy` for `aarch64-apple-darwin` with the arguments of the clippy gate. No tests.

## 4. How the Windows run works
- `cargo xwin env` prints the compiler, linker and flags; `xtask` gives them to its child processes with
  `CARGO_BUILD_TARGET=x86_64-pc-windows-msvc`, so plain `cargo` commands build for Windows.
- Wine gets its own prefix, FFmpeg's `bin` in `WINEPATH`, no debug output and no `winedbg`: a crashed test otherwise
  hangs in the debugger (seen 2026-12-28).
- Tests run on one thread. The theme tests of `koma-ui` crash under Wine when they run in parallel (in `windows-core`; five of
  five runs on one thread pass).
- A test binary is stopped after 300 s; for a mutant the limit of cargo-mutants holds.
- Every run says first what it leaves out.

## 5. What is left out
- `koma-render`: its tests need a D3D12 device, which Wine does not open here. clippy still checks the crate.
- Tests that Wine cannot run (no D3D12 device, links to files, names that are not Unicode, watching subfolders). They are
  listed in `xtask/src/cross/gaps.rs`, each with a reason. A row whose test is gone fails the command.
- Mutants of the files those tests cover, because they would be reported as missed.
- Coverage: with tests left out it cannot reach 100 %, so it is not a gate here.
- Installers, and everything that needs a real Windows or a Mac.

CI stays the gate. A pass here makes a pass there likely, not certain; a failure here can be Wine's.

## 6. FFmpeg for Windows
The `gate / windows` job uploads `.ffmpeg/install` as the artefact `ffmpeg-windows-<stamp>` (renamed `ffmpeg-windows-x64-<stamp>` by ADR-0077, 2026-12-31), where the stamp is the SHA-256
of `xtask/ffmpeg.toml`. `cross-setup` takes the newest one whose run came from this repository and not from a fork, because
its DLLs are run on the developer's machine. After a change of the pins, or 90 days after the last run, there is none until
CI has run again.

## 7. Not chosen
A Windows VM (about 80 GB of disk and 8 of 14 GB of memory), the owner's Windows PC and MacBook over SSH (not reachable),
`act` (runs Linux containers), a macOS VM (Apple's licence allows macOS on Apple computers only), Apple's SDK in the
`cargo-zigbuild` container (its licence allows use on Apple computers only) and Darling (needs a root install of an untested
nightly build, for tests that mostly do not depend on the system).
