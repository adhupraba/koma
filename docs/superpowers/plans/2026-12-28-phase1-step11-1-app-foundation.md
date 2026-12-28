# Phase 1 Step 11, Pull Request 1: App Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to
> implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Koma starts and ends safely without a window: one instance, folders of the system, log, crash reports, databases with recovery, orderly shutdown.

**Architecture:** Pure parts (redaction, folder rules, command line, start-up machine, shutdown sequence) with thin drivers over real files, all in libraries and tested in
temporary folders. `koma_app::run` joins them; `main.rs` only passes the real functions in. Pull request 2 puts the window between start-up and shutdown.

**Tech Stack:** Rust 1.95, edition 2024; std threads and channels; `tracing` 0.1.44, `tracing-subscriber` 0.3 (`fmt` only), `sha2` 0.11.3, `tempfile` 3 for tests. No crate
that is not in `Cargo.lock` already.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.5 and 4.6, [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0027](../../adr/0027-data-lifecycle.md)

**Branch:** `feat/app-foundation` from `main`. It takes the commit that updates the progress page after step 10 with it.

## Global Constraints
- Every new module is safe Rust; `koma-app` and `koma-platform` keep `#![forbid(unsafe_code)]`. Public items are documented.
- No `unwrap`, `expect`, `panic!`, `println!` or `eprintln!` outside tests. Errors are `thiserror` in libraries, `anyhow` only in `koma-app`.
- No title, path, address or operating system error text in a log, a report or an error message: use `Redacted` and `io::ErrorKind`.
- `koma --version`, `--check-runtime` and `--help` touch no folder, lock, log or database. The output of the first two does not change: packaging checks read it.
- Tests use temporary folders and made-up names only, never the folders of the person who runs them. No test waits for a clock.
- The tests of each new module go into `<module>/tests.rs`, declared with `#[cfg(test)] mod tests;`, as in `koma-db` and `koma-player`. `cargo llvm-cov` 0.8.7 leaves files of that name out of the 100 % region gate. In an inline
  module every region of the tests counts too, and the fakes and closures here that must never run (`unreachable!()`, `flush`) would fail it.
- At most 300 mutants in the pull request **[Call]**. Expected: about 290 (tasks 1 to 11: 20, 25, 30, 35, 25, 45, 20, 10, 35, 25, 20; estimates, not counted). Count with `cargo mutants --list --in-diff` after task 9; over 300,
  tasks 10 and 11 become a second pull request.
- FFmpeg crates need `eval "$(cargo xtask ffmpeg env)"` in the shell before `cargo test -p koma-app`.
- Commits follow AGENTS.md section 6, with the attribution trailer that the session gives.

## Review Focus
1. **Personal data in a log or crash report:** a file "Mr.Bean" whose "extension" is a name, a panic text that quotes a string, a third-party crate that logs a URL. Pinned in tasks 1
   (`an_unknown_extension_is_not_shown`), 5 (`only_koma_reaches_the_log`) and 6 (`a_message_ends_before_anything_quoted`).
2. **A second launch while the first runs** must not rotate its log, change its session marker or open its databases. Pinned in task 11 (`a_second_launch_touches_nothing`).
3. **`user.db` is gone but backups exist, and Koma is killed while it asks:** the question must come again, and no empty file may replace the lost one before the answer. Pinned in tasks 8
   (`looking_creates_nothing`) and 9 (`quitting_at_the_question_changes_nothing`).
4. **The log folder cannot be written** (read-only, full disk): Koma starts without a log. Pinned in task 11 (`an_unusable_log_folder_does_not_stop_koma`).
5. **A shutdown stage panics or hangs:** the later stages still run, and the watchdog ends the process. Pinned in task 10 (`a_panic_in_a_stage_does_not_stop_the_rest`,
   `an_expired_watchdog_calls_its_function`).
6. **A backup cannot be read just now** (disk busy, full): the way back must stay open, and starting empty must not bring the old file back later. Pinned in task 9 (`a_restore_that_may_work_later_is_offered_again`,
   `starting_empty_after_a_failed_restore_sets_everything_aside`).

---

### Task 1: `Redacted` in `koma-core`

**Files:**
- Create: `crates/koma-core/src/redact.rs`, `crates/koma-core/src/redact/tests.rs`
- Modify: `crates/koma-core/src/lib.rs`, `crates/koma-core/Cargo.toml` (`sha2 = "0.11.3"`), `crates/koma-core/README.md`
- Modify: `crates/koma-net/src/redact.rs` (its `short_hash` goes; `pub use koma_core::short_hash;` takes its place, so `koma_net::short_hash` stays)
- Test: also `crates/koma-library/src/scan/tests.rs`

**Interfaces:**
- Consumes: `koma_core::VPath::path(&self) -> &str`
- Produces:

```rust
/// The first 8 lowercase hexadecimal characters of the SHA-256 hash of `input`.
pub fn short_hash(input: impl AsRef<[u8]>) -> String;

/// Extensions that may stand in a log, in lower case: video, subtitle, picture and metadata files. Any other could be part of a name.
pub const LOGGED_EXTENSIONS: &[&str];

/// Personal data as a log may show it: `<kind>#<short hash>[.<extension>]`. `Display` and `Debug` print the same.
#[derive(Clone, Copy)]
pub struct Redacted<'a> { /* kind: &'static str, value: &'a [u8], extension: Option<&'static str> */ }

impl<'a> Redacted<'a> {
    pub fn path(path: &'a Path) -> Redacted<'a>;                       // kind "path"
    pub fn file(path: &'a VPath) -> Redacted<'a>;                      // kind "file", the path inside its source
    pub fn title(title: &'a str) -> Redacted<'a>;                      // kind "title", never an extension
    pub fn text(kind: &'static str, value: &'a str) -> Redacted<'a>;   // never an extension
}
```

One name must have one hash in every log line, so `koma-net` and `koma-core` share `short_hash`. `LOGGED_EXTENSIONS` holds every entry of `VIDEO_EXTENSIONS` in `scan.rs` and `srt`, `ass`,
`ssa`, `vtt`, `ttml`, `dfxp`, `sub`, `idx`, `sup`, `nfo`, `jpg`, `jpeg`, `png`, `webp`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_path_shows_its_hash_and_a_known_extension() {
    let path = Path::new("/films/Glass Harbour (2021).mkv");
    assert_eq!(Redacted::path(path).to_string(), "path#1cb98646.mkv");
    assert_eq!(format!("{:?}", Redacted::path(path)), "path#1cb98646.mkv");
}

#[test]
fn an_extension_is_shown_in_lower_case() {
    let shown = Redacted::path(Path::new("/films/Glass Harbour.MKV")).to_string();
    assert!(shown.ends_with(".mkv"), "{shown}");
}

#[test]
fn an_unknown_extension_is_not_shown() {
    assert_eq!(Redacted::path(Path::new("/films/Mr.Bean")).to_string(), "path#88436281");
}

#[test]
fn a_file_of_a_source_shows_the_hash_of_its_path_there() {
    let file = VPath::new(SourceId(7), "Films/Glass Harbour.mkv").unwrap();
    assert_eq!(Redacted::file(&file).to_string(), "file#19ecec57.mkv");
}

#[test]
fn titles_and_other_text_never_show_an_extension() {
    assert_eq!(Redacted::title("Glass Harbour").to_string(), "title#400713d5");
    assert_eq!(Redacted::text("server", "Glass Harbour (2021).mkv").to_string(), "server#7bf2a7b3");
}

#[test]
fn the_hash_is_the_start_of_sha_256() {
    assert_eq!(short_hash("https://example.org/a"), "b5b10dd0");
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_unicode_is_hashed_too() {
    use std::os::unix::ffi::OsStrExt;
    let shown = Redacted::path(Path::new(std::ffi::OsStr::from_bytes(b"/films/\xff.mkv"))).to_string();
    assert!(shown.starts_with("path#") && shown.ends_with(".mkv"), "{shown}");
}
```

In the tests of `koma-library`'s scanner, so that the two lists cannot drift apart:

```rust
#[test]
fn every_video_extension_may_stand_in_a_log() {
    for extension in VIDEO_EXTENSIONS {
        assert!(koma_core::redact::LOGGED_EXTENSIONS.contains(extension), "{extension}");
    }
}
```

- [ ] **Step 2:** Run `cargo test -p koma-core redact`. Expected: does not compile, `Redacted` not found.
- [ ] **Step 3:** Implement the interface in `redact.rs`; export `pub use redact::{Redacted, short_hash};` and `pub mod redact;`. Move `koma-net` to the shared function and remove its imports that are no longer used
  (`hex_lower` stays: the disk cache uses it).
- [ ] **Step 4:** Run `cargo test -p koma-core -p koma-net -p koma-library`. Expected: PASS, with `koma-net`'s own tests unchanged.
- [ ] **Step 5:** Commit

```
feat(core): add redacted wrapper for logs

- show a kind, a short hash and a known extension
- share one hash function with koma-net
```

### Task 2: `AppDirs` in `koma-platform`

**Files:**
- Create: `crates/koma-platform/src/dirs.rs`, `crates/koma-platform/src/dirs/tests.rs`
- Modify: `crates/koma-platform/src/lib.rs`, `crates/koma-platform/README.md`

**Interfaces:**
- Consumes: `SERVICE_ID` (`io.github.adhupraba.koma`), which names the folders
- Produces:

```rust
/// Where Koma keeps its files. Nothing is created here.
#[derive(Clone, PartialEq, Eq)]
pub struct AppDirs { pub data: PathBuf, pub cache: PathBuf, pub logs: PathBuf, pub crashes: PathBuf }
// Debug prints "AppDirs { .. }": the paths hold the user's name.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DirsError {
    #[error("the user's home folder is not known")]
    NoHome,
}

impl AppDirs {
    /// The folders on this computer: `std::env::consts::OS`, `std::env::var_os` and `std::env::home_dir`.
    pub fn locate() -> Result<AppDirs, DirsError>;
    /// The folders for `system` (`"linux"`, `"windows"` or `"macos"`), so that each rule is tested on each host.
    pub fn resolve(system: &str, var: &dyn Fn(&str) -> Option<OsString>, home: Option<PathBuf>) -> Result<AppDirs, DirsError>;
}
```

| | Linux and others | Windows | macOS |
|---|---|---|---|
| data | `$XDG_DATA_HOME/<id>`, else `<home>/.local/share/<id>` | `%LOCALAPPDATA%\<id>\data` | `<home>/Library/Application Support/<id>` |
| cache | `$XDG_CACHE_HOME/<id>`, else `<home>/.cache/<id>` | `…\<id>\cache` | `<home>/Library/Caches/<id>` |
| logs | `$XDG_STATE_HOME/<id>/logs`, else `<home>/.local/state/<id>/logs` | `…\<id>\logs` | `<home>/Library/Logs/<id>` |
| crashes | beside `logs`: `<id>/crashes` | `…\<id>\crashes` | `<home>/Library/Logs/<id>/crashes` |

An XDG variable that is empty or not absolute is ignored (XDG Base Directory Specification). Test it with `Path::has_root`, not `is_absolute`: on a Windows host `/x/data` is not absolute. Without
`LOCALAPPDATA` Windows uses `<home>\AppData\Local`. An empty home counts as none.

- [ ] **Step 1: Write the failing tests**

```rust
const ID: &str = "io.github.adhupraba.koma";

fn resolve(system: &str, vars: &[(&str, &str)], home: Option<&str>) -> Result<AppDirs, DirsError> {
    let var = |name: &str| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| OsString::from(value));
    AppDirs::resolve(system, &var, home.map(PathBuf::from))
}

#[test]
fn linux_uses_the_xdg_folders_and_needs_no_home_then() {
    let vars = [("XDG_DATA_HOME", "/x/data"), ("XDG_CACHE_HOME", "/x/cache"), ("XDG_STATE_HOME", "/x/state")];
    let dirs = resolve("linux", &vars, None).unwrap();
    assert_eq!(dirs.data, Path::new("/x/data").join(ID));
    assert_eq!(dirs.cache, Path::new("/x/cache").join(ID));
    assert_eq!(dirs.logs, Path::new("/x/state").join(ID).join("logs"));
    assert_eq!(dirs.crashes, Path::new("/x/state").join(ID).join("crashes"));
}

#[test]
fn linux_ignores_empty_and_relative_xdg_folders() {
    let vars = [("XDG_DATA_HOME", ""), ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "./state")];
    let dirs = resolve("linux", &vars, Some("/home/someone")).unwrap();
    let home = Path::new("/home/someone");
    assert_eq!(dirs.data, home.join(".local/share").join(ID));
    assert_eq!(dirs.cache, home.join(".cache").join(ID));
    assert_eq!(dirs.logs, home.join(".local/state").join(ID).join("logs"));
}

#[test]
fn windows_keeps_everything_in_the_local_folder() {
    let local = r"C:\Users\someone\AppData\Local";
    let dirs = resolve("windows", &[("LOCALAPPDATA", local)], None).unwrap();
    let base = Path::new(local).join(ID);
    assert_eq!(dirs.data, base.join("data"));
    assert_eq!(dirs.cache, base.join("cache"));
    assert_eq!(dirs.logs, base.join("logs"));
    assert_eq!(dirs.crashes, base.join("crashes"));
    let home = Path::new(r"C:\Users\someone");
    let dirs = resolve("windows", &[("LOCALAPPDATA", "")], home.to_str()).unwrap();
    assert_eq!(dirs.data, home.join("AppData").join("Local").join(ID).join("data"));
}

#[test]
fn macos_uses_the_library_folders() {
    let dirs = resolve("macos", &[("XDG_DATA_HOME", "/x/data")], Some("/Users/someone")).unwrap();
    let library = Path::new("/Users/someone/Library");
    assert_eq!(dirs.data, library.join("Application Support").join(ID));
    assert_eq!(dirs.cache, library.join("Caches").join(ID));
    assert_eq!(dirs.logs, library.join("Logs").join(ID));
    assert_eq!(dirs.crashes, library.join("Logs").join(ID).join("crashes"));
}

#[test]
fn without_a_home_there_are_no_folders() {
    for system in ["linux", "windows", "macos"] {
        assert_eq!(resolve(system, &[], None).unwrap_err(), DirsError::NoHome, "{system}");
        assert_eq!(resolve(system, &[], Some("")).unwrap_err(), DirsError::NoHome, "{system}");
    }
}

#[test]
fn debug_shows_no_path() {
    let dirs = resolve("linux", &[], Some("/home/someone")).unwrap();
    assert!(!format!("{dirs:?}").contains("someone"));
}

#[test]
fn this_computer_has_folders() {
    let dirs = AppDirs::locate().unwrap();
    assert!(dirs.data.has_root());
    assert!(dirs.data.iter().any(|part| part == ID));
}
```

- [ ] **Step 2:** Run `cargo test -p koma-platform dirs`. Expected: does not compile.
- [ ] **Step 3:** Implement the interface in `dirs.rs`; export `AppDirs` and `DirsError`.
- [ ] **Step 4:** Run `cargo test -p koma-platform`. Expected: PASS.
- [ ] **Step 5:** Commit

```
feat(platform): add folders of the application

- follow the rules of Linux, Windows and macOS
- take system and variables as input for tests
```

### Task 3: Command line

**Files:**
- Create: `crates/koma-app/src/cli.rs`, `crates/koma-app/src/cli/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`, `crates/koma-app/src/main.rs`, `crates/koma-app/Cargo.toml` (`thiserror = "2.0.21"`, `tracing = "0.1.44"`)

**Interfaces:**
- Produces:

```rust
/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Action { Run(Launch), Version, CheckRuntime, Help }

/// How to start. `file` is personal data: log it with `Redacted::path` only.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch { pub file: Option<PathBuf>, pub safe_mode: bool, pub log_level: Option<tracing::Level> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UsageError {
    #[error("unknown option")] UnknownOption,
    #[error("--log-level needs error, warn, info, debug or trace")] LogLevel,
    #[error("only one file can be opened")] TwoFiles,
    #[error("addresses cannot be opened yet")] Address,
}

pub fn parse(args: &[OsString]) -> Result<Action, UsageError>;
```

```rust
// lib.rs; `run` is called for Action::Run only and gives the exit code (task 11 fills it in, until then it prints name and version)
pub fn main_with(
    args: &[OsString],
    manifest: &str,
    version: &str,
    out: &mut dyn Write,
    check_runtime: impl FnOnce() -> anyhow::Result<String>,
    run: impl FnOnce(&Launch, &mut dyn Write) -> ExitCode,
) -> ExitCode;

const USAGE: &str = "usage: koma [--safe-mode] [--log-level LEVEL] [--] [FILE]\n       koma --version | --check-runtime | --help";
```

`--version`, `--check-runtime` and `--help` stand alone. After `--` everything is a file name. An address is text whose part before the first `://` is not empty and has only ASCII letters, digits, `+`, `-` and `.`;
`./http://x` is a file. A usage error prints `error: <why>` and the usage, exit code 2.

- [ ] **Step 1: Write the failing tests**

```rust
fn parse_text(args: &[&str]) -> Result<Action, UsageError> {
    parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
}

#[test]
fn nothing_starts_koma_plainly() {
    assert_eq!(parse_text(&[]), Ok(Action::Run(Launch::default())));
}

#[test]
fn options_and_a_file_come_in_any_order() {
    let expected = Launch { file: Some("a.mkv".into()), safe_mode: true, log_level: Some(Level::DEBUG) };
    assert_eq!(parse_text(&["--safe-mode", "a.mkv", "--log-level", "debug"]), Ok(Action::Run(expected)));
}

#[test]
fn every_level_has_a_name_and_nothing_else_is_one() {
    for (name, level) in [("error", Level::ERROR), ("warn", Level::WARN), ("info", Level::INFO), ("debug", Level::DEBUG), ("trace", Level::TRACE)] {
        let launch = Launch { log_level: Some(level), ..Launch::default() };
        assert_eq!(parse_text(&["--log-level", name]), Ok(Action::Run(launch)), "{name}");
    }
    for args in [&["--log-level"][..], &["--log-level", "loud"], &["--log-level", "3"]] {
        assert_eq!(parse_text(args), Err(UsageError::LogLevel), "{args:?}");
    }
}

#[test]
fn single_actions_stand_alone() {
    assert_eq!(parse_text(&["--version"]), Ok(Action::Version));
    assert_eq!(parse_text(&["--check-runtime"]), Ok(Action::CheckRuntime));
    assert_eq!(parse_text(&["--help"]), Ok(Action::Help));
    assert_eq!(parse_text(&["--version", "a.mkv"]), Err(UsageError::UnknownOption));
    assert_eq!(parse_text(&["a.mkv", "--help"]), Err(UsageError::UnknownOption));
}

#[test]
fn what_follows_two_dashes_is_a_file() {
    let launch = Launch { file: Some("--version".into()), ..Launch::default() };
    assert_eq!(parse_text(&["--", "--version"]), Ok(Action::Run(launch)));
}

#[test]
fn a_second_file_and_an_unknown_option_are_errors() {
    assert_eq!(parse_text(&["a.mkv", "b.mkv"]), Err(UsageError::TwoFiles));
    assert_eq!(parse_text(&["--play"]), Err(UsageError::UnknownOption));
}

#[test]
fn addresses_are_told_from_files() {
    for address in ["https://example.org/a.mkv", "smb://server/films", "a+b-c.d://x"] {
        assert_eq!(parse_text(&[address]), Err(UsageError::Address), "{address}");
    }
    for file in ["./http://x", "://x", "C:/films/a.mkv"] {
        assert!(matches!(parse_text(&[file]), Ok(Action::Run(_))), "{file}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_need_not_be_unicode() {
    use std::os::unix::ffi::OsStringExt;
    let name = OsString::from_vec(b"\xff.mkv".to_vec());
    let launch = Launch { file: Some(name.clone().into()), ..Launch::default() };
    assert_eq!(parse(&[name]), Ok(Action::Run(launch)));
}
```

In `lib.rs` keep every test of `main_with` with the new signature, and change these: `no_arguments_run_koma` (`run` is called once, its exit code is returned), `version_flag_prints_name_and_version` (`run` is
not called), `help_prints_usage` (the new usage of two lines), `unknown_argument_is_usage_error` (output `error: unknown option\n` and the usage, exit code 2). `broken_manifest_fails_with_message` passes `--version`.

- [ ] **Step 2:** Run `cargo test -p koma-app`. Expected: does not compile.
- [ ] **Step 3:** Implement `cli.rs` and the new `main_with`. In `main.rs` collect `std::env::args_os()`: `args()` panics when an argument is not Unicode.
- [ ] **Step 4:** Run `cargo test -p koma-app`. Expected: PASS. Run `cargo run -p koma-app -- --version`. Expected: `Koma 0.1.0`.
- [ ] **Step 5:** Commit

```
feat(app): read file and options at the start

- accept one file, safe mode and a log level
- accept file names that are not Unicode
- refuse addresses until phase 2
```

### Task 4: Log files that rotate by size

**Files:**
- Create: `crates/koma-app/src/logfile.rs`, `crates/koma-app/src/logfile/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`, `crates/koma-app/Cargo.toml` (dev: `tempfile = "3"`)

**Interfaces:**
- Produces:

```rust
/// Five files of 10 MiB (ADR-0028).
pub const LOG_FILES: usize = 5;
pub const LOG_FILE_BYTES: u64 = 10 * 1024 * 1024;

/// `koma.log` and the older `koma.1.log` to `koma.<files - 1>.log` in one folder.
pub struct LogFiles { /* folder, limit, files, current: File, written: u64 */ }

impl LogFiles {
    /// Creates the folder if needed and goes on in `koma.log`.
    pub fn open(folder: &Path, limit: u64, files: usize) -> io::Result<LogFiles>;
}
impl Write for LogFiles { /* one call of write is one line and is never split over two files */ }
```

A line that would take `koma.log` over the limit starts a new file first, unless `koma.log` is empty. When a file cannot be moved, `write` returns the error, the line is not written, and the next line tries
again. So the limit holds in every case.

A rotation moves all files or none: delete a left-over `koma.old.log`; move the oldest file there; move the others up by one, from the oldest to `koma.log`; delete `koma.old.log`. After an error what has moved goes back in reverse
order, so repeated failures never eat the older files. A numbered file that does not exist is left out. When `koma.log` itself does not exist, nothing moves and it is only created: that is the state after a rotation that could not create the new
file (a full disk), and rotating again for each line would push out all older files. The moving is a private function, so that a test can make any step fail:

```rust
/// Moves `koma.log` and the `files - 1` older ones up by one, or changes nothing. Without a `koma.log` there is nothing to do.
fn rotate(folder: &Path, files: usize, rename: &dyn Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()>;
```

- [ ] **Step 1: Write the failing tests**

```rust
fn read(folder: &Path, name: &str) -> Option<String> {
    fs::read_to_string(folder.join(name)).ok()
}

fn write(files: &mut LogFiles, lines: &[&str]) {
    for line in lines {
        assert_eq!(files.write(line.as_bytes()).unwrap(), line.len());
    }
}

#[test]
fn a_full_file_moves_back_and_the_oldest_goes() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("new").join("logs");
    let mut files = LogFiles::open(&folder, 10, 3).unwrap();
    write(&mut files, &["aaaa\n", "bbbb\n"]);
    assert_eq!(read(&folder, "koma.log").as_deref(), Some("aaaa\nbbbb\n"), "exactly the limit fits");
    write(&mut files, &["cccc\n"]);
    assert_eq!(read(&folder, "koma.1.log").as_deref(), Some("aaaa\nbbbb\n"));
    assert_eq!(read(&folder, "koma.log").as_deref(), Some("cccc\n"));
    write(&mut files, &["dddd\n", "eeee\n", "ffff\n", "gggg\n"]);
    assert_eq!(read(&folder, "koma.2.log").as_deref(), Some("cccc\ndddd\n"));
    assert_eq!(read(&folder, "koma.1.log").as_deref(), Some("eeee\nffff\n"));
    assert_eq!(read(&folder, "koma.log").as_deref(), Some("gggg\n"));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
}

#[test]
fn the_next_start_goes_on_in_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    write(&mut LogFiles::open(dir.path(), 10, 3).unwrap(), &["aaaa\n"]);
    let mut files = LogFiles::open(dir.path(), 10, 3).unwrap();
    write(&mut files, &["bbbb\n", "cccc\n"]);
    assert_eq!(read(dir.path(), "koma.1.log").as_deref(), Some("aaaa\nbbbb\n"));
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("cccc\n"));
}

#[test]
fn a_line_longer_than_a_file_stands_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = LogFiles::open(dir.path(), 4, 3).unwrap();
    write(&mut files, &["a long line\n", "b\n"]);
    assert_eq!(read(dir.path(), "koma.1.log").as_deref(), Some("a long line\n"));
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("b\n"));
}

#[test]
fn a_file_that_cannot_be_moved_does_not_grow() {
    let dir = tempfile::tempdir().unwrap();
    let in_the_way = dir.path().join("koma.old.log");
    fs::create_dir(&in_the_way).unwrap();
    fs::write(in_the_way.join("x"), "").unwrap();
    let mut files = LogFiles::open(dir.path(), 5, 2).unwrap();
    write(&mut files, &["aaaa\n"]);
    assert!(files.write(b"bbbb\n").is_err());
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("aaaa\n"));
    fs::remove_dir_all(&in_the_way).unwrap();
    write(&mut files, &["cccc\n"]);
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("cccc\n"));
}

#[test]
fn a_rotation_that_fails_anywhere_changes_nothing() {
    let names = ["koma.log", "koma.1.log", "koma.2.log", "koma.3.log"];
    // Four files are four moves: the oldest aside, then three up by one.
    for failing in 1..=4 {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let calls = Cell::new(0);
        let rename = |from: &Path, to: &Path| {
            calls.set(calls.get() + 1);
            if calls.get() == failing { Err(io::ErrorKind::PermissionDenied.into()) } else { fs::rename(from, to) }
        };
        let error = rotate(dir.path(), 4, &rename).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        for name in names {
            assert_eq!(read(dir.path(), name).as_deref(), Some(name), "step {failing}");
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
        rotate(dir.path(), 4, &|from, to| fs::rename(from, to)).unwrap();
        let moved = names.map(|name| read(dir.path(), name));
        assert_eq!(moved, [None, Some("koma.log".into()), Some("koma.1.log".into()), Some("koma.2.log".into())]);
    }
}

#[test]
fn a_missing_file_is_only_created() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = LogFiles::open(dir.path(), 5, 3).unwrap();
    write(&mut files, &["aaaa\n", "bbbb\n"]);
    // As after a rotation that moved the files and then could not create `koma.log`.
    rotate(dir.path(), 3, &|from, to| fs::rename(from, to)).unwrap();
    rotate(dir.path(), 3, &|_, _| unreachable!()).unwrap();
    write(&mut files, &["cccc\n"]);
    assert_eq!(read(dir.path(), "koma.2.log").as_deref(), Some("aaaa\n"));
    assert_eq!(read(dir.path(), "koma.1.log").as_deref(), Some("bbbb\n"));
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("cccc\n"));
}

#[test]
fn a_folder_that_cannot_be_made_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("logs"), "").unwrap();
    assert!(LogFiles::open(&dir.path().join("logs"), 10, 3).is_err());
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app logfile`. Expected: does not compile.
- [ ] **Step 3:** Implement `LogFiles`.
- [ ] **Step 4:** Run `cargo test -p koma-app logfile`. Expected: PASS.
- [ ] **Step 5:** Commit

```
feat(app): add log files that rotate by size

- keep five files of 10 MiB
- lose a line rather than exceed the limit
```

### Task 5: The log thread

**Files:**
- Create: `crates/koma-app/src/logging.rs`, `crates/koma-app/src/logging/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`, `crates/koma-app/Cargo.toml` (`tracing-subscriber = { version = "0.3.23", default-features = false, features = ["fmt"] }`)

**Interfaces:**
- Produces:

```rust
/// How many lines may wait for the disk before new ones are dropped.
pub const WAITING_LINES: usize = 1024;

/// Takes lines from any thread and never waits: a line that finds no room is counted and dropped.
#[derive(Clone)]
pub struct LogLines { /* SyncSender<Message>, Arc<AtomicU64> */ }
impl Write for LogLines { /* one call is one line; always Ok(buf.len()) */ }
impl<'a> MakeWriter<'a> for LogLines { type Writer = LogLines; }

/// The thread `koma-log`, which writes them.
pub struct LogThread { /* LogLines, JoinHandle<()> */ }
impl LogThread {
    pub fn start(out: Box<dyn Write + Send>, waiting: usize) -> io::Result<LogThread>;
    pub fn lines(&self) -> LogLines;
    /// Writes what waits and ends the thread. Lines that come later are dropped.
    pub fn finish(self);
}

/// Records events of Koma's crates up to `level`, without colour codes. Other crates are left out, because their messages can hold addresses and paths.
pub fn subscriber(lines: LogLines, level: Level) -> impl Subscriber + Send + Sync + 'static;
/// Makes it the subscriber of the program. A second call changes nothing.
pub fn subscribe(lines: LogLines, level: Level);
```

The filter is `tracing_subscriber::filter::Targets::new().with_target("koma", level)`: it compares the start of the target (`starts_with` in `filter/directive.rs`, 0.3.24, read 2026-12-28), so it takes `koma_app`,
`koma_net` and the rest. The `fmt` layer gives each event to the writer in one `write_all` (`fmt/fmt_layer.rs:1050`). After each line the thread writes `log lines dropped: <n>` if any were, counting those the disk
refused.

- [ ] **Step 1: Write the failing tests**

```rust
#[derive(Clone, Default)]
struct Text(Arc<Mutex<Vec<u8>>>);
impl Text { fn get(&self) -> String { String::from_utf8(self.0.lock().unwrap().clone()).unwrap() } }
impl Write for Text {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> { self.0.lock().unwrap().write(buf) }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

/// Tells when it is called, and writes when `go` gives something or is closed.
struct Gate { called: Sender<()>, go: Receiver<()>, text: Text }
impl Write for Gate {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.called.send(()).ok();
        self.go.recv().ok();
        self.text.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

#[test]
fn lines_without_room_are_counted_and_never_waited_for() {
    let (called, was_called) = channel();
    let (go, wait) = channel();
    let text = Text::default();
    let log = LogThread::start(Box::new(Gate { called, go: wait, text: text.clone() }), 1).unwrap();
    let mut lines = log.lines();
    lines.write_all(b"one\n").unwrap();
    was_called.recv().unwrap(); // the thread holds "one", so the queue is empty
    for line in ["two\n", "three\n", "four\n"] {
        lines.write_all(line.as_bytes()).unwrap();
    }
    drop(go);
    log.finish();
    assert_eq!(text.get(), "one\nlog lines dropped: 2\ntwo\n");
}

#[test]
fn a_line_that_the_disk_refuses_does_not_end_the_log() {
    struct FirstFails(bool, Text);
    impl Write for FirstFails {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if std::mem::replace(&mut self.0, false) { Err(io::ErrorKind::StorageFull.into()) } else { self.1.write(buf) }
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    let text = Text::default();
    let log = LogThread::start(Box::new(FirstFails(true, text.clone())), 8).unwrap();
    log.lines().write_all(b"one\n").unwrap();
    log.lines().write_all(b"two\n").unwrap();
    log.finish();
    assert_eq!(text.get(), "log lines dropped: 1\ntwo\n");
}

#[test]
fn only_koma_reaches_the_log() {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 8).unwrap();
    tracing::subscriber::with_default(subscriber(log.lines(), Level::INFO), || {
        tracing::info!(target: "koma_net::client", "kept");
        tracing::debug!(target: "koma_net::client", "too fine");
        tracing::error!(target: "ureq", "https://example.org/secret");
    });
    log.finish();
    let text = text.get();
    assert!(text.contains("kept") && text.ends_with('\n'), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(!text.contains('\u{1b}'), "{text}");
}

#[test]
fn a_line_after_the_end_is_dropped_without_an_error() {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 8).unwrap();
    let mut lines = log.lines();
    log.finish();
    lines.write_all(b"late\n").unwrap();
    lines.flush().unwrap();
    assert_eq!(text.get(), "");
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app logging`. Expected: does not compile.
- [ ] **Step 3:** Implement the interface. Then run `cargo test --workspace --no-run` and `cargo test -p koma-app --tests --no-run`: the second must build workspace crates only
  ([`koma-features`](../../../crates/koma-features/README.md#how-to-test)); add what its README asks for if it does not.
- [ ] **Step 4:** Run `cargo test -p koma-app logging`. Expected: PASS. `subscribe` is covered by the child process of task 11.
- [ ] **Step 5:** Commit

```
feat(app): write the log on a thread of its own

- never wait for the disk, count lost lines
- leave out other crates, whose text may be private
```

### Task 6: Crash reports

**Files:**
- Create: `crates/koma-app/src/crash.rs`, `crates/koma-app/src/crash/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`

**Interfaces:**
- Produces:

```rust
/// Reports of each kind that are kept **[Call]**.
pub const REPORTS_KEPT: usize = 10;

pub struct Crash<'a> {
    pub version: &'a str,
    pub thread: &'a str,
    /// Whether it ends Koma. A worker's panic does not.
    pub fatal: bool,
    pub place: Option<(&'a str, u32)>,
    pub message: &'a str,
    pub backtrace: &'a str,
}
/// The text of a report, with the message, the place and the backtrace cut by the functions below.
pub fn report(crash: &Crash<'_>) -> String;
/// The message up to the first backtick, quotation mark, slash, backslash or line break. That covers paths and the ways in which Rust's own messages and
/// `{:?}` quote a value. A message that puts a name in without quoting it is not covered.
pub fn safe_message(message: &str) -> &str;
/// A source path without the folders of the computer that built it, which can hold a user name. Parts are joined with `/`. It keeps what starts at
/// `crates/koma-…`, what follows `registry/src/<index>/` or `rustc/<hash>/`, and else only the file name.
pub fn safe_place(path: &str) -> String;
/// The backtrace with `safe_place` applied to each line that begins with `at ` after its spaces.
pub fn safe_backtrace(backtrace: &str) -> String;

#[derive(Clone)]
pub struct CrashFolder { /* PathBuf */ }
impl CrashFolder {
    pub fn new(folder: &Path) -> CrashFolder;
    /// Writes `crash-<unix seconds>.txt` and the file `unseen` when fatal, else `error-<unix seconds>.txt`. A taken name gets `-2`, `-3` and so on. The oldest of that kind go.
    pub fn save(&self, text: &str, fatal: bool, now: SystemTime) -> io::Result<PathBuf>;
    /// Whether Koma crashed since the last call.
    pub fn take_unseen(&self) -> bool;
}

/// Replaces the panic hook. A panic of the calling thread is fatal, one of another thread is not.
pub fn install_hook(folder: CrashFolder, version: &str);
```

The hook does not call the hook before it: Rust's own prints the whole message to the error output, which desktops keep in the system log. It writes the report to the folder and its first lines, without the backtrace, to the error output with
`writeln!`. All errors in it are ignored, because a panic in a panic hook aborts the program.

What stays open: a library could panic with an unquoted title in its text. Koma's own code may not panic with user data at all (AGENTS.md section 3: only `expect("invariant: …")` with fixed text), and a report leaves the computer only when the user sends it.
`Backtrace` prints the paths of the build with their line numbers when debug information is there, and shortens only those below the current folder (`output_filename` in `std/src/sys/backtrace.rs`, Rust 1.95).

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_report_has_what_a_developer_needs() {
    let crash = Crash {
        version: "0.1.0", thread: "koma-jobs", fatal: false, place: Some(("crates/koma-app/src/a.rs", 12)),
        message: "no page 7", backtrace: "0: koma_app::a",
    };
    let expected = "Koma 0.1.0\nthread: koma-jobs\nended Koma: no\nplace: crates/koma-app/src/a.rs:12\nmessage: no page 7\n\n0: koma_app::a\n";
    assert_eq!(report(&crash), expected);
    let text = report(&Crash { fatal: true, place: None, ..crash });
    assert!(text.contains("ended Koma: yes\nplace: unknown\n"), "{text}");
}

#[test]
fn a_message_ends_before_anything_quoted() {
    for (message, shown) in [
        ("index out of bounds: the len is 3 but the index is 7", "index out of bounds: the len is 3 but the index is 7"),
        ("byte index 99 is out of bounds of `Glass Harbour`", "byte index 99 is out of bounds of "),
        ("no file \"Glass Harbour\"", "no file "),
        ("not a boundary; it is inside 'é' of Glass", "not a boundary; it is inside "),
        ("cannot open /films/Glass Harbour.mkv", "cannot open "),
        (r"cannot open C:\films", "cannot open C:"),
        ("first\nGlass Harbour", "first"),
    ] {
        assert_eq!(safe_message(message), shown);
    }
}

#[test]
fn places_do_not_show_the_folders_of_the_build() {
    for (path, shown) in [
        ("crates/koma-app/src/a.rs", "crates/koma-app/src/a.rs"),
        ("/home/someone/src/koma/crates/koma-app/src/a.rs", "crates/koma-app/src/a.rs"),
        (r"C:\Users\someone\koma\crates\koma-db\src\a.rs", "crates/koma-db/src/a.rs"),
        ("/home/someone/.cargo/registry/src/index.crates.io-0a1b/dep-1.0.0/src/lib.rs", "dep-1.0.0/src/lib.rs"),
        ("/rustc/0a1b2c/library/std/src/panicking.rs", "library/std/src/panicking.rs"),
        ("/home/someone/crates/other/build.rs", "build.rs"),
        ("/home/someone/registry/build.rs", "build.rs"),
        ("/home/someone/rustc", "rustc"),
        ("a.rs", "a.rs"),
    ] {
        assert_eq!(safe_place(path), shown, "{path}");
    }
}

#[test]
fn a_report_shows_no_folder_of_the_build() {
    let backtrace = "   0: koma_app::a\n             at /home/someone/koma/crates/koma-app/src/a.rs:12:5\n   1: dep::b\n             at ./home/someone/b.rs:3:1\n   2: at_home\n";
    let shown = "   0: koma_app::a\n             at crates/koma-app/src/a.rs:12:5\n   1: dep::b\n             at b.rs:3:1\n   2: at_home\n";
    assert_eq!(safe_backtrace(backtrace), shown);
    let place = Some(("/home/someone/.cargo/registry/src/index.crates.io-0a1b/dep-1.0.0/src/lib.rs", 3));
    let text = report(&Crash { version: "0.1.0", thread: "main", fatal: true, place, message: "made up", backtrace });
    assert!(text.contains("place: dep-1.0.0/src/lib.rs:3\n") && text.contains(shown), "{text}");
    assert!(!text.contains("someone"), "{text}");
}

#[test]
fn reports_are_kept_apart_and_only_the_newest_stay() {
    let dir = tempfile::tempdir().unwrap();
    let folder = CrashFolder::new(&dir.path().join("crashes"));
    let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + seconds);
    let name = |path: PathBuf| path.file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(name(folder.save("a", true, at(0)).unwrap()), "crash-1800000000.txt");
    assert_eq!(name(folder.save("b", true, at(0)).unwrap()), "crash-1800000000-2.txt");
    for seconds in 1..=11 {
        folder.save("c", false, at(seconds)).unwrap();
    }
    let has = |name: &str| dir.path().join("crashes").join(name).exists();
    assert!(has("crash-1800000000.txt"), "errors do not push out crashes");
    assert!(!has("error-1800000001.txt"));
    assert!(has("error-1800000002.txt") && has("error-1800000011.txt"));
}

#[test]
fn a_crash_is_told_once_and_an_error_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let folder = CrashFolder::new(dir.path());
    folder.save("a", false, SystemTime::UNIX_EPOCH).unwrap();
    assert!(!folder.take_unseen());
    folder.save("b", true, SystemTime::UNIX_EPOCH).unwrap();
    assert!(folder.take_unseen());
    assert!(!folder.take_unseen());
}

const CHILD: &str = "KOMA_TEST_CRASH_FOLDER";

#[test]
fn the_hook_reports_panics_of_all_threads() {
    if let Some(folder) = env::var_os(CHILD) {
        install_hook(CrashFolder::new(Path::new(&folder)), "0.1.0");
        let worker = thread::Builder::new().name("koma-jobs".to_owned());
        worker.spawn(|| panic!("in a worker /films/Glass Harbour.mkv")).unwrap().join().unwrap_err();
        catch_unwind(|| panic!("in the interface")).unwrap_err();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .args(["crash::tests::the_hook_reports_panics_of_all_threads", "--exact", "--nocapture"])
        .env(CHILD, dir.path())
        .output()
        .unwrap();
    assert!(child.status.success());
    let texts: Vec<(String, String)> = fs::read_dir(dir.path()).unwrap().map(|entry| {
        let entry = entry.unwrap();
        (entry.file_name().into_string().unwrap(), fs::read_to_string(entry.path()).unwrap())
    }).collect();
    let find = |start: &str| texts.iter().find(|(name, _)| name.starts_with(start)).unwrap().1.as_str();
    assert!(find("error-").contains("thread: koma-jobs\nended Koma: no\n"), "{}", find("error-"));
    assert!(find("crash-").contains("ended Koma: yes\n"), "{}", find("crash-"));
    assert!(find("crash-").contains("message: in the interface\n\n"));
    let printed = String::from_utf8_lossy(&child.stderr);
    assert!(printed.contains("message: in a worker \n"), "{printed}");
    for text in texts.iter().map(|(_, text)| text.as_str()).chain([&*printed]) {
        assert!(!text.contains("Glass Harbour"), "{text}");
    }
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app crash`. Expected: does not compile.
- [ ] **Step 3:** Implement the interface with `std::panic::set_hook`, `PanicHookInfo` and `Backtrace::force_capture` (all in Rust 1.95).
- [ ] **Step 4:** Run `cargo test -p koma-app crash`. Expected: PASS.
- [ ] **Step 5:** Commit

```
feat(app): write crash reports

- tell a crash from a caught panic of a worker
- cut messages at the first quote or path
- leave out the folders of the build
- keep the last ten of each kind
```

### Task 7: The session marker

**Files:**
- Create: `crates/koma-app/src/session.rs`, `crates/koma-app/src/session/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`

**Interfaces:**
- Produces:

```rust
/// The file `session` in the data folder: there while Koma runs. Use it only while the instance lock is held.
pub struct Session { /* marker: PathBuf */ }

/// How the last run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Previous {
    /// Runs in a row that ended before they had started.
    pub failed_starts: u32,
    /// The last run left its marker: a crash, a kill or a power cut.
    pub cut_short: bool,
}
impl Previous { /* true from two failed starts on (ADR-0028) */ pub fn offer_safe_mode(self) -> bool; }

impl Session {
    pub fn begin(folder: &Path) -> (Session, Previous);
    /// Koma has started: the next crash is not one of the start.
    pub fn started(&self);
    pub fn end(self);
}
```

The marker holds `starting <n>` or `running`. Native crashes leave no report, so every start that did not finish counts. Unknown content counts as `running`. An error of the disk is logged by its `ErrorKind` and does not
stop Koma.

- [ ] **Step 1: Write the failing tests**

```rust
const CLEAN: Previous = Previous { failed_starts: 0, cut_short: false };

#[test]
fn an_orderly_end_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (session, previous) = Session::begin(dir.path());
    assert_eq!(previous, CLEAN);
    session.started();
    session.end();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(Session::begin(dir.path()).1, CLEAN);
}

#[test]
fn starts_that_fail_in_a_row_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let begin = || Session::begin(dir.path()).1;
    let failed = |failed_starts| Previous { failed_starts, cut_short: true };
    assert_eq!([begin(), begin(), begin()], [CLEAN, failed(1), failed(2)]);
    assert_eq!([CLEAN, failed(1), failed(2), failed(3)].map(Previous::offer_safe_mode), [false, false, true, true]);
}

#[test]
fn a_crash_after_the_start_ends_the_row() {
    let dir = tempfile::tempdir().unwrap();
    drop(Session::begin(dir.path()));
    Session::begin(dir.path()).0.started();
    assert_eq!(Session::begin(dir.path()).1, Previous { failed_starts: 0, cut_short: true });
}

#[test]
fn unknown_content_is_no_failed_start() {
    for content in ["", "starting", "starting x", "starting -1"] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("session"), content).unwrap();
        assert_eq!(Session::begin(dir.path()).1, Previous { failed_starts: 0, cut_short: true }, "{content}");
    }
}

#[test]
fn a_marker_that_cannot_be_written_stops_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (session, previous) = Session::begin(&dir.path().join("missing"));
    assert_eq!(previous, CLEAN);
    session.started();
    session.end();
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app session`. Expected: does not compile.
- [ ] **Step 3:** Implement the interface. `Session` has no `Drop`: a dropped one stands for a crash.
- [ ] **Step 4:** Run `cargo test -p koma-app session`. Expected: PASS.
- [ ] **Step 5:** Commit

```
feat(app): notice when the last run was cut short

- count failed starts in a row for safe mode
```

### Task 8: Look at `user.db` before it is opened

**Files:**
- Modify: `crates/koma-db/src/databases.rs`, `crates/koma-db/src/lib.rs`, `crates/koma-db/README.md`
- Test: `crates/koma-db/src/databases/tests.rs`

`Databases::open` creates a missing `user.db` and tells only that one time that backups exist. A kill while Koma asks would lose the question, so it has to be asked before.

**Interfaces:**
- Produces:

```rust
/// What lies in the place of `user.db` before [`Databases::open`] touches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserFile {
    /// There is no file, or an empty one, and no restored one that waits to take its place.
    pub missing: bool,
    pub backups: usize,
}

/// Reads names and sizes only. Changes and creates nothing.
///
/// # Errors
/// [`DbError::Io`] when the folder of the backups or the file cannot be read.
pub fn look_at_user(folder: &Path) -> Result<UserFile, DbError>;
```

A pending `user.db.restored` counts only when `user.db` does not exist: `open` deletes it beside an empty one.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn looking_creates_nothing() {
    let folder = Folder::new();
    assert_eq!(look_at_user(&folder.data()), Ok(UserFile { missing: true, backups: 0 }));
    assert!(!folder.data().exists());
}

#[test]
fn a_user_file_that_is_gone_or_empty_is_missing() {
    let folder = Folder::with_backup("old");
    assert_eq!(look_at_user(&folder.data()), Ok(UserFile { missing: false, backups: 1 }));
    fs::write(folder.path("user.db"), "").unwrap();
    assert_eq!(look_at_user(&folder.data()), Ok(UserFile { missing: true, backups: 1 }));
    fs::write(folder.path(RESTORED), "x").unwrap();
    assert_eq!(look_at_user(&folder.data()).map(|user| user.missing), Ok(true));
    fs::remove_file(folder.path("user.db")).unwrap();
    assert_eq!(look_at_user(&folder.data()).map(|user| user.missing), Ok(false));
    fs::remove_file(folder.path(RESTORED)).unwrap();
    assert_eq!(look_at_user(&folder.data()).map(|user| user.missing), Ok(true));
}

#[test]
fn backups_that_cannot_be_listed_are_an_error_and_not_none() {
    let folder = Folder::new();
    fs::create_dir_all(folder.data()).unwrap();
    fs::write(folder.path("backups"), "").unwrap();
    assert!(matches!(look_at_user(&folder.data()), Err(DbError::Io(_))));
}
```

- [ ] **Step 2:** Run `cargo test -p koma-db look_at_user`. Expected: does not compile.
- [ ] **Step 3:** Implement and export both.
- [ ] **Step 4:** Run `cargo test -p koma-db`. Expected: PASS.
- [ ] **Step 5:** Commit

```
feat(db): tell a missing user.db before opening

- let the program ask before a new file is made
```

### Task 9: Start-up

**Files:**
- Create: `crates/koma-app/src/startup.rs`, `crates/koma-app/src/startup/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`, `crates/koma-app/Cargo.toml` (`koma-core`, `koma-db`, `koma-platform` as path dependencies)

**Interfaces:**
- Consumes: `InstanceLock::acquire(&Path) -> Result<InstanceLock, InstanceError>`, `koma_db::{Backup, Databases, DbError, DbFile, UserFile, look_at_user, restore_backup, set_aside}`
- Produces:

```rust
/// The data folder, held by this process alone. What opens a database takes it, so the lock always comes first.
pub struct DataFolder { /* folder: PathBuf, lock: InstanceLock */ }
/// Written by hand, not derived: prints `DataFolder { .. }`, because the path holds the user's name.
impl fmt::Debug for DataFolder {}
impl DataFolder {
    pub fn take(folder: &Path) -> Result<DataFolder, InstanceError>;
    pub fn path(&self) -> &Path;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause { Damaged, Missing }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question { pub cause: Cause, pub can_restore: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer { Restore, StartEmpty, Quit }

/// What to do next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step { Look, Open, Ask(Question), Restore, SetAside, Run(Option<Backup>), Quit, Fail(DbError) }
/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Looked(Result<UserFile, DbError>), Opened(Result<(), DbError>), Answered(Answer),
    Restored(Result<Backup, DbError>), SetAside(Result<(), DbError>),
}
pub struct Startup { /* the question that is open, whether a restore failed, and the backup that was restored */ }
impl Startup {
    pub fn new() -> Startup;   // the first step is Step::Look
    pub fn next(&mut self, event: Event) -> Step;
}

/// The open databases, and which backup took the place of `user.db`: its number and date are to be told to the user.
pub struct Opened { pub databases: Databases, pub restored: Option<Backup> }

/// Runs the machine over the real files. `ask` may block. `None`: the user quits.
pub fn open_databases(data: &DataFolder, ask: &mut dyn FnMut(Question) -> Answer) -> Result<Option<Opened>, DbError>;
```

Transitions (everything not listed cannot happen in the driver; the machine answers `Quit` to it):

| Event | Step |
|---|---|
| `Looked(Ok)`, file there, or missing without backups | `Open` |
| `Looked(Ok)`, missing with backups | `Ask(Missing, can_restore: true)` |
| `Opened(Ok)` | `Run` with the backup of the last `Restored(Ok)`, if nothing was set aside after it |
| `Opened(Err(Damaged(User) or Foreign(User)))` | `Ask(Damaged, can_restore: true)` if there are backups, `false` without any or when the file is one just restored |
| `Answered(Restore)` and it can | `Restore`; if it cannot, the same question again |
| `Answered(StartEmpty)` | `SetAside` after `Damaged` or after any restore that failed, else `Open` |
| `Answered(Quit)` | `Quit` |
| `Restored(Ok)`, `SetAside(Ok)` | `Open` |
| `Restored(Err)` with `NoBackup`, `Damaged`, `Newer` or `Foreign` | the same question, `can_restore: false`: no backup is usable |
| `Restored(Err)` with `Io`, `Sqlite` or anything else | the same question, `can_restore: true`: it may work at the next try |
| `Looked(Err)`, `SetAside(Err)`, `Opened(Err)` with anything else | `Fail` with that error |

`restore_backup` passes over backups that are damaged, foreign or too new and stops at every other error, so the kind of the error tells whether another try makes sense. When only its last move fails, `user.db.restored` stays, and the next
`Databases::open` would put it in place. `set_aside` deletes it and accepts that `user.db` is missing. So starting empty goes through it after every failed restore. Quitting leaves it: the user had chosen to restore.

- [ ] **Step 1: Write the failing tests** — the table first, one row per transition, then the driver:

```rust
const USER: DbError = DbError::Damaged(DbFile::User);
const FULL: DbError = DbError::Io(io::ErrorKind::StorageFull);
const BACKUP: Backup = Backup { number: 1, made: SystemTime::UNIX_EPOCH };

fn newer() -> DbError { DbError::Newer { file: DbFile::User, schema: 9, koma: "9.0.0".to_owned() } }

fn steps(events: &[Event]) -> Vec<Step> {
    let mut startup = Startup::new();
    events.iter().map(|event| startup.next(event.clone())).collect()
}
fn looked(missing: bool, backups: usize) -> Event { Event::Looked(Ok(UserFile { missing, backups })) }
fn ask(cause: Cause, can_restore: bool) -> Step { Step::Ask(Question { cause, can_restore }) }

#[test]
fn sound_files_open_without_a_question() {
    for start in [looked(false, 0), looked(false, 3), looked(true, 0)] {
        assert_eq!(steps(&[start, Event::Opened(Ok(()))]), [Step::Open, Step::Run(None)]);
    }
}

#[test]
fn a_missing_file_with_backups_is_asked_for_first() {
    let asked = ask(Cause::Missing, true);
    let restored = [looked(true, 1), Event::Answered(Answer::Restore), Event::Restored(Ok(BACKUP)), Event::Opened(Ok(()))];
    assert_eq!(steps(&restored), [asked.clone(), Step::Restore, Step::Open, Step::Run(Some(BACKUP))]);
    assert_eq!(steps(&[looked(true, 1), Event::Answered(Answer::StartEmpty)]), [asked.clone(), Step::Open]);
    assert_eq!(steps(&[looked(true, 1), Event::Answered(Answer::Quit)]), [asked, Step::Quit]);
}

#[test]
fn a_damaged_file_is_set_aside_only_when_the_user_says_so() {
    for error in [USER, DbError::Foreign(DbFile::User)] {
        let events = [looked(false, 0), Event::Opened(Err(error)), Event::Answered(Answer::Restore), Event::Answered(Answer::StartEmpty), Event::SetAside(Ok(()))];
        let asked = ask(Cause::Damaged, false);
        assert_eq!(steps(&events), [Step::Open, asked.clone(), asked, Step::SetAside, Step::Open]);
    }
}

/// Both causes, each with backups, up to the answer that asks for a restore.
fn restoring() -> [(Cause, Vec<Event>); 2] {
    let restore = Event::Answered(Answer::Restore);
    [
        (Cause::Missing, vec![looked(true, 2), restore.clone()]),
        (Cause::Damaged, vec![looked(false, 2), Event::Opened(Err(USER)), restore]),
    ]
}

#[test]
fn backups_that_cannot_be_used_are_not_offered_again() {
    for (cause, start) in restoring() {
        for error in [DbError::NoBackup, USER, DbError::Foreign(DbFile::User), newer()] {
            let events = [start.clone(), vec![Event::Restored(Err(error.clone()))]].concat();
            assert_eq!(steps(&events).last(), Some(&ask(cause, false)), "{error:?}");
        }
    }
}

#[test]
fn a_restore_that_may_work_later_is_offered_again() {
    for (cause, start) in restoring() {
        for error in [FULL, DbError::Sqlite { file: DbFile::User, code: 5 }] {
            let again = [start.clone(), vec![Event::Restored(Err(error)), Event::Answered(Answer::Restore), Event::Restored(Ok(BACKUP)), Event::Opened(Ok(()))]].concat();
            assert_eq!(steps(&again)[start.len()..], [ask(cause, true), Step::Restore, Step::Open, Step::Run(Some(BACKUP))]);
        }
    }
}

#[test]
fn starting_empty_after_a_failed_restore_goes_through_set_aside() {
    for (_, start) in restoring() {
        for error in [FULL, DbError::NoBackup] {
            let events = [start.clone(), vec![Event::Restored(Err(error)), Event::Answered(Answer::StartEmpty), Event::SetAside(Ok(())), Event::Opened(Ok(()))]].concat();
            assert_eq!(steps(&events)[start.len() + 1..], [Step::SetAside, Step::Open, Step::Run(None)]);
        }
    }
}

#[test]
fn a_restored_file_that_is_damaged_is_not_restored_again() {
    for (_, start) in restoring() {
        let events = [start.clone(), vec![Event::Restored(Ok(BACKUP)), Event::Opened(Err(USER)), Event::Answered(Answer::StartEmpty), Event::SetAside(Ok(())), Event::Opened(Ok(()))]].concat();
        assert_eq!(steps(&events)[start.len()..], [Step::Open, ask(Cause::Damaged, false), Step::SetAside, Step::Open, Step::Run(None)]);
    }
}

#[test]
fn other_errors_end_the_start() {
    assert_eq!(steps(&[Event::Looked(Err(FULL))]), [Step::Fail(FULL)]);
    for error in [FULL, newer(), DbError::Damaged(DbFile::Library)] {
        assert_eq!(steps(&[looked(false, 1), Event::Opened(Err(error.clone()))])[1], Step::Fail(error));
    }
    let aside = [looked(false, 0), Event::Opened(Err(USER)), Event::Answered(Answer::StartEmpty), Event::SetAside(Err(FULL))];
    assert_eq!(steps(&aside)[3], Step::Fail(FULL));
}

/// A data folder whose `user.db` is marked, with a backup of it.
fn marked() -> (TempDir, DataFolder) {
    let dir = tempfile::tempdir().unwrap();
    let data = DataFolder::take(dir.path()).unwrap();
    let databases = open_databases(&data, &mut |_| unreachable!()).unwrap().unwrap().databases;
    databases.user().set_first_start_notice_seen(true).unwrap();
    databases.close().unwrap();
    fs::create_dir_all(dir.path().join("backups")).unwrap();
    fs::copy(dir.path().join("user.db"), dir.path().join("backups/user-1.db")).unwrap();
    (dir, data)
}
fn is_marked(data: &DataFolder) -> bool {
    open_databases(data, &mut |_| unreachable!()).unwrap().unwrap().databases.user().first_start_notice_seen().unwrap()
}

#[test]
fn a_damaged_file_is_restored() {
    let (dir, data) = marked();
    fs::write(dir.path().join("user.db"), "damaged".repeat(1000)).unwrap();
    let mut asked = Vec::new();
    let opened = open_databases(&data, &mut |question| { asked.push(question); Answer::Restore }).unwrap().unwrap();
    assert!(opened.databases.user().first_start_notice_seen().unwrap());
    assert_eq!(opened.restored.unwrap().number, 1);
    assert_eq!(asked, [Question { cause: Cause::Damaged, can_restore: true }]);
    assert!(dir.path().join("user-1.corrupt").exists());
}

#[test]
fn starting_empty_after_a_failed_restore_sets_everything_aside() {
    let (dir, data) = marked();
    fs::remove_file(dir.path().join("user.db")).unwrap();
    // The highest number is taken, so nothing can be set aside and the restore fails with `Io`.
    let in_the_way = dir.path().join("user-4294967295.corrupt");
    fs::write(&in_the_way, "").unwrap();
    let left_over = dir.path().join("user.db.restored");
    let mut asked = Vec::new();
    let opened = open_databases(&data, &mut |question| {
        asked.push(question);
        if asked.len() == 1 {
            return Answer::Restore;
        }
        fs::remove_file(&in_the_way).unwrap();
        // As after a restore whose last step failed.
        fs::copy(dir.path().join("backups/user-1.db"), &left_over).unwrap();
        Answer::StartEmpty
    }).unwrap().unwrap();
    assert_eq!(asked, [Question { cause: Cause::Missing, can_restore: true }; 2]);
    assert!(!opened.databases.user().first_start_notice_seen().unwrap());
    assert!(opened.restored.is_none() && !left_over.exists());
}

#[test]
fn starting_empty_asks_only_once() {
    let (dir, data) = marked();
    fs::remove_file(dir.path().join("user.db")).unwrap();
    drop(open_databases(&data, &mut |_| Answer::StartEmpty).unwrap().unwrap());
    assert!(!is_marked(&data));
}

#[test]
fn quitting_at_the_question_changes_nothing() {
    let (dir, data) = marked();
    fs::remove_file(dir.path().join("user.db")).unwrap();
    for _ in 0..2 {
        let mut asked = 0;
        assert!(open_databases(&data, &mut |_| { asked += 1; Answer::Quit }).unwrap().is_none());
        assert_eq!(asked, 1, "the question comes again at the next start");
        assert!(!dir.path().join("user.db").exists());
    }
}

#[test]
fn only_one_process_takes_the_folder_and_debug_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let data = DataFolder::take(dir.path()).unwrap();
    assert_eq!(data.path(), dir.path());
    assert!(!format!("{data:?}").contains(dir.path().to_str().unwrap()));
    assert_eq!(DataFolder::take(dir.path()).unwrap_err(), InstanceError::AlreadyRunning);
    drop(data);
    assert!(DataFolder::take(dir.path()).is_ok());
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app startup`. Expected: does not compile.
- [ ] **Step 3:** Implement the interface. Log what was found (`library_state`, `user_state`), each question and answer, and the number and date of a restored backup at `info`; they hold no names.
  `koma-db` and `koma-platform` are new dependencies, so repeat the check of the shared test build from task 5: `cargo test --workspace --no-run`, then `cargo test -p koma-app --tests --no-run` must build workspace crates only.
- [ ] **Step 4:** Run `cargo test -p koma-app startup`. Expected: PASS. Count the mutants so far (Global Constraints).
- [ ] **Step 5:** Commit

```
feat(app): open the databases at the start

- take the instance lock first
- ask before a lost or damaged user.db is replaced
- offer a failed restore again if it may work later
- tell which backup was restored
```

### Task 10: Shutdown

**Files:**
- Create: `crates/koma-app/src/shutdown.rs`, `crates/koma-app/src/shutdown/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`

**Interfaces:**
- Produces:

```rust
/// ADR-0066: Koma ends after this time in any case.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(3);

/// The stages, in the order in which they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage { Commands, Playback, Workers, Pictures, Player, Databases, Window, End }

pub struct Shutdown<'a> { /* limit, clock, begun: Option<Duration>, steps: Vec<(Stage, Box<dyn FnOnce(Duration) + 'a>)> */ }
impl<'a> Shutdown<'a> {
    /// `clock` tells the time since any fixed moment.
    pub fn new(limit: Duration, clock: &'a dyn Fn() -> Duration) -> Shutdown<'a>;
    /// Adds what to do in `stage`. It gets the time that is left. Steps of one stage run in the order they were added.
    pub fn on(&mut self, stage: Stage, step: impl FnOnce(Duration) + 'a);
    /// Runs the steps up to and with `last` that have not run yet, and returns the stages in which one panicked. The time counts from the first call.
    pub fn run_through(&mut self, last: Stage) -> Vec<Stage>;
}

/// Starts the thread `koma-watchdog`, which calls `expired` after `limit`. Nothing disarms it: it ends with the process.
pub fn start_watchdog(limit: Duration, expired: impl FnOnce() + Send + 'static) -> io::Result<()>;
```

Steps run on the calling thread, because Slint's images and the window belong to it. The time that is left never goes below zero.

`run_through` exists because a window ends in parts (ADR-0066): the close request runs the stages up to `Workers` while the event loop still runs, Slint's teardown runs `Pictures`, and the rest follows after the event loop. This pull request
calls it once, with `End`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn stages_run_in_their_order_and_get_the_time_that_is_left() {
    let now = Cell::new(Duration::from_secs(100));
    let seen = RefCell::new(Vec::new());
    let clock = || now.get();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    let mut add = |stage, name: &'static str, takes| {
        let (now, seen) = (&now, &seen);
        shutdown.on(stage, move |left: Duration| {
            seen.borrow_mut().push((name, left.as_millis()));
            now.set(now.get() + Duration::from_millis(takes));
        });
    };
    add(Stage::End, "lock", 0);
    add(Stage::Player, "player", 2_100);
    add(Stage::Workers, "jobs", 300);
    add(Stage::Pictures, "renderer", 0);
    add(Stage::Workers, "scan", 200);
    add(Stage::Databases, "databases", 900);
    assert_eq!(shutdown.run_through(Stage::End), []);
    let expected = [("jobs", 3_000), ("scan", 2_700), ("renderer", 2_500), ("player", 2_500), ("databases", 400), ("lock", 0)];
    assert_eq!(*seen.borrow(), expected);
}

#[test]
fn a_close_request_runs_the_first_stages_and_the_rest_follows_once() {
    let now = Cell::new(Duration::ZERO);
    let seen = RefCell::new(Vec::new());
    let clock = || now.get();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    for stage in [Stage::Player, Stage::Commands, Stage::Pictures, Stage::Workers] {
        let seen = &seen;
        shutdown.on(stage, move |left: Duration| seen.borrow_mut().push((stage, left.as_secs())));
    }
    now.set(Duration::from_secs(50)); // the clock of the shutdown begins with its first stage
    shutdown.run_through(Stage::Workers);
    assert_eq!(*seen.borrow(), [(Stage::Commands, 3), (Stage::Workers, 3)]);
    now.set(Duration::from_secs(51));
    shutdown.run_through(Stage::Workers);
    shutdown.run_through(Stage::End);
    assert_eq!(seen.borrow()[2..], [(Stage::Pictures, 2), (Stage::Player, 2)]);
}

#[test]
fn the_renderer_goes_before_the_player_and_the_lock_last() {
    use Stage::{Commands, Databases, End, Pictures, Playback, Player, Window, Workers};
    let mut stages = [End, Window, Databases, Player, Pictures, Workers, Playback, Commands];
    stages.sort();
    assert_eq!(stages, [Commands, Playback, Workers, Pictures, Player, Databases, Window, End]);
}

#[test]
fn a_panic_in_a_stage_does_not_stop_the_rest() {
    let ran = Cell::new(false);
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &|| Duration::ZERO);
    shutdown.on(Stage::Player, |_| panic!("made up"));
    shutdown.on(Stage::Databases, |_| ran.set(true));
    assert_eq!(shutdown.run_through(Stage::End), [Stage::Player]);
    assert!(ran.get());
}

#[test]
fn an_expired_watchdog_calls_its_function() {
    let (tell, told) = channel();
    start_watchdog(Duration::ZERO, move || tell.send(()).unwrap()).unwrap();
    told.recv().unwrap();
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app shutdown`. Expected: does not compile.
- [ ] **Step 3:** Implement the interface.
- [ ] **Step 4:** Run `cargo test -p koma-app shutdown`. Expected: PASS.
- [ ] **Step 5:** Commit

```
feat(app): add the shutdown sequence

- run the stages in the order of ADR-0066
- go on when a stage panics
- end the process after three seconds
```

### Task 11: Join the parts

**Files:**
- Create: `crates/koma-app/src/run.rs`, `crates/koma-app/src/run/tests.rs`
- Modify: `crates/koma-app/src/lib.rs`, `crates/koma-app/src/main.rs`, `crates/koma-app/README.md`
- Modify: `docs/testing/coverage-exclusions.md` (the reason for `main.rs`), `docs/privacy.md` (the folders of task 2, in place of "the exact folders per OS are listed here when they are fixed in phase 1"),
  `docs/architecture/overview.md` (`koma-app`, `koma-core`, `koma-platform`, `koma-db`), `docs/progress.md`, `docs/verify-register.md` (V-117), the comment on version 1 in `crates/koma-db/src/schema.rs`

**Interfaces:**
- Consumes: everything above
- Produces:

```rust
/// What the program takes from outside, so that a test can give its own.
pub struct Host<'a> {
    pub dirs: &'a dyn Fn() -> Result<AppDirs, DirsError>,
    pub on_panic: &'a dyn Fn(CrashFolder, &str),
    pub subscribe: &'a dyn Fn(LogLines, Level),
    pub ask: &'a dyn Fn(Question) -> Answer,
    /// Called on the watchdog's thread 3 s after the shutdown began, unless the process has ended by then.
    pub expired: fn(),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended { Normally, AlreadyRunning, Quit }

/// Starts Koma and ends it again. Pull request 2 shows the window between the two.
pub fn run(launch: &Launch, version: &str, host: &Host<'_>) -> anyhow::Result<Ended>;
/// The exit code and the line for the terminal: `Koma <version>`, or why it did not start (exit code 1).
pub fn finish(ended: anyhow::Result<Ended>, version: &str, out: &mut dyn Write) -> ExitCode;
```

Order in `run`: folders → `on_panic` → `DataFolder::take` → log (`LogFiles`, `LogThread`, `subscribe`; without a usable folder Koma goes on without) → `Session::begin` and `take_unseen` → `open_databases` → `started` → shutdown with the
stages `Databases` (`close`) and `End` (`Session::end`). The log thread and the lock end after the shutdown sequence, the lock last. When the start fails or the user quits, the session ends in an orderly way too: only a crash leaves the marker.
`main.rs` passes `AppDirs::locate`, `crash::install_hook`, `logging::subscribe`, `|_| Answer::Quit` (there is no window to ask in, and nothing may be replaced without an answer) and `|| std::process::abort()`.

**The watchdog** starts directly before the first stage of the shutdown, also when the start failed or the user quit, and stays armed until the process is gone. `run` does not stop it on return: the C exit handlers that run after `main` (drivers, sound, Skia) can hang too.
`abort` and not `exit`, because `exit` runs those same handlers ([ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md)). It does not start for a second launch, which has nothing to end. If its thread cannot be started, the shutdown goes on without it.
In the tests `expired` does nothing, so a watchdog that is left over from a test harms no other.

- [ ] **Step 1: Write the failing tests**

```rust
struct Case { dir: TempDir, subscribed: RefCell<Vec<Level>>, asked: Cell<u32> }
impl Case {
    fn new() -> Case { /* an empty temporary folder */ }
    fn dirs(&self) -> AppDirs { /* data, cache, logs and crashes below dir */ }
    /// Runs with fakes that record; `ask` answers Quit and `expired` does nothing.
    fn run(&self, launch: &Launch) -> anyhow::Result<Ended> { /* ... */ }
}

#[test]
fn a_run_opens_the_databases_and_leaves_no_marker() {
    let case = Case::new();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::Normally);
    let dirs = case.dirs();
    assert!(dirs.data.join("user.db").exists() && dirs.data.join("library.db").exists());
    assert!(!dirs.data.join("session").exists());
    assert_eq!(*case.subscribed.borrow(), [Level::INFO]);
    assert!(DataFolder::take(&dirs.data).is_ok(), "the lock is free again");
}

#[test]
fn the_log_level_comes_from_the_command_line() {
    let case = Case::new();
    case.run(&Launch { log_level: Some(Level::DEBUG), ..Launch::default() }).unwrap();
    assert_eq!(*case.subscribed.borrow(), [Level::DEBUG]);
}

#[test]
fn a_second_launch_touches_nothing() {
    let case = Case::new();
    let dirs = case.dirs();
    let first = DataFolder::take(&dirs.data).unwrap();
    fs::write(dirs.data.join("session"), "running").unwrap();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::AlreadyRunning);
    assert_eq!(fs::read_to_string(dirs.data.join("session")).unwrap(), "running");
    assert!(!dirs.logs.exists() && !dirs.data.join("user.db").exists());
    assert!(case.subscribed.borrow().is_empty());
    drop(first);
}

#[test]
fn an_unusable_log_folder_does_not_stop_koma() {
    let case = Case::new();
    fs::write(case.dirs().logs, "a file in the way").unwrap();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::Normally);
    assert!(case.subscribed.borrow().is_empty());
}

#[test]
fn quitting_at_the_question_is_an_orderly_end() {
    let case = Case::new();
    let backups = case.dirs().data.join("backups");
    fs::create_dir_all(&backups).unwrap();
    fs::write(backups.join("user-1.db"), "").unwrap();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::Quit);
    assert_eq!(case.asked.get(), 1);
    assert!(!case.dirs().data.join("session").exists());
}

#[test]
fn errors_name_no_path() {
    let case = Case::new();
    fs::write(case.dirs().data, "a file in the way").unwrap();
    let error = format!("{:#}", case.run(&Launch::default()).unwrap_err());
    assert!(!error.contains(case.dir.path().to_str().unwrap()), "{error}");
}

#[test]
fn the_terminal_hears_how_it_ended() {
    let said = |ended| { let mut out = Vec::new(); let code = finish(ended, "0.1.0", &mut out); (code, String::from_utf8(out).unwrap()) };
    assert_eq!(said(Ok(Ended::Normally)), (ExitCode::SUCCESS, "Koma 0.1.0\n".to_owned()));
    assert_eq!(said(Ok(Ended::AlreadyRunning)), (ExitCode::FAILURE, "Koma is already running.\n".to_owned()));
    let quit = "Koma did not start: user.db is missing or damaged. Nothing was changed.\n";
    assert_eq!(said(Ok(Ended::Quit)), (ExitCode::FAILURE, quit.to_owned()));
    assert_eq!(said(Err(anyhow::anyhow!("made up"))), (ExitCode::FAILURE, "error: made up\n".to_owned()));
}

const CHILD: &str = "KOMA_TEST_RUN_FOLDER";

#[test]
fn the_real_log_holds_no_file_name() {
    // In the child: run with logging::subscribe and the file "/films/Glass Harbour.mkv", below the folder in CHILD.
    // Here: start the child as in task 6, then:
    let log = fs::read_to_string(logs.join("koma.log")).unwrap();
    let file = Redacted::path(Path::new("/films/Glass Harbour.mkv")).to_string();
    assert!(log.contains(&file), "{log}");
    assert!(log.contains("0.1.0") && !log.contains("Glass"), "{log}");
}
```

- [ ] **Step 2:** Run `cargo test -p koma-app run`. Expected: does not compile.
- [ ] **Step 3:** Implement `run` and `finish`, and wire `main.rs` without a branch. Log at the start: version, `safe_mode`, the file as `Redacted::path`, `Previous`, and whether the last run crashed. Safe mode has no effect yet.
- [ ] **Step 4:** Run `cargo test -p koma-app`. Expected: PASS. Then by hand, with folders of its own so that no real data is touched:

```sh
eval "$(cargo xtask ffmpeg env)"
T=$(mktemp -d)
env XDG_DATA_HOME="$T/data" XDG_CACHE_HOME="$T/cache" XDG_STATE_HOME="$T/state" cargo run -p koma-app
find "$T" -type f
cargo run -p koma-app -- --check-runtime
```

  Expected: `Koma 0.1.0`; `koma.lock`, `koma-db.lock`, `user.db`, `library.db` and `logs/koma.log`, no `session`; the report of the runtime check as before.

- [ ] **Step 5:** Update the documents listed above. V-117 stays open unless it was checked in a Flatpak.
- [ ] **Step 6:** Stage the new files and run `cargo xtask ci --base origin/main`. Expected: every gate passes, 100 % coverage, no missed mutant.
- [ ] **Step 7:** Commit

```
feat(app): start and end without a window

- join lock, log, databases and shutdown
- start without a log if its folder is unusable
- list the folders on the privacy page
```

- [ ] **Step 8:** Open the pull request with the gate summary, get the independent review of the whole branch ([ADR-0036](../../adr/0036-review-requirement-with-one-maintainer.md)), fix what it finds, and merge when all checks are green.

## Left for later pull requests
- The question as a sheet, the crash notice, handing the file to the first instance, and the end-of-start mark after the first frame: pull request 2.
- What safe mode does, "Export diagnostics…" and the setting for the log level: pull request 20. FFmpeg's own log stays silent until then.
- `check_files` after the first frame: pull request 2, with the first worker thread. The same pull request keeps the databases and the lock until the process ends when a worker was not joined (ADR-0066), and
  runs the first three stages in the close request.
- Quitting while the restore question is open: pull request 2, which opens the databases on a worker and asks in a sheet. The worker waits for the answer and stage 3 waits for the worker, so stage 1 has to answer Quit, also to a question that
  comes after it; dropping the sender of the answers does both, when a closed channel means `Answer::Quit`. Stage 2 saves nothing while the databases are not open. Tests:
  `quitting_while_the_restore_question_is_open_ends_koma` (the opening worker is joined, `user.db` and the backups are unchanged) and `a_question_after_the_quit_is_answered_with_quit`.
- The wait for `koma-store` in stage 2, with tests that a failed save and a closed channel both end it, and that the other workers are interrupted before it: the pull request that adds `koma-store`.
- Telling the user which backup was restored, with its date (`Opened::restored`): pull request 2.
