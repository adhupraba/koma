# Packaging native libraries and audio output

- **Date:** 2026-12-25
- **Status:** Accepted for implementation (pre-Step-11 milestone)
- **Related:** [ADR-0034](../../adr/0034-packaging-and-installers.md),
  [ADR-0037](../../adr/0037-linux-audio-output-and-iec61937-packer.md),
  [ADR-0038](../../adr/0038-ffmpeg-build-adds-libswresample.md),
  [ADR-0052](../../adr/0052-subtitles-rendered-through-libass.md),
  [verify register](../../verify-register.md) (V-44, V-76)

## 1. Goal

Ship Koma's pinned FFmpeg libraries (`libavutil`, `libavcodec`, `libavformat`, `libswresample`),
`dav1d`, `libass` (plus `FreeType`, `HarfBuzz`, and `FriBidi` on Windows and macOS), and audio output
(`cpal` with ALSA/PulseAudio on Linux) inside every package format Koma builds (`.deb`, `.AppImage`,
Windows NSIS, macOS `.app`/`.dmg`, and Flatpak), and verify inside each package that dynamic loading
works without pointing `LD_LIBRARY_PATH`, `DYLD_LIBRARY_PATH`, or `PATH` at `.ffmpeg/install`.

## 2. Verified `cargo-packager` 0.11.8 facts (checked 2026-12-25)

Checked directly in the published `cargo-packager-0.11.8/src/` crate sources:

- `deb.files` (`src/package/deb/mod.rs:248-287`): maps source directories or files to paths inside
  the `.deb` data archive (absolute targets strip the leading `/`). Uses `fs::copy`, so symlinks are
  followed and copied as regular files.
- `deb.depends` (`src/config/mod.rs:178-179`, `src/package/deb/mod.rs:326-331`): writes a
  comma-separated `Depends:` line in `DEBIAN/control`.
- `appimage.files` (`src/package/appimage/mod.rs:110-112`): calls `deb::copy_custom_files` into
  `appimage_deb/data`, which `src/package/appimage/appimage:13` copies into `<app>.AppDir`.
- `appimage.excludedLibs` (`src/config/mod.rs:384-385`, `src/package/appimage/mod.rs:155-162`):
  passes `--exclude-library <glob>` to `linuxdeploy`.
- `resources` (`src/config/mod.rs:1703-1710`, `src/package/nsis/mod.rs:94-110`): supports glob
  patterns. For NSIS, matched files are installed directly into `$INSTDIR` next to `koma.exe`. When a
  glob matches no files, `glob::glob` returns an empty list, so `resources = ["../../target/package-libs/*.dll"]`
  adds nothing on Linux or macOS.
- `macos.frameworks` (`src/package/app/mod.rs:429-480`): copies `.dylib` files into
  `Contents/Frameworks`, but requires paths relative to `crates/koma-app/` at config-parse time.
  Copying inside `xtask/src/package.rs` after `cargo packager --formats app` lets us select the
  exact versioned dylibs built in `.ffmpeg/install/lib` without hard-coding SONAME versions in
  `Cargo.toml`, and sign them inside-out before signing `Koma.app`.

## 3. Per-OS runtime library layout

`xtask::package::runtime_libraries` selects only the runtime SONAME / versioned dylib / DLL files
from `.ffmpeg/install` so no duplicate copies exist inside packages:

- **Linux** (`.ffmpeg/install/lib`): `lib<stem>.so.<digits>` for `avutil`, `avcodec`, `avformat`,
  `swresample`, `dav1d`, and `ass` (6 files). Staged into `target/package-libs`.
  - Binary `DT_RUNPATH`: `$ORIGIN/../lib/koma:$ORIGIN/../lib` (emitted with `--enable-new-dtags`
    from `crates/koma-app/build.rs`).
  - `.deb`: `/usr/lib/koma/<lib>`, plus `Depends:` listing `libasound2t64 | libasound2`,
    `libfontconfig1`, `libfreetype6`, `libharfbuzz0b`, `libfribidi0`, `libva2`, `libva-drm2`, and
    `libdrm2`.
  - `.AppImage`: `/usr/lib/<lib>`, with `libva.so*` and `libva-drm.so*` excluded from `linuxdeploy`
    bundling so host graphics drivers stay compatible.
  - **Ubuntu 22.04 cache isolation**: `.github/actions/prepare-packaging/action.yml` uses the cache
    key `ffmpeg-ubuntu-22.04-${{ runner.arch }}-${{ hashFiles('xtask/ffmpeg.toml') }}` on Linux so
    glibc 2.39 binaries from `ci.yml` (`ubuntu-latest`) are never reused in `ubuntu-22.04` packages.
- **macOS** (`.ffmpeg/install/lib`): `lib<stem>.<digits>.dylib` for `avutil`, `avcodec`, `avformat`,
  `swresample`, `dav1d`, `ass`, `freetype`, `harfbuzz`, and `fribidi` (9 files).
  - Binary `LC_RPATH`: `@executable_path/../Frameworks` (from `crates/koma-app/build.rs`).
  - Copied into `Koma.app/Contents/Frameworks/<lib>` after `cargo packager --formats app`.
  - Signed inside-out: each dylib is signed with `--force --options runtime` (no entitlements), then
    `Koma.app` is signed with `--entitlements crates/koma-app/macos/entitlements.plist`, then verified
    with `codesign --verify --deep --strict --verbose=2`.
- **Windows** (`.ffmpeg/install/bin`): `*.dll` matching `<stem>`, `<stem>-*`, `lib<stem>`, or
  `lib<stem>-*` (case-insensitive) for `avutil`, `avcodec`, `avformat`, `swresample`, `dav1d`, `ass`,
  `freetype`, `harfbuzz`, and `fribidi` (9 stems).
  - Staged into `target/package-libs` and bundled into `$INSTDIR` via `resources`.
- **Flatpak** (`packaging/flatpak/io.github.adhupraba.koma.yml`):
  - Builds pinned `vulkan-headers` (`1.4.341.0`), `dav1d` (`1.5.5`), `libass` (`0.17.5` with the
    three carried patches), and `ffmpeg` (`9.1`, `buildsystem: simple` with the exact LGPL common
    and Linux flags from `xtask/ffmpeg.toml`, minus `--extra-ldsoflags`) into `/app`.
  - Sets `FFMPEG_DIR: /app` in `build-options.env`.
  - Asserts the required `config.h` and `config_components.h` defines, LGPL licence string, and
    absence of GPL/nonfree/version 3 during the Flatpak build.
  - Adds `finish-args` for Wayland, fallback X11, IPC, DRI, PulseAudio, network, file-manager
    reveal, and MPRIS ownership.

## 4. End-to-end runtime check (`--check-runtime`)

`koma-app` now links `koma-ffmpeg`, `koma-subs`, and `koma-audio` (no `unsafe` added to `koma-app`)
and exposes `--check-runtime`:

- Calls `koma_ffmpeg::check_runtime()` to confirm `libavutil`, `libavcodec`, and `libavformat` load
  and match compiled major versions (transitively proving `libswresample` and `libdav1d` resolve).
- Calls `koma_subs::library_version()` (new safe wrapper over `ass_library_version()` in
  `koma-subs`) and requires a positive version integer.
- Calls `koma_audio::Backend::device` on `CpalBackend` (retaining `libasound.so.2` linkage on Linux
  and proving initialisation does not panic). Headless runners have no sound device, so an
  `OutputError` is reported as `unavailable (<error>)` rather than failing the check.

Every packaging verification runs `--check-runtime` with the build-time library path removed
(`env -u LD_LIBRARY_PATH`, `env -u DYLD_LIBRARY_PATH`, or `PATH="$env:SystemRoot\System32;$env:SystemRoot"`
on Windows), plus `flatpak run io.github.adhupraba.koma --check-runtime` in `flatpak.yml`.

## 5. Non-goals and open items

- Does not yet wire the UI (`koma-ui`) or playback engine (`koma-player`) into `koma-app` (Step 11).
- Windows and macOS package runtime execution checks run on CI (`package / windows` is active;
  `package / macos` remains off by owner request until the end of Phase 1).
- LGPL relinking instructions for signed macOS bundles remain tracked as V-45.
