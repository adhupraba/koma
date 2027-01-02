# xtask

Development automation for Koma, run as `cargo xtask <command>` (alias in `.cargo/config.toml`, with `--locked` so a
`Cargo.lock` that does not match the manifests fails instead of being rewritten). It holds the
gate every commit passes ([testing strategy](../docs/testing/strategy.md), [ADR-0008](../docs/adr/0008-testing-and-coverage.md)).

## Commands
| Command | What it checks |
|---|---|
| `ci [--base <rev>] [--shard <k/n>] [--in-place] [--no-mutants]` | Every gate in order, stopping at the first failure: fmt, clippy, check-exclusions, lint-tokens, check-docs, check-identity, check-features, check-os-files, deny, coverage (100 % lines and regions, unit tests), doc tests, mutants on the diff from the merge base of `<rev>` (default `HEAD`) within 15 minutes; with `--shard`, only that shard of the mutants; `--in-place` runs cargo-mutants in the source tree (CI only, [ADR-0050](../docs/adr/0050-mutation-budget-900-s-and-in-place-ci.md)); `--no-mutants` runs every gate except mutation testing and prints no `[skipped]` line (the arm64 CI gate jobs, [ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md)); it conflicts with `--shard` and `--in-place` |
| `mutants [--base <rev>] [--shard <k/n>] [--in-place]` | The mutation gate of `ci` alone, with the same budget (the second shard in CI); `--in-place` runs cargo-mutants in the source tree |
| `mutants-full [--shard <k/n>]` | Mutation testing of the whole workspace, no time budget (weekly schedule in six shards, [ADR-0067](../docs/adr/0067-weekly-mutation-run-in-six-shards.md), Ubuntu only; files of other systems are left out); with `--shard`, only that shard of the mutants |
| `test-runner <program> [args]` | Runs a test binary with `RUSTC_BOOTSTRAP=1` in the current folder, the mutated module's tests first ([ADR-0056](../docs/adr/0056-mutated-module-tests-first.md)); cargo calls it as the target runner during the mutation gate, not meant to be typed ([ADR-0054](../docs/adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)) |
| `lint-tokens` | No colour (`#rgb`, `rgb(`, `hsv(`, `Colors.x`), length (`px`, `phx`, `pt`, `in`, `mm`, `cm`, `rem`) or duration (`ms`, `s`) literal other than zero in `.slint` files outside `crates/koma-ui/ui/theme/` ([ADR-0007](../docs/adr/0007-centralised-theme-tokens.md)); comments and strings are ignored, `%`, `deg` and plain numbers are allowed |
| `check-docs` | In every Markdown file git lists: relative targets of inline links, images and reference definitions name an existing file or folder, and anchors into Markdown files match a heading as GitHub slugs it; every folder with a `Cargo.toml` (other than the root) has a `README.md`; every ADR is in [the index](../docs/adr/README.md) with the same first status word |
| `check-identity` | The identity in `crates/koma-app/Cargo.toml` (`[package.metadata.packager]`) equals its copies: the Flatpak manifest `id`, desktop file `Name` and `Icon`, metainfo `<id>`, `<name>` and developer `<name>`, `[package.metadata.winresource]` `CompanyName` and `ProductName`, and `authors` (= the publisher); the Flatpak files must exist, named after the identifier ([packaging/flatpak](../packaging/flatpak/README.md)). Validators (`desktop-file-validate`, `appstreamcli`) run in CI, not here |
| `check-features` | Every dependency that `Cargo.lock` lists for [`koma-features`](../crates/koma-features/README.md) is also one of another package, so no entry builds a version of its own ([ADR-0055](../docs/adr/0055-shared-test-build.md)) |
| `check-os-files` | Every `linux.rs`, `macos.rs` and `windows.rs` that git lists is declared as a module directly below the matching `#[cfg(target_os = "…")]`, because the mutation gates of the other systems leave it out ([ADR-0061](../docs/adr/0061-mutants-of-other-systems-left-out.md)) |
| `check-exclusions` | Every row of [coverage-exclusions.md](../docs/testing/coverage-exclusions.md) has a path in backticks, a reason and a date, appears once, and matches a file |
| `ffmpeg build` | Builds FFmpeg 9.1 (LGPL; libavutil, libavcodec, libavformat and libswresample, with dav1d, Vulkan 1.4 headers + VA-API/libdrm on Linux, and zlib on Windows) and the pinned libass stack (libass 0.17.5 with three carried upstream patches and Koma's two patches, FreeType 2.15.0, HarfBuzz 15.2.0 and FriBidi 1.0.18 on Windows/macOS) from the sources pinned in `xtask/ffmpeg.toml` (revision 6) into `.ffmpeg/install`: verifies each patch file's SHA-256 before checking tools, downloading, removing or building anything, checks the tools, downloads and hash-checks the archives, applies the patches with `patch -p1 --forward --batch --fuzz=0`, builds (Linux builds only libass against the system libraries; Windows builds the stack with Meson/MSVC and DirectWrite, and on Windows arm64 uses `clangarm64` pkgconf, LLVM `clang`/`clang-cl`, FFmpeg `--arch=aarch64 --as=clang`, dav1d `CC=clang-cl` and the libass clang-assembly patch; macOS builds FreeType/HarfBuzz/FriBidi with Meson and libass with autotools/Core Text), checks `config.h` (including `CONFIG_SWRESAMPLE`, Linux Vulkan/VA-API/libdrm defines, and libass's OS font provider and `CONFIG_ASM`), `config_components.h` (`CONFIG_OPUS_DECODER` and Linux Vulkan/VA-API hwaccels), libass's link (shared FriBidi and no install-prefix dependencies), the Windows DLLs (`ass-*.dll` and `fribidi-*.dll`) and the libraries' run paths, then writes a stamp; does nothing when the stamp matches the pin file; refuses a workspace path that contains whitespace; on macOS gives the stack libraries and libdav1d `@rpath` install names before the next library links them; after a real build runs `cargo clean -p ffmpeg-sys-next`. `ffmpeg env` prints shell lines (`export` or PowerShell) that set `FFMPEG_DIR` and the run-time library path. `ci`, `mutants` and `mutants-full` refuse (`[FAILED] ffmpeg: ...`) unless the stamp matches the pin file, and give every child process that environment |
| `cross-setup [--accept-microsoft-license]` | On Linux: prepares `.ffmpeg/cross` for the next two commands ([ADR-0069](../docs/adr/0069-local-windows-and-macos-checks.md)). Names missing programs with how to install them, adds the two Rust targets, downloads Microsoft's Windows SDK and C runtime (only with the flag, which accepts their licence), makes a Wine prefix and downloads the x86_64 FFmpeg that CI built for Windows (`ffmpeg-windows-x64-<stamp>`). Finished parts are skipped, so run it again after a change of `xtask/ffmpeg.toml` or an interruption. About 2 GB |
| `windows [--base <rev>]` | On Linux: clippy, tests (under Wine), doc tests and mutants of the diff for `x86_64-pc-windows-msvc`, stopping at the first failure. An early warning, not a gate: [what it leaves out](../docs/testing/strategy.md#checks-for-windows-and-macos-on-linux) |
| `macos` | On Linux: clippy for `aarch64-apple-darwin`, without Apple's SDK and without tests |
| `perf [--save <class>]` | Linux only ([V-26](../docs/verify-register.md)). Runs the `perf` example of `koma-app` in a release build three times (`target/perf/run-<n>.tsv`) and prints, per scene, frames, UI-thread time at p50, p99 and for the worst frame, picture time at p99, missed vsyncs and late frames, then resident memory, each as the median with the worst of the three runs in brackets; a median over its [budget](../docs/testing/performance.md#budgets) is bold. With `--save` the same Markdown goes to `docs/testing/perf/<class>.md` (`<class>` has only `a` to `z`, `0` to `9` and `-`, such as `linux-laptop-amd`). A missed budget does not fail the command; a run that fails, a cut-off sample, other scenes, a hidden window (fewer than 60 frames in a scene) or runs on different GPUs or windows do. It opens a normal window, which needs an untouched desktop for the about 4 minutes that it runs; `DRI_PRIME` picks the GPU |
| `package` | Builds and checks the installable packages for this OS and architecture, stages and bundles Koma's pinned FFmpeg, `dav1d`, `libass` (plus `FreeType`/`HarfBuzz`/`FriBidi` on Windows/macOS) libraries, checks identity, version, `.deb` dependencies and `Architecture`, architecture-matched AppImage/NSIS names, the installed `koma.exe` PE machine and bundled files, signs macOS dylibs inside-out, and runs `--check-runtime` with the build-time library path removed |
| `release-check --tag <tag>` | The tag is `v` plus the workspace version (the error names both) and `HEAD` is an ancestor of `origin/main` (needs a full clone; the release workflow checks out with `fetch-depth: 0`) |
| `sign-windows <path>` | Signs a file with a PFX certificate and verifies it (called by `cargo-packager` through `signCommand`). Uses `KOMA_SIGNTOOL`, `KOMA_WINDOWS_PFX`, `KOMA_WINDOWS_PFX_PASSWORD`, `KOMA_WINDOWS_TIMESTAMP_URL`; none set (or empty) skips with success, some set fails naming the missing ones. Errors never show the signtool command line, which holds the password. Publicly trusted CA code-signing keys have been hardware-bound since 2023-06-01 (CA/Browser Forum Code Signing Baseline Requirements §6.2.7.4.2, effective 2023-06-01, checked 2026-12-06) and cannot be exported as a PFX; provider-specific branches come later ([ADR-0034](../docs/adr/0034-packaging-and-installers.md)) |

## Public API
- `run(args, sys, out) -> ExitCode` — parses and runs a command; 0 = pass, 1 = fail or error, 2 = usage error.
- `cross::{setup, run, env, gaps}` — the checks for other systems on Linux: `setup::{run, ready}`, `run::{windows, macos}`, `env::{parse_exports, wine}` (the output of `cargo xwin env`, and what Wine gets) and `gaps::{GAPS, skip_args, files, stale}` (the tests Wine cannot run, each with a reason).
- `runner::{install, copy, variable, run, COMMAND, FOLDER, WINE}` — copies xtask to `target/xtask/runner` and names it in `CARGO_TARGET_<TRIPLE>_RUNNER` (host triple from `rustc -vV`); `run` is the runner itself; `TEST_ARGS` are the gate's test binary arguments; `ABNORMAL_EXIT`, `reports_failure` and `shows_failure` are the lines it and the gate look for.
- `System` — the boundary to the machine (`run`, `run_here`, `current_exe`, `capture`, `read_to_string`, `write`, `read_bytes`, `create_dir_all`,
  `remove_dir_all`, `copy`, `env_var`, `list_dir`, `modified`, `exists`, `absolute`, `set_child_env`, `parallelism`); `RealSystem` is the real one, a scripted fake lives in the tests. Helpers
  `system::stdout_of`, `system::run_checked` and `system::list_files` hold the decisions about exit status.
- `system::{ChildProcess, supervise, relay, Ended, Exit}` — passing on a child's output and killing it at a given line.
- `tools::{HostOs, HostArch, PinnedTool, Unpack, appimage_runtime, pinned_tools, sha256_hex, tool_cache_dir, seed, install}` — the build tools
  `cargo-packager` would download, placed in its cache from SHA-256-pinned downloads ([ADR-0034](../docs/adr/0034-packaging-and-installers.md)).
  `HostArch::{X64, Arm64}` has `from_name`, `current`, `name`, `deb_arch`, `nsis_arch`; `appimage_runtime(arch)` names the
  `AppImage/runtime-x86_64` or `AppImage/runtime-aarch64` file; `pinned_tools(os, arch)` and `seed(os, arch, sys, out)`
  choose the per-architecture pins (none on macOS; Linux arm64 pins its AppImage tools and runtime, [ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md)).
- `ffmpeg::{build, env, pins, recipe}` — the FFmpeg and libass stack build: pin file parsing and stamp, the pure recipe (commands, checks, tool lists), the ordered runner `build(os, arch, sys, out)`, and `env::{environment, render, ready}` (the environment for FFmpeg and the stamp check the gates use). `pins::Pins::configure_for(os, arch)` adds `[configure].windows_arm64`; `recipe::{windows_pkgconf_path, windows_pkgconf_hint, dav1d_cc}` and the arch-taking `ffmpeg_steps` and `required_tools` hold the Windows arm64 decisions.
- `System::absolute` (a path below the workspace root, with the root's separator), `System::set_child_env` (variables every later child process gets) and `System::parallelism` (the job count for `make` and `ninja`).
- `system::{normalize, absolute_path}` — lexical path normalisation and root-relative paths with the root's separator.
- `package::{run, run_with, runtime_libraries, OUT_DIR, STAGE_DIR, ENTITLEMENTS}` — `run(os, arch, version, sys, out)` and `run_with(os, arch, version, tools, sys, out)` build the packages for the host OS and architecture, bundle the pinned native runtime libraries, and check identity, version, architecture and `--check-runtime`.
- `sign::windows` — signs a file with a PFX certificate and verifies it, or skips when no signing variable is set.
- `release::{check_tag, check}` — the tag matches the workspace version and `HEAD` is on `origin/main`.
- `identity::{AppIdentity, read, problems, check}` — the identity and the check that its copies agree.
- `features::{LOCK, problems, check}` — the check that no entry of `koma-features` was left behind.
- `os_files::{of_other_systems, check}` — the names of files that only one system compiles, and the check of their declarations.
- `exclusions::{parse_table, load, validate, coverage_regex, check}`.
- `docs::{slug, anchors, links, link_problems, missing_readmes, adr_index_problems, check}`, `Link`.
- `tokens::{lint_source, is_theme_file, check}`, `LiteralKind`, `Violation`.
- `gates::{ci(os, .., base, shard, in_place, no_mutants), mutants(os, .., base, shard, in_place), mutants_full(os, .., shard), coverage_args, mutants_args, touches_rust, check_budget, unviable_logs, caught_logs}`, `MUTATION_BUDGET` (900 s, for each shard). `ci` with `no_mutants` runs every gate through doc tests and leaves out only the mutants gate. Every mutation run passes `--output .`, starts without `mutants.out`, and fails when an unviable mutant's log shows a linker failure or no line starting with `error: could not compile` ([ADR-0043](../docs/adr/0043-mutation-gate-checks-unviable-builds.md)), or a caught mutant's log shows no failed test. The diff and full runs are one cargo-mutants invocation with `cargo test`; its arguments end in `-- -- -Zunstable-options --fail-fast` for the test binaries ([ADR-0054](../docs/adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)).
- `perf::{run, SCENES}` — the measurement of the frame times; `perf::sample::{parse, Sample, Window, Scene, Frame, Present}` reads the file of one run, `perf::stats::{percentile, missed, late, summarise, SceneStats, spread, Spread}` does the arithmetic and `perf::report::render` writes the table.
- `cli::{parse, Command, USAGE}` — `ci` and `mutants` take `--base <rev>`, `--shard <k/n>` (counted from 0) and `--in-place`, each at most once, in any order; `ci` also takes `--no-mutants` once in any position, which `mutants` rejects and which conflicts with `--shard` and `--in-place`; `mutants-full` takes `--shard <k/n>` only.

## Invariants
- The gates refuse a stale FFmpeg build: `ci`, `mutants` and `mutants-full` fail with `[FAILED] ffmpeg: ...` unless
  `.ffmpeg/install/koma-ffmpeg.stamp` holds the SHA-256 of the current `xtask/ffmpeg.toml`, and every child process
  they start gets `FFMPEG_DIR` and the run-time library path from `ffmpeg::env::environment`. The build writes the
  stamp last, after the `config.h`, `config_components.h` (`CONFIG_OPUS_DECODER`), libass `config.h`, link, run-path
  and Windows DLL checks pass. `.cargo/config.toml` also sets `FFMPEG_DIR` for plain cargo runs.
- The libass stack shares the FFmpeg pins file, install prefix, stamp and CI cache key. Its five patch files (three
  upstream patches and Koma's `koma-memory-bounds` and `koma-clang-arm64-asm`) are
  checked against the SHA-256s in `xtask/ffmpeg.toml` before any download, removal or build; each applies with
  `patch -p1 --forward --batch --fuzz=0` from its absolute path inside the libass source directory (macOS uses the
  Xcode command line tools' system `/usr/bin/patch`; Windows uses MSYS2 `patch`). On Windows and macOS every libass-stack
  Meson setup (FreeType, HarfBuzz, FriBidi, and libass on Windows) passes `--wrap-mode=nofallback` and the install
  prefix's `--pkg-config-path` in native form; `-Dauto_features=disabled` comes from each library's pinned option list.
  Linux builds only libass against the system libraries; its `libass.so` must link the shared `libfribidi.so.0` and must
  have no dependency inside the install prefix, and no RUNPATH is required. Windows and macOS build FreeType, HarfBuzz,
  FriBidi and libass as shared libraries, with FriBidi dynamically linked (never static);
  macOS fixes each library's install name to `@rpath/<name>` before the next library links it and gives libass
  `LC_RPATH` `@loader_path`.
- On Windows the build runs FFmpeg's `configure` and `make` through the MSYS2 login shell (`KOMA_MSYS2`, default
  `C:\msys64`), and dav1d (meson), the libass stack (meson/MSVC, with DirectWrite) and zlib (CMake, static) with
  the MSVC tools; paths for MSYS2 are converted to `/c/...` form. Meson gets
  `PKG_CONFIG={msys2_root}\ucrt64\bin\pkgconf.exe` on x64 (native UCRT64 `pkgconf`, installed by
  `pacman -S mingw-w64-ucrt-x86_64-pkgconf`) or `{msys2_root}\clangarm64\bin\pkgconf.exe` on arm64 (installed by
  `pacman -S mingw-w64-clang-aarch64-pkgconf`, [ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md)) and
  the native Windows `--pkg-config-path`, because MSYS2's msys-2.0 `pkgconf` splits `PKG_CONFIG_PATH` on `:` and
  cannot read Windows `.pc` paths; the MSYS2 `pkgconf` stays for FFmpeg's MSYS shell. On Windows arm64 the build
  also requires LLVM `clang` and `clang-cl` on `PATH`, and dav1d runs with `CC=clang-cl`, restored to `CC=cl` before
  FFmpeg; Linux arm64 uses the existing Linux recipe unchanged. The checks look for the real Meson/MSVC DLL names
  `ass-9.dll` and `fribidi-0.dll` (by stem, without assuming a `lib` prefix).
- Every decision is in pure, unit-tested code; `main.rs` and `real_system.rs` only pass parameters and are the
  only excluded files.
- Output goes to the `out` writer; write errors to the terminal are ignored. One line per gate:
  `[ok] name (1.2 s)`, `[FAILED] name[: reason]` or `[skipped] name: reason` (ASCII, for Windows consoles).
- A number with a unit directly after a letter, digit, `_` or `-` is part of a Slint identifier (`item-16px`), not a
  literal.
- `check-docs` reads ATX headings (`# …`), inline links and images (link text may wrap; the reported line holds the
  target) and reference definitions (`[name]: path`, not footnotes); targets with a scheme (`https:`, `mailto:`) are
  not fetched. Repeated headings get GitHub's smallest unused `-N` suffix.
- The mutation diff is written with fixed `a/` and `b/` prefixes and unquoted paths, whatever the user's git
  config (`diff.mnemonicPrefix`, `diff.noprefix`, `core.quotePath`), because cargo-mutants reads only that form.
- The test runner is a copy of xtask, so a mutant of xtask cannot replace it, and it sets `RUSTC_BOOTSTRAP` for test
  processes only: in cargo's environment build scripts would see it and dependencies could turn on nightly features. It
  must be Koma's own program: macOS removes `DYLD_LIBRARY_PATH` from system programs, and Windows has no `env`. It
  runs in the folder cargo started it in (the package folder). Cargo splits the runner string at spaces, so the
  workspace path must have none (`ffmpeg build` already refuses one).
- With the gate's arguments the runner starts a test binary twice: the tests of the module of the newest `src/**/*.rs`
  file (cargo-mutants' mutated file), then, if they pass, all others
  ([ADR-0056](../docs/adr/0056-mutated-module-tests-first.md)). Every `tests` module must therefore pass on its own,
  and the other tests without it; otherwise the mutants of that module count as caught whatever they change.
- The runner reads the standard output of a test binary line by line. Code under test must not write a line starting
  with `test result: FAILED.` straight to the process's output, past libtest's capture: the runner would kill the binary
  and report a failure. Tests of the runner therefore write to a buffer. Killing a binary does not end processes it
  started itself.
- `cross-setup` takes the x86_64 Windows FFmpeg only (`ffmpeg-windows-x64-<stamp>`) from an unexpired artefact of a
  CI run whose commit came from this repository, never from a fork: its DLLs run on the developer's machine. The stamp
  in it must match `xtask/ffmpeg.toml`. Local cross checks remain x86_64 Windows (`windows`) and arm64 macOS
  (`macos`); Linux arm64 and Windows arm64 are tested on their native CI runners only
  ([ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md)).
- `windows` uses the Wine prefix `.ffmpeg/cross/wine`, never the user's own. `timeout` stops a test binary of the
  tests step after 300 s; mutants have the limit of cargo-mutants, whose kill would not reach a program behind `timeout`.
  The command refuses to run with `RUSTFLAGS` set, because cargo would take it instead of the flags of cargo-xwin. Wine links
  `Documents` and similar folders of the prefix to those of the user, so no test may write there.
- A row of `cross::gaps::GAPS` whose test is gone fails `windows`. Add a row only for something Wine does not do, never
  for a test that fails on Windows too.
- Untracked `.rs` files fail the mutation gate, because `git diff` cannot see them.
- Without `--in-place`, the mutation gate (and the Windows mutants of `windows`) builds with no debug information, to
  write less to the disk
  ([ADR-0078](../docs/adr/0078-local-mutation-runs-write-less.md)).
- `--in-place` is off by default so local runs mutate a copy rather than tracked files. CI passes it only in its
  throwaway checkout, where cargo-mutants restores each file after its scenario; with in-place mode the shared
  target folder keeps matching the workspace path, so the baseline does not rebuild workspace crates under a
  scratch path. No cargo build or test may follow the mutation gate in the same job after its final invocation.
- `--no-mutants` is accepted by `ci` only, once, in any position; it conflicts with `--shard` and `--in-place` and
  is a usage error with `mutants`. It removes only the mutants gate: FFmpeg readiness and every earlier gate run
  unchanged, and no `[skipped]` line is printed. The arm64 CI gate jobs use it; mutation testing stays x86_64 only.
- The coverage regex uses syntax valid both for the `regex` crate and for LLVM's POSIX-style engine, which
  `llvm-cov` applies to `--ignore-filename-regex` (found 2026-12-03: a `(?:` group silently matched nothing).

## The `revision` rule
Raise `revision` in `xtask/ffmpeg.toml` whenever a change in `xtask/src/ffmpeg/` changes what the build installs. The
rule holds on pull-request branches as well as on `main`, because their CI caches persist: a cache keyed by the old pin
hash restores the old install and the changed recipe never runs. (The rule is stated here, not in the pin file, because
editing that file changes its hash and forces a rebuild.) The pin tests read the revision from the file, so a bump edits
only `xtask/ffmpeg.toml`. The revision is 6 since the Windows arm64 FFmpeg stack and libass patch
([ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md)).

## Platform facts about the FFmpeg build
Learned in CI on 2026-12-09 (runs on GitHub-hosted runners, pull request #14):
- MSYS2's login shell (`bash -l`) runs `/etc/profile`, which resets `PKG_CONFIG_PATH`. The recipe therefore passes it
  to FFmpeg's `configure` as `env PKG_CONFIG_PATH=...` and names `--pkg-config=pkgconf`, because the Windows runner image
  also has Strawberry Perl's broken `pkg-config.bat` on `PATH`.
- A job-wide MSVC environment (`VCINSTALLDIR` and the like set for every step) makes rustc take the first `link.exe`
  on `PATH`; in Git Bash that is Git's coreutils `link`, so Rust builds fail. CI enters the MSVC environment
  (`Enter-VsDevShell`) only inside the FFmpeg build step. Developers run `cargo xtask ffmpeg build` from a Developer
  PowerShell for Visual Studio and do not run the gate from Git Bash with an MSVC environment loaded.
- Current Xcode's `otool` is LLVM-based and rejects `-version`, so the tool check uses `--version`.
- FFmpeg's `configure` evaluates its arguments, so Windows paths in `--extra-cflags` and `--extra-ldflags` use forward
  slashes.
- FFmpeg's MSVC shared build installs its import libraries (`avutil.lib` and the others) into `bin/`, next to the DLLs
  (2026-12-09). The build copies the three it needs to `lib/`, where `ffmpeg-sys-next` looks.
- FFmpeg's `configure` splits the pkg-config `-I` and `-L` flags at whitespace, and `config.mak` holds the prefix
  unquoted, so a workspace path with a space cannot build (reproduced 2026-12-09: `dav1d >= 1.0.0 not found using
  pkg-config`). `ffmpeg build` refuses such a path up front.
- Meson's install step rewrites the id of every installed dylib to its absolute path (`depfixer.py`, `fix_darwin`,
  meson 1.10.1, checked 2026-12-10), so libavcodec would record an absolute path for libdav1d. On macOS the build sets
  `@rpath/libdav1d.<N>.dylib` with `install_name_tool` (on the versioned file, not the `libdav1d.dylib` symlink)
  before FFmpeg is configured, and the link check (`otool -L`) fails when libavcodec references anything outside
  `@rpath/`, `/usr/lib/` and `/System/`. A second check reads `otool -l` and fails when libavcodec has no
  `LC_RPATH` of `@loader_path` (the build passes `-Wl,-rpath,@loader_path`); without it the `@rpath/` names would
  not resolve at run time. Both checks passed on real `otool` output in the macOS gate of pull request #14 (run 48539738749, 2026-12-10).
- `ffmpeg-sys-next` does not rerun its build script when FFmpeg's headers change (`FFMPEG_DIR` stays the same string),
  so a real build runs `cargo clean -p ffmpeg-sys-next` (also for `target/llvm-cov-target`) and CI keys its cargo
  cache on `xtask/ffmpeg.toml`.
- Cold build times on GitHub-hosted runners: Linux x64 4 min 17 s, Windows x64 6 min 56 s, macOS arm64 3 min 46 s.
- Windows arm64 (facts checked 2026-12-31, [design §2](../docs/superpowers/specs/2026-12-31-arm64-ci-packaging-design.md#2-constraints-and-facts-checked-2026-12-31);
  confirmed by the arm64 CI runs on 2026-12-31: gates in run 52979423655, packages in run 52979423584):
  the runner enters Visual
  Studio's Developer Shell with `Enter-VsDevShell -DevCmdArguments "-arch=arm64 -host_arch=arm64"`; the MSYS2 base
  runtime stays x86_64 under emulation and provides the same `make`, `nasm`, `patch`, `diffutils` and `pkgconf`; the
  native pkgconf for Meson is `{msys2_root}\clangarm64\bin\pkgconf.exe` from
  `pacman -S mingw-w64-clang-aarch64-pkgconf`; `clang` and `clang-cl` are required tools; FFmpeg gets
  `--arch=aarch64 --as=clang` from `[configure].windows_arm64`; dav1d builds with `CC=clang-cl` (restored to `CC=cl`
  before FFmpeg); libass's `koma-clang-arm64-asm` patch compiles its aarch64 `.S` files with
  `clang --target=arm64-pc-windows-msvc`. No `gas-preprocessor.pl` is used (GPLv2-or-later). For the coverage gate,
  Windows arm64 needs `RUSTFLAGS='-C linker=rust-lld'`: LLVM's Windows runtime padding-handling defect exposed by
  `link.exe`'s three-byte `.lprfn` gap leaves `.profraw` symbol names empty (LLVM #243922, rust-lang/rust #150123,
  cargo-llvm-cov#436; checked 2026-12-31); `rust-lld` produced readable profiles in run 52979423655. The gate sets it
  only on `gate / windows-arm64` (not `gate / linux-arm64`); for a local `cargo xtask ci` on Windows arm64, set it
  yourself: PowerShell `$env:RUSTFLAGS = '-C linker=rust-lld'`, bash
  `RUSTFLAGS='-C linker=rust-lld' cargo xtask ci`. Package builds
  do not need it. Linux arm64 uses the unchanged Linux recipe. Measured times: warm `gate / linux-arm64` 12m17s and
  `gate / windows-arm64` 12m46s; warm `package / linux-arm64` 2m40s and `package / windows-arm64` 5m46s; the cold
  first arm64 runs were 15m14s, 17m48s (the Windows arm64 gate failed only coverage before the `rust-lld` fix;
  V-138), 7m1s and 16m39s. `V-132`, `V-133`, `V-134`, `V-136`, `V-137` and `V-138` are closed.

## Platform facts about the libass stack (checked 2026-12-20)
- Linux builds only libass (autotools) against the system fontconfig, FreeType, HarfBuzz and FriBidi; CI and
  contributors install `libfontconfig1-dev libfreetype-dev libharfbuzz-dev libfribidi-dev` and `patch`. The recipe
  sets no `$ORIGIN` RUNPATH on libass: its link check requires a `(NEEDED)` entry for `libfribidi.so.0`, rejects
  dependencies into the install prefix and does not require a RUNPATH. libass configure options:
  `--enable-shared --disable-static --enable-fontconfig --disable-coretext --disable-directwrite
  --disable-libunibreak --disable-test --disable-compare --disable-profile --disable-fuzz --enable-asm`.
- Windows builds FreeType, HarfBuzz, FriBidi and libass with native Meson and MSVC, after zlib and before dav1d and
  FFmpeg. Libass Meson options (`[libass].options` in `xtask/ffmpeg.toml`): `-Dauto_features=disabled -Dtest=disabled
  -Dcompare=disabled -Dprofile=disabled -Dfuzz=disabled -Dcheckasm=disabled -Dfontconfig=disabled
  -Ddirectwrite=enabled -Dlibunibreak=disabled -Dasm=enabled`. Each Meson setup also passes `--prefix=<install>
  --buildtype=release --libdir=lib -Ddefault_library=shared --wrap-mode=nofallback --pkg-config-path=<native
  prefix>/lib/pkgconfig` and the library's pinned option list. `build.rs` sets native Meson's
  `PKG_CONFIG=C:\msys64\ucrt64\bin\pkgconf.exe` on x64 (UCRT64 `pkgconf`; `pacman -S mingw-w64-ucrt-x86_64-pkgconf`)
  or `C:\msys64\clangarm64\bin\pkgconf.exe` on arm64 (`pacman -S mingw-w64-clang-aarch64-pkgconf`), while
  MSYS2 `pkgconf` and MSYS-form `PKG_CONFIG_PATH` serve FFmpeg's MSYS shell. V-105 (confirmed 2026-12-21, PR #74
  run 50774081272): UCRT64 `pkgconf` on Windows `.pc` paths and the libass MSVC options. V-132 and V-133 (confirmed
  2026-12-31, CI run 52979423655): the arm64 `clangarm64` `pkgconf` path and toolchain, and the Windows arm64 build.
  On Windows arm64 the `koma-clang-arm64-asm` patch compiles libass's aarch64 `.S` files with
  `clang --target=arm64-pc-windows-msvc` (no `gas-preprocessor.pl`,
  [ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md)).
- macOS builds FreeType, HarfBuzz and FriBidi with Meson and libass with its autotools `./configure`, in that order
  and before dav1d and FFmpeg. Each installed stack dylib gets an `@rpath/<name>` install name with
  `install_name_tool` on the versioned file before the next library links it; libass configure adds
  `LDFLAGS=-Wl,-rpath,@loader_path` (`LC_RPATH @loader_path`), and `run_path_check` checks both `libavcodec.dylib`
  and `libass.dylib`. Libass configure options on macOS: `--enable-shared --disable-static --enable-coretext
  --disable-fontconfig --disable-directwrite --disable-libunibreak --disable-test --disable-compare
  --disable-profile --disable-fuzz --enable-asm` plus `LDFLAGS=-Wl,-rpath,@loader_path`. macOS uses the Xcode
  command line tools' system `/usr/bin/patch` (Homebrew has no `patch` formula; `brew install meson ninja pkgconf`
  stays). No `nasm` is needed on macOS arm64: GNU-syntax libass `.S` assembly uses the compiler and `configure.ac`
  skips the nasm check. **[Verify] V-99**, **[Verify] V-107**: install names/rpath and the system `patch` flags are
  confirmed by the 6b-1a macOS CI job.
- FreeType options: `-Dharfbuzz=disabled -Dpng=disabled -Dbrotli=disabled -Dbzip2=disabled -Dzlib=disabled
  -Dtests=disabled -Dhvf=disabled -Dauto_features=disabled` (libass loads glyphs with `FT_LOAD_NO_BITMAP`, so PNG,
  brotli, bzip2 and zlib fonts are unused). HarfBuzz options: `-Dglib=disabled -Dgobject=disabled -Dcairo=disabled
  -Dchafa=disabled -Dicu=disabled -Dfreetype=disabled -Dpng=disabled -Dzlib=disabled -Dgraphite2=disabled
  -Dtests=disabled -Ddocs=disabled -Dintrospection=disabled -Dutilities=disabled -Dbenchmark=disabled
  -Dsubset=disabled -Draster=disabled -Dvector=disabled -Dgpu=disabled -Dgpu_demo=disabled
  -Dauto_features=disabled`; **[Verify] V-98** until the MSVC and macOS CI jobs build with these options (Windows
  arm64 builds FreeType, HarfBuzz and FriBidi under MSVC ARM64, confirmed 2026-12-31, CI run 52979423655). FriBidi
  options: `-Ddocs=false -Dbin=false -Dtests=false -Dauto_features=disabled` (shared library only).
- libass patches: `xtask/patches/libass/<commit>.patch` carries upstream commits `89cc0f4e45...`, `be773a5a24...`
  and `587bec52029...` until libass 0.17.6; each is upstream `git format-patch` output with only the author's e-mail
  removed from the `From:` header. They are applied in pin order with `patch -p1 --forward --batch --fuzz=0 -i
  <absolute path>` (the patch path is workspace-absolute, MSYS2-form on Windows) in the libass source directory.
  **[Verify] V-107**: the system `patch` on macOS and MSYS2 `patch` on Windows accept these flags.
- Koma's own libass patches are applied after the upstream ones in the same way: `local = "koma-memory-bounds"`
  (`xtask/patches/libass/koma-memory-bounds.patch`,
  [ADR-0068](../docs/adr/0068-koma-patch-bounding-libass-memory.md)) and `local = "koma-clang-arm64-asm"`
  (`xtask/patches/libass/koma-clang-arm64-asm.patch`,
  [ADR-0077](../docs/adr/0077-linux-and-windows-arm64-support.md), which compiles libass's aarch64 `.S` files with
  `clang --target=arm64-pc-windows-msvc` on Windows arm64 MSVC; other platforms keep their current assembly path).
  To change one, apply the upstream patches to a clean copy of the pinned source, edit, write the difference back to
  the file with `diff -ruN a b` and update the pin's hash.
- libass checks: `config.h` is `{SRC}/libass-0.17.5/config.h` on Linux/macOS and `{BUILD}/libass/config.h` on
  Windows; it must define `CONFIG_FONTCONFIG 1` (Linux), `CONFIG_CORETEXT 1` (macOS) or `CONFIG_DIRECTWRITE 1`
  (Windows) and `CONFIG_ASM 1` on all three, and must not enable another OS's provider. Windows `bin` must contain
  `ass-*.dll` and `fribidi-*.dll` (real names `ass-9.dll` and `fribidi-0.dll`). The success banner is
  `[ok] ffmpeg: built FFmpeg 9.1 and the libass stack into .ffmpeg/install`.

## How to test
`cargo test -p xtask`. Mutation testing: `cargo mutants --file 'xtask/src/*.rs'
--exclude xtask/src/main.rs --exclude xtask/src/real_system.rs` (plain `cargo mutants` runs whole suites, without fail-fast; flags `--in-diff`, `--exclude`, `--file`,
`--in-place` checked in cargo-mutants 27.1.0 on 2026-12-03).
