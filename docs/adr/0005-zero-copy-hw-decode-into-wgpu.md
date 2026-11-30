# ADR-0005: Zero-copy hardware decode into wgpu

- **Status:** Proposed — accepted only if spike S1 passes
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
Best performance requires decoded frames to stay on the GPU. The owner's Linux laptop is a hybrid: internal panel on an AMD iGPU, HDMI output (Odyssey G40B) on an NVIDIA RTX 4060 (verified from sysfs on 2026-12-01).

## Decision
- Windows: D3D11VA → shared handle → D3D12 texture, or FFmpeg's D3D12 decoder directly (availability in the pinned FFmpeg **[Verify]**).
- macOS: VideoToolbox → CVPixelBuffer → IOSurface → Metal texture.
- Linux AMD/Intel: VA-API → DMA-BUF → Vulkan external-memory import. Linux NVIDIA: NVDEC/CUDA or Vulkan Video (decided in S1).
- Imports via `wgpu-hal` raw-texture APIs; software decode uploads into pooled textures.
- Decode and render on the GPU that drives the window's display; rebuild on display change; cross-GPU copy only as fallback.
- Decoder frame pools sized for the GPU queue depth plus reference frames.

## Consequences
- Highest technical risk; validated first, on both Linux GPUs, Windows and macOS. Fallback: GPU-to-GPU copy (never a CPU round trip).

## Alternatives considered
- Always copy decoded frames through CPU memory: rejected — bandwidth cost at 4K HDR.
- Let FFmpeg/OS render video in a separate native surface: kept only as the HDR fallback (design doc §7.4).
