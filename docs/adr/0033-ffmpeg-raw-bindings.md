# ADR-0033: FFmpeg raw bindings crate

- **Status:** Proposed — awaiting the owner's approval
- **Date:** 2026-12-06
- **Proposed by:** Claude, from spike S1 · **Approval:** pending
- **Supersedes:** [ADR-0010](0010-licensing-policy.md) in part (its list of allowed licences gains a crate-level
  WTFPL exception), once accepted; ADR-0010 then gets a link here (ADR-0001)
- **Related:** [ADR-0004](0004-own-playback-engine-on-ffmpeg.md), [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md), [ADR-0010](0010-licensing-policy.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
ADR-0004 and ADR-0032 leave the choice of the raw bindings crate under `koma-ffmpeg`, `ffmpeg-sys-next` or
`rusty_ffmpeg`, to spike S1. Zero-copy decoding ([ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md)) needs FFmpeg's
hardware-context structs (`AVVulkanDeviceContext`, `AVVkFrame` and the VA-API, D3D11VA, D3D12VA and VideoToolbox
contexts). Checked on crates.io and in the published crate sources on 2026-12-06:
- `ffmpeg-sys-next` 9.1.1 (published 2026-11-11), licence WTFPL. It binds `hwcontext.h`, `hwcontext_drm.h` and,
  through a wrapper header, the per-API hardware contexts (Vulkan, VA-API, VideoToolbox and QSV with stand-ins for the
  vendor SDK headers; D3D11VA and D3D12VA with opaque handle types; CUDA). It supports FFmpeg up to 9.1. Spike S1 used
  it on Linux with FFmpeg 8.0.1.
- `rusty_ffmpeg` 0.17.0+ffmpeg.8.1 (published 2026-04-10), licence MIT. Every `hwcontext_*.h` header is commented out
  in its build script; it supports FFmpeg up to 8.1.
- FFmpeg 9.1 is the newest release (ffmpeg.org download page, 2026-12-06); ADR-0032 pins the newest stable release when
  phase 1 starts.
- WTFPL is not in [ADR-0010](0010-licensing-policy.md)'s list of allowed licences. It grants every permission and sets
  no conditions, so it adds no obligation to Koma's MIT source or to its binaries.

## Decision
- `koma-ffmpeg` uses `ffmpeg-sys-next`, pinned to an exact version, with only the features it calls.
- `deny.toml` gets a licence exception for `WTFPL` limited to that crate, added together with the crate; the
  third-party notices list it. This supersedes ADR-0010 in part: it adds one crate-level exception to ADR-0010's
  list, like the Slint exception there.

## Consequences
- The hardware-context bindings for every OS come from one crate; Koma maintains no bindings of its own.
- New FFmpeg releases need a matching release of the crate before Koma can upgrade.

## Alternatives considered
- `rusty_ffmpeg` (MIT): lacks the hardware-context bindings, so Koma would generate them itself and duplicate FFmpeg
  types between two binding sets; supports FFmpeg up to 8.1 only.
- Koma's own sys crate generated with `bindgen` (MIT): full control, but a build script to maintain and a new crate
  under [ADR-0019](0019-workspace-and-crate-boundaries.md).
