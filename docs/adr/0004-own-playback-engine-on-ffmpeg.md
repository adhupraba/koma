# ADR-0004: Own playback engine on FFmpeg demux/decode

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Playback quality is the top priority; video must be composited with a wgpu-based UI without copies; HDR/Dolby Vision handling must be precisely controlled.

## Decision
Build `koma-player`: our own state machine, clock, threads and frame scheduler, with `koma-render` for the GPU pipeline. Use FFmpeg only for demuxing and decoding (incl. hwaccel) through `koma-ffmpeg` (thin safe wrapper over raw sys bindings; candidates `ffmpeg-sys-next` or `rusty_ffmpeg`, chosen in S1). All IO goes through Koma's `RandomAccess` via a custom `AVIOContext`.

## Consequences
- Full control and zero-copy integration with the UI.
- We own A/V sync, seeking, frame pacing and tone mapping — significant work, heavily unit-tested with pure logic separated from FFI.

## Alternatives considered
- libmpv: rejected — C-heavy, OpenGL-centric render API, weaker UI integration.
- GStreamer: rejected — heavier, plugin licensing/packaging, codec parity.
- Pure-Rust decoders: rejected (ADR-0002).
