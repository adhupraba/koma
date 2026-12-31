# Linux and Windows arm64 CI and packaging design

**Status:** Implemented in pull request #188, 2026-12-31; arm64 gates and packages are green (run 52979423655, 52979423584).

**Decision record:** [ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md)

**Plan:** [2026-12-31-arm64-ci-packaging.md](../plans/2026-12-31-arm64-ci-packaging.md)

## 1. Intent

The owner asked on 2026-12-31 for Linux arm64 and Windows arm64 tests and packaging on every pull request and
release, with mutation testing skipped on arm64, delivered in one ADR plus FFmpeg, packaging and CI change. Today
only x86_64 Linux and Windows run in CI and package. The change must keep the x86_64 paths and macOS status
unchanged, keep the 100 % functional coverage and mutation gates on x86_64, and preserve the strict licence and
supply-chain rules.

The arm64 platforms remain best-effort: CI proves compilation, unit and GPU software tests, packaging and the
runtime self-check; no owner hardware exists for arm64, so hardware decode, HDR, audio devices and performance are
not validated.

## 2. Constraints and facts (checked 2026-12-31)

| Subject | Fact | Source |
|---|---|---|
| GitHub runners | `ubuntu-24.04-arm`, `ubuntu-22.04-arm` and `windows-11-arm` exist for public repositories with 4 CPU / 16 GB RAM / 14 GB disk; `runner.arch` and `RUNNER_ARCH` are `ARM64`; standard runners are free for public repositories | actions/runner-images and GitHub docs, checked 2026-12-31 |
| Linux apt packages | all packages installed by `ci.yml` and `prepare-packaging` exist on Ubuntu 22.04 jammy and 24.04 noble arm64 (`libfreetype6-dev` is only needed on jammy; CI uses `libfreetype-dev`) | packages.ubuntu.com arm64 and ports indexes, checked 2026-12-31 |
| Linux tools | `cargo-llvm-cov 0.8.7` and `cargo-deny 0.19.4` have arm64 Linux assets in `taiki-e/install-action` v2.91.2; `cargo-mutants 27.1.0` has no arm64 asset and is not installed on arm64 | release pages and install-action manifest, checked 2026-12-31 |
| Skia | `skia-binaries 0.157.0` publishes `aarch64-unknown-linux-gnu` and `aarch64-pc-windows-msvc` archives; Slint 1.19.1 selects them by target triple and features | release assets and `skia-bindings` build support, checked 2026-12-31 |
| Windows runner | image 20261213.244.1: VS Enterprise 2026 with native ARM64 MSVC tools, LLVM 22.1.8 (`clang`, `clang-cl`), MSYS2 at `C:\msys64` (base runtime x86_64 under emulation), Python 3.13 arm64, pip, CMake, NSIS 3.10, Windows SDK 10.0.22621/26100 | `Windows11-VS2026-Arm64-Readme.md`, checked 2026-12-31 |
| MSYS2 arm64 pkgconf | `mingw-w64-clang-aarch64-pkgconf` provides native `clangarm64\bin\pkgconf.exe`; `mingw-w64-ucrt-x86_64-pkgconf` is x86_64; MSYS2 base `make`, `nasm`, `patch`, `diffutils`, `pkgconf` are x86_64 packages running under emulation; no `ucrt-aarch64-*` package exists | packages.msys2.org, checked 2026-12-31 |
| FFmpeg MSVC arm64 | FFmpeg 9.1 `configure` defaults aarch64 MSVC assembly to `armasm64.exe` via `gas-preprocessor.pl`; `--as=clang` replaces the assembler; without `--arch=aarch64`, MSYS2's `MSYSTEM_CARCH=x86_64` picks x86_64 | FFmpeg 9.1 `configure`, checked 2026-12-31 |
| dav1d MSVC arm64 | dav1d 1.5.5 uses `gas-preprocessor.pl` only for MSVC-like compilers other than `clang-cl`; with `clang-cl` it compiles `.S` through the compiler | dav1d 1.5.5 `meson.build` and `src/meson.build`, checked 2026-12-31 |
| libass MSVC arm64 | libass 0.17.5 has aarch64 `.S` files that `cl.exe` cannot assemble; a small Meson patch compiles them with `clang --target=arm64-pc-windows-msvc` (same approach as vcpkg's port); all five files assemble to ARM64 COFF with clang 21 locally and with the patch applied | libass 0.17.5 `meson.build`, vcpkg `arm64-windows-asm.patch`, checked 2026-12-31 |
| gas-preprocessor | `FFmpeg/gas-preprocessor` `gas-preprocessor.pl` is GPLv2-or-later; not used | script header, checked 2026-12-31 |
| Python wheels | `ninja 1.13.2` has a `win_arm64` wheel; `meson 1.10.1` is a pure Python wheel | PyPI JSON, checked 2026-12-31 |
| AppImage arm64 assets | `AppRun-aarch64` sha256 `072f17c0895a85c490282fe5395c5007e5fc75da727e553b3b8fb680feb11578`; `linuxdeploy-aarch64.AppImage` `b12b5cc57bd0921e1f98d73f58aa364503bc1a27f54b7a69fd2870bce7fa2f55`; dated `linuxdeploy-plugin-appimage-aarch64.AppImage` (tag `1-alpha-20250213-1`) `83c292149274965a865dcd44c135cfca8ba28c6b7de3eb628d4b8b5f248af17c`; `runtime-aarch64` (tag `20251108`) `00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444`; all HTTP 200, ELF 64-bit ARM aarch64 | downloaded and hashed 2026-12-31 |
| cargo-packager 0.11.8 | detects the host triple (`rustc --print cfg`); arm64 outputs `koma_<v>_arm64.deb`, `koma_<v>_aarch64.AppImage`, `koma_<v>_arm64-setup.exe`; AppImage expects `AppRun-aarch64`, `linuxdeploy-aarch64.AppImage`, fixed destination `linuxdeploy-plugin-appimage.AppImage`, and uses `LDAI_RUNTIME_FILE`; NSIS maps `aarch64` to `arm64` but uses the x86-only NSIS 3.09 stubs and `Plugins/x86-unicode` | crate source, checked 2026-12-31 |
| NSIS | Tauri `nsis-3.09.zip` and `nsis-3.13.zip` contain x86 stubs/plugins only; NSIS 3.12 has only preliminary ARM64 support for its own installer; the runner's NSIS 3.10 is separate and unused | NSIS changelog, Tauri archives, runner readme, checked 2026-12-31 |
| SignTool | Windows SDK ships `arm64\signtool.exe` and `x64\signtool.exe`; prefer arm64 on the arm64 runner with x64 fallback | Microsoft docs and runner SDK layout, checked 2026-12-31 |
| Flatpak | manifest pins x86_64 Skia only; `flatpak.yml` runs on x86_64; an aarch64 Skia asset exists upstream | manifest and release assets, checked 2026-12-31 |

## 3. Approaches

- **A. Native arm64 runners with architecture-qualified names, `--no-mutants`, clang-assembled Windows arm64
  FFmpeg stack (chosen).** Keeps x86_64 untouched, matches the owner's "tests and packages on every PR/release"
  scope, avoids GPL tooling, and validates the actual Windows arm64 binaries and installers.
- **B. Keep old `linux`/`windows` labels and add `linux-arm64`/`windows-arm64`.** Faster initial ruleset update
  but leaves `linux` and `windows` meaning x86_64 in checks and artefacts; rejected.
- **C. Use `gas-preprocessor.pl` for Windows arm64 assembly.** Upstream FFmpeg/dav1d path, but the script is
  GPLv2-or-later; rejected by licence policy.
- **D. Disable all aarch64 assembly on Windows from the start.** Simplest build but loses NEON assembly for
  FFmpeg, dav1d and libass; kept only as per-library fallback if clang assembly fails on the runner.
- **E. Cross-compile from x86_64 runners.** No native execution of package validation and GPU tests; rejected.
- **F. Include arm64 Flatpak.** Needs a separate manifest Skia pin, arm64 builder setup and job; out of scope.

## 4. Design

### 4.1 Workflows and names

- `ci.yml`: gate matrix adds `ubuntu-24.04-arm` (`linux-arm64`) and `windows-11-arm` (`windows-arm64`);
  existing entries are labelled `linux-x64` and `windows-x64`. `mutants` jobs stay x86_64 only. The matrix has no
  `arch` field: arm64 is recognised by the `-arm64` label suffix — `!endsWith(matrix.label, '-arm64')` gates the
  cargo-mutants install and the mutation-log upload, while `endsWith(matrix.label, '-arm64')` sets `NO_MUTANTS`
  and selects `cargo xtask ci --no-mutants`.
  Windows steps choose pkgconf package and VS DevShell architecture from `RUNNER_ARCH`. The `cargo xtask` step on
  `gate / windows-arm64` sets `RUSTFLAGS=-C linker=rust-lld`, because Microsoft `link.exe` on ARM64 pads `.lprfn`
  sections and leaves `.profraw` symbol names empty (LLVM #243922, rust#150123, cargo-llvm-cov#436, checked
  2026-12-31); x86_64 and Linux arm64 keep the default linker, and package jobs do not set it (V-138). The FFmpeg
  cache keys already include `runner.arch`; the Windows FFmpeg artifact becomes `ffmpeg-${matrix.label}-${stamp}`.
- `package.yml`: matrix has `linux-x64` (`ubuntu-22.04`), `windows-x64` (`windows-latest`), `linux-arm64`
  (`ubuntu-22.04-arm`), `windows-arm64` (`windows-11-arm`); artifact `koma-${matrix.label}`. macOS stays
  commented out.
- `prepare-packaging/action.yml`: same architecture-aware Windows tools and DevShell as `ci.yml`; the FFmpeg
  cache key already includes `runner.arch`.
- `release.yml`: matrix adds `linux-arm64` and `windows-arm64` next to `linux-x64`, `windows-x64`, `macos`;
  steps switch from `matrix.label == '...'` to `runner.os == '...'`; Windows signtool discovery searches
  `%ProgramFiles(x86)%\Windows Kits\10\bin\<version>\<arch>\signtool.exe`, preferring `arm64\signtool.exe` on
  `RUNNER_ARCH=ARM64` with `x64\signtool.exe` fallback (and `x64` only on x64); publish's `koma-*` download
  collects all five package artifacts plus `koma-flatpak`.
- `cross-setup` (`xtask/src/cross/setup.rs`) downloads `ffmpeg-windows-x64-<stamp>`; its error message names
  `gate / windows-x64`.
- `.github/rulesets/main-protection.json` lists the 11 checks (four gate, two mutants x86_64 only, four package,
  flatpak); stale macOS rows removed. The live ruleset (id 28830149) was updated via `gh api --method PUT` on
  2026-12-31 to these 11 checks and verified by API (active, no bypass actors).

### 4.2 CLI and host architecture

- `Command::Ci` gains `no_mutants: bool`; `--no-mutants` is parsed for `ci` only, once, and rejected with
  `--shard` or `--in-place`, and by `mutants`. `gates::ci` builds its gate list without the mutants entry when
  set; `prepare()` and all earlier gates run unchanged.
- `HostArch { X64, Arm64 }` in `xtask::tools`, from `std::env::consts::ARCH` (`x86_64`/`aarch64`) once in
  `lib.rs` dispatch; pure helpers: `name()` (`x86_64`/`aarch64`), `deb_arch()` (`amd64`/`arm64`),
  `nsis_arch()` (`x64`/`arm64`), `appimage_runtime(arch)` (`AppImage/runtime-x86_64`/`runtime-aarch64`).
- `pinned_tools(os, arch)`: Linux x64 and arm64 slices, Windows common slice, macOS empty. `seed(os, arch, ...)`.
- `package::run/run_with` take `HostArch`; Linux uses the arch runtime, finds `.deb`/`.AppImage` by expected
  suffix, checks `dpkg-deb --field Architecture`; Windows finds `_{version}_{nsis_arch}-setup.exe`, checks the
  installed `koma.exe` PE machine (`0x8664`/`0xAA64`) with PowerShell, then runs the existing checks. macOS keeps
  its Apple-Silicon-only path.

### 4.3 FFmpeg stack

- `Pins` gains `configure_windows_arm64` from `[configure].windows_arm64`; `configure_for(os, arch)` appends it
  on Windows arm64.
- `[configure] windows_arm64 = ["--arch=aarch64", "--as=clang"]`; `[libass] patches` gains
  `{ local = "koma-clang-arm64-asm", sha256 = ... }`; `revision = 6`.
- `ffmpeg::build(os, arch, sys, out)`: Windows arm64 selects native pkgconf `clangarm64\bin\pkgconf.exe`,
  requires `clang` and `clang-cl`, sets `CC=clang-cl` around dav1d's steps, then restores `CC=cl` before FFmpeg.
  `ffmpeg_steps` takes `arch` for the configure options. Linux and macOS paths are unchanged.
- The libass patch adds `asm_is_clang` for Windows MSVC non-`clang-cl` aarch64 and compiles each arm64 `.S` with
  `clang --target=arm64-pc-windows-msvc`; all other platforms keep their current assembly path.
- `required_tools(os, arch)` adds `clang` and `clang-cl` for Windows arm64; `windows_pkgconf_path/hint` replace
  the UCRT64 constants.
- If a clang path fails on the runner, the ADR fallback disables assembly for that library only and records it.

### 4.4 Tests and verification

- `xtask` unit tests cover: CLI parsing of `--no-mutants` and its conflicts; `gates::ci` omitting mutants and
  keeping all other gates/FFmpeg readiness; `HostArch` parsing and names; arm64 pinned tool tables and seed
  commands; arm64 Linux/Windows package validation and wrong-arch/mismatch failures; pins parse/configure;
  Windows arm64 FFmpeg recipe steps, pkgconf path/hint, tool lists, dav1d CC env and build order; cross-setup
  artifact name.
- Local gates on Linux x86_64 (`cargo xtask ci --base origin/main`), `cargo xtask windows --base origin/main`
  and `cargo xtask macos` prove x86_64 and code structure before pushing. Remote PR jobs prove arm64 on
  `ubuntu-24.04-arm`, `ubuntu-22.04-arm` and `windows-11-arm`; a release dry run (`workflow_dispatch`) proves the
  five-job release matrix and publish path. A dry run attempted on `feat/arm64-support` (run 52982560062,
  2026-12-31) had its five `package / …` jobs rejected at 14:33:26–28 by the `release` environment protection
  rule, which allows only `main` and `v*` ("Branch feat/arm64-support is not allowed to deploy to release due to
  environment protection rules"), so no package or publish job ran; the `flatpak / flatpak` job (no `release`
  environment) ran to success, `check` and `publish` were skipped and the whole run failed. The package/publish
  dry run remains to be run on `main` after merge.
- Verify register gains V-132 (Windows arm64 runner toolchain), V-133 (Windows arm64 FFmpeg/dav1d/libass/stub
  stack and FFI ABI), V-134 (Windows arm64 NSIS install and PE machines), V-135 (Windows arm64 signing), V-136
  (Linux arm64 packages/tools), V-137 (arm64 libass/FFmpeg callback and `VaList` ABI) and V-138 (Windows arm64
  gate uses `rust-lld` for readable coverage profiles); V-43, V-44, V-46, V-47, V-52 and V-121 mention their arm64
  scope.

## 5. Open items

The arm64 CI runs on 2026-12-31 confirmed the Windows arm64 DevShell arguments, `clang` assembly paths, native
pkgconf with MSVC, the `rust-lld` coverage linker workaround (V-138), NSIS silent install under emulation, and the
Linux arm64 packages (V-132, V-133, V-134, V-136, V-137, V-138 closed; no assembly fallback was needed). Warm
times were 12m17s and 12m46s for the gates and 2m40s and 5m46s for the packages; cold first runs were 15m14s,
17m48s (Windows arm64 gate failed only coverage before the fix), 7m1s and 16m39s. Still open: arm64 signing with
a certificate (V-135, no certificate secret) and the release dry run (V-46) on `main` after merge, since the
`release` environment blocks feature branches.
