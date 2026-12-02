# ADR-0002: Rust-first with performance-critical FFI

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner originally required pure Rust. No production-quality pure-Rust decoders exist for H.264, HEVC, VC-1, MPEG-2, AC-3, E-AC-3, DTS or TrueHD; hardware decoding is only reachable through OS/driver APIs. The owner accepted Rust-first on the condition of "absolute best performance" and support for all codecs.

## Decision
- All Koma code is Rust.
- FFI only where no production-quality Rust alternative exists. Current list: FFmpeg (libavformat, libavcodec, libavutil, libswresample as needed) with dav1d; SQLite (via `rusqlite`, bundled); libass and its dependencies (FriBidi, FreeType, HarfBuzz, fontconfig on Linux); **Skia** (C++, underneath Slint's renderer); OS APIs (D3D11/D3D12, VideoToolbox/CoreVideo/Metal, VA-API/Vulkan, WASAPI/CoreAudio/ALSA, keychains, media controls).
- Each FFI dependency sits behind a safe Rust API; `unsafe` only where ADR-0019 allows, each block with a `// SAFETY:` comment.
- FFI performance rules: zero-copy GPU frames, no per-frame heap allocation (pools), calls at packet/frame granularity, no FFI work on the UI thread except GPU commands in Slint's render callback (single-layer composition, [ADR-0025](0025-video-and-ui-composition.md)).

## Consequences
- Full codec coverage via FFmpeg; hardware decode on every OS.
- C/C++ libraries are built and shipped per platform; LGPL ones are dynamically linked (ADR-0010).
- Replacing an FFI component later (e.g. a Rust ASS renderer) only touches its crate/module.

## Alternatives considered
- Pure Rust only: rejected — fails "all codecs" and hardware decode.
