# Phase 1 step 3a — the FFmpeg build — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** FFmpeg 9.1 and dav1d 1.5.5 (plus zlib 1.4 on Windows) built from pinned, checksum-verified sources by
`cargo xtask ffmpeg build` on Linux, Windows and macOS, cached in CI, used by every gate, and proven by a minimal
`koma-ffmpeg` crate whose tests load the build on all three OSes.

**Architecture:** A pin file (`xtask/ffmpeg.toml`) defines the build; its SHA-256 is the stamp and the CI cache key.
A new `xtask::ffmpeg` module holds pure functions (pin parsing, per-OS command lines, `config.h` and run-path checks,
environment) and one orchestrator that runs them through `System`. The gates refuse to start without a matching build
and pass its environment to every cargo command. `koma-ffmpeg` starts as a version check over `ffmpeg-sys-next`.

**Tech Stack:** Rust 1.95.0 (edition 2024); `ffmpeg-sys-next` =9.1.1; `thiserror` 2.0.21; FFmpeg 9.1, dav1d 1.5.5, zlib
1.4; meson, ninja, nasm; MSVC with MSYS2 on Windows; `actions/cache` v6.1.0, `ilammy/msvc-dev-cmd` v1.13.0
(2026-12-10 note: replaced by `Enter-VsDevShell` in the build step only, see ruling R12 in the local ledger and the xtask README's platform facts).

**Spec:** [step 3 design](../specs/2026-12-09-koma-ffmpeg-step3-design.md), sections "Design: 3a"; ADR-0019, ADR-0030,
ADR-0032, ADR-0033; AGENTS.md §3 and §6.

## Global Constraints
- LGPL only: never `--enable-gpl`, `--enable-version3` or `--enable-nonfree`; the build fails unless `config.h` holds
  `#define FFMPEG_LICENSE "LGPL version 2.1 or later"`.
- Pins (signatures checked 2026-12-09 against the keys named in the spec):
  - `https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz` — `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433`
  - `https://downloads.videolan.org/pub/videolan/dav1d/1.5.5/dav1d-1.5.5.tar.xz` — `ca96b1d0ba3f01f55de7231d775892b64994ba061aaeeaaa4f662a390b3abf9e`
  - `https://github.com/madler/zlib/releases/download/v1.4/zlib-1.4.tar.xz` — `4f11c512053d7bab8d9e9b89bde3575add3e4c50a383b42ef6cb837035fc5a7c`
- Folders (workspace-relative, git-ignored as `/.ffmpeg/`): `.ffmpeg/downloads`, `.ffmpeg/src`, `.ffmpeg/build`,
  `.ffmpeg/install`. Stamp `.ffmpeg/install/koma-ffmpeg.stamp` = lowercase SHA-256 hex of `xtask/ffmpeg.toml`'s bytes.
- No hardware decoders in this step; no system or prebuilt FFmpeg anywhere in the gate.
- xtask rules (xtask README): every decision in pure code unit-tested with `FakeSystem`; only `main.rs` and
  `real_system.rs` are excluded from coverage; output lines `[ok] …`, `[FAILED] …`, `[skipped] …`, ASCII only.
- `koma-ffmpeg`: `#![deny(unsafe_code)]`, `#![deny(missing_docs)]`, one `ffi` module with a justified
  `#[allow(unsafe_code)]`, a `// SAFETY:` comment on every `unsafe` block, `[lints] workspace = true`.
- Each task ends with `cargo xtask ci` passing and a commit per AGENTS.md §6 that ticks the task's checkboxes here.
- Third-party actions pinned by commit SHA with a `# vX (checked 2026-12-09)` comment (ADR-0030).

## Review Focus
1. **A half-finished earlier build** (`.ffmpeg/install` present, stamp missing or stale): the next build starts from
   clean folders and never reuses them. Task 3 pins it.
2. **A corrupt or truncated archive in `.ffmpeg/downloads`**: it is downloaded again; a second mismatch fails naming the
   file, the expected and the actual hash. Task 3 pins it.
3. **A workspace path with spaces** (`C:\Users\a b\koma`, `/home/a b/koma`): commands run through `sh -c` or MSYS2
   `bash` keep it one argument (Task 2), but FFmpeg's configure still splits pkg-config flags, so (2026-12-10, review
   finding I1) `ffmpeg build` refuses such a path up front.
4. **A machine with a system FFmpeg** (this one has Ubuntu's GPL 8.0.1): tests load the pinned build, never the system
   one. Task 5 pins it (run-time majors equal compiled ones; licence string is LGPL).
5. **Pins changed while an old build is cached**: `ci` refuses with a clear message instead of linking the old build.
   Task 4 pins it.

---

### Task 1: Pin file and parser

**Files:**
- Create: `xtask/ffmpeg.toml`, `xtask/src/ffmpeg/mod.rs`, `xtask/src/ffmpeg/pins.rs`
- Modify: `xtask/src/lib.rs` (`pub mod ffmpeg;`), `.gitignore` (`/.ffmpeg/` with a comment naming the spec)

**Interfaces:**
- Produces (`xtask::ffmpeg::pins`, re-exported from `xtask::ffmpeg`):
  - `pub const PINS_PATH: &str = "xtask/ffmpeg.toml";`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Archive { pub url: String, pub sha256: String }` with
    `pub fn file_name(&self) -> &str` (last URL segment) and `pub fn folder(&self) -> &str` (the file name without
    `.tar.xz`: the folder the archive unpacks to).
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Pins { pub revision: u32, pub ffmpeg: Archive, pub dav1d: Archive, pub zlib: Archive, pub configure: Vec<String>, pub configure_linux: Vec<String>, pub configure_macos: Vec<String>, pub configure_windows: Vec<String>, pub dav1d_options: Vec<String> }`
  - `pub fn parse_pins(text: &str) -> anyhow::Result<Pins>`
  - `pub fn stamp(pins_text: &str) -> String` (`tools::sha256_hex` of the bytes)
  - `impl Pins { pub fn configure_for(&self, os: HostOs) -> Vec<String> }` (common options, then the OS's)

- [x] **Step 1: Write `xtask/ffmpeg.toml`.** A header comment saying what defines the build, that `revision` is raised
  when a change in `xtask/src/ffmpeg/` changes the output, and that each hash was checked against the archive's
  signature on the date given (key fingerprints as in the spec; no e-mail addresses). Content:
  - `revision = 1`; tables `[ffmpeg]`, `[dav1d]` and `[zlib]` (comment: Windows only) with `url` and `sha256` from
    Global Constraints; `[dav1d]` also has `options = ["--buildtype=release", "--libdir=lib", "-Ddefault_library=shared", "-Denable_tools=false", "-Denable_tests=false"]`.
  - `[configure]`: `common` = `--enable-shared`, `--disable-static`, `--disable-programs`, `--disable-doc`,
    `--disable-network`, `--disable-protocols`, `--disable-devices`, `--disable-avdevice`, `--disable-avfilter`,
    `--disable-swscale`, `--disable-swresample`, `--disable-encoders`, `--disable-muxers`, `--disable-filters`,
    `--disable-autodetect`, `--enable-libdav1d`, `--enable-zlib`, `--extra-version=koma`; `linux` = `--enable-pthreads`
    and the TOML literal string `'--extra-ldsoflags=-Wl,-rpath,\\\$\$\$\$ORIGIN'` (exactly these characters; the
    spec explains the escaping); `macos` = `--enable-pthreads`, `--install-name-dir=@rpath`,
    `--extra-ldsoflags=-Wl,-rpath,@loader_path`; `windows` = `--toolchain=msvc`, `--enable-w32threads`.

- [x] **Step 2: Write the failing tests** in `pins.rs`:

```rust
const REAL: &str = include_str!("../../ffmpeg.toml");

#[test]
fn the_real_pin_file_parses() {
    let pins = parse_pins(REAL).unwrap();
    assert_eq!(pins.ffmpeg.folder(), "ffmpeg-9.1");
    assert_eq!(pins.dav1d.file_name(), "dav1d-1.5.5.tar.xz");
    assert_eq!(pins.zlib.folder(), "zlib-1.4");
    assert!(pins.configure.contains(&"--disable-autodetect".to_owned()));
    for forbidden in ["--enable-gpl", "--enable-nonfree", "--enable-version3"] {
        assert!(!REAL.contains(forbidden));
    }
}

#[test]
fn configure_for_puts_common_options_first() {
    let pins = parse_pins(REAL).unwrap();
    let linux = pins.configure_for(HostOs::Linux);
    assert_eq!(&linux[..pins.configure.len()], pins.configure.as_slice());
    assert!(linux.contains(&"--enable-pthreads".to_owned()));
    assert!(pins.configure_for(HostOs::Windows).contains(&"--toolchain=msvc".to_owned()));
    assert!(pins.configure_for(HostOs::MacOs).contains(&"--install-name-dir=@rpath".to_owned()));
}

#[test]
fn a_missing_key_is_named() {
    let text = REAL.replace("[dav1d]", "[dav1dx]");
    assert!(parse_pins(&text).unwrap_err().to_string().contains("dav1d.url"));
}

#[test]
fn hashes_must_be_64_lowercase_hex() {
    let text = REAL.replacen("1a4d394a", "1A4D394A", 1);
    assert!(parse_pins(&text).unwrap_err().to_string().contains("ffmpeg.sha256"));
}

#[test]
fn urls_must_be_https_tar_xz() {
    let text = REAL.replacen("https://ffmpeg.org", "http://ffmpeg.org", 1);
    assert!(parse_pins(&text).unwrap_err().to_string().contains("ffmpeg.url"));
}

#[test]
fn the_stamp_is_the_hash_of_the_text() {
    assert_eq!(stamp(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_ne!(stamp(REAL), stamp(&REAL.replace("revision = 1", "revision = 2")));
}
```

- [x] **Step 3: Run** `cargo test -p xtask ffmpeg::pins` — Expected: compile errors for the missing items.
- [x] **Step 4: Implement** `parse_pins`, `stamp`, `Archive` and `configure_for` with `toml::Table` as in `identity.rs`;
  errors name the dotted key (`ffmpeg.sha256`); a URL must start with `https://` and end with `.tar.xz`.
- [x] **Step 5: Run** `cargo test -p xtask` — Expected: PASS. Then `cargo xtask ci` — Expected: every gate `[ok]`.
- [x] **Step 6: Commit** `build(xtask): pin the ffmpeg build sources`.

### Task 2: Build recipe (pure)

**Files:**
- Create: `xtask/src/ffmpeg/recipe.rs`

**Interfaces:**
- Consumes: `Pins`, `HostOs`.
- Produces (`xtask::ffmpeg::recipe`):
  - Constants `DOWNLOADS`, `SRC`, `BUILD`, `INSTALL`, `STAMP` with the paths in Global Constraints.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Step { pub program: String, pub args: Vec<String> }`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Shell { pub program: String, pub login: bool }` and
    `pub fn shell(os: HostOs, msys2_root: &str) -> Shell`: `sh` (not login) on Linux and macOS,
    `<msys2_root>\usr\bin\bash.exe` (login) on Windows.
  - `pub fn in_dir(shell: &Shell, dir: &str, command: &[String]) -> Step`: program = the shell; args = `-l` when login,
    then `-c`, the script `cd "$1" && shift && exec "$@"`, `sh` (as `$0`), `dir` and the command's words, so no word
    needs quoting.
  - `pub fn msys_path(path: &str) -> String`: `C:\a b\c` → `/c/a b/c`; `d:/x` → `/d/x`; other paths unchanged.
  - `pub fn dav1d_steps(pins: &Pins, root: &str) -> Vec<Step>`: `meson setup <root>/.ffmpeg/build/dav1d <root>/.ffmpeg/src/dav1d-1.5.5 --prefix=<root>/.ffmpeg/install <options…>`,
    then `meson install -C <root>/.ffmpeg/build/dav1d` (platform separators throughout).
  - `pub fn zlib_steps(pins: &Pins, root: &str) -> Vec<Step>` (Windows): `cmake -S <src>\zlib-1.4 -B <build>\zlib -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=<install>`
    plus zlib 1.4's option for a static-only build (read its `CMakeLists.txt` in `.ffmpeg/src` or the archive),
    `cmake --build <build>\zlib`, `cmake --install <build>\zlib`. FFmpeg's `-lz` becomes `z.lib` under MSVC, so the
    orchestrator copies the installed static library to `.ffmpeg/install/lib/z.lib`; its name comes from
    `pub fn zlib_static_name(lib_listing: &[String]) -> Option<String>` (the first `*.lib` other than `z.lib`).
  - `pub fn ffmpeg_steps(os: HostOs, pins: &Pins, root: &str, jobs: usize, shell: &Shell) -> Vec<Step>`: each through
    `in_dir` in `<root>/.ffmpeg/src/ffmpeg-9.1` (MSYS form on Windows): `./configure --prefix=<install> <configure_for(os)…>`
    (MSYS form prefix on Windows, which also gets `--extra-cflags=-I<install>\include` and
    `--extra-ldflags=-LIBPATH:<install>\lib` in Windows form), `make -j<jobs>`, `make install`.
  - `pub fn config_problems(os: HostOs, config_h: &str) -> Vec<String>`: one message each for a missing
    `#define CONFIG_LIBDAV1D 1`, `#define CONFIG_ZLIB 1`, `#define HAVE_PTHREADS 1` (Linux, macOS) or
    `#define HAVE_W32THREADS 1` (Windows), or `#define FFMPEG_LICENSE "LGPL version 2.1 or later"`, and for any of
    `#define CONFIG_GPL 1`, `#define CONFIG_NONFREE 1`, `#define CONFIG_VERSION3 1`.
  - `pub fn link_check(os: HostOs, root: &str) -> Option<Step>` (`readelf -d <install>/lib/libavcodec.so` on Linux,
    `otool -D <install>/lib/libavcodec.dylib` on macOS, `None` on Windows) and
    `pub fn link_problem(os: HostOs, output: &str) -> Option<String>` (Linux: no `RUNPATH` line containing `[$ORIGIN]`;
    macOS: the install-name line does not start with `@rpath/`; Windows: `None`).
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Tool { pub program: &'static str, pub version_arg: &'static str, pub hint: &'static str }`
    and `pub fn required_tools(os: HostOs) -> Vec<Tool>`: Linux `curl`, `tar`, `make`, `cc`, `nasm`, `meson`, `ninja`,
    `pkg-config`, `readelf` (hints such as `sudo apt install nasm meson ninja-build`); macOS `curl`, `tar`, `make`, `cc`,
    `meson`, `ninja`, `pkg-config`, `otool` (hint `brew install meson ninja pkgconf`); Windows `curl`, `cl` (hint: run
    from a Developer PowerShell for Visual Studio), `cmake`, `meson`, `ninja` (hint `pip install meson ninja`). The
    MSYS2 checks are Task 3's.

- [x] **Step 1: Write the failing tests** (one per behaviour, values exact):
  - `in_dir_keeps_paths_with_spaces_as_one_argument`: Linux `in_dir(&shell(HostOs::Linux, ""), "/home/a b/k", &["make"])`
    gives program `sh` and args `["-c", "cd \"$1\" && shift && exec \"$@\"", "sh", "/home/a b/k", "make"]` (Rust
    literals); Windows with root `C:\msys64` gives program `C:\msys64\usr\bin\bash.exe` and `-l` first.
  - `msys_path_converts_drive_paths` with the three cases above.
  - `ffmpeg_steps_configure_with_prefix_and_os_options` per OS: Linux `--prefix=/ws/.ffmpeg/install` and the `$ORIGIN`
    option byte for byte; Windows (root `C:\ws`) `--prefix=/c/ws/.ffmpeg/install` and
    `--extra-ldflags=-LIBPATH:C:\ws\.ffmpeg\install\lib`; then `make -j4` and `make install`, in that order.
  - `dav1d_steps_set_up_and_install_into_the_prefix`; `zlib_steps_build_static_with_ninja`;
    `zlib_static_name_skips_z_lib`.
  - `config_problems_accept_a_good_config` (a fixture with every required define gives none) and one test per problem:
    `config_problems_name_a_missing_dav1d`, `…_missing_zlib`, `…_missing_threads` (per OS), `…_a_gpl_build`,
    `…_a_wrong_licence`.
  - `link_problem_reads_readelf_and_otool`: `" 0x000000000000001d (RUNPATH)            Library runpath: [$ORIGIN]"`
    gives `None` and `[/usr/lib]` gives `Some`; otool `"libavcodec.dylib:\n@rpath/libavcodec.62.dylib\n"` gives `None`
    and an absolute name `Some`; Windows `None`.
  - `required_tools_differ_per_os` (Linux has `nasm`, macOS does not; Windows has `cl`).
- [x] **Step 2: Run** `cargo test -p xtask ffmpeg::recipe` — Expected: FAIL (items missing).
- [x] **Step 3: Implement** the functions in `recipe.rs` with the signatures above.
- [x] **Step 4: Run** `cargo test -p xtask`, then `cargo xtask ci` — Expected: PASS, every gate `[ok]`.
- [x] **Step 5: Commit** `build(xtask): add the ffmpeg build recipe`.

### Task 3: `cargo xtask ffmpeg build`

**Files:**
- Create: `xtask/src/ffmpeg/build.rs`
- Modify: `xtask/src/system.rs`, `xtask/src/real_system.rs`, `xtask/src/fake_system.rs`, `xtask/src/cli.rs`,
  `xtask/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1 and 2; `tools::sha256_hex`; `system::{run_checked, remove_dir_if_present}`.
- Produces:
  - `System` gains `fn absolute(&self, path: &str) -> String` (the workspace root joined with `path`, platform
    separators), `fn set_child_env(&mut self, key: &str, value: &str)` (applied to every later `run` and `capture`)
    and `fn parallelism(&self) -> usize`. `RealSystem::new` normalises its root with a new pure
    `system::normalize(path: &str) -> String` (removes `.` and `..` components lexically). `FakeSystem`: `absolute`
    gives `/ws/<path>`, or `C:\ws\<path>` after `with_windows_root()`; `set_child_env` records `[env] KEY=VALUE` in
    `commands`; `parallelism` gives 4.
  - `pub fn build(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>` in `ffmpeg::build`.
  - `cli::Command::FfmpegBuild` (`ffmpeg build`) and `cli::Command::FfmpegEnv` (`ffmpeg env`, dispatched in Task 4),
    both listed in `USAGE`.

Order inside `build` (any failure stops it with `[FAILED] ffmpeg: <reason>` and returns `false`):
1. Read `PINS_PATH`; if `STAMP`'s content equals `stamp(text)`, print `[ok] ffmpeg: up to date` and return `true`.
2. Check `required_tools(os)` with `capture(program, [version_arg])` (success = present). On Windows also: MSYS2's
   bash exists (root from `KOMA_MSYS2`, default `C:\msys64`); `<root>\usr\bin\link.exe` does **not** exist (hint:
   rename it, so MSVC's `link.exe` wins inside the shell); `make`, `nasm` and `pkgconf` answer inside it. Every
   missing tool is reported in one line with its hint.
3. Remove `SRC`, `BUILD` and `INSTALL` with `remove_dir_if_present`.
4. For each archive needed (zlib only on Windows): reuse `DOWNLOADS/<file>` if its hash matches; otherwise run
   `curl -fsSL --retry 3 -o <file> <url>` and check again; a mismatch then fails naming the file and both hashes.
5. Unpack each with `tar -xJf <file> -C .ffmpeg/src` (on Windows MSYS2's `usr\bin\tar.exe`).
6. Windows: `set_child_env` `MSYSTEM=MSYS`, `MSYS2_PATH_TYPE=inherit` and `CHERE_INVOKING=1`; run `zlib_steps`; copy the
   static library to `z.lib`. All OSes: `set_child_env` `PKG_CONFIG_PATH=<install>/lib/pkgconfig` (MSYS form on
   Windows); run `dav1d_steps`, then `ffmpeg_steps(os, &pins, &root, sys.parallelism(), &shell)`.
7. `config_problems(os, <src>/ffmpeg-9.1/config.h)`, then `link_check` and `link_problem`.
8. Write `STAMP` and print `[ok] ffmpeg: built FFmpeg 9.1 into .ffmpeg/install`.

- [x] **Step 1: Write the failing tests** (`FakeSystem`, Linux unless named):
  `build_is_a_no_op_when_the_stamp_matches` (no commands); `build_reports_every_missing_tool_with_its_hint` (two
  unscripted tools, one `[FAILED]` line naming both, nothing removed or downloaded);
  `build_starts_from_clean_folders` (install present without stamp: the three `[remove]` entries come before the
  first `curl`); `build_reuses_a_download_with_the_right_hash`; `build_downloads_again_when_the_hash_is_wrong`;
  `a_second_hash_mismatch_fails_naming_both_hashes`; `build_runs_dav1d_then_ffmpeg_and_writes_the_stamp` (the full
  command order, ending with the stamp write); `windows_build_uses_msys2_and_builds_zlib_first` (the `[env]` lines,
  the zlib steps, the `z.lib` copy, configure through bash); `windows_refuses_msys2_link_exe`;
  `a_bad_config_h_fails_without_writing_the_stamp`; `a_missing_runpath_fails_without_writing_the_stamp`;
  `cli_parses_ffmpeg_build_and_env`; `run_dispatches_ffmpeg_build`; `normalize_removes_dot_and_dot_dot`
  (`/a/xtask/..` → `/a`; `C:\a\xtask\..` → `C:\a`; `/a/./b` → `/a/b`).
- [x] **Step 2: Run** `cargo test -p xtask ffmpeg::build` — Expected: FAIL.
- [x] **Step 3: Implement** the `System` additions, `build`, and the CLI entries; dispatch `FfmpegBuild` in `lib.rs` as
  `tools::HostOs::current().and_then(|os| ffmpeg::build(os, sys, out))`.
- [x] **Step 4: Run** `cargo test -p xtask`, then `cargo xtask ci` — Expected: PASS.
- [x] **Step 5: Commit** `build(xtask): add cargo xtask ffmpeg build`.

### Task 4: Environment and the gates

**Files:**
- Create: `xtask/src/ffmpeg/env.rs`
- Modify: `xtask/src/gates.rs`, `xtask/src/lib.rs`, `.cargo/config.toml`

**Interfaces:**
- Produces:
  - `pub fn environment(os: HostOs, sys: &dyn System) -> Vec<(String, String)>`: `FFMPEG_DIR` = the absolute install
    folder, plus Linux `LD_LIBRARY_PATH` = `<install>/lib`, macOS `DYLD_LIBRARY_PATH` = `<install>/lib`, Windows `PATH` =
    `<install>\bin`; each put in front of the current value (`:` or `;`) when one is set.
  - `pub fn render(os: HostOs, vars: &[(String, String)]) -> String`: POSIX `export KEY='value'` lines (a `'` written as
    `'\''`) or, on Windows, PowerShell `$env:KEY = 'value'` lines (a `'` doubled).
  - `pub fn ready(sys: &dyn System) -> Result<(), String>`: `Err("not built for the current pins; run cargo xtask ffmpeg build")`
    unless `STAMP` equals `stamp` of the pin file.
  - `gates::ci(os: HostOs, sys, out, base)` and `gates::mutants_full(os: HostOs, sys, out)`: `ready` first (failure prints
    `[FAILED] ffmpeg: <reason>` and returns `Ok(false)`), then `set_child_env` for each variable, then the gates as today.

- [x] **Step 1: Write the failing tests:** `environment_prepends_to_existing_values` (each OS, with and without a
  current value via `FakeSystem::with_env`); `render_quotes_for_posix_and_powershell` (a value holding `'`);
  `ready_needs_a_matching_stamp` (missing, stale, matching); `ci_refuses_a_stale_ffmpeg_build` (no `cargo` command
  runs); `ci_passes_the_ffmpeg_environment_to_cargo` (the `[env]` lines come before `cargo fmt`);
  `mutants_full_refuses_a_stale_ffmpeg_build`; `run_dispatches_ffmpeg_env`. Update the existing `gates` and `lib`
  test helpers so a passing system holds the pin file and a matching stamp.
- [x] **Step 2: Run** `cargo test -p xtask` — Expected: FAIL.
- [x] **Step 3: Implement** `env.rs` and the gate changes; dispatch `FfmpegEnv` (prints
  `render(os, &environment(os, sys))`) and pass `HostOs::current()` to `ci` and `mutants_full` in `lib.rs`. In
  `.cargo/config.toml` add `[env]` with `FFMPEG_DIR = { value = ".ffmpeg/install", relative = true }` and a comment (an
  explicit `FFMPEG_DIR` wins; the run-time path comes from `cargo xtask ffmpeg env`).
- [x] **Step 4: Run** `cargo test -p xtask` — Expected: PASS. From here on `cargo xtask ci` needs the build: run
  Task 5 Step 1 first, then `cargo xtask ci` — Expected: every gate `[ok]`.
- [x] **Step 5: Commit** `build(xtask): give the gates the ffmpeg environment`.

### Task 5: Real build and `koma-ffmpeg`

**Files:**
- Create: `crates/koma-ffmpeg/Cargo.toml`, `crates/koma-ffmpeg/README.md`, `crates/koma-ffmpeg/src/lib.rs`,
  `crates/koma-ffmpeg/src/ffi.rs`, `crates/koma-ffmpeg/src/version.rs`, `crates/koma-ffmpeg/src/error.rs`
- Modify: `Cargo.toml` (members), `Cargo.lock`, `deny.toml`; `xtask/ffmpeg.toml` and the recipe only if the real build
  needs a fix (with a test; `revision` stays 1 because nothing has been cached yet)

**Interfaces:**
- Produces (`koma_ffmpeg`):
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct Versions { pub avutil: u32, pub avcodec: u32, pub avformat: u32 }` (major versions).
  - `pub fn check_versions(compiled: Versions, runtime: Versions) -> Result<(), FfmpegError>` (pure, `version.rs`).
  - `pub fn compiled_versions() -> Versions` (from `ffmpeg_sys_next::LIBAVUTIL_VERSION_MAJOR` and the other two) and
    `pub fn runtime_versions() -> Versions` (`avutil_version() >> 16` and the other two) in `ffi.rs`, re-exported;
    `pub(crate) fn licence() -> String` (from `avcodec_license()`).
  - `pub fn check_runtime() -> Result<Versions, FfmpegError>` (the run-time versions when they match).
  - `#[derive(Debug, thiserror::Error)] #[non_exhaustive] pub enum FfmpegError { #[error("FFmpeg's {library} has major version {runtime}, but Koma was built for {compiled}")] VersionMismatch { library: &'static str, compiled: u32, runtime: u32 } }`

- [ ] **Step 1: Build FFmpeg for real.** It needs `nasm` and `meson` on this machine; if `cargo xtask ffmpeg build`
  names them, ask the owner to run `sudo apt install nasm meson`. Run `cargo xtask ffmpeg build` — Expected:
  `[ok] ffmpeg: built FFmpeg 9.1 into .ffmpeg/install`, and `readelf -d .ffmpeg/install/lib/libavformat.so` shows
  `RUNPATH [$ORIGIN]` and `NEEDED` entries only for libraries in `.ffmpeg/install/lib` and the C runtime (libc, libm,
  libz). Fix `ffmpeg.toml` or the recipe, with tests, if not.
- [ ] **Step 2: Create the crate:** `description = "Koma's only FFmpeg binding: a thin safe wrapper (ADR-0004)"`;
  workspace fields; `[lints] workspace = true`; `ffmpeg-sys-next = { version = "=9.1.1", default-features = false, features = ["avcodec", "avformat"] }`;
  `thiserror = "2.0.21"`. Add it to the workspace `members`. In `deny.toml` add the licence exception allowing `WTFPL`
  for `ffmpeg-sys-next` only, with a comment citing ADR-0033 (cargo-deny 0.19.4's `[licenses] exceptions` syntax).
- [ ] **Step 3: Write the failing tests:**

```rust
// version.rs
fn v(avutil: u32, avcodec: u32, avformat: u32) -> Versions {
    Versions { avutil, avcodec, avformat }
}

#[test]
fn equal_majors_pass() {
    assert!(check_versions(v(60, 62, 62), v(60, 62, 62)).is_ok());
}

#[test]
fn a_different_major_names_the_library() {
    let error = check_versions(v(60, 62, 62), v(60, 61, 62)).unwrap_err();
    assert_eq!(error.to_string(), "FFmpeg's libavcodec has major version 61, but Koma was built for 62");
    assert!(check_versions(v(60, 62, 62), v(59, 62, 62)).unwrap_err().to_string().contains("libavutil"));
    assert!(check_versions(v(60, 62, 62), v(60, 62, 63)).unwrap_err().to_string().contains("libavformat"));
}

// lib.rs
#[test]
fn the_loaded_ffmpeg_is_the_one_koma_was_built_for() {
    assert_eq!(check_runtime().unwrap(), compiled_versions());
}

#[test]
fn the_loaded_ffmpeg_is_lgpl() {
    assert_eq!(ffi::licence(), "LGPL version 2.1 or later");
}
```

- [ ] **Step 4: Run** `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-ffmpeg` — Expected: FAIL (items missing).
- [ ] **Step 5: Implement** `version.rs`, `error.rs`, `ffi.rs` (in `lib.rs`: `#[allow(unsafe_code)]` on `mod ffi` with a
  comment: FFmpeg's C API, ADR-0019; `// SAFETY:` on each call: these functions take no arguments and return a number
  or a static NUL-terminated string) and `check_runtime`. README with the four AGENTS.md §8 headings: purpose (the 3a
  scope; 3b adds demuxing and decoding), public API, invariants (run-time majors must match; the build is LGPL), how
  to test (`cargo xtask ffmpeg build`, then `eval "$(cargo xtask ffmpeg env)"` and `cargo test -p koma-ffmpeg`, or
  simply `cargo xtask ci`).
- [ ] **Step 6: Run** the tests again — Expected: PASS. Run `cargo xtask ci` — Expected: every gate `[ok]`, including
  `deny` and `coverage`. Then, in a shell without the `ffmpeg env` variables, run `cargo test -p koma-ffmpeg` and check
  that it fails to load the libraries rather than picking up the system FFmpeg (Review Focus 4); note the result in
  the commit body.
- [ ] **Step 7: Commit** `feat(ffmpeg): add koma-ffmpeg with a version check`.

### Task 6: CI on three OSes and the documentation

**Files:**
- Modify: `.github/workflows/ci.yml`, `.github/workflows/scheduled.yml`, `CONTRIBUTING.md`, `xtask/README.md`,
  `docs/architecture/overview.md`, `docs/verify-register.md`, `docs/progress.md`, `docs/roadmap.md`; the recipe and pins
  only as CI shows (with tests)

- [x] **Step 1: Gate job.** In `ci.yml`'s `gate`, after `rust-cache` and before `cargo xtask ci`: restore `.ffmpeg/install`
  with `actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9 # v6.1.0 (checked 2026-12-09)` (id `ffmpeg-cache`, key
  `ffmpeg-${{ runner.os }}-${{ runner.arch }}-${{ hashFiles('xtask/ffmpeg.toml') }}`). Only on a miss, install the tools:
  Linux `sudo apt-get update && sudo apt-get install -y nasm meson ninja-build`; macOS `brew install meson ninja pkgconf`;
  Windows `ilammy/msvc-dev-cmd@0b201ec74fa43914dc39ae48a89fd1d8cb592756 # v1.13.0 (checked 2026-12-09)` (2026-12-10 note:
  replaced by `Enter-VsDevShell` in the build step only, ruling R12), then
  `C:\msys64\usr\bin\pacman.exe -S --noconfirm --needed make pkgconf nasm diffutils`, the rename of
  `C:\msys64\usr\bin\link.exe`, and `pip install meson ninja`. Then always run `cargo xtask ffmpeg build` (a no-op on a
  hit). Raise `timeout-minutes` to 90 for cold builds.
- [x] **Step 2: Scheduled mutants job:** the same cache, Linux tools and build step before `cargo xtask mutants-full`.
- [x] **Step 3: Docs.** CONTRIBUTING "Development setup": the tools per OS, `cargo xtask ffmpeg build` (the first run
  takes 10 to 30 minutes; measured cold builds in CI on 2026-12-09: Linux x64 4 min 17 s, Windows x64 6 min 56 s,
  macOS arm64 3 min 46 s), `cargo xtask ffmpeg env` for plain `cargo test`, and on Windows the MSYS2 `link.exe` rename
  and `KOMA_MSYS2`. xtask README: the two commands, the `System` additions, the `ffmpeg` module in Public API, and an
  invariant that the gates refuse a stale build. Architecture overview: `koma-ffmpeg` exists (version check only) and
  how FFmpeg is built. (2026-12-10 note: stale since ruling R14: `koma-ffmpeg` moved to a later pull request, so only
  how FFmpeg is built applies on this branch.) Verify register V-43: the step 3 subset was checked against FFmpeg 9.1's `configure` on
  2026-12-09 (threads, zlib and dav1d enabled explicitly under `--disable-autodetect`); the hardware flags stay open
  until step 5. Progress: Now and In flight; roadmap step 3 status "3a done" when merged.
- [x] **Step 4: Run** `cargo xtask ci` — Expected: every gate `[ok]`. Commit `ci: build ffmpeg in the gate on every os`.
- [x] **Step 5: Push the branch, open the pull request, and get `gate` green on Linux, Windows and macOS.** Expect the
  first cold Windows and macOS builds to need fixes; make each in the recipe or pins with a test (no `revision` bump is
  needed before the first merge; 2026-12-10 note: no longer true, `revision` was raised to 2 on this branch once its CI
  caches existed, see the xtask README's `revision` rule), and record every platform fact learned in the xtask README with its date (AGENTS.md
  §8). Record each OS's cold build time in the pull request. (2026-12-10: the macOS mutation run of the whole change took
  785.9 s against the 600 s budget, so the pin file and recipe merged first as pull request #15 and #14 kept the rest.)
