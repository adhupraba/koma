# Linux and Windows arm64 CI and Packaging Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for
> tracking.

**Goal:** Run tests and packaging for Linux arm64 and Windows arm64 on every pull request and release, skipping
mutation testing on arm64, with the same gates, signing, artefacts and review trail as x86_64.

**Architecture:** Native GitHub arm64 runners (`ubuntu-24.04-arm`, `ubuntu-22.04-arm`, `windows-11-arm`) with
architecture-qualified labels and 11 required checks. `cargo xtask ci --no-mutants` skips only mutation testing.
`xtask` gains a `HostArch`, architecture-aware tool pins and package checks, and an architecture-aware Windows
FFmpeg stack that assembles aarch64 assembly with LLVM `clang`/`clang-cl` (no GPL `gas-preprocessor.pl`).
`xtask/ffmpeg.toml` gains `configure.windows_arm64`, a libass clang-assembly patch and revision 6.

**Tech Stack:** Rust 1.95; no new crate dependency; GitHub Actions; cargo-packager 0.11.8; FFmpeg 9.1, dav1d 1.5.5,
libass 0.17.5, FreeType/HarfBuzz/FriBidi; LLVM 22.1.8 on the Windows arm64 runner; MSYS2 `clangarm64` pkgconf.

**Spec:** [design](../specs/2026-12-31-arm64-ci-packaging-design.md),
[ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md)

**Branch:** `feat/arm64-support` from `main` (`7554266`).

## Global Constraints

- 100 % lines and regions, no missed mutants, in every changed `xtask` file; no new row in
  `coverage-exclusions.md`; no `unwrap`, `expect` or `panic!` outside tests.
- Every decision is pure and unit-tested; `System` is the only process/file boundary in `xtask`.
- No GPL/AGPL tooling: `gas-preprocessor.pl` is not used. No new crate dependency.
- x86_64 CI, release and local cross checks keep their behaviour, except for the architecture-qualified labels
  and artefact names.
- No personal data, home paths or AI session links in the repository.
- Commits follow AGENTS.md §6 (Conventional Commits, subject ≤ 50 characters, at most five short bullets).

## Review Focus

1. **Ruleset and checks:** the 11 required contexts exactly match the workflow `name:` expressions and every
   arm64 gate/package job is required; no arm64 mutants context exists; stale macOS rows are gone from the
   committed JSON. The live ruleset is updated and verified by API during the PR.
2. **`--no-mutants`:** only the mutants gate is skipped; FFmpeg readiness, every earlier gate and failure
   propagation are unchanged; conflicting options are usage errors.
3. **Architecture validation:** wrong-arch `.deb`/AppImage/NSIS names, `.deb Architecture` and PE machine are
   rejected, not just accepted by suffix.
4. **Windows arm64 assembly:** no fallback to `gas-preprocessor.pl`; dav1d `CC=clang-cl` is scoped to dav1d and
   restored; the libass patch only changes the Windows MSVC non-`clang-cl` aarch64 branch; x64 builds are
   byte-for-byte unchanged in flags.
5. **Artifact names:** `cross-setup` still downloads `ffmpeg-windows-x64-<stamp>`; `koma-*` release download
   includes all five package artefacts; mutation logs are uploaded on x86_64 only.

---

### Task 1: ADR, design, plan and verify rows
**Files:** create `docs/adr/0077-linux-and-windows-arm64-support.md`,
`docs/superpowers/specs/2026-12-31-arm64-ci-packaging-design.md`,
`docs/superpowers/plans/2026-12-31-arm64-ci-packaging.md`; modify `docs/adr/README.md`,
`docs/verify-register.md`.

- [x] Write ADR-0077 with context, decisions, consequences, alternatives and open `[Verify]` rows.
- [x] Write the design record and this plan.
- [x] Add the ADR row to the index with matching status; add V-132 to V-137 and cross-reference arm64 scope in
  V-43, V-44, V-46, V-47, V-52 and V-121.
- [x] `cargo xtask check-docs` passes; commit `docs(adr): add arm64 support decision`.

### Task 2: `cargo xtask ci --no-mutants`
**Files:** modify `xtask/src/cli.rs`, `xtask/src/lib.rs`, `xtask/src/gates.rs`; tests in those modules.

- [x] Write failing tests: `ci --no-mutants` parses in any position; duplicate is a usage error; rejected by
  `mutants`, and together with `--shard` and `--in-place`; `gates::ci` with `no_mutants` runs every gate through
  doc tests with no mutant command/runner/removal, still refuses a stale FFmpeg stamp, and stops at a failing
  gate; `run` dispatches `ci --no-mutants`.
- [x] Implement `Command::Ci { .., no_mutants }`, `DiffOptions`, `gates::ci(..., no_mutants)`, dispatch.
- [x] `cargo test -p xtask` passes; commit `feat(xtask): add no-mutants ci option`.

### Task 3: Host architecture, arm64 tool pins and package validation
**Files:** modify `xtask/src/tools.rs`, `xtask/src/package.rs`, `xtask/src/lib.rs`.

**Interfaces produced:** `HostArch::{X64, Arm64}` with `from_name`, `current`, `name`, `deb_arch`, `nsis_arch`;
`tools::appimage_runtime(arch)`, `tools::pinned_tools(os, arch)`, `tools::seed(os, arch, sys, out)`;
`package::{run, run_with}(os, arch, ..)`; `Command::Package` resolves both OS and architecture.

- [x] Write failing tests: `HostArch` parse/unknown/current/names; arm64 pinned tools table (URLs, SHA-256 of the
  four arm64 AppImage assets, no `continuous`, executable bit seeding); Linux arm64 package flow uses
  `runtime-aarch64` and expects `koma_0.1.0_arm64.deb`, `koma_0.1.0_aarch64.AppImage`, checks
  `Architecture: arm64`; wrong arch names fail; Windows arm64 expects `koma_0.1.0_arm64-setup.exe` and PE machine
  `AA64`; x64 expects `8664`.
- [x] Implement `HostArch`; pin arm64 AppImage tools/runtime (`AppRun-aarch64`, `linuxdeploy-aarch64.AppImage`,
  dated `linuxdeploy-plugin-appimage-aarch64.AppImage` to `AppImage/linuxdeploy-plugin-appimage.AppImage`,
  `runtime-aarch64`); select runtime by arch; validate `.deb`/AppImage/NSIS names, `.deb Architecture` and PE
  machine via PowerShell; update existing tests/fixtures.
- [x] `cargo test -p xtask` passes; commit `feat(xtask): add host arch and arm64 tools`.

### Task 4: Windows arm64 FFmpeg stack and pin revision 6
**Files:** create `xtask/patches/libass/koma-clang-arm64-asm.patch`; modify `xtask/ffmpeg.toml`,
`xtask/src/ffmpeg/{recipe.rs,build.rs,pins.rs}`, `xtask/src/lib.rs`; tests in those modules.

**Interfaces produced:** `Pins::configure_for(os, arch)`, `configure_windows_arm64`;
`recipe::{windows_pkgconf_path, windows_pkgconf_hint, dav1d_cc}`; `recipe::{ffmpeg_steps, required_tools}` take
`HostArch`; `ffmpeg::build(os, arch, sys, out)`.

- [x] Write failing tests: pins parse/`configure_for` with `windows_arm64`; FFmpeg Windows arm64 configure
  contains `--arch=aarch64 --as=clang` while x64 does not; `windows_pkgconf_path`/`hint` for both arches;
  `required_tools(Windows, Arm64)` includes `clang` and `clang-cl`; `dav1d_cc` only Windows arm64; build on
  Windows arm64 sets `PKG_CONFIG` to `clangarm64\bin\pkgconf.exe`, checks that pkgconf, sets `CC=clang-cl` around
  dav1d and restores `CC=cl` before FFmpeg; x64 command list unchanged.
- [x] Implement recipe/build/pins changes; add the libass patch from the verified vcpkg approach with Koma's
  comment style and SHA-256; add `[configure] windows_arm64 = ["--arch=aarch64", "--as=clang"]`; add the patch
  to `[libass] patches` as `local = "koma-clang-arm64-asm"`; raise `revision` to `6`.
- [x] `cargo test -p xtask` passes; rebuild the local Linux FFmpeg (`cargo xtask ffmpeg build`, revision 6);
  commit `feat(ffmpeg): build arm64 windows stack`.

### Task 5: CI, package jobs and cross-setup
**Files:** modify `.github/workflows/ci.yml`, `.github/workflows/package.yml`,
`.github/actions/prepare-packaging/action.yml`, `xtask/src/cross/setup.rs` (and its tests).

- [x] `ci.yml`: architecture-qualified labels, with arm64 chosen by the `-arm64` label suffix (no `arch` field:
  `!endsWith(matrix.label, '-arm64')` for the cargo-mutants install and mutation-log upload,
  `endsWith(matrix.label, '-arm64')` for `NO_MUTANTS` / `--no-mutants`); arm64 gate jobs (`ubuntu-24.04-arm`,
  `windows-11-arm`); split `taiki-e/install-action` so cargo-mutants is installed on x64 only; Windows pkgconf
  package and VS DevShell architecture selected from `RUNNER_ARCH`; `--no-mutants` on arm64;
  `ffmpeg-${matrix.label}-${stamp}` artifact; mutation logs only on x64.
- [x] `package.yml`: four entries (`linux-x64`, `windows-x64`, `linux-arm64`, `windows-arm64`), `koma-${label}`.
- [x] `prepare-packaging/action.yml`: architecture-aware Windows tools and VS DevShell.
- [x] `cross/setup.rs`: `ffmpeg-windows-x64-{wanted}`, updated `NO_BUILD` message and tests.
- [x] `cargo test -p xtask` passes; commit `feat(ci): add arm64 gate and package jobs`.

### Task 6: Release workflow
**Files:** modify `.github/workflows/release.yml`.

- [x] Add `linux-arm64` (`ubuntu-22.04-arm`) and `windows-arm64` (`windows-11-arm`); rename labels to
  `linux-x64`, `windows-x64`; switch signing/package/notary conditions to `runner.os`; prefer
  `arm64\signtool.exe` on `RUNNER_ARCH=ARM64` with x64 fallback and a clear error when missing; keep publish
  `koma-*` download covering all artefacts.
- [x] Commit `feat(release): publish arm64 installers`.

### Task 7: Required checks and live ruleset
**Files:** modify `.github/rulesets/main-protection.json`.

- [x] Replace required contexts with the 11 checks (x64 and arm64 gates and packages, x64 mutants, flatpak;
  remove stale macOS rows).
- [x] Commit `ci(ruleset): require arm64 checks`.
- [x] Push the branch, wait for the new check names to appear, apply the live ruleset
  (`gh api --method PUT repos/adhupraba/koma/rulesets/28830149 --input .github/rulesets/main-protection.json`),
  verify with `gh api`, and record the date/id in `docs/progress.md`: live updated 2026-12-31 (id 28830149),
  verified active with no bypass actors and 11 required contexts.

### Task 8: Documentation, arm64 CI evidence and pull request
**Files:** modify `docs/platforms.md`, `docs/testing/hardware-matrix.md`, `docs/testing/strategy.md`,
`docs/requirements/owner-requirements.md`, `docs/superpowers/specs/2026-12-01-koma-design.md`,
`docs/release/signing.md`, `xtask/README.md`, `CONTRIBUTING.md`, `AGENTS.md`, `docs/roadmap.md`,
`docs/progress.md`, `docs/verify-register.md`, `crates/koma-subs/src/ffi/library.rs`,
`crates/koma-ffmpeg/src/ffi/log.rs`, `packaging/flatpak/README.md`.

- [x] Update platform tier wording (best effort: CI-tested and packaged, no mutants, no owner hardware), hardware
  matrix, testing strategy gates/layers, owner requirements, design doc note, signing runbook, xtask README
  (command, API, invariants, platform facts, revision 6), CONTRIBUTING/AGENTS check counts (11 checks, macOS off,
  arm64 no mutants), roadmap/progress, FFI ABI comments and Flatpak scope note (confirmed run references added
  2026-12-31).
- [x] Push the branch; iterate until `gate / linux-arm64` (12m17s), `gate / windows-arm64` (12m46s),
  `package / linux-arm64` (2m40s) and `package / windows-arm64` (5m46s) are green (runs 52979423655 and
  52979423584, 2026-12-31; the first arm64 run 52975979597/52975979768 failed `gate / windows-arm64` only on
  coverage, fixed by `rust-lld` in `d6857b4`; no assembly fallback was needed). All 11 checks were green on
  `723708d` (runs 52979423655, 52979423584 and 52979422942); `0b1e620`'s run was cancelled when `47149fc` was
  pushed (only the x64 mutants and package jobs completed).
- [x] Run a release `workflow_dispatch` dry run: attempted on `feat/arm64-support` (run 52982560062,
  2026-12-31), where the five `package / …` jobs failed at 14:33:26–28 with "Branch feat/arm64-support is not
  allowed to deploy to release due to environment protection rules": the `release` environment protection rule
  rejected them, so no package or publish job ran; the `flatpak / flatpak` job (no `release` environment) ran to
  success, `check` and `publish` were skipped and the whole run failed. The post-merge dry run on `main` `b242234`
  (run 52988220822, 2026-12-31) first had `package / macos` cancelled for GitHub hosted runner capacity; after
  approval and rerun, all five package jobs including macOS, Flatpak and publish passed, and the dry-run artifacts
  were kept as `release-dist`. V-46 is closed; V-135 stays open (no certificate exercised).
- [x] Update verify register closed rows/rows with run IDs, dates and timings; finalize `docs/progress.md` with
  measured arm64 results and the ruleset update: V-132, V-133, V-134, V-136, V-137 and V-138 closed 2026-12-31;
  V-43, V-44, V-46, V-47, V-52, V-121 and V-135 updated; results and live ruleset recorded in `docs/progress.md`.
- [x] Run local gates: `cargo xtask ci --base origin/main` (fmt 1.2s, clippy 5.6s, deny 2.4s, coverage 123.4s at
  100.00% lines/regions, doc tests 8.3s, 66 mutants: 58 caught, 8 unviable, 0 missed, 81.7s),
  `cargo xtask windows --base origin/main` (clippy 25.4s, tests 144.9s, doc tests 4.4s, 66 mutants: 58 caught,
  8 unviable, 0 missed, 140.2s) and `cargo xtask macos` (clippy 6.4s) all passed on 2026-12-31.
- [x] Open the PR with the gate summary (including arm64 jobs), request/post the independent whole-branch review
  comment (ADR-0036), address findings, confirm all 11 required checks green, squash-merge, sync `main`, clean
  scratch and send the owner notification: PR #188 is merged; independent review and squash-merge done.
