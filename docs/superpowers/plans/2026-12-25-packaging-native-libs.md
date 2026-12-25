# Packaging native libraries and audio output — implementation plan

- **Date:** 2026-12-25
- **Spec:** [2026-12-25-packaging-native-libs-design.md](../specs/2026-12-25-packaging-native-libs-design.md)
- **Branch:** `feat/package-native-libs` (from `origin/main` at `0d60ede`)

## Tasks

1. **Expose `koma_subs::library_version()` (TDD):**
   - Declare `ass_library_version` in `crates/koma-subs/src/ffi/mod.rs` and wrap it in a safe
     documented `pub fn library_version() -> i32`.
   - Re-export `library_version` from `crates/koma-subs/src/lib.rs` and add a unit test.
2. **Wire `koma-ffmpeg`, `koma-subs`, and `koma-audio` into `koma-app` (TDD):**
   - Add dependencies and `[package.metadata.packager]` (`resources`, `deb.depends`, `deb.files`,
     `appimage.excludedLibs`, `appimage.files`) to `crates/koma-app/Cargo.toml`.
   - Add Linux `DT_RUNPATH` and macOS `LC_RPATH` `#[cfg(...)]` arms in `crates/koma-app/build.rs`.
   - Add `check_runtime_with` and `--check-runtime` handling to `crates/koma-app/src/lib.rs` and
     wire `main.rs`.
   - Verify 100% coverage and zero missed mutants in `koma-app`.
3. **Stage, sign, and verify bundled native libraries in `xtask/src/package.rs` (TDD):**
   - Add `STAGE_DIR`, `runtime_libraries(os, listing)`, and FFmpeg readiness/environment setup in
     `run_with`.
   - Linux: clear `LD_LIBRARY_PATH`, verify `.deb` `Depends`, extract `.deb`, confirm every staged
     library exists under `usr/lib/koma`, and run `--version` and `--check-runtime` on both `.deb`
     and `.AppImage`.
   - macOS: copy dylibs into `Koma.app/Contents/Frameworks`, sign each dylib before signing `Koma.app`
     inside-out, verify with `codesign --verify --deep --strict --verbose=2`, and run `--version`
     and `--check-runtime` without `DYLD_LIBRARY_PATH`.
   - Windows: verify every DLL exists in `%LOCALAPPDATA%\Koma` and run `--check-runtime` with `PATH`
     restricted to Windows system directories.
4. **Update CI packaging action, Flatpak manifest, and Flatpak workflow:**
   - Update `.github/actions/prepare-packaging/action.yml` to install Linux system libraries,
     restore/build/save `.ffmpeg/install` (isolating `ubuntu-22.04` cache key on Linux), and build
     `xtask`, `ffmpeg`, `cargo-packager`, and `koma-app`.
   - Update `packaging/flatpak/io.github.adhupraba.koma.yml` with `finish-args`, `FFMPEG_DIR: /app`,
     pinned `vulkan-headers`, `dav1d`, `libass`, and `ffmpeg` modules, and `.ffmpeg` skip.
   - Add `--check-runtime` smoke test to `.github/workflows/flatpak.yml`.
5. **Update docs and verify end-to-end:**
   - Update `docs/testing/coverage-exclusions.md` (`crates/koma-app/build.rs` reason only), crate
     READMEs (`koma-app`, `koma-subs`, `xtask`), `packaging/flatpak/README.md`,
     `docs/verify-register.md` (V-44; close V-76 after Flatpak CI passes), and `docs/progress.md`.
   - Stage all `.rs` files, run `cargo xtask ci --base origin/main` and `cargo xtask package`
     locally, inspect `readelf -d target/release/koma` and `dpkg-deb -c target/packages/*.deb`.
   - Run independent `pro` review (ADR-0036), open PR, wait for all 7 active CI checks, squash-merge,
     and sync `main`.
