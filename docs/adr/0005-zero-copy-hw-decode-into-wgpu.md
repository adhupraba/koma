# ADR-0005: Zero-copy hardware decode into wgpu

- **Status:** Proposed — accepted only if spike S1 passes; the Linux part met the go criterion on 2026-12-06
  (see Spike results); Windows and macOS are not yet run
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner approved the design 2026-12-03; this ADR is accepted when spike S1 passes
- **Related:** [ADR-0025](0025-video-and-ui-composition.md), [ADR-0031](0031-concurrency-and-lifecycle.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
Best performance requires decoded frames to stay on the GPU. The owner's Linux laptop is a hybrid: internal panel on an AMD iGPU, HDMI output (Odyssey G40B) on an NVIDIA RTX 4060 (verified from sysfs on 2026-12-01). FFmpeg 7.0 added D3D12VA decoding of H.264, HEVC, VP9, AV1, MPEG-2 and VC-1 (FFmpeg `Changelog`, checked 2026-12-01). Slint 1.19.1 accepts an application-created wgpu device (`WGPUConfiguration::Manual`, [ADR-0003](0003-slint-ui-with-skia-wgpu.md)).

## Decision
- Windows: D3D11VA → shared handle → D3D12 texture, or FFmpeg's D3D12VA decoder directly (available since FFmpeg 7.0; maturity compared in S1).
- macOS: VideoToolbox → CVPixelBuffer → IOSurface → Metal texture.
- Linux AMD/Intel: VA-API → DMA-BUF → Vulkan external-memory import. Linux NVIDIA: Vulkan Video on the shared device (S1, 2026-12-06). Vulkan Video also works on AMD (S1); it can replace VA-API there once FFmpeg's DPB images pass Vulkan validation (see Spike results).
- Imports via `wgpu-hal` raw-texture APIs; software decode uploads into pooled textures.
- Decode and render on the GPU that drives the window's display; rebuild on display change; cross-GPU copy only as fallback.
- Decoder frame pools sized for the GPU queue depth plus reference frames.

### Frame hand-off contract
- **Owner of decoder surfaces:** `koma-ffmpeg`. It hands `koma-player` a decoded frame that holds a reference to the
  hardware frame (no copy) and returns the surface to the decoder pool when dropped. The software frames are
  `VideoFrame` and `AudioFrame` (step 3b; they settle the `DecodedFrame` **[Call]**): each owns one FFmpeg frame,
  allocated once and refilled, whose buffers return to the decoder's pool when it is refilled or dropped. The hardware
  frame type is named in step 5. Frame structs are pre-allocated with the pool, so no heap allocation happens per
  frame.
- **Descriptor:** `koma-render` defines `GpuFrame` (name **[Call]**), plain data with no FFmpeg types: the platform
  handle (DMA-BUF file descriptors with modifier and plane layout; a D3D shared handle or resource with its array
  slice; an IOSurface), pixel format, size and colour metadata (matrix, range, primaries, transfer, HDR
  metadata). `koma-ffmpeg` fills it from its frame. Dependency edges stay as [ADR-0019](0019-workspace-and-crate-boundaries.md)
  states: `koma-player` → `koma-ffmpeg` and `koma-render`; `koma-render` does not depend on `koma-ffmpeg`.
- **Import cache:** `koma-render` imports each decoder surface once and reuses the wgpu texture while the pool
  recycles that surface.
- **Lifetime:** `koma-player` keeps a decoded frame alive until the GPU work that samples it has completed
  (submission index reached), then drops it. Dropping earlier is a use-after-free on the GPU.
- **Synchronisation:** decoder-to-renderer synchronisation per OS is measured and fixed in S1. Linux (S1,
  2026-12-06): with Vulkan Video, the conversion submission waits on the frame's FFmpeg timeline semaphore
  (`AVVkFrame`) and signals its next value; with VA-API, the decode thread calls `vaSyncSurface` before the hand-off,
  and the imported DMA-BUF image is acquired from and released to the foreign queue family each frame. Windows
  (shared D3D fences or keyed mutexes) and macOS (IOSurface completion) **[Verify]**.
- **Presentation:** the frame scheduler in `koma-player` picks the frame; `koma-render` draws it into the video
  texture that Slint shows (phase 1), or into a phase-2 HDR surface ([ADR-0025](0025-video-and-ui-composition.md)).

## Spike results
**Linux part, 2026-12-06** (GNOME 50.1 on Wayland; AMD Radeon 780M, RADV in Mesa 26.0.8, driving the built-in
2560 × 1600 panel at 165 Hz; NVIDIA RTX 4060 Laptop, driver 595.99.02, driving the Odyssey G40B over HDMI at
239.76 Hz; FFmpeg 8.0.1 from the distribution through `ffmpeg-sys-next` 9.1.1; Slint 1.19.1 with Skia on wgpu 30.0.2;
sample: the 4K HEVC Main 10 clip at 120 Mb/s listed in [sample media](../testing/sample-media.md#public-samples)). Spike
code is throwaway and not in the repository ([ADR-0022](0022-spikes-outside-the-gated-workspace.md)).

| Question | Result |
|---|---|
| Shared device | Koma creates the Vulkan device with wgpu-hal's `open_with_callback`, adding the video-decode and compute queue families, the video, external-memory and external-semaphore extensions, sampler Y′CbCr conversion, synchronization2, timeline semaphores, host query reset and video maintenance 1. FFmpeg's Vulkan device context is built over that device, and Slint's Skia renderer runs on it through `WGPUConfiguration::Manual`. Works on both GPUs. |
| Decode rate (decode only, 8 s) | NVIDIA Vulkan Video 272.7 fps; AMD Vulkan Video 188 fps; AMD VA-API 193.5 fps. Decode-thread CPU 0.60–0.68 ms per frame. |
| Zero copy | Decoded frames stay on the GPU. One conversion pass samples the 10-bit planes (`R10X6` and `R10X6G10X6` views) into the `Rgba8Unorm` texture that Slint shows. Conversion GPU time p50 with redraw forced every vsync: 0.10 ms (NVIDIA), 0.54–1.21 ms (AMD); paced to video frames, 1.06–1.72 ms p50, with an NVIDIA p99 of 5.66 ms as its clocks dropped. |
| Synchronisation | As described under the frame hand-off contract. Vulkan synchronisation validation is clean on NVIDIA and on the AMD VA-API path; removing the semaphore wait makes it report a write-racing-read hazard, so the check is live. On NVIDIA, Koma had to create FFmpeg's frames context itself (no storage or encode usage, no alias flag) to be clean. The AMD Vulkan Video path reports one error, `VUID-VkImageCreateInfo-pNext-06811`, on FFmpeg's own DPB images: FFmpeg 8.0.1 sets the mutable-format flag on DPB-only images (`hwcontext_vulkan.c`). |
| Allocations | 28–37 per 30 s run in Koma's hand-off code, all on the first use of each decoder surface (import and descriptor caches); none per frame. Allocations inside wgpu were not counted (V-67 in the [verify register](../verify-register.md)). |
| Pacing | Redraw forced every vsync, 30 s, no dropped video frames: NVIDIA 3 missed UI frames of 6 658 at 240 Hz; AMD 30 of 4 513 at 165 Hz (8 with the performance power profile, 10 with VA-API). Pacing to video frames with a plain timer left 21 of 834 video frames late on NVIDIA at 240 Hz as the GPU clocked down, so the frame scheduler must prepare frames ahead of the target vsync (V-69). |
| Bindings | Compared in [ADR-0033](0033-ffmpeg-raw-bindings.md). |

**Outcome (Linux):** the go criterion holds on Linux AMD and NVIDIA: textures are imported without CPU copies, Skia
runs on Koma's device, the hand-off contract and the synchronisation hold, and the hand-off allocates nothing per
frame. Windows and macOS remain.

## Consequences
- Highest technical risk; validated first on both Linux GPUs (S1, 2026-12-06). Windows and macOS are validated before
  their hardware-decode paths are built; the owner deferred their S1 parts on 2026-12-09, and until then they use the
  software-decode upload. Fallback: GPU-to-GPU copy (never a CPU round trip).
- The hottest and most `unsafe` interface has one owner per side and an explicit lifetime rule.

## Alternatives considered
- Always copy decoded frames through CPU memory: rejected — bandwidth cost at 4K HDR.
- Let FFmpeg or the OS render video into its own native surface: rejected; Koma's own renderer
  ([ADR-0025](0025-video-and-ui-composition.md)) keeps tone mapping, subtitles and pacing under Koma's control.
