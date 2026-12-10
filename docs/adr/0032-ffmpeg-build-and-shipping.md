# ADR-0032: FFmpeg build and shipping

- **Status:** Superseded by [ADR-0038](0038-ffmpeg-build-adds-libswresample.md) (2026-12-10)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0002](0002-rust-first-ffi-policy.md), [ADR-0004](0004-own-playback-engine-on-ffmpeg.md), [ADR-0010](0010-licensing-policy.md), [ADR-0026](0026-security-model.md), [ADR-0030](0030-supply-chain-and-release-engineering.md)

## Context
FFmpeg is Koma's largest build, licensing and security footprint. The design doc only said "pinned version, LGPL
configuration, dynamically linked". FFmpeg 7.0 added "D3D12VA hardware accelerated H264, HEVC, VP9, AV1, MPEG-2
and VC1 decoding" (FFmpeg `Changelog`, checked 2026-12-01 in the docs review). Koma reads all input through its own
AVIO callbacks, so FFmpeg never needs network or file protocols.

## Decision
- **Version.** The newest stable FFmpeg release when phase 1 starts (at least 7.0, for D3D12VA), pinned by version
  and source SHA-256; upgraded by hand, with sample-media integration tests, and for security fixes per
  [ADR-0026](0026-security-model.md).
- **Configuration.** LGPL only: never `--enable-gpl` or `--enable-nonfree` ([ADR-0010](0010-licensing-policy.md)).
  Enabled: every decoder, demuxer and parser; dav1d (`--enable-libdav1d`); the hardware decoders per OS (D3D11VA
  and D3D12VA on Windows, VideoToolbox on macOS, VA-API, Vulkan and NVDEC on Linux). Disabled: programs, docs,
  network and protocols, devices, encoders, muxers, filters and every library Koma does not call. The exact flag
  list is written and **[Verify]**-checked against the pinned version when `koma-ffmpeg` is built, and it is
  published with each release.
- **Build.** CI builds FFmpeg and dav1d from the pinned sources for every OS and architecture as shared
  libraries, cached by version and flag hash ([ADR-0030](0030-supply-chain-and-release-engineering.md)). Release
  builds never use a system FFmpeg; development builds may, if its major version matches **[Call]**.
- **Shipping.** Windows: DLLs next to `koma.exe`. macOS: dylibs in `Koma.app/Contents/Frameworks` with `@rpath`,
  signed with the app. Linux AppImage: in the image's library folder. Flatpak: built as a module of Koma's
  manifest with the same flags. Exact layouts are **[Verify]**-checked with `cargo-packager`.
- **LGPL compliance.** Dynamic linking only; every release publishes the exact FFmpeg source, any patches and the
  configure flags; the notices list FFmpeg's licence. Whether replacing a dylib inside a signed macOS app bundle
  needs extra instructions for users is **[Verify]** before the first signed release.
- **Bindings.** Raw sys bindings generated against the pinned headers; the crate (`ffmpeg-sys-next` or
  `rusty_ffmpeg`) is chosen in spike S1 ([ADR-0004](0004-own-playback-engine-on-ffmpeg.md)).

## Consequences
- A smaller attack surface and smaller binaries than a default FFmpeg build.
- Each FFmpeg upgrade is a deliberate change with integration tests on the hardware matrix.

## Alternatives considered
- **System FFmpeg on Linux:** configurations differ between distributions (some include GPL parts) and versions
  drift. Rejected for releases.
- **Static linking:** would make LGPL compliance harder (relinking). Rejected.
- **Prebuilt third-party FFmpeg packages:** unknown flags and provenance. Rejected.
