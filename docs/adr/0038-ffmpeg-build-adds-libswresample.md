# ADR-0038: FFmpeg build adds libswresample

- **Status:** Accepted (owner decision, 2026-12-10)
- **Date:** 2026-12-10
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-10
- **Supersedes:** [ADR-0032](0032-ffmpeg-build-and-shipping.md) (FFmpeg build and shipping)
- **Related:** [ADR-0002](0002-rust-first-ffi-policy.md), [ADR-0004](0004-own-playback-engine-on-ffmpeg.md), [ADR-0010](0010-licensing-policy.md), [ADR-0026](0026-security-model.md), [ADR-0030](0030-supply-chain-and-release-engineering.md), [ADR-0033](0033-ffmpeg-raw-bindings.md), [step 3 design](../superpowers/specs/2026-12-09-koma-ffmpeg-step3-design.md)

## Context
[ADR-0032](0032-ffmpeg-build-and-shipping.md) built only the FFmpeg libraries Koma calls: `libavutil`, `libavcodec` and
`libavformat`, with `--disable-swresample`. Planning step 3b showed what that costs (FFmpeg 9.1 sources, checked
2026-12-10):
- **DSD audio is not playable.** Without libswresample, the DSD decoders (`dsd_lsbf`, `dsd_msbf`, their planar
  forms), the DST decoder and WavPack's DSD mode output the raw 1-bit stream (`AV_SAMPLE_FMT_DSD`), not PCM
  (`libavcodec/dsddec.c`, `dstdec.c`, `wavpack.c`: the conversion is compiled only when
  `CONFIG_SWRESAMPLE && FF_API_DSD_PCM`). Koma has no DSD-to-PCM converter of its own.
- **FFmpeg's native Opus decoder is not built.** `configure` declares `opus_decoder_deps="swresample"`, so
  `--disable-swresample` silently turned it off (`config_components.h` of the current build: `CONFIG_OPUS_DECODER 0`),
  although ADR-0032 and the step 3 design meant every decoder to stay enabled.

With libswresample built, `configure` adds it to libavcodec's dependencies
(`prepend avcodec_deps "swresample"`, `configure` lines 8250–8251), the DSD and DST decoders output float PCM
(`AV_SAMPLE_FMT_FLTP`, DST `AV_SAMPLE_FMT_FLT`) at the stream's byte rate (352,800 Hz for DSD64), and the Opus decoder
is built. Koma's own code still does not call libswresample.

## Decision
- **Version.** Unchanged from ADR-0032: the newest stable FFmpeg release when phase 1 starts (at least 7.0, for
  D3D12VA; FFmpeg 9.1 today), pinned by version and source SHA-256; upgraded by hand, with sample-media integration
  tests, and for security fixes per [ADR-0026](0026-security-model.md).
- **Configuration.** LGPL only: never `--enable-gpl` or `--enable-nonfree` ([ADR-0010](0010-licensing-policy.md)).
  Enabled: every decoder, demuxer and parser; dav1d (`--enable-libdav1d`); the hardware decoders per OS (D3D11VA and
  D3D12VA on Windows, VideoToolbox on macOS, VA-API, Vulkan and NVDEC on Linux, from step 5). Libraries built:
  `libavutil`, `libavcodec`, `libavformat` and, **new in this ADR, `libswresample`**, which libavcodec needs for
  DSD, DST and Opus decoding. Disabled: programs, docs, network and protocols, devices, encoders, muxers, filters,
  `libavdevice`, `libavfilter` and `libswscale`. The build check fails unless `config.h` has
  `CONFIG_SWRESAMPLE 1` and `config_components.h` has `CONFIG_OPUS_DECODER 1`. The exact flag list is checked against the pinned version
  (V-43) and published with each release.
- **Build.** Unchanged: CI builds FFmpeg and dav1d from the pinned sources for every OS and architecture as shared
  libraries, cached by version and flag hash ([ADR-0030](0030-supply-chain-and-release-engineering.md)). Release builds
  never use a system FFmpeg; development builds may, if its major version matches **[Call]**.
- **Shipping.** Unchanged, with one more library: Windows: DLLs next to `koma.exe`. macOS: dylibs in
  `Koma.app/Contents/Frameworks` with `@rpath`, signed with the app. Linux AppImage: in the image's library
  folder. Flatpak: built as a module of Koma's manifest with the same flags. Exact layouts are **[Verify]**-checked
  with `cargo-packager` (V-44); `libswresample` ships wherever `libavcodec` does.
- **LGPL compliance.** Unchanged: dynamic linking only; every release publishes the exact FFmpeg source, any patches
  and the configure flags; the notices list FFmpeg's licence. libswresample is LGPL 2.1 or later like the rest of
  the build, so the licence terms do not change. Whether replacing a dylib inside a signed macOS app bundle needs
  extra instructions for users stays **[Verify]** (V-45).
- **Bindings.** Raw bindings through `ffmpeg-sys-next` ([ADR-0033](0033-ffmpeg-raw-bindings.md)). Its
  `swresample` feature stays off: Koma does not call libswresample, and the libraries find it at run time through
  their own run paths (`$ORIGIN`, `@rpath` with `@loader_path`, or one DLL folder), as they find dav1d.

## Consequences
- DSD (DSF, DFF, WavPack DSD) and Opus files decode to PCM with no conversion code in Koma.
- One more shared library to build, cache and ship. Every FFmpeg cache rebuilds once, because the pin
  file's hash changes.
- **Deprecation risk.** FFmpeg marks DSD-to-PCM conversion inside the decoder as deprecated: it exists only while
  `FF_API_DSD_PCM` is set, which is `LIBAVCODEC_VERSION_MAJOR < 64` (`libavcodec/version_major.h`), and the decoder
  logs a deprecation warning. The next libavcodec major version removes it. Upgrading to that version must then set
  `request_sample_fmt` to `AV_SAMPLE_FMT_DSD` and convert with libswresample from Koma (the `swresample` feature of
  `ffmpeg-sys-next`, a small FFI addition), or with a Rust converter. The upgrade's integration tests catch the change:
  the DSD test expects PCM.
- The attack surface grows by libswresample's DSD conversion code, reached only through those decoders.

## Alternatives considered
- **Keep libswresample out and skip DSD in phase 1:** leaves DSD unplayable and the Opus decoder missing. Rejected by
  the owner (2026-12-10).
- **Request raw DSD and convert in Rust:** avoids the deprecated path, but adds a DSP component Koma does not need
  yet; still possible when `FF_API_DSD_PCM` goes away.
- **Call libswresample from Koma now:** more FFI for no gain while the decoders convert by themselves.
