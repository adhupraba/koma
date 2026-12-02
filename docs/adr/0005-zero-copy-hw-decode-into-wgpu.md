# ADR-0005: Zero-copy hardware decode into wgpu

- **Status:** Proposed — accepted only if spike S1 passes
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner approved the design 2026-12-03; this ADR is accepted when spike S1 passes
- **Related:** [ADR-0025](0025-video-and-ui-composition.md), [ADR-0031](0031-concurrency-and-lifecycle.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
Best performance requires decoded frames to stay on the GPU. The owner's Linux laptop is a hybrid: internal panel on an AMD iGPU, HDMI output (Odyssey G40B) on an NVIDIA RTX 4060 (verified from sysfs on 2026-12-01). FFmpeg 7.0 added D3D12VA decoding of H.264, HEVC, VP9, AV1, MPEG-2 and VC-1 (FFmpeg `Changelog`, checked 2026-12-01). Slint 1.19.1 accepts an application-created wgpu device (`WGPUConfiguration::Manual`, [ADR-0003](0003-slint-ui-with-skia-wgpu.md)).

## Decision
- Windows: D3D11VA → shared handle → D3D12 texture, or FFmpeg's D3D12VA decoder directly (available since FFmpeg 7.0; maturity compared in S1).
- macOS: VideoToolbox → CVPixelBuffer → IOSurface → Metal texture.
- Linux AMD/Intel: VA-API → DMA-BUF → Vulkan external-memory import. Linux NVIDIA: NVDEC/CUDA or Vulkan Video (decided in S1).
- Imports via `wgpu-hal` raw-texture APIs; software decode uploads into pooled textures.
- Decode and render on the GPU that drives the window's display; rebuild on display change; cross-GPU copy only as fallback.
- Decoder frame pools sized for the GPU queue depth plus reference frames.

### Frame hand-off contract
- **Owner of decoder surfaces:** `koma-ffmpeg`. It hands `koma-player` a `DecodedFrame` (name **[Call]**) that holds
  a reference to the hardware frame (no copy) and returns the surface to the decoder pool when dropped. Frame
  structs are pre-allocated with the pool, so no heap allocation happens per frame.
- **Descriptor:** `koma-render` defines `GpuFrame` (name **[Call]**), plain data with no FFmpeg types: the platform
  handle (DMA-BUF file descriptors with modifier and plane layout; a D3D shared handle or resource with its array
  slice; an IOSurface), pixel format, size and colour metadata (matrix, range, primaries, transfer, HDR
  metadata). `koma-ffmpeg` fills it from its frame. Dependency edges stay as [ADR-0019](0019-workspace-and-crate-boundaries.md)
  states: `koma-player` → `koma-ffmpeg` and `koma-render`; `koma-render` does not depend on `koma-ffmpeg`.
- **Import cache:** `koma-render` imports each decoder surface once and reuses the wgpu texture while the pool
  recycles that surface.
- **Lifetime:** `koma-player` keeps a `DecodedFrame` alive until the GPU work that samples it has completed
  (submission index reached), then drops it. Dropping earlier is a use-after-free on the GPU.
- **Synchronisation:** decoder-to-renderer synchronisation per OS (shared D3D fences or keyed mutexes; implicit or
  explicit DMA-BUF synchronisation with Vulkan; IOSurface completion on macOS) is measured and fixed in S1
  **[Verify]**.
- **Presentation:** the frame scheduler in `koma-player` picks the frame; `koma-render` draws it into the video
  texture that Slint shows (phase 1), or into a phase-2 HDR surface ([ADR-0025](0025-video-and-ui-composition.md)).

## Consequences
- Highest technical risk; validated first, on both Linux GPUs, Windows and macOS. Fallback: GPU-to-GPU copy (never a CPU round trip).
- The hottest and most `unsafe` interface has one owner per side and an explicit lifetime rule.

## Alternatives considered
- Always copy decoded frames through CPU memory: rejected — bandwidth cost at 4K HDR.
- Let FFmpeg or the OS render video into its own native surface: rejected; Koma's own renderer
  ([ADR-0025](0025-video-and-ui-composition.md)) keeps tone mapping, subtitles and pacing under Koma's control.
