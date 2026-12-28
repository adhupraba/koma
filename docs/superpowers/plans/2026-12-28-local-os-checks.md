# Local Windows and macOS Checks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to
> implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `cargo xtask cross-setup`, `windows` and `macos` find Windows and macOS failures on the Linux development machine.

**Architecture:** A new module `xtask::cross` holds the pure decisions (environment, arguments, gap list) and the ordered runs over the
existing `System` boundary. The gates of `gates.rs` are reused: the same arguments, with the target chosen by the environment.

**Tech Stack:** Rust 1.95; no new crate dependency. Programs used: `cargo-xwin` 0.25.0, `cargo-zigbuild` 0.22.3, Zig 0.14.1, Wine 10.0,
LLVM 21, `gh`.

**Spec:** [design](../specs/2026-12-28-local-os-checks-design.md), [ADR-0069](../../adr/0069-local-windows-and-macos-checks.md)

**Branch:** `feat/local-os-checks` from `main` (`4ee4821`).

## Global Constraints
- 100 % lines and regions, no missed mutants, in every new file; no new row in `coverage-exclusions.md`.
- No `unwrap`, `expect` or `panic!` outside tests. Every process and file goes through `System`.
- The commands and output of `ci`, `mutants` and `mutants-full` do not change.
- No absolute home paths or user names in the repository.
- Commits follow AGENTS.md section 6.

## Review Focus
1. **A fork's artefact:** a run whose `head_repository_id` differs from `repository_id` is never taken (Task 2).
2. **A half-finished setup:** `windows` refuses with the command to run, and a second `cross-setup` finishes the job (Tasks 2, 3).
3. **A value with quotes or spaces in `cargo xwin env`** reaches the child process unchanged (Task 1).
4. **A renamed test in the gap list** fails with its name instead of silently running or hiding a test (Task 3).
5. **The user's own `WINEPREFIX` or `~/.wine`** is never used or changed (Tasks 2, 3).

---

### Task 1: The environment and the gap list
**Files:** create `xtask/src/cross/mod.rs`, `xtask/src/cross/env.rs`, `xtask/src/cross/gaps.rs`; modify `xtask/src/lib.rs`.

**Interfaces, produced:**
- `cross::DIR = ".ffmpeg/cross"`, `cross::WINDOWS_TARGET = "x86_64-pc-windows-msvc"`, `cross::MACOS_TARGET = "aarch64-apple-darwin"`.
- `env::parse_exports(text: &str) -> anyhow::Result<Vec<(String, String)>>` reads the `export NAME=value;` lines of `cargo xwin env`
  (shell quoting: single quotes, `'\''`, double quotes, backslash) and skips `unset` lines and blank lines; anything else is an error naming the line.
- `env::wine(sys: &dyn System) -> Vec<(String, String)>`: `WINEPREFIX` = absolute `.ffmpeg/cross/wine`, `WINEPATH` =
  `Z:` + absolute `.ffmpeg/cross/ffmpeg/bin`, `WINEDEBUG=-all`, `WINEDLLOVERRIDES=winedbg.exe=d`, `RUST_TEST_THREADS=1`.
- `gaps::{Gap { test, file, also, reason }, GAPS, skip_args() -> Vec<String>, files() -> Vec<&'static str>, stale(sys) -> Vec<String>}`.
  `test` is the full path such as `watch::tests::folder_watcher_reports_errors_and_detects_new_file`; `file` declares it; `also` are further files
  whose coverage depends on it. `files()` is sorted without duplicates. `stale` names rows whose `file` cannot be read or has no `fn <name>(`.

- [x] Write failing tests: each quoting form, `unset`, a malformed line; the exact `wine` list; `skip_args` gives `--skip <test>` pairs;
  `stale` for a missing file, a missing function and a good row; one test that `GAPS` has no duplicate test and no empty reason.
- [x] Run `cargo test -p xtask cross`; expect compile errors, then implement; expect a pass.
- [x] Fill `GAPS` with the 16 tests of the trial (below) and commit.

The 16 tests: `koma-library` `folder_watcher_reports_errors_and_detects_new_file`; `koma-sources` `listing_skips_a_name_that_is_not_unicode`,
`list_does_not_follow_links`, `list_with_stat_tells_what_links_lead_to`; `koma-viewer` `discover_follows_a_linked_subs_folder`,
`discover_leaves_out_links_to_folders`; `koma-player` `player_with_video_stages_frames_and_defers_release`,
`staged_subtitles_come_once_and_closing_waits_for_their_thread`, `a_staged_canvas_comes_with_the_take_that_shows_it`,
`upload_buffers_that_are_not_shown_go_back`, `a_canvas_is_staged_when_there_is_a_device`,
`another_size_keeps_the_upload_buffers_that_are_large_enough`, `switching_off_lets_the_upload_buffers_go`,
`without_a_free_upload_buffer_the_canvas_still_shows`, `a_full_staging_ring_still_advances_software_pictures_for_direct_upload`,
`staging_stages_software_frames_rebuilds_on_format_change_and_handles_full_ring`. Files with coverage gaps in the trial besides the declaring ones:
`crates/koma-player/src/frames.rs`, `crates/koma-player/src/subtitles/worker.rs`, `crates/koma-player/src/test_media.rs`.

### Task 2: `cross-setup` and the CI artefact
**Files:** create `xtask/src/cross/setup.rs`; modify `xtask/src/cli.rs`, `xtask/src/lib.rs`, `.github/workflows/ci.yml`.

**Interfaces, produced:** `setup::run(os: HostOs, accept_license: bool, sys, out) -> anyhow::Result<bool>`;
`setup::ready(sys: &dyn System) -> Result<(), String>` (the SDK's `xwin/xwin/DONE`, the prefix's `wine/system.reg`, and
`ffmpeg/koma-ffmpeg.stamp` equal to `stamp(pins)`; the error names `cargo xtask cross-setup --accept-microsoft-license`).
CLI: `cross-setup [--accept-microsoft-license]`.

- [x] Write failing tests: not Linux; several programs missing are named together with their install hints; no flag prints the licence address
  (https://go.microsoft.com/fwlink/?LinkId=2086102, given by cargo-xwin's README: check it) and returns `false` before any download; the exact
  commands of a full run in order; every finished part is skipped on a second run; a fork's run is not taken; no artefact says how to get one;
  a downloaded stamp that differs fails.
- [x] Implement. The artefact: `gh api --paginate` is not needed; ask
  `repos/{owner}/{repo}/actions/artifacts?name=ffmpeg-windows-<stamp>&per_page=100` with a `--jq` filter on `expired`, `head_repository_id` and
  `repository_id` that prints run ids, newest first; then `gh run download <id> --name <name> --dir .ffmpeg/cross/ffmpeg` into a folder removed before.
- [x] CI: after "Build FFmpeg (Windows)", for `matrix.job == 'gate'` on Windows, upload `.ffmpeg/install` as `ffmpeg-windows-<stamp>` with the pinned
  `upload-artifact` action, `include-hidden-files: true`, `overwrite: true`, `if-no-files-found: error`, `retention-days: 90`. The name comes from a step
  that reads `.ffmpeg/install/koma-ffmpeg.stamp`.
- [x] Run `cargo test -p xtask`; expect a pass; commit.

### Task 3: `windows` and `macos`
**Files:** create `xtask/src/cross/run.rs`; modify `xtask/src/gates.rs`, `xtask/src/runner.rs`, `xtask/src/cli.rs`, `xtask/src/lib.rs`.

**Interfaces, produced:** `run::windows(os: HostOs, sys, out, base: &str) -> anyhow::Result<bool>`,
`run::macos(os: HostOs, sys, out) -> anyhow::Result<bool>`. CLI: `windows [--base <rev>]`, `macos`.
Share the clippy and doc-test arguments and `report`, `cargo`, `mutants_on_diff` with `gates.rs` (`pub(crate)`) instead of copying them.

- `windows`: `[FAILED] cross: <reason>` when `setup::ready` or `gaps::stale` objects. Then the environment: `cargo xwin env --target …` captured with
  `XWIN_CACHE_DIR` set and parsed, `FFMPEG_DIR` = absolute `.ffmpeg/cross/ffmpeg`, `CARGO_BUILD_TARGET`, `env::wine`, and the runner
  `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER` = `timeout --kill-after=10 300 wine`.
- Tests: `cargo test --workspace --exclude koma-render --all-targets --locked --no-fail-fast -- <skip_args>`.
- Mutants: the diff, checks and budget of `mutants_on_diff`, for `HostOs::Windows` (so `linux.rs` and `macos.rs` are left out), with the gap files and
  `crates/koma-render/**` excluded and `skip_args` after `TEST_ARGS`. The runner becomes
  `timeout --kill-after=10 300 <xtask copy> test-runner wine`: `timeout` outside, so that the test runner's kill reaches Wine itself.
- `macos`: `env::ready` of the host's FFmpeg (only its headers are used), `FFMPEG_DIR`, then
  `cargo zigbuild clippy --target aarch64-apple-darwin` with the clippy gate's arguments. Check whether `cargo zigbuild clippy` or `cargo-zigbuild clippy`
  is the form that works.

- [x] Write failing tests: the exact command list and child environment of each command; stops at the first failure; not Linux; setup missing; a stale gap; a
  diff without Rust skips the mutants; the existing tests of `gates` and `runner` pass unchanged.
- [x] Implement; `cargo test -p xtask` passes; commit.

Changed while building: `cross-setup` also adds the Rust targets and waits for the Wine prefix, which `wineboot` finishes after it has
returned; the list of what Wine leaves out is one constant; `cargo-zigbuild clippy` is the form that works;
the runner of the mutants has no `timeout`, which would keep a hanging mutant from the kill of cargo-mutants.

### Task 4: Real runs and documents
- [x] Run `cross-setup`, `windows --base origin/main` and `macos` on this machine and record output and times.
- [x] Prove each finds a failure: `windows` on a planted `#[cfg(windows)]` error, a planted failing test and an untested function; `macos` on a planted error in a
  `macos.rs`. Remove the plants.
- [x] Documents: `xtask/README.md` (commands, API, invariants), `docs/testing/strategy.md` (a section "Checks for other systems on Linux"), AGENTS.md section 2 step 4 (run
  both before opening or updating a pull request, on Linux with the setup), ADR index, `docs/progress.md`, and the design's figures if they differ.
- [x] `cargo xtask ci --base origin/main` passes; commit.
