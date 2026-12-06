# koma-app

The Koma application crate: the `koma` program. In phase 1 step 1 it only reports its name and version, so that
packaging, signing and releases can be built and tested before the player exists
([plan 1b](../../docs/superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md)). The UI and the player are
integrated here in phase 1 step 11.

## App identity
`Cargo.toml` is the one config file for the identity ([ADR-0023](../../docs/adr/0023-release-signing-readiness.md),
[ADR-0034](../../docs/adr/0034-packaging-and-installers.md)): `[package.metadata.packager]` holds the app ID
`io.github.adhupraba.koma`, the product name and the publisher. `cargo-packager` reads it, and the program embeds the
same file at build time. The version is the workspace version. Other formats need copies (`[package.metadata.winresource]`
here, the Flatpak files in `packaging/flatpak/`); `cargo xtask check-identity` keeps them equal.

## Public API
- `main_with(args, manifest, version, out) -> ExitCode` — no argument or `--version` prints `Koma <version>`;
  `--help` prints the usage line; exit 0, 1 when the manifest cannot be read, 2 for an unknown argument.
- `identity::parse(manifest, version) -> anyhow::Result<Identity>`, `Identity { app_id, product_name, publisher, version }`.

## Invariants
- Release builds on Windows use the GUI subsystem: no console window opens, so `--version` prints nothing there; the
  packaging check reads the program's version resource instead.
- `main.rs` and `build.rs` only pass parameters (coverage exclusions); every decision is in `lib.rs` and `identity.rs`.
- `macos/entitlements.plist` is empty: the hardened runtime with no exceptions (ADR-0023).
- `icons/` holds placeholders ([icons/README.md](icons/README.md)).

## How to test
`cargo test -p koma-app`; `cargo run -p koma-app -- --version` prints `Koma 0.1.0`. Packages: `cargo xtask package`.
