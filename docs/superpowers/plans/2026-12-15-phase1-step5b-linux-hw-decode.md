# Linux Zero-Copy Hardware Decoding (Phase 1 Step 5b) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Decode H.264, HEVC, VP9 and AV1 in 8-bit (`NV12`) and 10-bit (`P010`) on the GPU on Linux (Vulkan Video on NVIDIA, VA-API + DMA-BUF on AMD/Intel) and sample them zero-copy in `koma-render`, with transparent software fallback (staged off the UI thread) and non-reference frame skipping so 4K seeks and UI-thread work meet their budgets.

**Architecture:** `koma-core::hw` carries zero-operation capability tokens (`VulkanDevice`, `VulkanSurface<'a>`) and safe Unix `DmaBufSurface<'a>` descriptors ([ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md)). `koma-ffmpeg` builds with pinned `Vulkan-Headers` 1.4.341.0, `--enable-vulkan`, `--enable-vaapi` and `--enable-libdrm` on Linux, opens Vulkan or VA-API contexts, falls back transparently to software (`libdav1d` for AV1), and skips non-reference frames far ahead of accurate-seek targets. `koma-render` opens the shared wgpu device (`open_device`, falling back to `DeviceType::Cpu` when no hardware GPU exists), adds a semi-planar `NV12`/`P010` convert pipeline with visible-crop chroma clamping, and caches imported Vulkan/DMA-BUF surfaces keyed by `(pool_id, surface_id)`. `koma-player` holds hardware frames until GPU submission completion and stages software frames on the video decode thread.

**Tech Stack:** Rust 1.95.0; FFmpeg 9.1 (`ffmpeg-sys-next =9.1.1`) + Khronos `Vulkan-Headers` 1.4.341.0 (Apache-2.0) + `libva` / `libdrm` on Linux; `wgpu =30.0.2` / `wgpu-hal 30.0.2`; `ash 0.38` + `libc 0.2` (Linux only); Slint `~1.19.1` in `koma-viewer`.

**Spec:** [step 5 design](../specs/2026-12-13-koma-render-step5-design.md) §6; [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0025](../../adr/0025-video-and-ui-composition.md), [ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md), [ADR-0046](../../adr/0046-development-viewer-crate.md), [ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md).

## Global Constraints
- Crate edges and `unsafe` ([ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md)): `koma-core` has `#![deny(unsafe_code)]` with `#[allow(unsafe_code)]` only on `koma_core::hw` (seal constructors only — zero pointer dereferences, zero FFI, zero IO, zero dependencies); `koma-render` has `#![deny(unsafe_code)]` with `#[allow(unsafe_code)]` only on `koma_render::interop` (no FFmpeg or Slint dependencies); `koma-ffmpeg` confines `unsafe` to `koma_ffmpeg::ffi` (no wgpu or `koma-render` dependencies); `koma-player` and `koma-viewer` keep `#![forbid(unsafe_code)]`. Every `unsafe` block and `unsafe fn` has a `// SAFETY:` / `# Safety` comment.
- FFmpeg build remains strictly LGPL (`LGPL version 2.1 or later`): never `--enable-gpl`, `--enable-version3` or `--enable-nonfree`. All dependencies pass `cargo deny`.
- Zero per-frame heap allocation in Koma's hand-off, surface export, import cache, or in-flight submission tracker. No `Box::leak` in device or decoder setup; every `koma-ffmpeg` FFI owner pairs `live::opened()` and `live::closed()`.
- Import cache keys combine `(pool_id: u64, surface_id: u64)` where each `AVHWFramesContext` gets a distinct monotonic `pool_id` (`NonZeroU64` / `u64 >= 1`), and stale pools are evicted when `pool_id` changes so recycled driver handles never collide and VRAM never leaks across films.
- Hardware surface cropping: visible origin is `(crop.left, crop.top)` and visible dimensions are `(crop.width, crop.height)` inside `(coded_width, coded_height)`; chroma interpolation clamps strictly to the visible chroma texel bounds so coded padding rows (such as `1080..1088` on 1080p) never bleed into the picture.
- P010 normalization: 10-bit samples sit in the upper 10 bits of each 16-bit unsigned normalized texel (`R16Unorm` / `Rg16Unorm`), so multiplying the `[0.0, 1.0]` texel value by `65535.0 / 64.0` recovers the exact `[0, 1023]` code value fed into `colour::normalise(full_range, 10)`.
- Accurate-seek frame skipping: `AVCodecContext.skip_frame = AVDISCARD_NONREF` is enabled only while an accurate seek (`from = Some(target)`) is more than `1_000_000_000` ns (`1 s`) ahead of `target`; within `1 s` of `target` (and during normal playback) `AVDISCARD_DEFAULT` is active so leaf B-frames at `target` are never dropped.
- Privacy & logs ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)): error types and log lines never include media paths or titles (beyond `koma-viewer`'s window title).
- Gates: 100 % line and region coverage, zero missed or unviable mutants (`cargo xtask ci --base origin/main`), GPU tests verified against `testing.rs`'s `f64` CPU reference ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).
- Commits follow `AGENTS.md` §6 (subject ≤ 50 chars, ≤ 5 crisp bullets ≤ 72 chars, no personal e-mails or session links). Four PRs sized for the 2-shard macOS mutation budget: **PR 5b-1** (Tasks 1–2), **PR 5b-2** (Tasks 3–4), **PR 5b-3** (Tasks 5–6), **PR 5b-4** (Tasks 7–8).

## Review Focus
1. **AV1 unsupported hardware profile (12-bit or 4:4:4) or container without extradata:** FFmpeg 9.1's native `"av1"` decoder has hwaccel hooks only (`libavcodec/av1dec.c:710-712`) and returns an error instead of software pixels when hwaccel rejects the stream. `VideoDecoder` must skip `"av1"` upfront when probed parameters are not 8-/10-bit 4:2:0, and if packet 1 still fails hardware init before any frame is produced, swap transparently to `libdav1d` and replay packet 1 without dropping a frame. (Task 4)
2. **1080p coded padding (`1920 × 1080` inside `1920 × 1088`) and non-zero `crop_left`/`crop_top`:** FFmpeg leaves `crop_left` and `crop_top` unapplied on hardware frames (`libavutil/frame.c:784-791`), and hardware surfaces carry coded padding rows below `1080`. With toxic bright-magenta values written into the `1080..1088` padding rows and left/top crop margins, the rendered bottom and top/left edges must still match the `f64` reference within ±1 code value. (Tasks 2, 4, and 5)
3. **Recycled driver surface handles across consecutive films:** opening a new film or switching tracks creates a new `AVHWFramesContext` that may reuse `VASurfaceID = 0` or a recycled `VkImage` pointer at a different resolution or format. Keying by `(pool_id, surface_id)` and evicting prior `pool_id` entries prevents stale textures/views and frees old VRAM. (Tasks 2, 4, and 6)
4. **Hybrid-laptop DRM render-node ordering:** on hybrid AMD + NVIDIA Linux laptops, `/dev/dri/renderD128` may belong to NVIDIA (`0x10de`) while `/dev/dri/renderD129` belongs to AMD (`0x1002`). VA-API must open the exact render node matching `VkPhysicalDeviceDrmPropertiesEXT`'s `(render_major, render_minor)`, never a hardcoded `renderD128`. (Task 6)
5. **Leaf B-frame at the exact seek target & early hardware-frame drop:** accurate seek with `skip_non_ref` must decode the exact same target picture timestamp and pixels as an unskipped accurate seek even when the target lands on a non-reference B-frame, and an in-flight hardware `VideoFrame` replaced on the next vsync must stay alive until its GPU submission completes rather than returning immediately to FFmpeg's decoder pool. (Tasks 7 and 8)

## Files and Pull Request Batches

| PR | Tasks | Files |
|---|---|---|
| **5b-1** | 1–2 | `docs/adr/0049-unforgeable-hardware-tokens-in-core.md`, `docs/adr/README.md`, `docs/superpowers/specs/2026-12-13-koma-render-step5-design.md`, `docs/superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md`, `docs/{architecture/overview.md, platforms.md, progress.md, glossary.md, verify-register.md}`, `crates/koma-core/{README.md, src/lib.rs, src/hw.rs}` |
| **5b-2** | 3–4 | `xtask/ffmpeg.toml`, `xtask/src/ffmpeg/{pins.rs, recipe.rs, build.rs}`, `xtask/README.md`, `CONTRIBUTING.md`, `.github/workflows/{ci.yml, scheduled.yml}`, `crates/koma-ffmpeg/{Cargo.toml, README.md, src/lib.rs, src/hw.rs, src/decode.rs, src/ffi/mod.rs, src/ffi/hw.rs, src/ffi/decode.rs, src/ffi/frame.rs}` |
| **5b-3** | 5–6 | `crates/koma-render/{Cargo.toml, README.md, src/lib.rs, src/frame.rs, src/uniforms.rs, src/textures.rs, src/renderer.rs, src/testing.rs, src/device_select.rs, src/interop.rs, src/shaders/convert.wgsl, src/shaders/convert_semi.wgsl}` |
| **5b-4** | 7–8 | `crates/koma-player/{README.md, src/lib.rs, src/picture.rs, src/frames.rs, src/video.rs, src/demux.rs, src/demux/reading.rs, src/engine.rs, src/player.rs, examples/play.rs}`, `crates/koma-viewer/{Cargo.toml, README.md, src/gpu.rs, src/window.rs, src/main.rs}`, `docs/{testing/coverage-exclusions.md, testing/performance.md, progress.md, roadmap.md}` |

---

### Task 1: Step 5b documentation updates (PR 5b-1)

**Files:**
- Modify: `docs/adr/README.md`
- Modify: `docs/architecture/overview.md`
- Modify: `docs/platforms.md`
- Modify: `docs/progress.md`
- Modify: `docs/glossary.md`
- Modify: `docs/verify-register.md`
- Verify existing: `docs/adr/0049-unforgeable-hardware-tokens-in-core.md`, `docs/superpowers/specs/2026-12-13-koma-render-step5-design.md`, `docs/superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md`

**Interfaces:**
- Consumes: `ADR-0049` and section 6 of `docs/superpowers/specs/2026-12-13-koma-render-step5-design.md`.
- Produces: consistent cross-linked docs passing `cargo xtask check-docs`.

- [x] **Step 1: Update the ADR index, architecture overview, platforms, progress, glossary and verify register**
  - `docs/adr/README.md`: add row `0049` (`Unforgeable hardware tokens in koma-core and shared GPU setup in koma-render`, `Accepted (2026-12-15)`), and note on `0019` `(refined by 0046, 0049)`.
  - `docs/architecture/overview.md`: note `koma-core`'s zero-operation `hw` seal module (`ADR-0049`) in the crate table and `koma_render::open_device` as the shared GPU setup used by `koma-viewer` and `koma-app`.
  - `docs/platforms.md`: update "When a requirement is not met" to note that `koma_render::open_device` falls back to a `wgpu::DeviceType::Cpu` software adapter (`lavapipe`, `WARP`) with software decoding when no hardware GPU is available (ADR-0049).
  - `docs/progress.md`: update `Last updated: 2026-12-15`; record under `Now` that step 5a (including PR 5a-4 `koma-viewer`) is merged on `main` (visual check of `REFERENCE_WHITE` and `KNEE` still listed under `Waiting on the owner`); update `Next action` and `In flight` for step 5b (`2026-12-15-phase1-step5b-linux-hw-decode.md`, PR 5b-1).
  - `docs/glossary.md`: add `Semi-planar YUV` (`NV12` / `P010` two-plane 4:2:0 hardware decoder layout: full-size luma plane plus half-width, half-height interleaved CbCr plane).
  - `docs/verify-register.md`: update `V-43` to note that the Linux hardware flags (`--enable-vulkan`, `--enable-vaapi`, `--enable-libdrm` with pinned `Vulkan-Headers` 1.4.341.0) were checked against FFmpeg 9.1's `configure` on 2026-12-15, leaving Windows and macOS hardware flags until their S1 spikes run.

- [x] **Step 2: Run the documentation gate**
  Run: `cargo run -p xtask -- check-docs`
  Expected: `[ok] docs` with zero broken links, missing anchors or ADR index mismatches.

- [x] **Step 3: Commit**
  ```bash
  git add docs/
  git commit -m "docs: design step 5b, add ADR-0049 and plan 5b"
  ```

### Task 2: Hardware capability tokens and surface descriptors in `koma-core::hw` (PR 5b-1)

**Files:**
- Create: `crates/koma-core/src/hw.rs`
- Modify: `crates/koma-core/src/lib.rs`
- Modify: `crates/koma-core/README.md`

**Interfaces:**
- Consumes: nothing outside `std` (`std::ffi::CStr`, `#[cfg(unix)] std::os::fd::BorrowedFd`).
- Produces (in `koma_core::hw`, re-exported from `koma_core::hw`):
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
  pub enum SemiPlanarFormat { Nv12, P010 }
  impl SemiPlanarFormat {
      pub const fn bit_depth(self) -> u32;               // 8 for Nv12, 10 for P010
      pub const fn bytes_per_component(self) -> usize;   // 1 for Nv12, 2 for P010
      pub const fn chroma_dimensions(coded_width: u32, coded_height: u32) -> (u32, u32); // div_ceil(2)
  }

  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
  pub struct CropRect { pub left: u32, pub top: u32, pub width: u32, pub height: u32 }
  impl CropRect {
      pub const fn full(width: u32, height: u32) -> Self;
      pub const fn fits_in(self, coded_width: u32, coded_height: u32) -> bool; // width > 0, height > 0, checked_add <= coded
  }

  #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
  pub struct SurfaceId { pub pool_id: u64, pub handle: u64 }

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct VulkanQueueFamily { pub index: u32, pub count: u32, pub flags: u32, pub video_ops: u32 }

  #[derive(Clone, Debug)]
  pub struct VulkanDevice { /* private fields */ }
  pub struct VulkanDeviceParts {
      pub get_proc_addr: usize,
      pub instance: u64,
      pub physical_device: u64,
      pub device: u64,
      pub instance_extensions: Vec<&'static CStr>,
      pub device_extensions: Vec<&'static CStr>,
      pub queues: Vec<VulkanQueueFamily>,
      pub has_video_maintenance1: bool,
      pub has_video_maintenance2: bool,
      pub has_vp9_decode: bool,
  }
  impl VulkanDevice {
      pub unsafe fn new(parts: VulkanDeviceParts) -> Self;
      pub fn get_proc_addr(&self) -> usize;
      pub fn instance(&self) -> u64;
      pub fn physical_device(&self) -> u64;
      pub fn device(&self) -> u64;
      pub fn instance_extensions(&self) -> &[&'static CStr];
      pub fn device_extensions(&self) -> &[&'static CStr];
      pub fn queues(&self) -> &[VulkanQueueFamily];
      pub fn has_video_maintenance1(&self) -> bool;
      pub fn has_video_maintenance2(&self) -> bool;
      pub fn has_vp9_decode(&self) -> bool;
  }

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct VulkanLockedFrame {
      pub image: u64,
      pub vk_format: i32,
      pub layout: i32,
      pub semaphore: u64,
      pub wait_value: u64,
  }

  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct VulkanCommit {
      pub new_layout: i32,
      pub new_access: u64,
      pub signal_value: u64,
  }

  pub struct VulkanSurface<'a> { /* private fields + PhantomData<&'a ()> */ }
  impl<'a> VulkanSurface<'a> {
      pub unsafe fn new(
          id: SurfaceId,
          device: u64,
          format: SemiPlanarFormat,
          coded_size: (u32, u32),
          crop: CropRect,
          context: usize,
          lock_fn: fn(usize, &mut dyn FnMut(VulkanLockedFrame) -> Option<VulkanCommit>),
      ) -> Self;
      pub fn id(&self) -> SurfaceId;
      pub fn device(&self) -> u64;
      pub fn format(&self) -> SemiPlanarFormat;
      pub fn coded_size(&self) -> (u32, u32);
      pub fn crop(&self) -> CropRect;
      pub fn with_locked<R>(&self, f: impl FnOnce(VulkanLockedFrame) -> (R, Option<VulkanCommit>)) -> R;
  }

  #[cfg(unix)]
  #[derive(Clone, Copy, Debug)]
  pub struct DmaBufLayer<'a> {
      pub fd: std::os::fd::BorrowedFd<'a>,
      pub drm_fourcc: u32,
      pub modifier: u64,
      pub offset: u64,
      pub pitch: u32,
      pub object_size: u64,
  }

  #[cfg(unix)]
  #[derive(Clone, Copy, Debug)]
  pub struct DmaBufSurface<'a> {
      pub id: SurfaceId,
      pub format: SemiPlanarFormat,
      pub coded_size: (u32, u32),
      pub crop: CropRect,
      pub layers: [DmaBufLayer<'a>; 2],
  }

  pub enum HwSurface<'a> {
      Vulkan(VulkanSurface<'a>),
      #[cfg(unix)]
      DmaBuf(DmaBufSurface<'a>),
  }
  impl<'a> HwSurface<'a> {
      pub fn id(&self) -> SurfaceId;
      pub fn format(&self) -> SemiPlanarFormat;
      pub fn coded_size(&self) -> (u32, u32);
      pub fn crop(&self) -> CropRect;
  }
  ```

- [x] **Step 1: Write failing unit tests in `crates/koma-core/src/hw.rs`**
  - `semi_planar_format_reports_bit_depth_bytes_and_halved_chroma`: `Nv12` → `(8, 1)`, `P010` → `(10, 2)`, `chroma_dimensions(1919, 1079)` → `(960, 540)`, `(1920, 1088)` → `(960, 544)`.
  - `crop_rect_rejects_empty_overflow_and_out_of_bounds_boxes`: `full(1920, 1080).fits_in(1920, 1088)` is `true`; zero width or zero height is `false`; `left + width > coded_width` or `u32::MAX` overflow is `false`; exact boundary `left: 8, top: 8, width: 1912, height: 1080` in `(1920, 1088)` is `true`.
  - `vulkan_device_preserves_every_sealed_part`: constructs `VulkanDevice` with non-empty extensions, queue families and distinct feature flags (`true`/`false` combinations) and asserts every getter.
  - `vulkan_surface_forwards_locked_frame_and_optional_commit`: uses a pure test `lock_fn` recording whether a `VulkanCommit` was returned (`Some` updates state, `None` leaves state untouched) and checks `HwSurface::Vulkan` accessors (`id`, `format`, `coded_size`, `crop`).
  - `#[cfg(unix)] dmabuf_surface_borrows_fds_and_exposes_common_metadata`: borrows `std::io::stdin()` (or a `UnixStream::pair()` fd) in `DmaBufSurface` and checks `HwSurface::DmaBuf` accessors.

- [x] **Step 2: Run `cargo test -p koma-core` to verify failure**
  Run: `cargo test -p koma-core`
  Expected: FAIL (module `hw` not yet implemented).

- [x] **Step 3: Implement `crates/koma-core/src/hw.rs`, update `src/lib.rs` (`#![deny(unsafe_code)]`, `#[allow(unsafe_code)] pub mod hw;`) and document in `crates/koma-core/README.md`**
  - Keep `#![forbid(unsafe_code)]` behaviour on every other module via `#![deny(unsafe_code)]` at crate root and a justified `#[allow(unsafe_code)]` on `pub mod hw;` referencing ADR-0049. Inside `hw.rs`, include `# Safety` docs on both `pub unsafe fn new` methods and zero `unsafe { ... }` blocks outside tests.

- [x] **Step 4: Run tests and full CI gate**
  Run: `cargo xtask ci --base origin/main`
  Expected: every gate (`fmt`, `clippy`, `exclusions`, `tokens`, `docs`, `identity`, `deny`, `coverage` 100%, `doctests`, `mutants`) passes `[ok]`.

- [x] **Step 5: Tick checkboxes for Tasks 1–2 and commit**
  ```bash
  git add crates/koma-core/ docs/superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md
  git commit -m "feat(core): add unforgeable hardware surface tokens"
  ```

### Task 3: Linux FFmpeg hardware build in `xtask` and CI (PR 5b-2)

**Files:**
- Modify: `xtask/ffmpeg.toml`
- Modify: `xtask/src/ffmpeg/pins.rs`
- Modify: `xtask/src/ffmpeg/recipe.rs`
- Modify: `xtask/src/ffmpeg/build.rs`
- Modify: `xtask/README.md`
- Modify: `CONTRIBUTING.md`
- Modify: `.github/workflows/ci.yml`
- Modify: `.github/workflows/scheduled.yml`

**Interfaces:**
- Consumes: Khronos `Vulkan-Headers` `vulkan-sdk-1.4.341.0.tar.gz` (`https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/vulkan-sdk-1.4.341.0.tar.gz`, SHA-256 `d73bc5036b6556b741f6985ff600ca720308c5f2850e4a43ceb498bd3de069e7`), Linux `libva-dev` and `libdrm-dev`.
- Produces:
  - `Archive` in `xtask::ffmpeg::pins` accepts `https://` URLs ending in `.tar.xz` or `.tar.gz` plus optional `folder = "..."` override (defaulting to file name stripped of `.tar.xz` or `.tar.gz`); `Archive::tar_extract_flag(&self) -> &'static str` returns `"-xJf"` for `.tar.xz` and `"-xzf"` for `.tar.gz`.
  - `Pins` gains `pub vulkan_headers: Archive` (`[vulkan_headers]` in `xtask/ffmpeg.toml` with `folder = "Vulkan-Headers-vulkan-sdk-1.4.341.0"`).
  - `recipe::vulkan_headers_steps(pins, root) -> Vec<Step>` and `recipe::vulkan_pc(install_prefix: &str) -> String`: on Linux, copies `include/vulkan` and `include/vk_video` into `.ffmpeg/install/include` and writes `.ffmpeg/install/lib/pkgconfig/vulkan.pc` (`Version: 1.4.341`, `Cflags: -I${includedir}`, `Libs:`).
  - `xtask/ffmpeg.toml`: `revision = 3`, `configure.linux` adds `"--enable-vulkan"`, `"--enable-vaapi"`, `"--enable-libdrm"`.
  - `recipe::config_problems(os, config_h)` on `HostOs::Linux` also requires `CONFIG_VULKAN`, `CONFIG_VULKAN_1_4`, `CONFIG_VAAPI` and `CONFIG_LIBDRM` to be `1`; `recipe::component_problems(os, config_components_h)` (taking `os: HostOs`) on `HostOs::Linux` also requires `CONFIG_H264_VULKAN_HWACCEL`, `CONFIG_HEVC_VULKAN_HWACCEL`, `CONFIG_AV1_VULKAN_HWACCEL`, `CONFIG_VP9_VULKAN_HWACCEL`, `CONFIG_H264_VAAPI_HWACCEL`, `CONFIG_HEVC_VAAPI_HWACCEL`, `CONFIG_AV1_VAAPI_HWACCEL` and `CONFIG_VP9_VAAPI_HWACCEL` to be `1`.

- [x] **Step 1: Write failing unit tests in `xtask/src/ffmpeg/pins.rs`, `recipe.rs` and `build.rs`**
  - `.tar.gz` URLs and optional `folder` parse cleanly; unsupported extensions (`.zip`) still fail naming the key; `tar_extract_flag` returns `"-xJf"` vs `"-xzf"`.
  - `vulkan_headers_steps` and `vulkan_pc` produce the exact header copy commands and `Version: 1.4.341` pkg-config file; Linux `build` fetches/unpacks `vulkan_headers` while Windows and macOS skip it.
  - `config_problems(HostOs::Linux, ...)` and `component_problems(HostOs::Linux, ...)` report each missing Vulkan/VA-API/libdrm define while `HostOs::Windows` and `HostOs::MacOs` do not require them.

- [x] **Step 2: Run `cargo test -p xtask` to verify failure**
  Run: `cargo test -p xtask`
  Expected: FAIL on the new tests.

- [x] **Step 3: Implement `pins.rs`, `recipe.rs`, `build.rs`, `xtask/ffmpeg.toml`, workflow apt packages (`libva-dev libdrm-dev` in `ci.yml` and both Linux jobs of `scheduled.yml`), `xtask/README.md` and `CONTRIBUTING.md`**
  - Ensure `scheduled.yml`'s `fuzz` job also installs `libva-dev libdrm-dev` before building/running FFmpeg on Linux so `libavutil.so` / `libavcodec.so` find `libva` and `libdrm` on both cache hits and misses.

- [x] **Step 4: Rebuild FFmpeg and run `xtask` tests**
  Run: `cargo run -p xtask -- ffmpeg build && cargo test -p xtask`
  Expected: `[ok] ffmpeg: built FFmpeg 9.1 into .ffmpeg/install` with all Vulkan 1.4 and VA-API hwaccels verified, and all `xtask` unit tests passing.

- [x] **Step 5: Tick checkboxes for Task 3 and commit**
  ```bash
  git add xtask/ CONTRIBUTING.md .github/workflows/ci.yml .github/workflows/scheduled.yml docs/superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md
  git commit -m "build(ffmpeg): enable Linux Vulkan and VA-API hwaccels"
  ```

### Task 4: `koma-ffmpeg` hardware contexts, transparent fallback, `skip_non_ref` and `hw_surface` (PR 5b-2)

**Files:**
- Create: `crates/koma-ffmpeg/src/hw.rs`
- Create: `crates/koma-ffmpeg/src/ffi/hw.rs`
- Modify: `crates/koma-ffmpeg/Cargo.toml`
- Modify: `crates/koma-ffmpeg/src/lib.rs`
- Modify: `crates/koma-ffmpeg/src/decode.rs`
- Modify: `crates/koma-ffmpeg/src/ffi/mod.rs`
- Modify: `crates/koma-ffmpeg/src/ffi/decode.rs`
- Modify: `crates/koma-ffmpeg/src/ffi/frame.rs`
- Modify: `crates/koma-ffmpeg/README.md`

**Interfaces:**
- Consumes: `koma_core::hw::{CropRect, DmaBufLayer, DmaBufSurface, HwSurface, SemiPlanarFormat, SurfaceId, VulkanCommit, VulkanDevice, VulkanLockedFrame, VulkanSurface}`.
- Produces (exported from `koma_ffmpeg`):
  ```rust
  #[derive(Clone)]
  pub struct HardwareDevice { /* Arc / AVBufferRef wrapper; Send + Sync */ }
  impl HardwareDevice {
      pub fn vulkan(device: &VulkanDevice) -> Result<Self, FfmpegError>;
      #[cfg(target_os = "linux")]
      pub fn vaapi(render_node: &std::path::Path) -> Result<Self, FfmpegError>;
  }

  impl VideoDecoder {
      pub fn open_with_hardware(
          demuxer: &Demuxer,
          stream: usize,
          threads: Option<NonZeroU32>,
          hardware: Option<&HardwareDevice>,
          extra_hw_frames: u32,
      ) -> Result<Self, FfmpegError>;
      pub fn is_hardware(&self) -> bool;
      pub fn set_skip_non_ref(&mut self, skip: bool);
  }

  impl VideoFrame {
      pub fn hw_surface(&self) -> Option<HwSurface<'_>>;
  }
  ```

- [x] **Step 1: Write failing unit tests in `crates/koma-ffmpeg/src/hw.rs`, `decode.rs` and integration tests**
  - Pure `hw.rs` tests:
    - `hw_decode_plan` enables hardware only when `has_hw` is true, codec is H.264 / HEVC / VP9 / AV1 / MPEG-2 / VC-1, and probed pixel format is unknown (`-1`) or 8-/10-bit 4:2:0 (`YUV420P`, `YUVJ420P`, `YUV420P10LE`); rejects 12-bit, 4:2:2, 4:4:4 and RGB; selects named decoder `"av1"` only for hardware AV1 and default decoder otherwise.
    - `crop_from_raw(coded_w, coded_h, frame_w, frame_h, crop_left, crop_top)` produces `CropRect { left, top, width: frame_w - left, height: frame_h - top }` and returns `None` on negative, zero, overflowing or out-of-coded-bounds values.
    - `map_drm_layers` maps both 2-layer separate DRM PRIME descriptors (`R8`+`GR88`, `R16`+`GR32`) and 1-layer 2-plane (`NV12`, `P010`) descriptors to two layer specs, rejecting invalid `object_index`, negative fds, or unknown fourccs.
  - Decoder tests against `test_media` clips:
    - Software `VideoDecoder::open_with_hardware(..., None, 0)` reports `!is_hardware()`, `frame.hw_surface().is_none()`, and `set_skip_non_ref(true)` followed by `set_skip_non_ref(false)` decodes without leak (`live::count() == 0`), skipping non-ref frames while enabled on a B-frame clip (`H264_AAC_MP4` / `HEVC10_FEATURES_MKV`).
    - Forced packet-1 hardware failure (for example opening `"av1"` on `AV1_OPUS_WEBM` with a failing/bogus VA-API device or simulated hwaccel init failure) transparently falls back to `libdav1d` on packet 1, reports `!is_hardware()`, and decodes all frames identically to software `VideoDecoder::open` with `live::count() == 0`!
    - On Linux, `HardwareDevice::vaapi(Path::new("/dev/null"))` returns `Err` cleanly with zero leaked allocations (`live::count() == 0`).

- [x] **Step 2: Run `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-ffmpeg` to verify failure**
  Run: `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-ffmpeg`
  Expected: FAIL (new items and tests missing).

- [x] **Step 3: Implement `src/hw.rs`, `src/ffi/hw.rs`, `src/ffi/decode.rs`, `src/ffi/frame.rs`, `Cargo.toml` (`libc` on Unix) and `README.md`**
  - In `ffi/hw.rs`:
    - `HardwareDevice::vulkan`: allocate `AVHWDeviceContext` (`AV_HWDEVICE_TYPE_VULKAN`), fill `AVVulkanDeviceContext` (`get_proc_addr`, `inst`, `phys_dev`, `act_dev`, `qf` entries, extension pointer arrays and `VkPhysicalDeviceFeatures2` chain for Vulkan 1.1 `samplerYcbcrConversion`, 1.2 `timelineSemaphore` + `hostQueryReset`, 1.3 `synchronization2`, `VideoMaintenance1`, `VideoMaintenance2`, `VideoDecodeVP9`), attach the backing Rust `Box` to `ctx->user_opaque` with a `guard::guarded` `ctx->free` callback, and call `av_hwdevice_ctx_init`. Track with `live::opened()` / `live::closed()`.
    - `HardwareDevice::vaapi`: `av_hwdevice_ctx_create(AV_HWDEVICE_TYPE_VAAPI, c_path, ...)`, tracked with `live`. Link `va` (`#[link(name = "va")]`) on Linux for `vaSyncSurface`.
    - `get_format` callback (under `guard::guarded`): assign a fresh monotonic `AtomicU64` `pool_id` (`>= 1`) stored in `AVHWFramesContext.user_opaque` (or decoder context); for Vulkan, configure custom `AVVulkanFramesContext` (`usage &= !(STORAGE | VIDEO_ENCODE_SRC_KHR)`, `img_flags = MUTABLE_FORMAT | EXTENDED_USAGE`).
    - In `VideoFrame`: hold a reusable lazy `drm_frame: Option<RawFrame>` for VA-API `av_hwframe_map(..., AV_PIX_FMT_DRM_PRIME, AV_HWFRAME_MAP_READ)` after `vaSyncSurface` in `receive_frame`, unreffed whenever the `VideoFrame` is refilled or dropped, so `hw_surface(&self)` lends `BorrowedFd<'_>` without allocating per frame.

- [x] **Step 4: Run `cargo xtask ci --base origin/main`**
  Run: `cargo xtask ci --base origin/main`
  Expected: all gates (`fmt`, `clippy`, `docs`, `deny`, 100% `coverage`, `doctests`, `mutants`) pass `[ok]`.

- [x] **Step 5: Tick checkboxes for Task 4 and commit**
  ```bash
  git add crates/koma-ffmpeg/ docs/superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md
  git commit -m "feat(ffmpeg): add Linux Vulkan and VA-API hardware decode"
  ```

### Task 5: Semi-planar `NV12`/`P010` convert pass and crop/padding clamping in `koma-render` (PR 5b-3)

**Files:**
- Create: `crates/koma-render/src/shaders/convert_semi.wgsl`
- Modify: `crates/koma-render/src/frame.rs`
- Modify: `crates/koma-render/src/uniforms.rs`
- Modify: `crates/koma-render/src/textures.rs`
- Modify: `crates/koma-render/src/renderer.rs`
- Modify: `crates/koma-render/src/testing.rs`
- Modify: `crates/koma-render/src/shaders/convert.wgsl`
- Modify: `crates/koma-render/README.md`

**Interfaces:**
- Consumes: `koma_core::hw::{CropRect, HwSurface, SemiPlanarFormat}`, `koma_core::{ColourDescription, HdrMetadata}`.
- Produces:
  ```rust
  // in koma_render::frame:
  pub struct GpuFrame<'a> {
      pub surface: HwSurface<'a>,
      pub sample_aspect: (u32, u32),
      pub colour: ColourDescription,
      pub hdr: HdrMetadata,
  }
  pub struct SemiPlanarFrame<'a> {
      pub format: SemiPlanarFormat,
      pub coded_width: u32,
      pub coded_height: u32,
      pub crop: CropRect,
      pub y_plane: Plane<'a>,
      pub uv_plane: Plane<'a>,
      pub sample_aspect: (u32, u32),
      pub colour: ColourDescription,
      pub hdr: HdrMetadata,
  }
  impl SemiPlanarFrame<'_> {
      pub fn check(&self) -> Result<(), RenderError>;
  }

  // in koma_render::renderer:
  impl Renderer {
      pub fn upload_semi_planar(
          &mut self,
          device: &wgpu::Device,
          queue: &wgpu::Queue,
          frame: &SemiPlanarFrame<'_>,
      ) -> Result<(), RenderError>;
  }
  ```

- [x] **Step 1: Write failing unit and GPU `f64`-reference tests in `frame.rs`, `uniforms.rs` and `renderer.rs`**
  - `SemiPlanarFrame::check` rejects bad `CropRect` (`!crop.fits_in(coded_width, coded_height)` → `RenderError::PlaneMismatch { plane: 0 }`) and short luma or interleaved-UV strides/slices (`PlaneMismatch { plane: 0 | 1 }`).
  - `uniforms` tests verify `crop_origin`, visible `chroma_bounds` (`min_cx, min_cy, max_cx, max_cy` clamped to the crop box inside coded dimensions) and `sample_scale` (`1.0` planar uint, `255.0` `Nv12` `Unorm8`, `65535.0 / 64.0` `P010` `Unorm16`).
  - GPU `f64`-reference tests ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md), max error ≤ 1 code value, mean ≤ 0.25):
    - `semi_planar_nv12_and_p010_match_cpu_reference`: 75% EBU colour bars + HDR10 PQ 1000-nit ramp + HLG ramp + Left/Centre chroma siting impulses through `upload_semi_planar` + `draw`.
    - `semi_planar_coded_padding_and_crop_offset_do_not_bleed`: `1920 × 1080` visible crop (and an offset crop `left: 16, top: 12, width: 320, height: 180`) inside a `1920 × 1088` (and `384 × 256`) `P010` frame whose rows outside `crop` are filled with bright magenta (`Y=1023, Cb=1023, Cr=1023`); output matches the `f64` reference of the cropped region alone with zero magenta bleed at the edges!

- [x] **Step 2: Run `cargo test -p koma-render` to verify failure**
  Run: `cargo test -p koma-render`
  Expected: FAIL (new types and shader missing).

- [x] **Step 3: Implement `SemiPlanarFrame`, `GpuFrame`, extended `ConvertUniforms`, `convert_semi.wgsl`, `convert.wgsl` crop bounds, and `Renderer::upload_semi_planar`**
  - `convert_semi.wgsl` binds `@binding(1) var tex_y: texture_2d<f32>` (`R8Unorm` or `R16Unorm`) and `@binding(2) var tex_uv: texture_2d<f32>` (`Rg8Unorm` or `Rg16Unorm`), reads with `textureLoad` at integer texel coordinates offset by `crop_origin`, interpolates `tex_uv.xy` bilinearly clamped to `chroma_bounds`, multiplies by `sample_scale`, and executes the identical YUV→RGB, transfer, tone-map and gamut math as `convert.wgsl`.
  - Linear `Rgba16Float` intermediate size equals `(crop.width, crop.height)`, so downstream `scale` and `output` passes require zero changes.

- [x] **Step 4: Run `cargo test -p koma-render`**
  Run: `cargo test -p koma-render`
  Expected: all pure and GPU reference tests pass.

- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-render/
  git commit -m "feat(render): add NV12/P010 convert pass and crop bounds"
  ```

### Task 6: Shared GPU setup (`open_device`) and Linux zero-copy surface import in `koma-render::interop` (PR 5b-3)

**Files:**
- Create: `crates/koma-render/src/device_select.rs`
- Create: `crates/koma-render/src/interop.rs`
- Modify: `crates/koma-render/Cargo.toml`
- Modify: `crates/koma-render/src/lib.rs`
- Modify: `crates/koma-render/src/frame.rs`
- Modify: `crates/koma-render/src/renderer.rs`
- Modify: `crates/koma-render/README.md`

**Interfaces:**
- Consumes: `koma_core::hw::{DmaBufSurface, HwSurface, SemiPlanarFormat, SurfaceId, VulkanCommit, VulkanDevice, VulkanSurface}`, `GpuFrame<'a>`, `ash 0.38` + `libc 0.2` on `#[cfg(target_os = "linux")]`.
- Produces (exported from `koma_render`, which also re-exports `pub use wgpu;`):
  ```rust
  pub use wgpu;

  pub enum HwDecodeCap {
      None,
      Vulkan(VulkanDevice),
      #[cfg(target_os = "linux")]
      Vaapi(std::path::PathBuf),
  }

  pub struct SharedGpu {
      pub instance: wgpu::Instance,
      pub adapter: wgpu::Adapter,
      pub device: wgpu::Device,
      pub queue: wgpu::Queue,
      pub adapter_label: String,
      pub is_software_adapter: bool,
      pub hw_decode: HwDecodeCap,
  }

  pub fn open_device() -> Result<SharedGpu, RenderError>;

  impl Renderer {
      pub fn draw_gpu(
          &mut self,
          device: &wgpu::Device,
          queue: &wgpu::Queue,
          encoder: &mut wgpu::CommandEncoder,
          frame: &GpuFrame<'_>,
          target: &wgpu::TextureView,
          output: Output,
      ) -> Result<(), RenderError>;

      pub fn draw_gpu_timed(
          &mut self,
          device: &wgpu::Device,
          queue: &wgpu::Queue,
          encoder: &mut wgpu::CommandEncoder,
          frame: &GpuFrame<'_>,
          target: &wgpu::TextureView,
          output: Output,
          query_set: &wgpu::QuerySet,
      ) -> Result<bool, RenderError>;
  }
  ```
  (`RenderError` gains `NoAdapter`, `DeviceOpen` and `HardwareImport`, carrying no user paths or secrets.)

- [x] **Step 1: Write failing unit tests in `device_select.rs` and GPU / Linux interop tests in `interop.rs`**
  - Pure `device_select.rs` tests (run on every OS):
    - `pick_adapter_index` filters case-insensitively by `adapter_filter` (`WGPU_ADAPTER_NAME`), prefers non-`Cpu` adapters in enumeration order (preserving `DRI_PRIME`), falls back to `DeviceType::Cpu` (`lavapipe` / `WARP`) when only a CPU adapter exists, and returns `None` on an empty/unmatched list.
    - `choose_linux_decode_mode` picks `Vulkan` on NVIDIA (`0x10de`) when decode + compute queues exist, `Vaapi` on AMD (`0x1002`) and Intel (`0x8086`) when DMA-BUF modifier extensions and a DRM render node exist, honours optional override (`vulkan`, `vaapi`, `off`), and returns `None` for `DeviceType::Cpu` or missing capabilities.
    - `match_render_node` matches `(render_major, render_minor)` against `(st_rdev major, minor)` entries from `/dev/dri/renderD*`, returning `/dev/dri/renderD129` even when `renderD128` is another vendor.
    - `ImportCache` evicts all entries of an older `pool_id` as soon as a newer `pool_id` is inserted, and reuses cached entries on repeat `(pool_id, handle)` lookups with zero allocations.
  - Real-adapter tests:
    - `open_device_succeeds_on_host_or_software_adapter`: calls `koma_render::open_device()` (succeeds on `lavapipe` in Linux CI, `WARP` in Windows CI, `Metal` in macOS CI, and real GPUs locally) and renders a `SemiPlanarFrame` on the returned `SharedGpu`.
    - `#[cfg(target_os = "linux")]` `draw_gpu_rejects_mismatched_device_or_invalid_crop_cleanly`: tests error handling without crashing or leaking locks.

- [x] **Step 2: Run `cargo test -p koma-render` to verify failure**
  Run: `cargo test -p koma-render`
  Expected: FAIL (modules `device_select` and `interop` missing).

- [x] **Step 3: Implement `device_select.rs`, `interop.rs` (`#[allow(unsafe_code)]`), `Cargo.toml` (`[target.'cfg(target_os = "linux")'.dependencies]` `ash`, `libc`) and `Renderer::draw_gpu` / `draw_gpu_timed`**
  - In `interop.rs`:
    - `open_device`: on Linux Vulkan non-CPU adapters, open via `wgpu-hal`'s `open_with_callback` enabling available video-decode, compute, external-memory/semaphore, DRM-modifier and foreign-queue extensions plus `sampler_ycbcr_conversion`, `synchronization2`, `timeline_semaphore`, `host_query_reset`, `video_maintenance1`, `video_maintenance2`, `video_decode_vp9`; query `VkPhysicalDeviceDrmPropertiesEXT` to resolve `/dev/dri/renderD*`; fall back cleanly to standard `adapter.request_device` when `Cpu` (`lavapipe`) or non-Linux.
    - Vulkan Video import in `draw_gpu`: verify `surface.device() == raw_vk_device`, call `surface.with_locked(...)`, cache `wgpu::Texture` wrapped via `texture_from_raw(..., TextureMemory::External)` + `create_texture_from_hal(..., TextureUses::RESOURCE)` (`TextureFormat::NV12` or `TextureFormat::P010`, plane views `Plane0` and `Plane1`), record layout transition barrier to `SHADER_READ_ONLY_OPTIMAL` via `encoder.as_hal_mut`, stage `add_wait_semaphore` (`FRAGMENT_SHADER`) + `add_signal_semaphore` (`wait_value + 1`) on `queue.as_hal`, return `Some(VulkanCommit)` to unlock, then record semi-planar convert + scale + output passes!
    - VA-API DMA-BUF import in `draw_gpu`: on cache miss for `(pool_id, handle)`, create two `VkImage`s (`R8_UNORM`+`R8G8_UNORM` or `R16_UNORM`+`R16G16_UNORM`) with `ImageTiling::DRM_FORMAT_MODIFIER_EXT`, duplicate `BorrowedFd` (`libc::dup`), bind `ImportMemoryFdInfoKHR` + `MemoryDedicatedAllocateInfo` (freed in `texture_from_raw`'s `DropCallback`), wrap in `wgpu::Texture` (`TextureUses::RESOURCE`), cache views + bind group; each frame emit `VK_QUEUE_FAMILY_FOREIGN_EXT` acquire barrier before convert pass and release barrier after convert pass!

- [x] **Step 4: Run `cargo xtask ci --base origin/main`**
  Run: `cargo xtask ci --base origin/main`
  Expected: all gates (`fmt`, `clippy`, `exclusions`, `docs`, `deny`, 100% `coverage`, `doctests`, `mutants`) pass `[ok]`.

- [x] **Step 5: Tick checkboxes for Tasks 5–6 and commit**
  ```bash
  git add Cargo.lock crates/koma-render/ docs/superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md
  git commit -m "feat(render): add shared GPU setup and Linux zero-copy interop"
  ```

### Task 7: `koma-player` hardware decode, submission-indexed frame retirement, staged software upload and seek skipping (PR 5b-4)

**Files:**
- Modify: `crates/koma-player/src/lib.rs`
- Modify: `crates/koma-player/src/picture.rs`
- Modify: `crates/koma-player/src/frames.rs`
- Modify: `crates/koma-player/src/video.rs`
- Modify: `crates/koma-player/src/demux.rs`
- Modify: `crates/koma-player/src/demux/reading.rs`
- Modify: `crates/koma-player/src/engine.rs`
- Modify: `crates/koma-player/src/player.rs`
- Modify: `crates/koma-player/README.md`

**Interfaces:**
- Consumes: `koma_ffmpeg::{HardwareDevice, VideoDecoder, VideoFrame}`, `koma_render::{Slot, Staging, frame::{GpuFrame, SourceFrame}}`.
- Produces (exported from `koma_player`):
  ```rust
  pub struct VideoConfig {
      pub hardware: Option<HardwareDevice>,
      pub staging_device: Option<koma_render::wgpu::Device>,
  }
  impl Default for VideoConfig { ... }

  pub fn gpu_frame(frame: &VideoFrame, sample_aspect: (u32, u32)) -> Option<GpuFrame<'_>>;

  pub struct ReleaseTicket(/* private Arc + u64 ticket */);
  impl ReleaseTicket {
      pub fn complete(self);
  }

  pub struct Picture<'a> {
      pub frame: Option<&'a VideoFrame>,
      pub staged: Option<Slot>,
      pub fresh: bool,
      pub busy: bool,
      pub skipped: u64,
  }

  impl Player {
      pub fn with_video(
          opener: Opener,
          backend: Box<dyn Backend>,
          video: VideoConfig,
          on_event: impl FnMut(PlayerEvent) + Send + 'static,
      ) -> io::Result<Player>;
      pub fn defer_release(&mut self) -> Option<ReleaseTicket>;
  }
  ```
  (`Player::new` delegates to `Player::with_video(..., VideoConfig::default(), ...)`.)

- [x] **Step 1: Write failing unit tests in `picture.rs`, `frames.rs`, `video/tests.rs` and `player/tests.rs`**
  - `picture::gpu_frame` returns `None` for software `VideoFrame`s and `Some(GpuFrame)` when `hw_surface()` is `Some`.
  - `FrameQueue` / `Player::defer_release`: when a shown hardware (or deferred) frame is replaced by a newer frame on the next `frame_at`, the displaced `VideoFrame` is held in `in_flight` (not returned to `spare` yet!) until its `ReleaseTicket::complete()` fires (such as from `wgpu::Queue::on_submitted_work_done`), at which point it returns to `FrameQueue`'s `spare` pool with zero per-frame allocation; dropping an incomplete `ReleaseTicket` on shutdown also releases cleanly without leaking.
  - `VideoWorker` staged software upload: when `staging_device` is `Some`, software frames arrive in `Picture.staged` as `Some(Slot)` matching direct `source_frame` bytes; when the staging ring is momentarily full, `Picture.staged` is `None` and playback continues without error via `source_frame`.
  - `VideoWorker` accurate-seek `skip_non_ref`: seeking accurately (`from = Some(target)`) in a multi-second B-frame clip toggles `skip_non_ref(true)` while > `1 s` before `target`, switches to `skip_non_ref(false)` within `1 s` of `target`, and lands on the exact same `pts` and pixel values as an unskipped decode!

- [x] **Step 2: Run `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-player` to verify failure**
  Run: `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-player`
  Expected: FAIL on the new interfaces and tests.

- [x] **Step 3: Implement `VideoConfig`, `gpu_frame`, `defer_release`/`ReleaseTicket`, `VideoWorker` `Staging` + `skip_non_ref`, and `DemuxWorker` `open_with_hardware` (`extra_hw_frames = 12`)**
  - Keep `#![forbid(unsafe_code)]` across all of `koma-player`.
  - Pre-allocate the `in_flight` ring buffer capacity (`16`) so `defer_release` and `ReleaseTicket::complete` never allocate in steady state.
  - Size `Staging` in `VideoWorker` with `ROOM + 2` (`8`) slots, rebuilding only when `(format, width, height)` changes.

- [x] **Step 4: Run `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-player`**
  Run: `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-player`
  Expected: all `koma-player` unit, thread and property tests pass.

- [x] **Step 5: Commit**
  ```bash
  git add crates/koma-player/
  git commit -m "feat(player): add HW decode lifetime, staging and seek skip"
  ```

### Task 8: `koma-viewer` and `play --hw` wiring plus 4K benchmarks on AMD 780M and RTX 4060 (PR 5b-4)

**Files:**
- Modify: `crates/koma-viewer/Cargo.toml`
- Modify: `crates/koma-viewer/src/gpu.rs`
- Modify: `crates/koma-viewer/src/window.rs`
- Modify: `crates/koma-viewer/src/main.rs`
- Modify: `crates/koma-viewer/README.md`
- Modify: `crates/koma-player/examples/play.rs`
- Modify: `docs/testing/coverage-exclusions.md`
- Modify: `docs/testing/performance.md`
- Modify: `docs/progress.md`
- Modify: `docs/roadmap.md`

**Interfaces:**
- Consumes: `koma_render::{HwDecodeCap, SharedGpu, open_device}`, `koma_ffmpeg::HardwareDevice`, `koma_player::{Player, VideoConfig, gpu_frame, source_frame}`.
- Produces:
  - `koma-viewer` opens its device via `koma_render::open_device()`, builds `Option<HardwareDevice>` from `SharedGpu.hw_decode` (logging the chosen adapter and hardware decode backend, or software fallback if `--no-hw` / unsupported), configures `Player::with_video`, draws hardware frames via `Renderer::draw_gpu` / `draw_gpu_timed` + `player.defer_release()` wired to `queue.on_submitted_work_done(move || ticket.complete())`, and draws software frames via `Renderer::upload_staged` (falling back to `Renderer::upload` only if `staged.is_none()`).
  - `cargo run --release -p koma-player --example play -- <file> [--hw] [--seek S]... [--scrub S]...` opens `koma_render::open_device()` + `HardwareDevice` when `--hw` is passed so headless open, keyframe-seek and exact-seek timings can be measured on both GPUs.

- [x] **Step 1: Update `koma-viewer`, `crates/koma-player/examples/play.rs` and `coverage-exclusions.md`**
  - Keep `#![forbid(unsafe_code)]` on every Koma-authored module in `koma-viewer`.
  - Support `--no-hw` in `koma-viewer` (parsed in `viewer.rs` with unit tests!) so software-staged playback and hardware zero-copy playback can both be measured cleanly.

- [x] **Step 2: Verify Linux end-to-end hardware decode parity and run 4K measurements on both GPUs + software GPU**
  - Run end-to-end Linux hardware decode check on both `DRI_PRIME=0` (AMD Radeon 780M, VA-API) and `DRI_PRIME=1` (NVIDIA RTX 4060, Vulkan Video) across H.264, HEVC 10-bit (`hdr10-meta.mkv`), VP9 (a synthetic local clip) and AV1 (`av1-flac.mkv`), plus `WGPU_ADAPTER_NAME=llvmpipe` software-GPU fallback check.
  - Measure on mains power (3 runs, median and worst recorded per `docs/testing/performance.md`):
    1. `DRI_PRIME=0 cargo run --release -p koma-player --example play -- <4K sample> --hw --scrub ... --seek ...` (AMD VA-API) and `DRI_PRIME=1 ...` (NVIDIA Vulkan Video): open time (budget ≤ 500 ms), 10 keyframe seeks (budget ≤ 150 ms), and 10 exact seeks across the 7–8 s GOPs (budget ≤ 500 ms).
    2. `DRI_PRIME=0 cargo run --release -p koma-viewer -- <4K sample> --measure 8` (AMD VA-API zero-copy) and `DRI_PRIME=1 ...` (NVIDIA Vulkan Video zero-copy), plus `--no-hw` (staged software fallback): UI-thread p50/p99 (budget ≤ 2 ms p99) and GPU pass timings.
  - Record all measured tables and outcomes in `docs/testing/performance.md`, `docs/progress.md`, `docs/roadmap.md`, and `crates/koma-viewer/README.md`.

- [x] **Step 3: Run full CI gate against `origin/main`**
  Run: `cargo xtask ci --base origin/main`
  Expected: every gate (`fmt`, `clippy`, `exclusions`, `tokens`, `docs`, `identity`, `deny`, 100% `coverage`, `doctests`, `mutants`) passes `[ok]`.

- [x] **Step 4: Tick checkboxes for Tasks 7–8 and commit**
  ```bash
  git add crates/koma-player/ crates/koma-viewer/ docs/
  git commit -m "feat(viewer): wire Linux zero-copy HW decode and measure 4K"
  ```
