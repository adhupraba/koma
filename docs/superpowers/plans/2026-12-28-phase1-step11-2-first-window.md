# Phase 1 Step 11, Pull Request 2: First Window Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to
> implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put Koma's first real window between start-up and shutdown in `koma-app`, with a shared `wgpu` device, splash screen, desktop settings, database recovery sheet, second-launch window activation, orderly staged shutdown, and the crash-hook fix for caught shutdown panics.

**Architecture:** Every policy decision lives in pure, 100%-covered library modules (`koma-app::crash`, `koma-app::notifier`, `koma-app::lifecycle`, `koma-platform::activate`, `koma-platform::alert`, `koma-ui::restore`). Logic-free OS, Wayland, GPU, and Slint/winit wiring lives in dedicated coverage-excluded shims (`crates/koma-platform/src/activate/wayland_shim.rs`, `crates/koma-app/src/gpu.rs`, `crates/koma-app/src/window.rs`).

**Tech Stack:** Rust 1.95, edition 2024; Slint `~1.19.1` (`skia-wgpu`, `winit`, `unstable-wgpu-30`, `unstable-winit-030`); `wgpu` `=30.0.2`; `zbus` `5.19.1` (`async-io`); `raw-window-handle` `0.6.2`, `wayland-client` `0.31.15`, `wayland-protocols` `0.32.13` (Linux only, all already in `Cargo.lock`).

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 3, 4.5, 4.6, 5, 6, 7 and 8, [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0061](../../adr/0061-mutants-of-other-systems-left-out.md)

**Branch:** `feat/app-first-window` from `main` (`0dd0675`).

## Global Constraints
- `koma-app` keeps `#![forbid(unsafe_code)]`. `koma-platform` moves from `#![forbid(unsafe_code)]` to `#![deny(unsafe_code)]` per ADR-0019, allowing `unsafe` only in `src/activate/wayland_shim.rs` with `// SAFETY:` comments, and keeps `#![forbid(unsafe_code)]` in every other module.
- No `unwrap`, `expect`, `panic!`, `println!` or `eprintln!` outside tests. Errors are `thiserror` in libraries, `anyhow` only in `koma-app`.
- No titles, paths, activation tokens, URIs, or operating system error text in logs, reports, or error messages.
- `koma --version`, `--check-runtime` and `--help` touch no folder, lock, log, bus, or GPU.
- New screens and states (the database recovery sheet) go into the UI spec and mock-up first.
- All `.slint` text comes from `Strings` (Fluent `.ftl` keys); all lengths, colours and durations come from `ui/theme/`.
- Tests for each new module live in `<module>/tests.rs` declared with `#[cfg(test)] mod tests;` so `cargo llvm-cov` excludes test helpers from the 100% region gate.
- OS-specific files named `linux.rs`, `windows.rs` or `macos.rs` are declared directly below `#[cfg(target_os = "...")]` (`check-os-files`, ADR-0061).
- Mutant budget: at most 250 mutants in the diff (`cargo mutants --list --in-diff`). Check after Task 6; split into 2a/2b if over budget.
- No live desktop GPU window run without desktop notification and manual approval from the project owner.
- Commits follow AGENTS.md section 6 (subject ≤ 50 chars, ≤ 5 bullets ≤ 72 chars).

## Review Focus
1. **Caught panics in shutdown:** a panic inside `Shutdown::run_through` on the main thread must be recorded as `error-*.txt` (`ended Koma: no`) without writing `unseen`, while uncaught main-thread panics still write `crash-*.txt`.
2. **Second launch privacy and isolation:** a second launch hands over an absolute resolved file path and activation token over `org.freedesktop.Application` without rotating logs, modifying the session marker, or opening databases.
3. **Database recovery flow:** `open_databases` runs off the UI thread while the splash/window is open; quitting while the question is open (window close, Esc, scrim click, or close button) answers `Answer::Quit` and changes nothing; `check_files` runs off the UI thread after the first frame.
4. **Single rendering notifier:** first-frame (`PageBridge.drawn`) and `RenderingTeardown` (`Stage::Pictures`) share one `Notifier` coordinator so future video and artwork hooks register without replacing it.
5. **Shutdown ordering and unjoined workers:** stages 1–3 run on close request before ending the event loop, stage 4 runs in `RenderingTeardown`, stages 5–8 run after the loop returns; an unjoined worker keeps databases open and lock held per ADR-0066.
6. **Missing GPU:** when not even a software adapter opens, Koma shows a native error dialog naming the platform graphics API and linking to `docs/platforms.md`, never panics, and exits cleanly with status 1.

---

### Task 1: Fix Crash Hook for Caught Shutdown Panics (`koma-app`)
- Add `NON_FATAL_DEPTH` thread-local counter and `NonFatalGuard` drop guard in `crates/koma-app/src/crash.rs`.
- Add `pub fn catch_non_fatal<T>(f: impl FnOnce() -> T) -> std::thread::Result<T>`.
- Compute `fatal: thread.id() == main && !in_non_fatal()` in `install_hook`.
- Replace `catch_unwind` in `Shutdown::run_through` with `crate::crash::catch_non_fatal`.
- Extend `crash/tests.rs` to verify caught non-fatal main-thread panics write `error-*.txt` without `unseen`, while regular main-thread panics still write `crash-*.txt` with `unseen`.

### Task 2: Second-Launch Hand-Over & Wayland Activation (`koma-platform`)
- Add `crates/koma-platform/src/activate.rs` (+ `tests.rs`), `linux.rs`, `macos.rs`, `windows.rs`, and `wayland_shim.rs` (Linux-only `#[allow(unsafe_code)]`, excluded in `docs/testing/coverage-exclusions.md`).
- Pure helpers: `pick_activation_token`, `resolve_launch_path`, `encode_file_uri`, `decode_file_uri`.
- `linux.rs`: `org.freedesktop.Application` client (`notify_running`) and server (`ActivationServer`, thread `koma-activate`) over existing `zbus 5` + `async-io` + `futures-lite`.
- `wayland_shim.rs`: calls `xdg_activation_v1::activate` using raw Wayland display/surface handles (`raw-window-handle`, `wayland-client`, `wayland-protocols` already in `Cargo.lock`).
- `macos.rs` / `windows.rs`: `HandoverError::Unsupported` stubs.
- Redacted `Debug` on `Activation`.

### Task 3: Native Error Message Box (`koma-platform`)
- Add `crates/koma-platform/src/alert.rs` (+ `tests.rs`), `linux.rs`, `macos.rs`, `windows.rs`.
- Pure `linux_dialog_commands(title, body)` returning `zenity`, `kdialog`, `xmessage` in order.
- Runner stops at first tool returning `Ok(true)`; returns `false` when unavailable.
- `macos.rs` / `windows.rs`: return `false` stubs.

### Task 4: Database Recovery Sheet in UI Spec, Mock-Up, and `koma-ui`
- Add §3 item 8 (**Database recovery**, 480 wide) to `docs/design/ui-spec.md`, `sheet-dialog-width: 480` to `docs/design/theme-tokens.md`, and `restoreSheet()` to `docs/design/mockup/app.js` and `README.md`.
- Add `Size.sheet-dialog-width: 480px;` to `crates/koma-ui/ui/theme/size.slint`.
- Add Fluent keys (`app-title`, `restore-*`, `restore-done`) to `i18n/en/koma.ftl`, matching properties to `ui/strings.slint`, and setters to `bind.rs`.
- Add pure view-model `crates/koma-ui/src/restore.rs` (+ `tests.rs`) with `RESTORE_SHEET`, `RestoreCause`, `RestoreChoice`, `RestorePrompt`, `RestoreActionView`, `RestoreView`, `format_utc_date`, and `format_restored_toast`.
- Move `SheetAction` into `ui/overlays/bridge.slint`, add `RestoreBridge`, emit `Event::SheetClosed(String)` in `shell.rs` when a sheet closes, populate `AppWindow` in `ui/app.slint`, and add `bind::show_restore`.

### Task 5: Shared Rendering Notifier Dispatcher (`koma-app`)
- Add `crates/koma-app/src/notifier.rs` (+ `tests.rs`) with `RenderPhase`, `RenderActions`, and `Notifier`.
- Tracks `first_frame` (once, first `AfterRendering`) and `teardown` (once, first `Teardown`), plus `fallback_first_frame`.
- Dispatches registered hooks forward on Setup/Before/After and in reverse on Teardown.

### Task 6: Async Startup Bridge, Lifecycle, Missing-GPU Message & Hand-Over (`koma-app`)
- Add `crates/koma-app/src/lifecycle.rs` (+ `tests.rs`): `no_gpu_message`, `QuestionBridge`, `StartupDriver` (async `open_databases` + post-first-frame `koma_db::check_files` off the UI thread), and staged shutdown coordination.
- Extend `run::Host` with `notify_running`, `activation_token`, and `run_window`; add `Ended::HandedOver` and `Ended::Unjoined`.
- Verify mutant count via `cargo mutants --list --in-diff` (≤ 250).

### Task 7: Real Window & GPU Wiring (`koma-app`)
- Add `koma-render`, `koma-ui`, `slint` (plus `raw-window-handle` and `i-slint-common` `fontconfig-dlopen` on Linux) to `crates/koma-app/Cargo.toml`.
- Add logic-free `crates/koma-app/src/gpu.rs` and `crates/koma-app/src/window.rs` (both excluded in `docs/testing/coverage-exclusions.md`).
- Update `crates/koma-app/src/main.rs`.
- Verify `koma-features` alignment (ADR-0055).

### Task 8: Docs, Verify Register & Full CI Gate
- Update `docs/progress.md`, `docs/verify-register.md` (`V-120` closed; `V-117`, `V-118`, `V-119` updated), crate READMEs, and `docs/testing/coverage-exclusions.md`.
- Record the Mesa CPU debug-build exit abort root cause (`i-slint-core` `GLOBAL_CONTEXT` TLS drop order).
- Run `cargo xtask ci --base origin/main`, `cargo build -p koma-ui --example gallery`, `koma --version`, and `koma --check-runtime`.
- Hand back for desktop notification and manual approval before any live desktop GPU window run.
