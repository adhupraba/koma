# ADR-0077: Linux and Windows arm64 builds, tests and packages

- **Status:** Accepted (2026-12-31)
- **Date:** 2026-12-31
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-31 (tests and packaging on every pull
  request and release; no mutation testing on arm64); implementation details decided by Claude under the
  owner's delegation
- **Related:** [design](../superpowers/specs/2026-12-31-arm64-ci-packaging-design.md),
  [plan](../superpowers/plans/2026-12-31-arm64-ci-packaging.md),
  [ADR-0008](0008-testing-and-coverage.md),
  [ADR-0030](0030-supply-chain-and-release-engineering.md),
  [ADR-0034](0034-packaging-and-installers.md),
  [ADR-0047](0047-pr-branch-workflow.md),
  [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md),
  [ADR-0069](0069-local-windows-and-macos-checks.md),
  [testing strategy](../testing/strategy.md), [platforms](../platforms.md)

## Context

Koma builds, tests and packages natively on Linux x86_64 and Windows x86_64; macOS is off in pull-request CI
since 2026-12-23 and still builds on `macos-latest` (Apple Silicon) for tags. Linux arm64 and Windows arm64 are
listed as best-effort platforms (design §3), and `[Verify]` V-46 records that hosted arm64 runners exist. Nothing
runs on them yet.

The owner decided on 2026-12-31 that arm64 gets tests and packaging on every pull request and release, with
mutation testing skipped on arm64, as a dedicated ADR plus FFmpeg, packaging and CI change.

The work is not only a matrix addition:

- Every pinned packaging tool is x86_64 (`xtask/src/tools.rs`), `cargo-packager` expects architecture-specific
  tool names and output names, and `xtask/src/package.rs` validates packages only loosely by suffix.
- The Windows FFmpeg recipe assumes the x64 toolchain: `-arch=x64 -host_arch=x64` in Visual Studio's Developer
  Shell, UCRT64 `pkgconf.exe`, and `MSYSTEM_CARCH=x86_64` in the emulated MSYS2 shell. FFmpeg 9.1 and dav1d 1.5.5
  ask for `gas-preprocessor.pl` + `armasm64.exe` for aarch64 assembly under MSVC; `gas-preprocessor.pl` is
  GPLv2-or-later, which Koma's licence policy excludes. libass 0.17.5 cannot assemble its aarch64 `.S` files with
  `cl.exe`.
- `cargo xtask ci` always runs the mutation gate, while an arm64 gate job must skip it.
- Before this change, the committed `.github/rulesets/main-protection.json` listed macOS checks while the live
  ruleset required seven checks (`gate`, `mutants` and `package` on Linux and Windows, plus `flatpak`).
- Microsoft `link.exe` on Windows ARM64 pads `.lprfn` sections so profraw symbol names are empty and the coverage
  gate fails (LLVM #243922, rust#150123, cargo-llvm-cov#436, checked 2026-12-31); the first `gate / windows-arm64`
  run reproduced it.

## Decision

1. **Native arm64 runners on every pull request and release.**
   - Gate jobs: `ubuntu-24.04-arm` for Linux arm64 and `windows-11-arm` for Windows arm64.
   - Package and release jobs: `ubuntu-22.04-arm` (the oldest supported Ubuntu LTS, like Linux x86_64 packages)
     and `windows-11-arm`.
   - The arm64 gate runs every gate except mutation testing through `cargo xtask ci --no-mutants`. There are no
     `mutants / …-arm64` jobs. x86_64 keeps both mutation shards unchanged (`gate` runs `--shard 0/2`, `mutants`
     runs `--shard 1/2`).
   - macOS stays off in pull-request CI and packaging; the tag release keeps `macos-latest` (`macos`, Apple
     Silicon).
2. **Architecture-qualified names.**
   - Matrix labels and check names become `linux-x64`, `linux-arm64`, `windows-x64`, `windows-arm64` (macOS
     stays `macos`). The required checks are `gate / linux-x64`, `gate / linux-arm64`, `gate / windows-x64`,
     `gate / windows-arm64`, `mutants / linux-x64`, `mutants / windows-x64`, `package / linux-x64`,
     `package / linux-arm64`, `package / windows-x64`, `package / windows-arm64` and `flatpak` (11 checks).
   - The workflow matrix has no `arch` field: steps recognise arm64 by the `-arm64` label suffix
     (`endsWith(matrix.label, '-arm64')` selects `--no-mutants`, `!endsWith(matrix.label, '-arm64')` gates the
     cargo-mutants install and the mutation-log upload).
   - Package artefacts become `koma-<label>` (for example `koma-linux-arm64`). Mutation logs are
     `mutants-logs-<label>-<job>` on x86_64 only. The Windows FFmpeg artifact is
     `ffmpeg-windows-x64-<stamp>` or `ffmpeg-windows-arm64-<stamp>`; `cargo xtask cross-setup` keeps downloading
     the x86_64 one for Wine.
   - `.github/rulesets/main-protection.json` is reconciled with the live ruleset: the stale macOS contexts are
     removed and the 11 checks above are listed. The live ruleset (id 28830149) was updated on 2026-12-31
     through the GitHub API to the same 11 checks and verified active with no bypass actors.
3. **`cargo xtask ci --no-mutants`.** An explicit flag skips only the mutation gate; it conflicts with `--shard`
   and `--in-place`. No `[skipped]` line is printed. `cargo xtask mutants` is unchanged.
4. **Host architecture in `xtask`.** A `HostArch` (`X64`, `Arm64`) value is resolved once in the command
   dispatch and passed explicitly to the pure functions of packaging and the FFmpeg build. `HostOs` stays
   OS-only. Packaging pins arm64 AppImage tools and runtime with SHA-256 hashes (checked 2026-12-31); `deb`
   `arm64`, AppImage `aarch64` and NSIS `arm64` names and the `.deb` `Architecture` field are validated, and the
   installed `koma.exe` must be the expected PE machine (`0x8664` x64, `0xAA64` arm64).
5. **Windows arm64 FFmpeg stack.**
   - Visual Studio is entered as arm64 (`-arch=arm64 -host_arch=arm64`) when `RUNNER_ARCH` is `ARM64`; x86_64
     keeps `-arch=x64 -host_arch=x64`.
   - MSYS2 is the same `C:\msys64` installation (its base runtime is x86_64 under emulation on the arm64 image).
     Meson's native `pkgconf` is `clangarm64\bin\pkgconf.exe` from `mingw-w64-clang-aarch64-pkgconf` on arm64,
     and `ucrt64\bin\pkgconf.exe` from `mingw-w64-ucrt-x86_64-pkgconf` on x64. The package and hint are chosen by
     architecture; `make`, `nasm`, `patch` and `diffutils` stay the MSYS2 packages.
   - FFmpeg receives `--arch=aarch64 --as=clang` (LLVM `clang` is installed on the runner image, Apache-2.0 with
     LLVM exception). dav1d's Meson setup gets `CC=clang-cl` on Windows arm64. libass carries a Koma patch
     (`koma-clang-arm64-asm`) that compiles its aarch64 `.S` files with `clang --target=arm64-pc-windows-msvc`.
     No GPL `gas-preprocessor.pl` is used.
   - `xtask/ffmpeg.toml` gains a `configure.windows_arm64` list and raises `revision` to `6`.
   - Linux arm64 uses the existing native recipe with no source changes.
   - **Fallback:** if a clang-assembly path fails on the arm64 runner, assembly is disabled for that library
     only (`--disable-asm` for FFmpeg, `-Denable_asm=false` for dav1d, `-Dasm=disabled` for libass) with the
     affected checks relaxed, and the loss is recorded here and in the verify register. The whole-stack build
     must not depend on `gas-preprocessor.pl`. No fallback was needed: the clang-assembly stack built on the
     first arm64 run (2026-12-31, runs 52975979597 and 52979423655).
6. **Windows arm64 packaging.** `cargo-packager` 0.11.8 emits an x86 NSIS stub/installer containing the arm64
   payload (`koma_<version>_arm64-setup.exe`), which Windows 11 on Arm runs under x86 emulation; Tauri's NSIS
   3.09 zip and plugins are x86-only and the pinned packager supports no native arm64 NSIS template. The pinned
   `WINDOWS_TOOLS` stay unchanged. `cargo xtask package` checks the arm64 filename and PE machine and runs the
   existing silent-install and `--check-runtime` checks.
7. **Windows signing.** Release discovery searches `%ProgramFiles(x86)%\Windows Kits\10\bin\<version>\<arch>\signtool.exe`
   (newest installed version first): on `windows-11-arm` (`RUNNER_ARCH=ARM64`) it prefers `arm64\signtool.exe` and
   falls back to `x64\signtool.exe`; on x64 it looks for `x64\signtool.exe` only and fails naming the architectures
   it looked for when none exists. `xtask/src/sign.rs` still receives `KOMA_SIGNTOOL` and does not change.
8. **Flatpak stays x86_64 only.** The Flatpak manifest pins an x86_64 Skia archive (`only-arches: [x86_64]`) and
   the Flatpak job runs on x86_64. An aarch64 Skia asset exists upstream, but arm64 Flatpak needs a separate
   manifest pin, builder setup and verification; it is out of scope and needs a new ADR.
9. **Support tier and coverage.** Windows arm64 and Linux arm64 stay **best effort**: built, tested (100 %
   unit coverage, doc tests, GPU software tests) and packaged in CI on every pull request and release, with no
   mutation testing and no owner-hardware testing (owner has no Windows-on-ARM machine and no arm64 Linux
   machine). No hardware-decode, HDR, audio or performance guarantee is made on arm64. Local cross checks
   (`cargo xtask windows`, `cargo xtask macos`) remain x86_64 Windows and arm64 macOS only.
   SBOM, checksums and attestations cover all package artefacts and installers through the existing `koma-*` glob
   (the four pull-request package jobs, macOS release builds and `koma-flatpak`); the SBOM is still produced on
   x86_64 only (V-48).
10. **Windows arm64 coverage linker.** The Windows arm64 gate step sets `RUSTFLAGS=-C linker=rust-lld`;
    Microsoft `link.exe` on Windows ARM64 pads three bytes between `.lprfn$A` and `.lprfn$M`, leaving empty
    profraw symbol names (`malformed instrumentation profile data: symbol name is empty`; LLVM issue #243922,
    rust#150123, cargo-llvm-cov#436, checked 2026-12-31). `rust-lld` links readable profiles; x86_64 and Linux
    arm64 keep the default linker, and package jobs do not set it (no coverage). Confirmed by `gate / windows-arm64`
    in run 52979423655 (2026-12-31, 12m46s); V-138 is closed.
11. **Documentation and records.** Update `docs/platforms.md`, `docs/testing/hardware-matrix.md`,
    `docs/testing/strategy.md`, `docs/requirements/owner-requirements.md`, the design doc, `xtask/README.md`,
    `CONTRIBUTING.md`, `AGENTS.md` §1.5, `docs/progress.md`, `docs/roadmap.md`, `docs/release/signing.md`, the
    `xtask/ffmpeg.toml`/patch notes, the FFI ABI comments in `koma-subs` and `koma-ffmpeg`, and the verify
    register. Add rows V-132 to V-138 for the arm64 facts that only a real runner can confirm (V-132, V-133,
    V-134, V-136, V-137 and V-138 closed 2026-12-31; V-135 remains open for signing).

## Consequences

- Every pull request and release produces working Linux arm64 (`.deb`, AppImage) and Windows arm64 (NSIS)
  packages next to the x86_64 ones, with the same review, ruleset and attestation trail.
- CI adds two gate jobs (without cargo-mutants) and two package jobs per push, and releases build two more
  packages; cache entries and artefacts are separated by `runner.arch` and the label. Arm64 gate and package
  times on the final green run (52979423655, 52979423584, 2026-12-31): gates 12m17s (`linux-arm64`) and 12m46s
  (`windows-arm64`); packages 2m40s and 5m46s; cold first runs 15m14s, 17m48s (Windows arm64 gate, failed only
  coverage before the `rust-lld` fix), 7m1s and 16m39s (V-132, V-136, V-138 closed).
- The Windows arm64 build depends on LLVM's `clang`/`clang-cl` in the Visual Studio Developer Shell in addition
  to MSVC. The x86_64 build path is unchanged.
- The Windows arm64 gate uses `rust-lld` so coverage profiles have readable symbol names (V-138, closed
  2026-12-31); x86_64 and release packages keep the default linker.
- Arm64-only code is not mutation-tested by decision; there is no arm64-specific production Rust code today
  (only `cfg(target_arch)` type aliases in FFI and build-script paths), which the arm64 gates compile and test.
- Required-check names change, so all open pull requests and the live ruleset must move together during the
  implementing pull request (live ruleset updated 2026-12-31, id 28830149).
- The Windows arm64 installer is an x86 (32-bit) NSIS executable wrapping an arm64 application; a native arm64
  installer waits for `cargo-packager`/Tauri NSIS tooling with arm64 stubs and plugins.
- Flatpak remains x86_64-only; Linux arm64 users have the `.deb` and AppImage.

## Alternatives considered

- **Keep `linux`/`windows` labels and add `linux-arm64`/`windows-arm64`:** fewer ruleset changes initially, but
  `linux` and `windows` would silently mean x86_64 in checks, logs and artefacts; renaming now avoids permanent
  ambiguity and costs one live ruleset update either way.
- **Separate `ci-arm64` command instead of `--no-mutants`:** duplicates the gate list and drifts from `ci`.
- **`gas-preprocessor.pl` (upstream FFmpeg/dav1d MSVC arm64 path):** it is GPLv2-or-later; Koma's policy admits
  no GPL code. LLVM's clang assembler gives the same result under a permissive licence.
- **Disable all arm64 assembly on Windows from the start:** simplest, but gives up NEON assembly for FFmpeg,
  dav1d and libass (noticeably slower software decoding) for no reason while LLVM is on the runner. Kept only
  as a per-library fallback.
- **Native arm64 NSIS installer:** impossible with the pinned cargo-packager 0.11.8 and Tauri's NSIS 3.09/3.13
  archives (x86-only stubs and plugins); revisit when the tooling ships arm64 targets.
- **Cross-compile from x86_64 runners:** packaging (`cargo-packager` target detection and NSIS silent-install
  validation) and GPU/software tests need native execution; native arm64 runners are free for public
  repositories.
- **Arm64 Flatpak in this change:** an additional manifest arch pin, builder setup and job, unrelated to the
  owner's packaging scope here; x86_64 Flatpak remains required.
- **Arm64 mutation testing:** owner decision; the 900 s budget and runner runtime make it unsuitable for now.
