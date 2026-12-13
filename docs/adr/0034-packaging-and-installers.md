# ADR-0034: Packaging and installers

- **Status:** Accepted (2026-12-06, with plan 1b); superseded in part by [ADR-0044](0044-flatpak-check-on-every-pull-request.md) (Flatpak trigger)
- **Date:** 2026-12-06
- **Proposed by:** Claude, with the owner's answers of 2026-12-06 (skeleton, publisher, Windows installer, Linux formats) · **Approval:** Claude, with the owner's delegation, 2026-12-06 (plan 1b approved)
- **Related:** [ADR-0019](0019-workspace-and-crate-boundaries.md), [ADR-0023](0023-release-signing-readiness.md), [ADR-0030](0030-supply-chain-and-release-engineering.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
ADR-0023 asks for signing-ready installable builds from phase 1, with the app identity in one config file read by
packaging and the app. ADR-0030 leaves the Windows installer type and the store channels to packaging, and asks for
pinned inputs. Facts checked on 2026-12-06 in the published sources of `cargo-packager` 0.11.8 (released 2025-11-27,
MIT OR Apache-2.0; paths inside the crate):
- Formats: NSIS, WiX, `.app`, DMG, AppImage, `.deb` and pacman (`src/package/`). NSIS installs per user without
  administrator rights by default (`config/mod.rs:1125-1132`).
- It reads `[package.metadata.packager]` from `Cargo.toml` (`cli/config.rs:127-160`), with camelCase keys and unknown
  keys rejected (`config/mod.rs`).
- On macOS it signs only when `signingIdentity` is configured (`package/app/mod.rs:146-165`) and always adds
  `--timestamp` (`codesign/macos.rs:212-252`); the identity cannot come from an environment variable.
- On Windows a `signCommand` with `%1` replaces `signtool` and signs the program, the uninstaller (through
  `!uninstfinalize`, run from `<out>/.cargo-packager/nsis/x64`) and the installer (`config/mod.rs:1432-1440`,
  `package/nsis/mod.rs:358, 394-396, 602`). The command is split on spaces (`codesign/windows.rs:130-138`).
- Tools are downloaded into `<user cache>/.cargo-packager` and reused when present (`package/context.rs:23-25`).
  The AppImage tools (AppRun, linuxdeploy and linuxdeploy-plugin-appimage, the last from the moving `continuous` tag;
  `package/appimage/mod.rs:26-40`) and the NSIS ApplicationID plugin (`package/nsis/mod.rs:317`) carry no checksum;
  the NSIS zip and `nsis_tauri_utils.dll` are checked with SHA-1 only. appimagetool, inside the plugin, also downloads
  the AppImage runtime from `continuous` unless given `--runtime-file` (`LDAI_RUNTIME_FILE` for the plugin).
- `winresource` 0.1.34 (MIT) writes version and publisher metadata into the Windows program from
  `[package.metadata.winresource]`.

**Owner decisions (2026-12-06):** the skeleton is a minimal binary (no window until `koma-ui`); the publisher is
"Koma contributors"; the Windows installer is NSIS; Linux gets AppImage, `.deb` and Flatpak.

## Decision
- **Identity.** `crates/koma-app/Cargo.toml` is the one config file: `[package.metadata.packager]` holds
  `identifier = "io.github.adhupraba.koma"`, `productName = "Koma"` and `publisher = "Koma contributors"`, and the
  app reads the same file, embedded at build time. Copies that other formats require (`[package.metadata.winresource]`,
  the Flatpak manifest, desktop file and metainfo) are checked against it by `cargo xtask check-identity` in the gate.
- **Formats.** `cargo-packager` 0.11.8 builds NSIS (Windows x86_64), `.app` (macOS arm64), AppImage and `.deb` (Linux
  x86_64, built on Ubuntu 22.04 for an older glibc). Koma makes the DMG itself with `hdiutil`, after signing the app.
  Flatpak is built with `flatpak-builder` from a manifest in `packaging/flatpak/`, offline from a crate list generated
  from `Cargo.lock`, on the freedesktop 26.08 runtime.
- **Pinned tools.** `cargo xtask package` places every tool that `cargo-packager` would download into its cache first,
  each checked against a SHA-256 recorded in `xtask`; the AppImage plugin comes from a dated release instead of
  `continuous`, and a dated AppImage runtime is pinned too and passed as `LDAI_RUNTIME_FILE`.
- **Signing.** `cargo xtask package` signs the macOS app itself with the hardened runtime and the checked-in
  entitlements: ad-hoc (`-`) unless `KOMA_MACOS_SIGNING_IDENTITY` is set, then verifies the signature. On Windows,
  `signCommand` calls `cargo xtask sign-windows %1`, which signs with `signtool` and a PFX certificate when its
  environment variables are set and does nothing otherwise. Notarisation runs in the release workflow when its
  secrets exist. Other Windows signing providers ([runbook](../release/signing.md)) add their branch to
  `sign-windows` when chosen.
- **Store channels** (Flathub, winget, Homebrew) are submitted at the first public release, not in phase 1.

## Consequences
- Every pull request builds and checks installable packages for all tier-1 platforms; Flatpak builds when packaging
  inputs change and on `main`.
- The app icon is a placeholder until the owner approves Koma's mark.
- Flatpak builds use the Rust of the SDK extension (1.98.0 in `rust-stable` 26.08 on 2026-12-06), not the pinned
  toolchain; the crate's `rust-version` keeps it at or above 1.95.
- `cargo-packager` has had no release for a year; if it stalls further, the formats it builds can move to their
  native tools (`makensis`, `appimagetool`, `dpkg-deb`) behind the same `cargo xtask package`.

## Alternatives considered
- **WiX (MSI):** per-machine, needs administrator rights; not chosen by the owner.
- **Identity in a separate file read by a build script:** build scripts are not measured by coverage, and the
  manifest is already read by `cargo-packager`.
- **`cargo-dist`:** no DMG, AppImage or NSIS output.
