# koma-app

The Koma application crate: the `koma` program. So far (phase 1 step 11, pull request 1,
[plan](../../docs/superpowers/plans/2026-12-28-phase1-step11-1-app-foundation.md)) it starts and ends safely without a
window: one instance, the folders of the system, a log, crash reports, both databases with recovery and an orderly
shutdown. The window and the player follow
([design](../../docs/superpowers/specs/2026-12-28-step11-app-integration-design.md)).

It also verifies that its bundled native libraries (`koma-ffmpeg`, `koma-subs`, and `koma-audio`) load at run time
(`--check-runtime`), so that packaging, signing and releases can be built and verified
([plan 1b](../../docs/superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md),
[packaging spec](../../docs/superpowers/specs/2026-12-25-packaging-native-libs-design.md)).

## Command line
`koma [--safe-mode] [--log-level LEVEL] [--] [FILE]`, or `koma --version | --check-runtime | --help`. After `--`
everything is a file name; before it, an address such as `https://…` is refused until phase 2. `--safe-mode` and
`FILE` are read and logged but have no effect yet. Exit codes: 0 on success, 1 when Koma did not start (also when it
already runs) or a check failed, 2 for a command line that cannot be followed.

## App identity
`Cargo.toml` is the one config file for the identity ([ADR-0023](../../docs/adr/0023-release-signing-readiness.md),
[ADR-0034](../../docs/adr/0034-packaging-and-installers.md)): `[package.metadata.packager]` holds the app ID
`io.github.adhupraba.koma`, the product name and the publisher. `cargo-packager` reads it, and the program embeds the
same file at build time. The version is the workspace version. Other formats need copies (`[package.metadata.winresource]`
here, the Flatpak files in `packaging/flatpak/`); `cargo xtask check-identity` keeps them equal.

## Public API
- `main_with(args, manifest, version, out, check_runtime, run) -> ExitCode` — reads the command line; `--version`,
  `--check-runtime` and `--help` answer at once and touch no folder, everything else calls `run`.
- `check_runtime_with(ffmpeg, libass_version, audio_device) -> anyhow::Result<String>` — checks FFmpeg runtime
  major versions, requires a positive libass version integer, and probes the audio device (reporting
  `unavailable (...)` on headless systems without failing the check).
- `identity::parse(manifest, version) -> anyhow::Result<Identity>`, `Identity { app_id, product_name, publisher, version }`.
- `cli::{parse, Action, Launch, UsageError}` — the command line.
- `run::{run, finish, Host, Ended}` — the whole run: folders, crash hook, single-instance lock, log, session marker,
  databases, shutdown. `Host` holds what it takes from outside.
- `logfile::LogFiles` — `koma.log` and four older files of 10 MiB (`LOG_FILES`, `LOG_FILE_BYTES`).
- `logging::{LogThread, LogLines, subscriber, subscribe}` — the thread `koma-log`; only Koma's crates are recorded.
- `crash::{install_hook, CrashFolder, report, safe_message, safe_place, safe_backtrace}` — crash reports.
- `session::{Session, Previous}` — the marker that tells how the last run ended.
- `startup::{open_databases, DataFolder, Startup, Question, Answer}` — opening the databases, with the questions about a
  lost or damaged `user.db`.
- `shutdown::{Shutdown, Stage, start_watchdog, SHUTDOWN_LIMIT}` — the stages of the end
  ([ADR-0066](../../docs/adr/0066-named-threads-instead-of-tokio.md)).

## Invariants
- Nothing that opens a database runs without a `DataFolder`, which holds the single-instance lock. A second launch
  touches neither the log, the session marker nor the databases.
- Koma starts without a log when the log folder cannot be used.
- A logger never waits for the disk: lines without room are dropped and counted.
- No title, path, address or system error text reaches a log, a crash report or an error message: use
  `koma_core::Redacted` and `io::ErrorKind`. A crash report cuts the panic message at the first quote or path; a panic
  message that puts a name in without quoting it is not covered, so Koma's own panics carry fixed text only.
- A session marker is left behind by a crash or a kill only; every orderly end, also a failed start, removes it.
- The watchdog is never disarmed and ends the process with `abort`.
- Release builds on Windows use the GUI subsystem: no console window opens, so `--version` prints nothing there; the
  packaging check reads the program's version resource instead and checks the exit code of `--check-runtime`.
- `build.rs` sets Linux `DT_RUNPATH` (`$ORIGIN/../lib/koma:$ORIGIN/../lib`) and macOS `LC_RPATH`
  (`@executable_path/../Frameworks`) on the `koma` binary using `cfg` attributes only.
- `main.rs` and `build.rs` only pass parameters (coverage exclusions); every decision is in the library.
- `macos/entitlements.plist` is empty: the hardened runtime with no exceptions (ADR-0023).
- `icons/` holds placeholders ([icons/README.md](icons/README.md)).

## How to test
`eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-app`; `cargo run -p koma-app -- --check-runtime` checks the
loaded FFmpeg, libass and audio backend. To try a run without touching your own data, set `XDG_DATA_HOME`,
`XDG_CACHE_HOME` and `XDG_STATE_HOME` to empty folders (Linux). Packages: `cargo xtask package`.
