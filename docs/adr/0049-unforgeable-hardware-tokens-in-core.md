# ADR-0049: Unforgeable hardware tokens in `koma-core` and shared GPU setup in `koma-render`

- **Status:** Accepted (2026-12-15)
- **Date:** 2026-12-15
- **Proposed by:** Gemini · **Approval:** project owner, 2026-12-15 (step 5b architecture direction)
- **Related:** refines [ADR-0019](0019-workspace-and-crate-boundaries.md) (crate boundaries and `unsafe`),
  [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md) (hardware decode and frame hand-off),
  [ADR-0025](0025-video-and-ui-composition.md) (single-layer composition in phase 1),
  [ADR-0046](0046-development-viewer-crate.md) (`koma-viewer`)

## Context
Step 5b connects two crates that are allowed to use `unsafe` — `koma-render` (its `interop` module) and `koma-ffmpeg`
(its `ffi` module) — through two crates that forbid `unsafe` (`koma-player` and `koma-viewer`, and later `koma-app` and
`koma-ui`):

1. **Device hand-off (`koma-render` → `koma-player` → `koma-ffmpeg`):** on Linux NVIDIA, Vulkan Video decodes on the
   exact `VkInstance`, `VkPhysicalDevice` and `VkDevice` that Koma opens for `wgpu` and hands to Slint
   (`WGPUConfiguration::Manual`). On Linux AMD and Intel, VA-API opens the DRM render node (`/dev/dri/renderD*`) that
   corresponds to that `VkPhysicalDevice` (`VK_EXT_physical_device_drm`; on a hybrid laptop `renderD128` and
   `renderD129` can appear in either vendor order).
2. **Surface hand-off (`koma-ffmpeg` → `koma-player` → `koma-render`):** each decoded hardware `VideoFrame` lends either
   a locked `AVVkFrame` (`VkImage`, format, layout, timeline `VkSemaphore` and wait/signal counter) or a two-layer
   `DRM_PRIME` DMA-BUF surface (`BorrowedFd<'_>` descriptors, DRM fourccs, modifiers, offsets and pitches).

Under [ADR-0019](0019-workspace-and-crate-boundaries.md), `koma-render` and `koma-ffmpeg` do not depend on each other,
and `koma-player` uses `#![forbid(unsafe_code)]`. If raw Vulkan handles crossed `koma-core` as plain public `u64` fields,
any safe caller could forge invalid handles and trigger undefined behaviour inside a safe public function of
`koma-render` or `koma-ffmpeg`. Conversely, marking the consumers `pub unsafe fn` would force `unsafe` into
`koma-player` and `koma-viewer` (violating ADR-0019 and [ADR-0046](0046-development-viewer-crate.md)).

In addition, two GPU-lifecycle questions were parked for step 5b:
- **Where device creation lives:** opening the Vulkan device with `wgpu-hal`'s `open_with_callback` is `unsafe`, cannot
  live in `koma-viewer` (`#![forbid(unsafe_code)]`), and would otherwise have to be rewritten in `koma-app` at step 11.
- **Live cross-display GPU hot-swap in phase 1:** Slint 1.19.1 stores its platform and `WGPUConfiguration::Manual`
  device in a process-once global (`i-slint-core-1.19.1/platform.rs:235-254`, `SetPlatformError::AlreadySet`, checked
  2026-12-15), so the shared UI + video `wgpu::Device` cannot be replaced mid-process while phase 1 uses single-layer
  composition ([ADR-0025](0025-video-and-ui-composition.md)). On Wayland, the compositor's PRIME scanout/blit path
  displays the window across both GPUs' outputs without crashing or copying through CPU memory.

## Decision
- **Zero-operation capability tokens in `koma-core::hw`:** `koma-core` changes its root lint from
  `#![forbid(unsafe_code)]` to `#![deny(unsafe_code)]` with a single `#[allow(unsafe_code)]` on `koma_core::hw`. That
  module performs **zero unsafe operations** (no pointer dereferences, no FFI, no IO, no external dependencies): it uses
  the `unsafe` keyword solely to mark the constructors of `VulkanDevice` and `VulkanSurface<'a>` as `pub unsafe fn`,
  sealing their handle-validity and lifetime invariants at creation time (`koma-render::interop` and
  `koma-ffmpeg::ffi`). Safe getters expose the sealed values, and `VulkanSurface<'a>` borrows `&'a VideoFrame` and wraps
  FFmpeg's frame lock/commit callback so `koma-render` never touches FFmpeg structs and cannot leak a frame lock.
- **Safe DMA-BUF descriptors:** on Unix, `DmaBufSurface<'a>` in `koma_core::hw` carries `std::os::fd::BorrowedFd<'a>`
  handles (already unforgeable in safe Rust), DRM fourcc codes, modifiers, plane offsets/pitches and a monotonic
  `(pool_id, surface_id)` cache key, requiring no `unsafe` constructor.
- **Shared GPU setup in `koma-render`:** `koma_render::open_device` (implemented inside `koma-render`'s `interop`
  module, with zero Slint dependency) opens the `wgpu` instance, adapter, device and queue, adds the Linux Vulkan Video
  and DMA-BUF extensions/queues when supported, resolves the adapter's DRM render node via
  `VK_EXT_physical_device_drm`, and returns `SharedGpu` (including `HwDecodeCap`: Vulkan Video on NVIDIA, VA-API on
  AMD/Intel, or `None` when software decoding is required). When no hardware GPU exists, `open_device` falls back to a
  `wgpu::DeviceType::Cpu` software adapter (`lavapipe` on Linux, `WARP` on Windows) paired with software decoding. Both
  `koma-viewer` now and `koma-app` in step 11 call `koma_render::open_device` without `unsafe` or refactoring.
- **Single-device lifetime in phase 1:** in phase 1, Koma selects the GPU once at startup (honouring `WGPU_ADAPTER_NAME`
  and `DRI_PRIME` / system Vulkan device-selection order) and relies on OS compositor cross-GPU presentation when a
  window moves between displays; per-display video-device rebuilds wait for phase 2 if a Koma-owned video surface is
  adopted ([ADR-0025](0025-video-and-ui-composition.md)).

## Consequences
- `koma-player`, `koma-viewer`, `koma-ui` and `koma-app` remain `#![forbid(unsafe_code)]`.
- Every public function on `koma-render::Renderer` and `koma-ffmpeg::HardwareDevice` / `VideoDecoder` is sound to call
  from safe Rust; lifetime `'a` statically prevents any `GpuFrame<'a>` from outliving its `VideoFrame`.
- Step 11 (`koma-app`) reuses `koma_render::open_device` verbatim with zero refactoring, and CPU-only systems / VMs with
  `lavapipe` or `WARP` play video instead of failing at startup.

## Alternatives considered
- Putting `#[allow(unsafe_code)]` in `koma-player` and `koma-viewer`: rejected — spreads `unsafe` call sites into
  state-machine and UI-wiring crates that ADR-0019 and ADR-0046 keep `#![forbid(unsafe_code)]`.
- Passing plain unsealed `u64` pointers across `koma-core`: rejected — makes safe public functions in `koma-render` and
  `koma-ffmpeg` unsound if called with arbitrary integers.
- Hot-swapping the `wgpu::Device` on display move in phase 1: rejected — impossible in stock Slint 1.19.1
  (`SetPlatformError::AlreadySet`).
