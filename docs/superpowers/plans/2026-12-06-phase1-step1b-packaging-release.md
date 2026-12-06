# Phase 1 step 1b — packaging skeleton and release pipeline — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every pull request builds, signs ad hoc where the OS needs it, and checks installable Koma packages for all
tier-1 platforms, and a tag `vX.Y.Z` on `main` produces a draft GitHub release with checksums, an SBOM and build
attestations, with real signing switched on only by adding secrets.

**Architecture:** A minimal `koma-app` crate (binary `koma`) carries the app identity in its `Cargo.toml`, which both
the app and `cargo-packager` read. All packaging logic lives in tested `xtask` commands (`package`,
`sign-windows`, `check-identity`, `release-check`) behind the existing `System` trait; workflows only call them.
Decisions and their sources are in [ADR-0034](../../adr/0034-packaging-and-installers.md).

**Tech Stack:** Rust 1.95.0; `cargo-packager` 0.11.8 (NSIS, `.app`, AppImage, `.deb`), `hdiutil`, `codesign`,
`signtool`, `flatpak-builder` with the freedesktop 26.08 runtime, `winresource` 0.1.34, `cargo-cyclonedx` 0.5.10,
`actions/attest-build-provenance` v4.2.2 (versions checked 2026-12-06).

**Spec:** [ADR-0023](../../adr/0023-release-signing-readiness.md), [ADR-0030](../../adr/0030-supply-chain-and-release-engineering.md),
[ADR-0034](../../adr/0034-packaging-and-installers.md), [design doc](../specs/2026-12-01-koma-design.md) §12 (packaging,
app identity), [platforms](../../platforms.md), [signing runbook](../../release/signing.md), AGENTS.md §3.

**Out of scope:** any window or UI (step 7), best-effort arm64 packages (step 11, V-46), Skia pinning for releases and offline Flatpak (V-47, with Slint),
FFmpeg bundling and the FFmpeg source and flags in releases (V-44, ADR-0030; step 3), third-party notices screen (step 11), store submissions and `CHANGELOG.md` (first
public release).

## Global Constraints
- Identity, fixed: identifier `io.github.adhupraba.koma`, product name `Koma`, publisher `Koma contributors`, binary `koma`,
  copyright `Copyright © 2026 Koma contributors`; version only from `[workspace.package] version`.
- Targets: Windows x86_64 on `windows-latest`; macOS arm64 on `macos-latest` (minimum system version `14.0`
  **[Call]**); Linux x86_64 on `ubuntu-22.04` (older glibc, platforms §Minimums); Flatpak x86_64 on `ubuntu-24.04`.
- `koma-app`: `#![forbid(unsafe_code)]`, `#![deny(missing_docs)]` on its library; `anyhow` allowed; output only through
  `&mut dyn Write` (the workspace denies `print_stdout`).
- New crates.io dependencies, each MIT-compatible and the newest release on the day of use (record version and date in
  the commit): `toml` in `koma-app` and `xtask` (read as `toml::Table`, no `serde` derive), `sha2` in `xtask`,
  `winresource` 0.1.34 as a Windows-only build dependency of `koma-app` (`[target.'cfg(windows)'.build-dependencies]`;
  CI never cross-compiles, so `build.rs` uses `#[cfg(windows)]` and holds no `if`, per testing strategy §4). Nothing
  else.
- Every downloaded build tool is pinned by SHA-256 (ADR-0030, ADR-0034); third-party actions by full commit SHA with the
  tag and check date in a comment; workflow permissions default to `contents: read`.
- Signing and notarisation run only when their secrets or variables exist and are skipped otherwise; no secret value
  or password is ever written to output.
- Coverage 100 % outside the exclusions list; zero missed mutants on the diff; `cargo xtask ci` green before every
  commit; commit messages per AGENTS.md §6 with the attribution trailer.
- Work on one short-lived branch `build/plan-1b-packaging` from `main`; repository settings (rulesets, environments)
  change only with the owner's go-ahead.

## Review Focus
1. **Secrets in logs and build scripts.** `sign-windows` never writes the certificate password, also not in error
   messages (Task 4 `output_never_contains_the_password`); in the release workflow the secrets exist only in the
   packaging step, after `koma-app` and `xtask` are built, so no dependency's build script runs with them (Task 7).
2. **Half-configured signing.** Some but not all Windows signing variables set must fail and name the missing ones,
   never skip silently or sign without a timestamp (Task 4 `partial_configuration_fails_naming_missing_variables`).
3. **Changed or tampered tool downloads.** A hash mismatch fails naming the URL and both hashes; tools already in the
   cache are replaced every run, never trusted (Task 2 `mismatched_download_fails`, `existing_tool_is_replaced`).
4. **Missing or Windows-style environment.** No `HOME` / `LOCALAPPDATA` must fail clearly instead of writing to a relative
   path; backslash paths from `LOCALAPPDATA` must work (Task 2 `cache_dir_*` tests).
5. **Drift.** A tag that differs from the workspace version stops the release before building (Task 7
   `tag_must_match_workspace_version`); identity copies that differ from the manifest fail the gate (Task 5); stale
   packages from an earlier run never pass verification (Task 3 `package_clears_previous_outputs`).

---

### Task 1: `koma-app` skeleton and identity

**Files:**
- Modify: `Cargo.toml` — `members = ["xtask", "crates/koma-app"]`.
- Create: `crates/koma-app/Cargo.toml` — workspace package fields, `description = "Koma video player"`,
  `authors = ["Koma contributors"]` (the `.deb` `Maintainer`), `[lints] workspace = true`,
  `[[bin]] name = "koma"`; `[package.metadata.packager]` (camelCase keys, ADR-0034): `productName`, `identifier`,
  `publisher`, `category = "Video"`, `copyright`, `licenseFile = "../../LICENSE"`, `icons` (the files below),
  `macos.minimumSystemVersion = "14.0"`, `nsis.installMode = "currentUser"`,
  `windows.signCommand = "cargo xtask sign-windows %1"`; `[package.metadata.winresource]` with `CompanyName`,
  `ProductName`, `FileDescription = "Koma"`, `LegalCopyright`, `OriginalFilename = "koma.exe"`, `InternalName = "koma"`.
- Create: `crates/koma-app/build.rs` — `#[cfg(windows)] fn main` calls `winresource::WindowsResource::new()` with
  `icons/icon.ico`, then `compile()`; `#[cfg(not(windows))] fn main() {}`; no `if` (testing strategy §4).
- Create: `crates/koma-app/src/main.rs` — `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`; passes
  `std::env::args().skip(1)`, `include_str!("../Cargo.toml")`, `env!("CARGO_PKG_VERSION")` and locked stdout to `main_with`.
- Create: `crates/koma-app/src/lib.rs`, `src/identity.rs`, `crates/koma-app/README.md`.
- Create: `crates/koma-app/macos/entitlements.plist` — an empty `<dict/>` (hardened runtime, no exceptions; ADR-0023).
- Create: `crates/koma-app/icons/` `32x32.png`, `128x128.png`, `256x256.png`, `512x512.png`, `icon.icns`, `icon.ico` and
  `README.md` — **placeholder**: a `house` (#1A0F14) rounded square (corner radius 22 % of the side) with a centred
  lit bulb, an `accent` (#E8B04B) disc 36 % of the side; made once with Pillow, the exact command in the README; replaced
  when the owner approves Koma's mark (V-71).
- Modify: `docs/verify-register.md` — add V-71 (Koma's final mark and app icon; before the first public release; Claude,
  with the owner's delegation of 2026-12-06).
- Modify: `docs/testing/coverage-exclusions.md` (the list also feeds the mutants excludes) — rows for
  `crates/koma-app/src/main.rs` (wiring) and
  `crates/koma-app/build.rs` (build-time wiring; `cfg` attributes only, no `if`), dated.

**Interfaces:**
- Produces:
  - `pub struct Identity { pub app_id: String, pub product_name: String, pub publisher: String, pub version: String }`
  - `pub fn identity::parse(manifest: &str, version: &str) -> anyhow::Result<Identity>` — reads
    `package.metadata.packager.{identifier, productName, publisher}`; an error names the missing key.
  - `pub fn main_with(args: &[String], manifest: &str, version: &str, out: &mut dyn Write) -> ExitCode` — no
    argument or `--version`: `"Koma 0.1.0\n"`, success; `--help`: `"usage: koma [--version | --help]\n"`, success;
    anything else: the usage line, exit 2; manifest error: `"error: …\n"`, exit 1.

- [ ] **Step 1: Write the failing tests** in `identity.rs` and `lib.rs`: `parse_reads_packager_metadata`,
  `parse_names_missing_identifier` (error text contains `identifier`), `parse_rejects_invalid_toml`,
  `embedded_manifest_has_the_fixed_identity` (the real `Cargo.toml` → `io.github.adhupraba.koma`, `Koma`,
  `Koma contributors`), `no_arguments_print_name_and_version`, `version_flag_prints_name_and_version`,
  `help_prints_usage`, `unknown_argument_is_usage_error` (exit 2), `broken_manifest_fails_with_message` (exit 1, output
  starts with `error:`).
- [ ] **Step 2: Run** `cargo test -p koma-app` — FAIL (missing items).
- [ ] **Step 3: Implement** `identity.rs`, `lib.rs`, `main.rs`, `build.rs`, the manifest, entitlements, icons and README.
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — every gate `[ok]`; `cargo run -p koma-app -- --version` prints
  `Koma 0.1.0`.
- [ ] **Step 5: Commit** — `feat(app): add koma-app skeleton with identity`.

### Task 2: Pinned tool cache for `cargo-packager`

**Files:** Create `xtask/src/tools.rs`; modify `xtask/src/system.rs`, `real_system.rs`, `fake_system.rs`, `lib.rs`,
`xtask/Cargo.toml` (`sha2`), `xtask/README.md`.

**Interfaces:**
- Consumes: `System`, `FakeSystem` (plan 1a).
- Produces:
  - `System` gains `fn read_bytes(&self, path: &str) -> io::Result<Vec<u8>>`,
    `fn create_dir_all(&mut self, path: &str) -> io::Result<()>`, `fn remove_path(&mut self, path: &str) -> io::Result<()>`
    (file or folder; absent is fine), `fn copy(&mut self, from: &str, to: &str) -> io::Result<()>` (creates the
    destination folder), `fn env_var(&self, key: &str) -> Option<String>`. Absolute paths pass through unchanged.
    `system::run_checked(sys, program, args: &[&str]) -> anyhow::Result<()>` fails naming the command.
  - `pub enum HostOs { Linux, MacOs, Windows }`; `HostOs::from_name(name: &str) -> anyhow::Result<HostOs>` (`linux`,
    `macos`, `windows`; anything else fails naming it); `HostOs::current()` = `from_name(std::env::consts::OS)`.
  - `pub enum Unpack { File, Zip { strip_components: u32, member: Option<&'static str> } }`
  - `pub struct PinnedTool { pub dest: &'static str, pub url: &'static str, pub sha256: &'static str, pub unpack: Unpack }`
    (`dest` relative to the tool cache).
  - `pub fn pinned_tools(os: HostOs) -> &'static [PinnedTool]`; `pub fn sha256_hex(bytes: &[u8]) -> String`;
    `pub fn tool_cache_dir(os: HostOs, sys: &dyn System) -> anyhow::Result<String>`;
    `pub fn seed(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<()>` =
    `install(os, pinned_tools(os), sys, out)`, where `pub fn install(os: HostOs, tools: &[PinnedTool], …)` does the work
    (fake downloads cannot match the real hashes, so tests drive `install` with synthetic tools);
    `pub const APPIMAGE_RUNTIME: &str = "AppImage/runtime-x86_64"`.

Tool cache = `dirs::cache_dir()` of `cargo-packager` + `/.cargo-packager` (`package/context.rs:23-25`): Linux
`$XDG_CACHE_HOME` or `$HOME/.cache`, macOS `$HOME/Library/Caches`, Windows `%LOCALAPPDATA%`. Pinned set (URLs as in
`cargo-packager` 0.11.8 except the plugin, which uses a dated release, and the runtime, which it does not download):

| OS | dest | url | unpack |
|---|---|---|---|
| Linux | `AppImage/AppRun-x86_64` | `https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64` | File |
| Linux | `AppImage/linuxdeploy-x86_64.AppImage` | `https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy/linuxdeploy-x86_64.AppImage` | File |
| Linux | `AppImage/linuxdeploy-plugin-appimage.AppImage` | `https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/1-alpha-20250213-1/linuxdeploy-plugin-appimage-x86_64.AppImage` | File |
| Linux | `AppImage/runtime-x86_64` | `https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64` | File |
| Windows | `NSIS` | `https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.9/nsis-3.09.zip` | Zip, strip 1 |
| Windows | `NSIS/Plugins/x86-unicode` | `https://github.com/tauri-apps/binary-releases/releases/download/nsis-plugins-v0/NSIS-ApplicationID.zip` | Zip, strip 1, member `ReleaseUnicode/ApplicationID.dll` |
| Windows | `NSIS/Plugins/x86-unicode/nsis_tauri_utils.dll` | `https://github.com/tauri-apps/nsis-tauri-utils/releases/download/nsis_tauri_utils-v0.2.1/nsis_tauri_utils.dll` | File |

`seed` first removes the tool folder (`<cache>/AppImage` or `<cache>/NSIS`; never one `dest` alone, since the NSIS zip
brings its own `Plugins/x86-unicode`), then per row in table order downloads with
`curl -fsSL --retry 3 -o <cache>/downloads/<name> <url>`, checks SHA-256, then `copy` to `dest` (File; then
`chmod 764 <dest>` on Linux) or extracts with `tar -xf <zip> -C <dest> --strip-components=N [member]` after
`create_dir_all(dest)`. On Windows, `tar` resolves to the system `tar.exe` (bsdtar, reads zip) ahead of `PATH`. macOS
has no tools. The runtime row exists because appimagetool, bundled in the plugin, downloads the AppImage runtime from
the moving `continuous` tag unless `--runtime-file` names one; Task 3 passes the pinned copy as `LDAI_RUNTIME_FILE`
(read by the plugin, `src/main.cpp:186-187` at tag `1-alpha-20250213-1`).

- [ ] **Step 1: Record the hashes:** download each URL once, compute SHA-256, write them into the table in `tools.rs` with
  the date in a comment.
- [ ] **Step 2: Write the failing tests:** `sha256_of_abc` (`ba7816bf…15ad`), `host_os_from_name`,
  `unknown_host_os_fails`, `cache_dir_linux_prefers_xdg`,
  `cache_dir_linux_falls_back_to_home`, `cache_dir_macos`, `cache_dir_windows_keeps_backslashes`,
  `cache_dir_without_home_fails` (message names `HOME`), `linux_seeds_files_with_exec_bit` (exact command list),
  `windows_extracts_nsis_and_plugins` (exact `tar` commands), `macos_seeds_nothing`, `mismatched_download_fails`
  (message contains the URL, expected and actual hash), `existing_tool_is_replaced` (`remove_path(<cache>/NSIS)` before the first download),
  `failed_download_stops_seeding`; `RealSystem` additions get no tests (humble, already excluded).
- [ ] **Step 3: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 4: Implement** the `System` additions (real and fake) and `tools.rs`.
- [ ] **Step 5: Run** `git add -A && cargo xtask ci` — all `[ok]`.
- [ ] **Step 6: Commit** — `build(xtask): pin cargo-packager tool downloads`.

### Task 3: `cargo xtask package`

**Files:** Create `xtask/src/package.rs`, `xtask/src/identity.rs`; modify `system.rs`, `real_system.rs`, `fake_system.rs`,
`cli.rs`, `lib.rs`, `xtask/Cargo.toml` (`toml`), `xtask/README.md`, `CONTRIBUTING.md` (packaging locally: `cargo install --locked cargo-packager@0.11.8`).

**Interfaces:**
- Consumes: `tools::{seed, tool_cache_dir, APPIMAGE_RUNTIME}`, `HostOs`, `System`, `run_checked`.
- Produces: `System` gains `fn list_dir(&self, path: &str) -> io::Result<Vec<String>>` (names, sorted) and
  `fn exists(&self, path: &str) -> bool`; `Command::Package`; `pub struct AppIdentity { pub identifier: String, pub product_name: String, pub publisher: String }`;
  `pub fn identity::read(sys: &dyn System) -> anyhow::Result<AppIdentity>` (from `crates/koma-app/Cargo.toml`);
  `pub fn package::run(os: HostOs, version: &str, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>`
  (`version` = xtask's `CARGO_PKG_VERSION`, the workspace version).

Flow (exact commands; `P` = `target/packages`):
1. `remove_path(P)`, then `create_dir_all(P)`: `cargo-packager` canonicalises `--out-dir` only when it exists, and it
   changes into the crate folder before packaging (`cli/mod.rs:116-121, 166-173`), so a missing relative folder would
   end up under `crates/koma-app/`. Then `tools::seed`; `cargo build --release --locked -p koma-app`.
2. `cargo packager --release -p koma-app --out-dir P --formats F` with F = `deb,appimage` (Linux), `app` (macOS),
   `nsis` (Windows); on Linux run through
   `env LDAI_RUNTIME_FILE=<cache>/AppImage/runtime-x86_64 APPIMAGE_EXTRACT_AND_RUN=1 cargo packager …` (pinned runtime;
   no FUSE needed).
3. macOS: identity `I` = `KOMA_MACOS_SIGNING_IDENTITY` or `-`;
   `codesign --force --options runtime --entitlements crates/koma-app/macos/entitlements.plist --timestamp[=none for -] --sign I P/Koma.app`;
   `codesign --verify --strict --verbose=2 P/Koma.app`; `sh -c "codesign -dv P/Koma.app 2>&1"` must contain `runtime`;
   `hdiutil create -volname Koma -srcfolder P/Koma.app -ov -format UDZO P/Koma_<version>_aarch64.dmg`; with a real
   identity also `codesign --sign I --timestamp` on the DMG.
4. Verify, failing on any mismatch: Linux — exactly one `.deb` and one `.AppImage` in `P`;
   `dpkg-deb --field <deb> Version` equals `version` and `Maintainer` equals the publisher; `env APPIMAGE_EXTRACT_AND_RUN=1 <appimage> --version` prints
   `Koma <version>`. macOS — `P/Koma.app/Contents/MacOS/koma --version` prints it. Windows — exactly one `*setup.exe`;
   run it with `/S`; `%LOCALAPPDATA%\Koma\koma.exe` exists (path confirmed on the first CI run, Task 6);
   `powershell -NoProfile -Command "(Get-Item '<exe>').VersionInfo | ConvertTo-Json"` has `CompanyName` = publisher,
   `ProductName` = product name, `ProductVersion` starting with `version`.

- [ ] **Step 1: Write the failing tests** (FakeSystem, each OS on any host): `parses_package`, `identity_read_from_manifest`,
  `package_clears_previous_outputs` (first command removes `target/packages`, the next creates it),
  `linux_flow_runs_in_order` (packager through `env LDAI_RUNTIME_FILE=…`), `deb_maintainer_mismatch_fails`,
  `macos_flow_signs_ad_hoc_without_identity` (`--timestamp=none --sign -`, no DMG signing),
  `macos_flow_signs_dmg_with_identity`, `macos_without_hardened_runtime_fails`, `windows_flow_installs_silently`,
  `windows_metadata_mismatch_fails` (message names `CompanyName`), `two_debs_fail_verification`,
  `appimage_wrong_version_fails`, `failing_build_stops_before_packaging`.
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 3: Implement** `identity.rs`, `package.rs`, CLI and dispatch.
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — all `[ok]`; on Linux also `cargo xtask package` — a `.deb` and an
  AppImage in `target/packages`, verification passes. (macOS and Windows run first in Task 6's CI.)
- [ ] **Step 5: Commit** — `build(xtask): package and verify koma per os`.

### Task 4: `cargo xtask sign-windows <path>`

**Files:** Create `xtask/src/sign.rs`; modify `cli.rs`, `lib.rs`, `xtask/README.md`.

**Interfaces:**
- Produces: `Command::SignWindows { path: String }`;
  `pub fn sign::windows(path: &str, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>`.

Variables: `KOMA_SIGNTOOL` (path to `signtool.exe`), `KOMA_WINDOWS_PFX` (path), `KOMA_WINDOWS_PFX_PASSWORD`,
`KOMA_WINDOWS_TIMESTAMP_URL`. None set → `"[skipped] signing <path>: no Windows certificate\n"`, success. All set →
`<signtool> sign /fd SHA256 /f <pfx> /p <password> /tr <url> /td SHA256 <path>`, then `<signtool> verify /pa <path>`.
Some set → error naming every missing variable. A failed `signtool` call reports `signtool sign failed for <path>`, never
the command line (not `run_checked`, which names its arguments). `cargo-packager` calls this for `koma.exe`, the
uninstaller (`makensis` runs `!uninstfinalize` from `target/packages/.cargo-packager/nsis/x64`, `nsis/mod.rs:394-396`)
and the installer; every such folder is inside the workspace, so the `cargo xtask` alias resolves (ADR-0034).

- [ ] **Step 1: Failing tests:** `parses_sign_windows`, `skips_without_any_variable`, `signs_and_verifies_with_all_variables`
  (exact commands), `partial_configuration_fails_naming_missing_variables`, `failed_signing_fails`,
  `output_never_contains_the_password` (password `s3cr3t-Pw` absent from `out` in every case).
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 3: Implement** `sign.rs` and wire it in.
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — all `[ok]`.
- [ ] **Step 5: Commit** — `build(xtask): add secret-gated windows signing`.

### Task 5: Flatpak files and the `check-identity` gate

**Files:** Create `packaging/flatpak/io.github.adhupraba.koma.yml`, `io.github.adhupraba.koma.desktop`,
`io.github.adhupraba.koma.metainfo.xml`, `packaging/flatpak/README.md` (local build commands); modify `.gitignore`
(`packaging/flatpak/cargo-sources.json`, `.flatpak-builder/`), `xtask/src/identity.rs`, `cli.rs`, `gates.rs` (after
check-docs), `xtask/README.md`.

- Manifest: `id` = identifier; runtime `org.freedesktop.Platform` `26.08`, sdk `org.freedesktop.Sdk`, sdk-extension
  `org.freedesktop.Sdk.Extension.rust-stable` (Rust 1.98.0 on 2026-12-06, newer than the pinned 1.95.0 and fine for
  edition 2024); `command: koma`; no `finish-args` (no window yet; sockets and devices arrive with `koma-ui`);
  `build-options` `append-path: /usr/lib/sdk/rust-stable/bin`, `env: CARGO_HOME: /run/build/koma/cargo`; module `koma`,
  `buildsystem: simple`, sources `type: dir, path: ../.., skip: [target, spikes, mutants.out, mutants.out.old]` and
  `cargo-sources.json`; build commands `cargo --offline build --release --locked -p koma-app` and `install -Dm…` of
  the binary, desktop file, metainfo and `512x512.png` as `/app/share/icons/hicolor/512x512/apps/<id>.png`.
- Desktop file: `Name=Koma`, `Exec=koma`, `Icon=<id>`, `Type=Application`, `Categories=AudioVideo;Video;Player;`,
  `Terminal=false`.
- Metainfo: `<id>`, `metadata_license` CC0-1.0, `project_license` MIT, `<name>Koma</name>`, summary "Video player
  and media library", one description paragraph, `<developer id="io.github.adhupraba"><name>Koma contributors</name></developer>`,
  launchable, homepage `https://github.com/adhupraba/koma`, `content_rating type="oars-1.1"`.
- `check-identity` compares against `AppIdentity`: manifest `id:`; desktop `Name=` and `Icon=`; metainfo `<id>`,
  `<name>`, developer `<name>`; winresource `CompanyName`, `ProductName`; `authors` = `[publisher]`. File names derive
  from the identifier.

**Interfaces:** Produces `Command::CheckIdentity`; `pub fn identity::problems(id: &AppIdentity, files: &BTreeMap<String, String>) -> Vec<String>`;
`pub fn identity::check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>`.

- [ ] **Step 1: Failing tests:** `matching_copies_pass`, `flatpak_id_mismatch_is_reported`
  (`"packaging/flatpak/io.github.adhupraba.koma.yml: id io.example.other differs from io.github.adhupraba.koma"`),
  `desktop_name_mismatch_is_reported`, `desktop_icon_mismatch_is_reported`, `metainfo_id_mismatch_is_reported`,
  `metainfo_developer_mismatch_is_reported`, `winresource_company_mismatch_is_reported`, `authors_mismatch_is_reported`,
  `missing_copy_is_reported`,
  `ci_runs_check_identity_after_check_docs`.
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 3: Implement** the Flatpak files and `check-identity`; build locally per the README if `flatpak-builder` is
  installed (otherwise first in Task 6's CI).
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — all `[ok]`, including `check-identity`.
- [ ] **Step 5: Commit** — `build(packaging): add flatpak manifest and identity check`.

### Task 6: Packaging in CI

**Files:** Create `.github/actions/prepare-packaging/action.yml` (composite: install the pinned toolchain,
`Swatinem/rust-cache`, `cargo install --locked cargo-packager@0.11.8`, `cargo build --release --locked -p koma-app -p xtask`),
`.github/workflows/package.yml`, `.github/workflows/flatpak.yml`; modify `.github/rulesets/main-protection.json`,
`.github/dependabot.yml` (`directories: ["/", "/.github/actions/*"]` so the composite action's pins are updated),
`CONTRIBUTING.md` (what CI runs).

- `package.yml`: on `pull_request` and `push` to `main`; job name `package / <label>` for `linux` (`ubuntu-22.04`),
  `windows`, `macos`; `fail-fast: false`; `timeout-minutes: 45`; the composite action, then `cargo xtask package`;
  uploads only `target/packages/*.deb`, `*.AppImage`, `*-setup.exe`, `*.dmg` (not the `Koma.app` folder, whose
  permissions an artefact loses) as `koma-<label>`, retention 14 days **[Call]**.
- `flatpak.yml`: on `push` to `main`, `workflow_call`, `workflow_dispatch`, and pull requests touching
  `packaging/flatpak/**`, `crates/koma-app/**`, `Cargo.toml`, `Cargo.lock` or the workflow; `ubuntu-24.04`; apt
  `flatpak flatpak-builder appstream desktop-file-utils python3-aiohttp python3-yaml python3-tomlkit`;
  `flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo`;
  `flatpak-cargo-generator.py` from flatpak-builder-tools commit `9d86d336a39b9af38b86f114b6ce5820fe260f91` with its
  SHA-256 checked; `flatpak-builder --user --install-deps-from=flathub --force-clean --repo=target/flatpak/repo target/flatpak/build <manifest>`;
  `desktop-file-validate` and `appstreamcli validate --no-net`; `flatpak build-bundle` to
  `target/packages/koma.flatpak`; install the bundle and `flatpak run io.github.adhupraba.koma --version` must print
  `Koma <version>`; upload as `koma-flatpak`. Not a required check (path-filtered).

- [ ] **Step 1:** Look up the full commit SHA behind each new action tag (dereference annotated tags) and the SHA-256 of
  the generator script; pin them with the tag and date.
- [ ] **Step 2:** `cargo xtask ci` — all `[ok]`.
- [ ] **Step 3: Commit** — `ci: build and verify packages on every os`.
- [ ] **Step 4:** Push the branch; open the pull request. Expected: `gate / *`, `package / linux|windows|macos` and
  `flatpak` green; download each artefact once and record sizes and durations in the PR. Fix failures on the branch,
  test-first; correct the Task 3 install path if the run shows another.
- [ ] **Step 5:** Add `package / linux`, `package / windows`, `package / macos` to the required checks in
  `main-protection.json` (commit `ci: require package checks`); apply it to the live ruleset only with the owner's
  go-ahead, after merge.

### Task 7: Release workflow

**Files:** Create `.github/workflows/release.yml`, `xtask/src/release.rs`; modify `cli.rs`, `lib.rs`,
`xtask/README.md`, `docs/release/signing.md` (secret names below).

**Interfaces:** Produces `Command::ReleaseCheck { tag: String }`;
`pub fn release::check_tag(tag: &str, version: &str) -> Result<(), String>`;
`pub fn release::check(tag: &str, version: &str, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>` (tag check,
then `git merge-base --is-ancestor HEAD origin/main`).

- Triggers: `push` of tags `v*`, `workflow_dispatch` (dry run: everything except creating the release). Checkouts use
  `fetch-depth: 0` so `origin/main` is present for `release-check`.
- Jobs:
  - `check` (tags only): `cargo xtask release-check --tag $GITHUB_REF_NAME`; skipped on dispatch.
  - `package`: its own matrix (as in `package.yml`) with `environment: release`, `needs: check` and
    `if: ${{ !failure() && !cancelled() }}` (so a skipped `check` on dispatch does not skip it, and a failed one stops it).
    Steps in order: checkout; the composite action (every build, before any secret exists); secret-gated steps, each
    gated by an `env:` flag such as `HAS_APPLE_CERTIFICATE: ${{ secrets.APPLE_CERTIFICATE != '' }}` (a step `if:`
    cannot read `secrets`) — macOS: import the certificate into a temporary keychain; Windows: decode the PFX to
    `$RUNNER_TEMP` and find `KOMA_SIGNTOOL`, the newest `signtool.exe` under the Windows Kits `x64` folders; then
    `cargo xtask package` with the signing values only in that step's `env:` (never `$GITHUB_ENV`):
    `KOMA_MACOS_SIGNING_IDENTITY` from `APPLE_SIGNING_IDENTITY`, the Task 4 variables; when `APPLE_API_KEY` exists,
    `xcrun notarytool submit <dmg> --key … --key-id … --issuer … --wait` and `xcrun stapler staple <dmg>`; an
    `if: always()` step deletes the PFX, the API key file and the keychain; upload the package files as in Task 6.
  - `flatpak`: `flatpak.yml` via `workflow_call` (it needs no secrets), `needs: check`, same `if:`.
  - `publish` (needs `package` and `flatpak`; `permissions: contents: write, id-token: write, attestations: write`):
    `actions/download-artifact` with `merge-multiple: true` into `dist/`; install `cargo-cyclonedx@0.5.10` with
    `taiki-e/install-action`, run
    `cargo cyclonedx --manifest-path crates/koma-app/Cargo.toml --format json --override-filename koma-<version>.cdx` and
    move the file it writes next to the manifest into `dist/` (fail if it is missing); `sha256sum * > SHA256SUMS` in
    `dist/`; `actions/attest-build-provenance` on `dist/*`; then on tags, with `GH_TOKEN: ${{ github.token }}`,
    `gh release create "$TAG" dist/* -R ${{ github.repository }} --draft --verify-tag --title "Koma <version>"` (the
    owner writes the notes and publishes); on dispatch, upload `dist/` as an artefact instead.
- Secret names: `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_API_KEY` (base64
  `.p8`), `APPLE_API_KEY_ID`, `APPLE_API_ISSUER`, `WINDOWS_CERTIFICATE` (base64 PFX), `WINDOWS_CERTIFICATE_PASSWORD`,
  `WINDOWS_TIMESTAMP_URL`, all in the `release` environment.

- [ ] **Step 1: Failing tests:** `parses_release_check`, `tag_must_match_workspace_version` (`v0.2.0` vs `0.1.0` →
  `Err` naming both), `tag_needs_v_prefix`, `matching_tag_on_main_passes`, `tag_not_on_main_fails`.
- [ ] **Step 2: Run** `cargo test -p xtask` — FAIL.
- [ ] **Step 3: Implement** `release.rs`, the workflow (actions pinned as in Task 6) and the runbook update.
- [ ] **Step 4: Run** `git add -A && cargo xtask ci` — all `[ok]`.
- [ ] **Step 5: Commit** — `ci: add release workflow with sbom and attestations`.

### Task 8: Docs, review, merge and repository settings

**Files:** Modify `docs/roadmap.md` (step 1 done), `docs/verify-register.md`, `docs/architecture/overview.md` (`koma-app` exists),
`README.md` (where test builds come from), `docs/superpowers/specs/2026-12-01-koma-design.md` §12 packaging line
(NSIS and `.deb` now, per ADR-0034).

- Verify register: close V-48 (`cargo-cyclonedx` 0.5.10) and V-50 (signing hooks per ADR-0034); update V-46 (hosted arm64
  runner labels `ubuntu-24.04-arm` and `windows-11-arm` exist, actions/runner-images README, 2026-12-06; best-effort arm64
  packages are built with phase 1 step 11, when FFmpeg is bundled per architecture), V-49 (installer NSIS, owner 2026-12-06; store
  channels at the first public release) and V-52 (only the PFX path exists; another provider adds its branch to
  `sign-windows`).

- [ ] **Step 1:** Write the doc changes; `cargo xtask ci` — all `[ok]`; commit `docs: record packaging setup`.
- [ ] **Step 2:** Independent review of the whole branch (separate reviewer subagent), findings fixed test-first, review
  recorded on the PR; squash-merge when every required check is green.
- [x] **Step 3 (done 2026-12-06; attestations checked through the REST API (subject digest, workflow, Sigstore certificate and log entry); `gh attestation verify` not run (local gh 2.46)):** With the owner's go-ahead: apply the updated `main-protection.json` (`gh api --method PUT repos/adhupraba/koma/rulesets/28830149 --input …`);
  create the `release` environment with the owner as required reviewer and deployments limited to tags `v*` and
  branch `main`; run `gh workflow run release.yml` (dry run) and
  check `SHA256SUMS`, the SBOM and `gh attestation verify dist/<file> -R adhupraba/koma` for one artefact.
