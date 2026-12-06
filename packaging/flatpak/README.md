# Flatpak packaging

The manifest, desktop file and AppStream metainfo for Koma ([ADR-0034](../../docs/adr/0034-packaging-and-installers.md)).
File names derive from the app identifier; `cargo xtask check-identity` keeps the names inside them equal to the
identity in `crates/koma-app/Cargo.toml`.

## Local build
Needs `flatpak`, `flatpak-builder`, the `org.freedesktop.Platform`/`Sdk` 26.08 runtimes and the
`org.freedesktop.Sdk.Extension.rust-stable` extension. `cargo-sources.json` is generated from `Cargo.lock` with
`flatpak-cargo-generator.py` from the flatpak-builder-tools project and is not committed.

```sh
python3 flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json
flatpak-builder --user --install --force-clean .flatpak-builder/build packaging/flatpak/io.github.adhupraba.koma.yml
flatpak run io.github.adhupraba.koma
```

## Validate
```sh
desktop-file-validate packaging/flatpak/io.github.adhupraba.koma.desktop
appstreamcli validate --no-net packaging/flatpak/io.github.adhupraba.koma.metainfo.xml
```
