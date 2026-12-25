# koma-app

The Koma application crate: the `koma` program. It reports its name and version and verifies that its bundled
native libraries (`koma-ffmpeg`, `koma-subs`, and `koma-audio`) load at run time (`--check-runtime`), so that
packaging, signing and releases can be built and verified before the full player exists
([plan 1b](../../docs/superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md),
[packaging spec](../../docs/superpowers/specs/2026-12-25-packaging-native-libs-design.md)). The UI and the player
are integrated here in phase 1 step 11.

## App identity
`Cargo.toml` is the one config file for the identity ([ADR-0023](../../docs/adr/0023-release-signing-readiness.md),
[ADR-0034](../../docs/adr/0034-packaging-and-installers.md)): `[package.metadata.packager]` holds the app ID
`io.github.adhupraba.koma`, the product name and the publisher. `cargo-packager` reads it, and the program embeds the
same file at build time. The version is the workspace version. Other formats need copies (`[package.metadata.winresource]`
here, the Flatpak files in `packaging/flatpak/`); `cargo xtask check-identity` keeps them equal.

## Public API
- `main_with(args, manifest, version, out, check_runtime) -> ExitCode` — no argument or `--version` prints
  `Koma <version>`; `--check-runtime` prints the native-library check report; `--help` prints the usage line; exit
  0, 1 when the manifest cannot be read or the runtime check fails, 2 for an unknown argument.
- `check_runtime_with(ffmpeg, libass_version, audio_device) -> anyhow::Result<String>` — checks FFmpeg runtime
  major versions, requires a positive libass version integer, and probes the audio device (reporting
  `unavailable (...)` on headless systems without failing the check).
- `identity::parse(manifest, version) -> anyhow::Result<Identity>`, `Identity { app_id, product_name, publisher, version }`.

## Invariants
- Release builds on Windows use the GUI subsystem: no console window opens, so `--version` prints nothing there; the
  packaging check reads the program's version resource instead and checks the exit code of `--check-runtime`.
- `build.rs` sets Linux `DT_RUNPATH` (`$ORIGIN/../lib/koma:$ORIGIN/../lib`) and macOS `LC_RPATH`
  (`@executable_path/../Frameworks`) on the `koma` binary using `cfg` attributes only.
- `main.rs` and `build.rs` only pass parameters (coverage exclusions); every decision is in `lib.rs` and `identity.rs`.
- `macos/entitlements.plist` is empty: the hardened runtime with no exceptions (ADR-0023).
- `icons/` holds placeholders ([icons/README.md](icons/README.md)).

## How to test
`eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-app`; `cargo run -p koma-app -- --check-runtime` checks the
loaded FFmpeg, libass and audio backend. Packages: `cargo xtask package`.
