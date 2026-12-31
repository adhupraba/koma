# Flatpak packaging

The manifest, desktop file and AppStream metainfo for Koma ([ADR-0034](../../docs/adr/0034-packaging-and-installers.md)).
File names derive from the app identifier; `cargo xtask check-identity` keeps the names inside them equal to the
identity in `crates/koma-app/Cargo.toml`.

## Local build
Needs `flatpak`, `flatpak-builder`, the `org.freedesktop.Platform`/`Sdk` 26.08 runtimes and the
`org.freedesktop.Sdk.Extension.rust-stable` and `org.freedesktop.Sdk.Extension.llvm22` extensions. `cargo-sources.json` is generated from `Cargo.lock` with
`flatpak-cargo-generator.py` from the flatpak-builder-tools project and is not committed.

```sh
python3 flatpak-cargo-generator.py Cargo.lock -o packaging/flatpak/cargo-sources.json
flatpak-builder --user --install --force-clean .flatpak-builder/build packaging/flatpak/io.github.adhupraba.koma.yml
flatpak run io.github.adhupraba.koma
```

## Scope
Flatpak is Linux x86_64 only ([ADR-0077](../../docs/adr/0077-linux-and-windows-arm64-support.md)): the manifest
pins the x86_64 Skia archive (`only-arches: [x86_64]`) and `flatpak.yml` runs on x86_64. An aarch64 Skia asset
exists upstream (checked 2026-12-31: [design §2](../../docs/superpowers/specs/2026-12-31-arm64-ci-packaging-design.md#2-constraints-and-facts-checked-2026-12-31),
[V-47](../../docs/verify-register.md)), but arm64 Flatpak needs a separate manifest pin, builder setup and
verification; it is out of scope and needs a new ADR. Linux arm64 ships `.deb` and AppImage.

## Native libraries and runtime permissions
The manifest builds pinned `Vulkan-Headers` (`1.4.341.0`), `dav1d` (`1.5.5`), `libass` (`0.17.5` with three upstream
patches and Koma's own two: `koma-memory-bounds` and `koma-clang-arm64-asm`) and LGPL `ffmpeg` (`9.1`, matching
`xtask/ffmpeg.toml`) into `/app`, sets
`FFMPEG_DIR=/app`, and requests Wayland/X11, IPC, DRI, PulseAudio, network, `FileManager1` reveal and MPRIS
ownership permissions.

## Validate
```sh
desktop-file-validate packaging/flatpak/io.github.adhupraba.koma.desktop
appstreamcli validate --no-net packaging/flatpak/io.github.adhupraba.koma.metainfo.xml
```
