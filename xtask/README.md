# xtask

Development automation for Koma, run as `cargo xtask <command>` (alias in `.cargo/config.toml`, with `--locked` so a
`Cargo.lock` that does not match the manifests fails instead of being rewritten). It holds the
gate every commit passes ([testing strategy](../docs/testing/strategy.md), [ADR-0008](../docs/adr/0008-testing-and-coverage.md)).

## Commands
| Command | What it checks |
|---|---|
| `ci [--base <rev>] [--shard <k/n>] [--in-place]` | Every gate in order, stopping at the first failure: fmt, clippy, check-exclusions, lint-tokens, check-docs, check-identity, deny, coverage (100 % lines and regions, unit tests), doc tests, mutants on the diff from the merge base of `<rev>` (default `HEAD`) within 15 minutes; with `--shard`, only that shard of the mutants; `--in-place` runs cargo-mutants in the source tree (CI only, [ADR-0050](../docs/adr/0050-mutation-budget-900-s-and-in-place-ci.md)) |
| `mutants [--base <rev>] [--shard <k/n>] [--in-place]` | The mutation gate of `ci` alone, with the same budget (the second shard in CI); `--in-place` runs cargo-mutants in the source tree |
| `mutants-full` | Mutation testing of the whole workspace, no time budget (weekly schedule) |
| `lint-tokens` | No colour (`#rgb`, `rgb(`, `hsv(`, `Colors.x`), length (`px`, `phx`, `pt`, `in`, `mm`, `cm`, `rem`) or duration (`ms`, `s`) literal other than zero in `.slint` files outside `crates/koma-ui/ui/theme/` ([ADR-0007](../docs/adr/0007-centralised-theme-tokens.md)); comments and strings are ignored, `%`, `deg` and plain numbers are allowed |
| `check-docs` | In every Markdown file git lists: relative targets of inline links, images and reference definitions name an existing file or folder, and anchors into Markdown files match a heading as GitHub slugs it; every folder with a `Cargo.toml` (other than the root) has a `README.md`; every ADR is in [the index](../docs/adr/README.md) with the same first status word |
| `check-identity` | The identity in `crates/koma-app/Cargo.toml` (`[package.metadata.packager]`) equals its copies: the Flatpak manifest `id`, desktop file `Name` and `Icon`, metainfo `<id>`, `<name>` and developer `<name>`, `[package.metadata.winresource]` `CompanyName` and `ProductName`, and `authors` (= the publisher); the Flatpak files must exist, named after the identifier ([packaging/flatpak](../packaging/flatpak/README.md)). Validators (`desktop-file-validate`, `appstreamcli`) run in CI, not here |
| `check-exclusions` | Every row of [coverage-exclusions.md](../docs/testing/coverage-exclusions.md) has a path in backticks, a reason and a date, appears once, and matches a file |
| `ffmpeg build` | Builds FFmpeg 9.1 (LGPL; libavutil, libavcodec, libavformat and libswresample, with dav1d, Vulkan 1.4 headers + VA-API/libdrm on Linux, and zlib on Windows) from the sources pinned in `xtask/ffmpeg.toml` into `.ffmpeg/install`: checks the tools, downloads and hash-checks the archives, builds, checks `config.h` (including `CONFIG_SWRESAMPLE` and Linux Vulkan/VA-API/libdrm defines), `config_components.h` (`CONFIG_OPUS_DECODER` and Linux Vulkan/VA-API hwaccels) and the library's run path, then writes a stamp; does nothing when the stamp matches the pin file; refuses a workspace path that contains whitespace; on macOS gives libdav1d an `@rpath` install name; after a real build runs `cargo clean -p ffmpeg-sys-next`. `ffmpeg env` prints shell lines (`export` or PowerShell) that set `FFMPEG_DIR` and the run-time library path. `ci`, `mutants` and `mutants-full` refuse (`[FAILED] ffmpeg: ...`) unless the stamp matches the pin file, and give every child process that environment |
| `package` | Builds and checks the installable packages for this OS |
| `release-check --tag <tag>` | The tag is `v` plus the workspace version (the error names both) and `HEAD` is an ancestor of `origin/main` (needs a full clone; the release workflow checks out with `fetch-depth: 0`) |
| `sign-windows <path>` | Signs a file with a PFX certificate and verifies it (called by `cargo-packager` through `signCommand`). Uses `KOMA_SIGNTOOL`, `KOMA_WINDOWS_PFX`, `KOMA_WINDOWS_PFX_PASSWORD`, `KOMA_WINDOWS_TIMESTAMP_URL`; none set (or empty) skips with success, some set fails naming the missing ones. Errors never show the signtool command line, which holds the password. Publicly trusted CA code-signing keys have been hardware-bound since 2023-06-01 (CA/Browser Forum Code Signing Baseline Requirements §6.2.7.4.2, effective 2023-06-01, checked 2026-12-06) and cannot be exported as a PFX; provider-specific branches come later ([ADR-0034](../docs/adr/0034-packaging-and-installers.md)) |

## Public API
- `run(args, sys, out) -> ExitCode` — parses and runs a command; 0 = pass, 1 = fail or error, 2 = usage error.
- `System` — the boundary to the machine (`run`, `capture`, `read_to_string`, `write`, `read_bytes`, `create_dir_all`,
  `remove_dir_all`, `copy`, `env_var`, `list_dir`, `exists`, `absolute`, `set_child_env`, `parallelism`); `RealSystem` is the real one, a scripted fake lives in the tests. Helpers
  `system::stdout_of`, `system::run_checked` and `system::list_files` hold the decisions about exit status.
- `tools::{HostOs, PinnedTool, Unpack, APPIMAGE_RUNTIME, pinned_tools, sha256_hex, tool_cache_dir, seed, install}` — the build tools
  `cargo-packager` would download, placed in its cache from SHA-256-pinned downloads ([ADR-0034](../docs/adr/0034-packaging-and-installers.md)).
- `ffmpeg::{build, env, pins, recipe}` — the FFmpeg build: pin file parsing and stamp, the pure recipe (commands, checks, tool lists), the ordered runner `build`, and `env::{environment, render, ready}` (the environment for FFmpeg and the stamp check the gates use).
- `System::absolute` (a path below the workspace root, with the root's separator), `System::set_child_env` (variables every later child process gets) and `System::parallelism` (the job count for `make` and `ninja`).
- `system::{normalize, absolute_path}` — lexical path normalisation and root-relative paths with the root's separator.
- `package::{run, run_with, OUT_DIR, ENTITLEMENTS}` — builds the packages for the host OS and checks them against the identity and version.
- `sign::windows` — signs a file with a PFX certificate and verifies it, or skips when no signing variable is set.
- `release::{check_tag, check}` — the tag matches the workspace version and `HEAD` is on `origin/main`.
- `identity::{AppIdentity, read, problems, check}` — the identity and the check that its copies agree.
- `exclusions::{parse_table, load, validate, coverage_regex, check}`.
- `docs::{slug, anchors, links, link_problems, missing_readmes, adr_index_problems, check}`, `Link`.
- `tokens::{lint_source, is_theme_file, check}`, `LiteralKind`, `Violation`.
- `gates::{ci(os, .., base, shard, in_place), mutants(os, .., base, shard, in_place), mutants_full(os, ..), coverage_args, mutants_args, touches_rust, check_budget, unviable_logs}`, `MUTATION_BUDGET` (900 s, for each shard). Every mutation run passes `--output .`, starts without `mutants.out`, and fails when no line of an unviable mutant's log starts with `error: could not compile` ([ADR-0043](../docs/adr/0043-mutation-gate-checks-unviable-builds.md)).
- `cli::{parse, Command, USAGE}` — `ci` and `mutants` take `--base <rev>`, `--shard <k/n>` (counted from 0) and `--in-place`, each at most once, in any order.

## Invariants
- The gates refuse a stale FFmpeg build: `ci`, `mutants` and `mutants-full` fail with `[FAILED] ffmpeg: ...` unless
  `.ffmpeg/install/koma-ffmpeg.stamp` holds the SHA-256 of the current `xtask/ffmpeg.toml`, and every child process
  they start gets `FFMPEG_DIR` and the run-time library path from `ffmpeg::env::environment`. The build writes the
  stamp last, after the `config.h`, `config_components.h` (`CONFIG_OPUS_DECODER`) and run-path checks pass. `.cargo/config.toml` also sets `FFMPEG_DIR` for plain cargo runs.
- On Windows the build runs FFmpeg's `configure` and `make` through the MSYS2 login shell (`KOMA_MSYS2`, default
  `C:\msys64`), and dav1d (meson) and zlib (CMake, static) with the MSVC tools; paths for MSYS2 are converted to
  `/c/...` form.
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
- Untracked `.rs` files fail the mutation gate, because `git diff` cannot see them.
- `--in-place` is off by default so local runs mutate a copy rather than tracked files. CI passes it only in its
  throwaway checkout, where cargo-mutants restores each file after its scenario; with in-place mode the shared
  target folder keeps matching the workspace path, so the baseline does not rebuild workspace crates under a
  scratch path. No cargo build or test may follow the mutation gate in the same job.
- The coverage regex uses syntax valid both for the `regex` crate and for LLVM's POSIX-style engine, which
  `llvm-cov` applies to `--ignore-filename-regex` (found 2026-12-03: a `(?:` group silently matched nothing).

## The `revision` rule
Raise `revision` in `xtask/ffmpeg.toml` whenever a change in `xtask/src/ffmpeg/` changes what the build installs. The
rule holds on pull-request branches as well as on `main`, because their CI caches persist: a cache keyed by the old pin
hash restores the old install and the changed recipe never runs. (The rule is stated here, not in the pin file, because
editing that file changes its hash and forces a rebuild.) The pin tests read the revision from the file, so a bump edits
only `xtask/ffmpeg.toml`.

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

## How to test
`cargo test -p xtask`. Mutation testing: `cargo mutants --file 'xtask/src/*.rs' --exclude xtask/src/main.rs
--exclude xtask/src/real_system.rs` (flags `--in-diff`, `--exclude`, `--file`, `--in-place` checked in
cargo-mutants 27.1.0 on 2026-12-03).
