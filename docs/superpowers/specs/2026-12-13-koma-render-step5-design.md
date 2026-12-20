# Phase 1 step 5: `koma-render` and hardware decoding — design

- **Date:** 2026-12-13 (amended 2026-12-15: section 6, step 5b Linux zero-copy hardware decoding, designed in full;
  amended 2026-12-19: section 7, step 5c dynamic peak, ambient light and the glass backdrop, designed in full)
- **Status:** approved; owner decisions of 2026-12-13: option A (section 2), the window in a development program (5.6),
  HDR as bright as SDR (5.3); owner direction of 2026-12-15: implement the highest-performance, zero-late-refactoring
  step 5b architecture now ([ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md)); owner decisions of 2026-12-19:
  5c keeps the roadmap's phases (7.1, option A) and dynamic peak is counted inside the convert pass and decided in Rust from a read-back histogram (7.3,
  option 1b)
- **Roadmap:** [phase 1 step 5](../../roadmap.md#phase-1--core-player-and-library-local--smb)
- **Builds on:** [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md) (hardware decode and the frame hand-off;
  Proposed, Linux part met), [ADR-0025](../../adr/0025-video-and-ui-composition.md) (one layer in phase 1, the six
  rules for later HDR output), [ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md) (Slint with Skia on wgpu),
  [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md) and
  [ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md) (crate edges, `unsafe`, hardware capability tokens,
  shared GPU setup), [ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md) (GPU reference tests),
  [ADR-0046](../../adr/0046-development-viewer-crate.md) (`koma-viewer`),
  [design doc §7.3–7.4](2026-12-01-koma-design.md#73-hardware-decode-and-zero-copy--adr-0005),
  [step 4 design](2026-12-12-koma-player-step4-design.md)

## 1. Intent
Step 4 made films play with sound and picture in software, but nothing draws the picture: `Player::frame_at` names a
`VideoFrame` and stops there. Step 5 turns that frame into the picture on screen, with the colour, tone mapping and
scaling quality the owner expects from a premium player, and decodes on the GPU on Linux so that 4K seeks meet their
budgets. The owner chose on 2026-12-13 to see the picture early: step 5 adds a bare playback window, in a development
program outside the installers, long before the interface of steps 7 and 11, so the owner can judge colour and motion
on their own displays while the pipeline grows.

## 2. Parts and order (owner decision, 2026-12-13: option A)
Step 5 is too large for one plan. It is built in three parts, each with its own plan and pull requests:

| Part | What | Why in this order |
|---|---|---|
| **5a** | The render core on software frames: colour conversion, linear light, HDR-to-SDR tone mapping, gamut mapping, bilinear and bicubic scaling, the 8-bit output pass. A bare window in the development program `koma-viewer` shows it. | Everything later draws through this pipeline, and the owner can judge the picture from the first part. |
| **5b** | Zero-copy hardware decoding on Linux: Vulkan Video on NVIDIA, VA-API on AMD, the `GpuFrame` hand-off, import cache and synchronisation per ADR-0005. | Fixes the 4K seek budgets; feeds the same conversion pass. |
| **5c** | Dynamic peak detection, ambient light and the blurred frame for glass (owner, 2026-12-19: HDR10+ and Dolby Vision stay in phase 2, the advanced scalers in phase 3; section 7.1). | Refinements on a pipeline that already works end to end. |

Approaches considered: **B** (hardware decoding first) gives fast 4K seeks sooner, but decoded frames would have no
correct way to the screen until the render core exists; **C** (render core without a window until step 11) is less
code now, but the owner could not see the picture for many steps, and the composition with Slint (shared device,
texture import, rendering notifier) would stay unproven until integration. This document designs 5a in full; 5b
(section 6) and 5c (section 7) were designed in full before their plans.

## 3. Goals, non-goals, anti-goals (5a)
**Goals**
- Every software frame `koma-ffmpeg` decodes today (8-, 10- and 12-bit planar YUV 4:2:0, 4:2:2, 4:4:4) is shown with
  correct colour: BT.601, BT.709 and BT.2020 matrices, limited and full range, correct chroma siting, SDR (BT.1886,
  sRGB), PQ and HLG transfer curves, BT.2020 and DCI-P3 primaries mapped to BT.709.
- HDR10 and HLG content is tone-mapped to SDR with a knee and a rational shoulder in PQ space (5.3), from the stream's
  static metadata.
- The picture is scaled to the window with the correct aspect ratio (sample aspect ratio included), letterboxed, with
  bilinear or bicubic filtering, and encoded to 8-bit sRGB with dither, so 10-bit gradients do not band.
- The pipeline follows ADR-0025's six rules from its first line: linear `Rgba16Float` intermediates, one output pass
  whose target is a parameter, no Slint calls in `koma-render`, display time as an input, colour metadata with every
  frame.
- `cargo run -p koma-viewer -- <file>` opens a window with only the picture, plays with sound, and answers Space (pause and play),
  Left and Right (seek 10 s back and forward) and Escape (close). Resizing the window keeps the picture correct.
- No allocation per frame in Koma's code; the UI thread stays within its budget (≤ 2 ms per frame at p99).

**Non-goals (5a)**: hardware decoding (5b); dynamic peak detection, ambient light, glass blur (5c); HDR10+ and Dolby
Vision (phase 2); EWA-Lanczos and FSR (phase 3); subtitles (step 6); any interface beyond the bare window (steps 7 and 11); HDR output
(phase 2); pixel formats `koma-ffmpeg` marks `Other` (RGB, grey, palette): the window shows black and the log says
why.

**Anti-goals** (failure even if it works): a colour or brightness shift against the reference math; visible banding in
gradients; HDR highlights clipped flat or the picture washed out; a stretched or squashed picture; a hitch when the
window is resized; per-frame allocation or UI-thread stalls that cost vsyncs; `koma-render` growing Slint or FFmpeg
dependencies; `koma-render` or `koma-viewer` changing the installers.

## 4. Constraints (verified)
- **Versions:** Slint 1.19.1 with its `unstable-wgpu-30` feature uses wgpu 30.0.2; the spikes built Slint 1.19.1, wgpu
  30.0.2 and `skia-bindings` 0.157.0 (`spikes/s1-s2/Cargo.lock`, checked 2026-12-13). Slint keeps its tilde requirement
  (ADR-0003). `koma-render` uses the same wgpu version as Slint, so one device serves both.
- **Composition (ADR-0025):** the video reaches Slint as an `Image` made from an `Rgba8Unorm` wgpu texture; Koma's work
  is recorded on the UI thread in Slint's before-rendering notifier, and no other thread may submit on the graphics
  queue, because Skia submits on it outside wgpu's tracking.
- **Crate edges (ADR-0019, ADR-0005):** `koma-render` depends on `koma-core` and wgpu only; `koma-player` depends on
  `koma-ffmpeg` and `koma-render`; `koma-viewer` (5.6) wires them for the bare window until `koma-app` takes that over. `koma-render` needs no `unsafe` in 5a
  (its interop module arrives in 5b).
- **Pictures today:** `Player::frame_at(Instant) -> Picture { frame: Option<&VideoFrame>, fresh, busy, skipped }` is
  called on the thread that shows pictures and never waits; `VideoFrame::plane(i)` borrows the planes (10- and 12-bit
  samples little-endian `u16`), `colour()` gives a `ColourDescription` (matrix, range, primaries, transfer).
- **Missing metadata:** `ColourDescription` has no chroma location and Koma reads no HDR static metadata yet
  (mastering display, content light level). Tone mapping and chroma siting need both, so 5a adds them.
- **Tests and coverage (ADR-0008):** 100 % line and region coverage; humble objects only for code without decisions.
  GitHub-hosted runners have no GPU: CI uses software adapters (lavapipe on Linux, WARP on Windows) and the macOS runner
  offers a Metal adapter (probe of 2026-12-13, [ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).
- **Packaging:** `koma-app` does not ship FFmpeg or sound yet: no package format carries Koma's FFmpeg build
  (ADR-0038), the `.deb` lacks `libasound2t64` and the Flatpak lacks `--socket=pulseaudio`. Wiring the player into
  `koma-app` would need all of that first, so 5a keeps the window out of the installers (owner, 2026-12-13).

## 5. Design of 5a

### 5.1 Data that travels with a frame
- `koma-core` gains `ChromaLocation` (`Left`, `Centre`, `TopLeft`, `Top`, `BottomLeft`, `Bottom`, `Unspecified`) in
  `ColourDescription`, and `HdrMetadata { mastering: Option<MasteringDisplay>, content_light: Option<ContentLight> }`
  (`MasteringDisplay`: primaries, white point, minimum and maximum luminance in cd/m²; `ContentLight`: `MaxCLL`,
  `MaxFALL`). Plain `Copy` data, no FFmpeg types.
- `koma-ffmpeg` reads `chroma_location` raw like the other colour fields (rule 1 of its coverage notes), and the two
  side-data entries of each frame (`AV_FRAME_DATA_MASTERING_DISPLAY_METADATA`, `AV_FRAME_DATA_CONTENT_LIGHT_LEVEL`)
  into `VideoFrame::hdr()`, without allocating. Values outside their valid range count as absent.
- `koma-render` defines `SourceFrame<'a>`: pixel format, width and height, up to three borrowed planes with strides,
  sample aspect ratio, `ColourDescription` and `HdrMetadata`. `koma-player` fills it from `VideoFrame` (a small,
  tested function); the 5b `GpuFrame` is its hardware sibling.

### 5.2 What is guessed when the stream says nothing
Pure functions in `koma-render::colour`, unit-tested, applied once per frame before the uniforms are built:
- **Matrix:** unspecified → BT.709 when the width is at least 1280 or the height is above 576, else BT.601; BT.2020 when
  the primaries say so.
- **Primaries:** unspecified → BT.709 when the width is at least 1280 or the height is above 576; else BT.601 PAL for a
  height of 576, BT.601 NTSC for 480 or 486, and BT.709 otherwise.
- **Transfer:** unspecified → BT.1886 (display gamma 2.4).
- **Range:** unspecified → limited.
- **Chroma location:** unspecified → left for 4:2:0 and 4:2:2 (the MPEG-2 and H.264 default), centre for 4:4:4.
- **HDR peak:** `MaxCLL`, else the mastering display's maximum, else 1000 cd/m².
These are the conventions other players follow; each has a test with the frame shape that triggers it. The
4K sample in [sample media](../../testing/sample-media.md) states no colour at all and must come out as BT.709.

### 5.3 The pipeline
Three GPU passes, recorded into one command encoder per shown frame. Every texture is created once and again only
when the frame's size or format or the target's size changes; bind groups are rebuilt only then.

1. **Convert** (fragment shader, source size, into `Rgba16Float`): samples the planes (`R8Uint` or `R16Uint` per
   plane, read with `textureLoad` and chroma upsampled bilinearly in the shader at the stream's siting), applies the YUV-to-RGB matrix and range with the bit
   depth's scale, linearises (BT.1886, sRGB, PQ to absolute cd/m², HLG with its OOTF for a 1000 cd/m² reference
   display), tone-maps HDR (below) and maps
   BT.2020 or P3 to BT.709 in linear light (3×3 matrix, then a soft clip of out-of-gamut values toward the luminance
   **[Call]**). SDR content is scaled so its reference white is 1.0; PQ and HLG put 203 cd/m² (BT.2408 reference
   white) at 1.0. Output: linear BT.709 light where 1.0 is SDR white.

   **Tone mapping (owner, 2026-12-13: HDR films as bright as SDR films).** Strict BT.2390 toward an SDR peak would put
   the knee near 90 cd/m² for a 1000 cd/m² source and darken faces and white walls. Instead, HDR reference white lands
   close to SDR white: values up to a knee pass unchanged, and only the range from the knee to the source peak is
   compressed into what is left below 1.0, with a rational shoulder on maximum RGB in PQ space, slope-continuous at the
   knee; BT.2390's Hermite spline overshoots with a knee this close to the SDR peak (controller ruling, 2026-12-13: for a
   1000 cd/m² source it rose to 1.087 at 407 cd/m² and fell after). With `m` the largest channel in cd/m², `pq` the
   PQ inverse EOTF, the SDR peak at `203 / 0.9` cd/m², `e = pq(m) / pq(peak)`, `ks = pq(knee · SDR peak) / pq(peak)`
   and `em = pq(SDR peak) / pq(peak)`: below `ks`, `e` is unchanged; above it, with `t = (e − ks) / (1 − ks)` and
   `s = (1 − ks) / (em − ks)`, `e' = ks + (em − ks) · s·t / (1 + (s − 1)·t)`. It is monotonic, has slope 1 at the knee
   and takes the source peak to exactly 1.0; `e' · pq(peak)` goes back through the PQ EOTF, and every channel is scaled by the same
   factor, so hue is kept. A source peak at or below the SDR peak is only scaled. Values in 5a **[Call]**:
   `REFERENCE_WHITE = 0.9`, `KNEE = 0.75` (203 cd/m² lands at 0.845 for a 1000 cd/m² source and 0.842 for 4000 cd/m²;
   HLG uses the 1000 cd/m² curve matching `hlg_to_display`'s 1000 cd/m² OOTF). The owner's check (5.7) confirms or tunes
   both.
2. **Scale** (fragment shader, target size, into `Rgba16Float`): bilinear, or bicubic (Catmull-Rom, two separable
   passes through one more `Rgba16Float` texture) when the picture is enlarged or reduced; draws the letterbox rectangle
   from `layout` and clears the bars to black. Subtitles (step 6) and on-screen information are composited here in
   linear light, before the output pass (ADR-0025 rule 4).
3. **Output** (fragment shader, into the target the caller gives): encodes linear light for the target. Phase 1 has
   one encoding, 8-bit sRGB into `Rgba8Unorm`, with an ordered dither of ±0.5 code value from interleaved gradient
   noise (no texture, deterministic). Phase 2 adds encodings here only (rule 1).

The curve, matrix and tone-map choices reach the shaders as uniform values, so one pipeline serves every stream and a
change of stream never builds a pipeline in the middle of playback **[Call]**.

The CPU side is pure Rust and holds every decision: `colour` (defaults, matrices from the standards' coefficients,
primaries-to-XYZ, gamut matrices), `tonemap` (source peak, knee and shoulder parameters), `layout` (letterbox from frame size,
sample aspect ratio and target size; whole physical pixels), `uniforms` (packing into the shaders' layout). The GPU
side is thin: textures, pipelines, passes, with no branching beyond what wgpu requires.

### 5.4 API
```rust
let mut renderer = Renderer::new(&device);                  // pipelines, layouts; once per device
renderer.upload(&device, &queue, &source_frame)?;           // writes the planes into its pooled textures
renderer.draw(&device, &mut encoder, &target, Output {
    scaler: Scaler::Bicubic, encoding: Encoding::Srgb8,
})?;                                                          // the three passes into the target; the caller submits
```
`upload` refuses a frame whose format is `Other` or whose planes do not match its size (`RenderError`, `thiserror`).
`draw` with no frame uploaded clears the target to black. Redrawing after a resize needs no new frame: the planes
stay in their textures.

### 5.5 Where the copy to the GPU runs
A 4K 10-bit 4:2:0 frame is about 25 MB. `queue.write_texture` on the UI thread copies it there, which may break the
UI-thread budget at 60 fps. The plan's first GPU task measures `upload` for that frame on the AMD laptop. If its p99
is at most 1 ms, the UI thread uploads. If not, 5a moves the copy to the video thread: `koma-render` offers a staging
ring (buffers mapped once, one slot per frame in the frame queue), the video thread writes each frame into a slot as
it queues it, and the UI thread only records a buffer-to-texture copy. The ring is allocated when the film's size is
known, so nothing is allocated per frame. The measurement and the outcome are recorded in `koma-render`'s README.

### 5.6 The window: `koma-viewer`
- **Where (owner, 2026-12-13):** a new binary crate `koma-viewer` (`publish = false`), run as
  `cargo run -p koma-viewer -- <file>`. No package builds it, so the installers, the Flatpak check and the packaging
  of FFmpeg and sound are untouched. Step 11 moves the window into `koma-app`, after the FFmpeg and sound packaging
  (its own task, listed in `docs/progress.md`). An ADR records the crate and its end (refines ADR-0019).
- It depends on `koma-player`, `koma-render`, Slint (`~1.19.1`; Skia renderer, winit backend, `unstable-wgpu-30`,
  `unstable-winit-030`) and wgpu 30. A GPU-setup file creates the instance, adapter and device and hands them to Slint
  with `WGPUConfiguration::Manual`; 5b adds the hardware-import extensions there.
- **Which GPU [Call]:** wgpu's default adapter for the window's surface. On the hybrid laptop the owner picks the GPU
  with the system's own switch (`DRI_PRIME=1` for the AMD or NVIDIA offload variables), and every measurement names
  the GPU it ran on. Following the window's display, with a rebuild when the window moves (design doc §6.2), is
  designed in 5b, where decoding depends on it.
- A `.slint` file with one window and one `Image` that fills it; the window title is the film's file name (the name
  only, never the path, in logs). No other element (owner: "bare window"). **No colour of its own [Call]:** the video
  texture is created with the window and `draw` fills it black before the first frame, bars included, so the `.slint`
  file holds no colour literal and needs no theme token before `koma-ui` exists.
- In the before-rendering notifier the app asks `frame_at(now + one refresh period)` (the monitor's refresh rate from
  winit; presentation feedback is not available through Slint, V-69 stays open), uploads a fresh frame, draws into a
  video texture of the window's physical size and asks for another redraw while playing. The video texture becomes a
  Slint `Image` once per texture; it is recreated when the window size changes.
- Keys and window events become commands in a view-model (`viewer.rs`, unit-tested): Space toggles pause, Left and
  Right seek ±10 s (keyframe seek while the key repeats, an exact seek on release, as the step 4 engine offers),
  Escape and closing the window stop the player and exit within the shutdown limit (ADR-0031). Errors from the
  player are logged and shown nowhere else.
- The first window size is the film's display size, reduced to fit 80 % of the monitor's work area, at the film's
  aspect ratio.

### 5.7 Testing
- **Pure code** (`colour`, `tonemap`, `layout`, `uniforms`, the frame conversion in `koma-player`, the viewer
  view-model, the new `koma-core` types): unit tests first, 100 % coverage and mutation testing. Reference values come
  from the standards: BT.601, BT.709 and BT.2020 matrix coefficients, the BT.2100 PQ and HLG equations, BT.2408's
  reference white.
- **GPU code** runs in the gate against a real adapter, like `koma-ffmpeg`'s FFI runs against real FFmpeg: a
  software adapter in CI (lavapipe installed on Linux, WARP on Windows), the real GPU on the owner's machines. Each
  test uploads a synthetic frame, draws, reads the result back and compares it with a CPU reference of the same math
  in `f64` (a test-support module): colour bars at every matrix, range and bit depth; ramps through every transfer
  curve and through the tone map; chroma siting with single-colour chroma edges; letterboxing at odd sizes; the
  scalers on a zone plate, against the reference. Tolerance: at most 1 code value per channel, mean error at
  most 0.25 **[Call]**. These tests count toward coverage.
- **Shader logic** cannot be measured by llvm-cov or mutated by cargo-mutants. A new ADR (refining ADR-0008) states
  the rule: every branch and curve in a shader has a GPU test against the `f64` reference, and the GPU tests count
  toward the coverage of the Rust files that drive the GPU (ADR-0008 so far said GPU integration tests do not count).
  The Rust GPU files are mutated like the rest, and the mutation gate runs their tests on lavapipe, WARP and Metal.
- **Humble files**, listed in the coverage exclusions: the GPU-setup file and the Slint window wiring in `koma-viewer`.
- **Media:** new synthetic clips in `crates/koma-ffmpeg/tests/media/` made by `generate.sh`: a 10-bit PQ clip with
  mastering-display and content-light metadata, an HLG clip, a BT.601 SD clip, a clip with centre chroma siting. The
  system FFmpeg makes them; it is never linked.
- **Owner's check:** the owner plays the 4K sample, an SDR film from their library and an HDR10 clip on the 165 Hz
  panel (AMD) and the 240 Hz Odyssey (NVIDIA), and judges colour, highlights, banding and motion. The result is
  recorded in `docs/progress.md`.
- **Performance:** a release example measures the three passes with timestamp queries and the UI-thread time per
  frame, 4K HEVC 10-bit into the 2560 × 1600 panel. Budget **[Call]**: GPU time ≤ 3 ms p99 on the AMD 780M; UI thread
  ≤ 2 ms p99. Results go to [performance](../../testing/performance.md).

#### 5.8 Packaging and CI
- No package changes in 5a: `koma-viewer` is not packaged, and `koma-app` stays as it is.
- CI installs lavapipe (`mesa-vulkan-drivers`) on Linux; Skia binaries are cached per `skia-bindings` version.
- New dependencies (Slint, wgpu and their trees) pass `cargo deny`; Slint's Royalty-free 2.0 exception (ADR-0010)
  already covers Slint. The About-screen requirement applies to the shipped app, from step 7.

## 6. Design of 5b — Zero-copy hardware decoding on Linux

### 6.1 Goals, non-goals, anti-goals (5b)
**Goals**
- **Zero-copy hardware decode on Linux:** H.264, HEVC, VP9 and AV1 in 8-bit (`NV12`) and 10-bit (`P010`) decode on the
  GPU and reach `koma-render` without copying pixel data through CPU memory: Vulkan Video on the shared `VkDevice` on
  NVIDIA, and VA-API on the adapter's matching DRM render node (`/dev/dri/renderD*`) with `DRM_PRIME` DMA-BUF import on
  AMD and Intel ([ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md)).
- **Transparent software fallback + staged software upload:** any stream or profile the hardware decoder does not handle
  (12-bit, 4:2:2, 4:4:4, H.264 High 10, unsupported dimensions, non-Linux hosts until their S1 spikes run, or a CPU
  software GPU) falls back seamlessly to software decoding (`libdav1d` for AV1, multithreaded software for others) —
  including packet-1 fallback when a container lacked extradata at open time. Software-decoded frames in `koma-player`
  stage into `koma-render::Staging` on the video decode thread so the UI thread stays within its ≤ 2 ms p99 budget for
  both hardware and software playback.
- **4K seek budgets met (≤ 150 ms keyframe, ≤ 500 ms accurate):** hardware decoding combines with non-reference frame
  skipping (`AVCodecContext.skip_frame = AVDISCARD_NONREF`) while more than 1 s ahead of an accurate-seek target `from`
  (restoring `AVDISCARD_DEFAULT` for the final 1 s so leaf B-frames at the target are decoded identically). Even at
  193.5 fps (AMD VA-API) and 272.7 fps (NVIDIA Vulkan Video), decoding all 240 frames of an 8 s 4K GOP would otherwise
  take 0.88–1.24 s.
- **Zero late-stage refactoring ([ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md)):** shared GPU setup
  (`koma_render::open_device`, with `wgpu-hal` `open_with_callback`, DRM render-node resolution via
  `VK_EXT_physical_device_drm`, and automatic fallback to `wgpu::DeviceType::Cpu` software adapters such as `lavapipe`
  and `WARP`) lives in `koma-render`, ready for `koma-app` in step 11 with zero `unsafe` in `koma-player`,
  `koma-viewer`, `koma-ui` or `koma-app`.
- **Cropping and coded-padding accuracy:** hardware surfaces carry coded dimensions (for example `1920 × 1088` for
  `1920 × 1080`) and unapplied `crop_left` / `crop_top` offsets (`libavutil/frame.c:784-791`, FFmpeg 9.1, checked
  2026-12-15). `koma-render`'s convert pass samples from `crop_origin` and clamps chroma interpolation to the visible
  crop bounds so coded padding never bleeds into the picture edges.

**Non-goals (5b)**: Windows (`D3D11VA`/`D3D12VA`) and macOS (`VideoToolbox`) hardware-decode hand-offs (wait for their
deferred S1 spikes); live mid-process `wgpu::Device` hot-swap when moving a window between GPUs (impossible in stock
Slint 1.19.1 single-layer composition, `i-slint-core-1.19.1/platform.rs:235-254` `SetPlatformError::AlreadySet`,
checked 2026-12-15; Wayland PRIME composites across displays); dynamic peak, ambient light and glass blur (5c); HDR10+ and Dolby Vision (phase 2).

**Anti-goals**: per-frame heap allocation in Koma's hand-off or import cache; dropping a hardware `VideoFrame` before
the GPU submission sampling it has completed (use-after-free); import-cache key collisions across films or resolution
changes; `Box::leak` in device-context setup; `unsafe` outside `koma-core::hw` (seal constructors only),
`koma-ffmpeg::ffi` and `koma-render::interop`.

### 6.2 Approaches considered for `koma-render` interop
1. **`wgpu-hal` zero-copy import into `koma-render`'s existing wgpu three-pass pipeline (chosen).** Verified in
   `wgpu-30.0.2` and `wgpu-hal-30.0.2` (checked 2026-12-15): `Device::create_texture_from_hal` accepts an explicit
   `TextureUses::RESOURCE` initial state; `TextureFormat::NV12` and `TextureFormat::P010` expose `Plane0`/`Plane1` views
   as `R8Unorm`/`Rg8Unorm` and `R16Unorm`/`Rg16Unorm` (`wgpu-types-30.0.2/src/texture/format.rs:487-490`);
   `CommandEncoder::as_hal_mut` records raw Vulkan image barriers (`AVVkFrame` layout transition and VA-API
   `VK_QUEUE_FAMILY_FOREIGN_EXT` acquire/release); and `wgpu_hal::vulkan::Queue::add_wait_semaphore` /
   `add_signal_semaphore` bind FFmpeg's `AVVkFrame` timeline semaphores directly to `wgpu::Queue::submit`. Hardware
   surfaces enter one semi-planar convert variant in the same command encoder, feeding the exact same linear
   `Rgba16Float` intermediate, Catmull-Rom/bilinear scale pass and dithered sRGB output pass as 5a, and the semi-planar
   shader is tested on `lavapipe`, `WARP` and `Metal` in CI against the `f64` CPU reference ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).
2. **Separate raw-Vulkan conversion pass outside wgpu (as in spike S1).** Rejected: duplicates colour, transfer,
   tone-mapping, gamut, scaling and dithering shaders, requires two queue submissions per frame, and will not extend to
   Windows D3D12 or macOS Metal.
3. **GPU-to-GPU blit from imported `VkImage` into pooled `R8Uint`/`R16Uint` planar textures.** Rejected: wastes 4K
   memory bandwidth every frame when direct sampling in the convert pass is zero-copy.

### 6.3 Capability tokens and descriptors (`koma-core::hw` and `koma-render::frame`)
Per [ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md), `koma-core::hw` defines:
- `SemiPlanarFormat` (`Nv12`, `P010`) and `CropRect { left: u32, top: u32, width: u32, height: u32 }` (validated against
  `(coded_width, coded_height)` with checked arithmetic and non-zero visible dimensions).
- `VulkanDevice` (`pub unsafe fn new(...)`): sealed raw Vulkan proc-address loader, `VkInstance`, `VkPhysicalDevice`,
  `VkDevice`, enabled instance and device extension `&'static CStr` lists, `VulkanQueueFamily` descriptors (graphics,
  compute and optional video-decode queue family with `video_ops`), and feature booleans (`has_video_maintenance1`,
  `has_video_maintenance2`, `has_vp9_decode`).
- `VulkanSurface<'a>` (`pub unsafe fn new(...)`): borrows `&'a VideoFrame`, carries `(pool_id: u64, surface_id: u64)`,
  `device: u64`, `format: SemiPlanarFormat`, `(coded_width, coded_height)`, `crop: CropRect`, and a frame-lock callback
  closure/vtable implemented by `koma-ffmpeg` (`with_locked`) that acquires `AVVulkanFramesContext.lock_frame`, yields
  `VulkanLockedFrame { images, vk_format, layouts, semaphores, wait_values }` (supporting single multiplanar or per-plane
  `AVVkFrame` layouts), writes back `VulkanCommit { new_layout, new_access, signal_values }` on success, and always
  calls `unlock_frame` in a drop guard.
- `#[cfg(unix)] DmaBufSurface<'a>`: safe struct holding `(pool_id: u64, surface_id: u64)`, `format: SemiPlanarFormat`,
  `(coded_width, coded_height)`, `crop: CropRect`, and `layers: [DmaBufLayer<'a>; 2]` (`BorrowedFd<'a>`, `drm_fourcc`,
  `modifier`, `offset`, `pitch`, `object_size`).
- `HwSurface<'a>`: `Vulkan(VulkanSurface<'a>)` or `#[cfg(unix)] DmaBuf(DmaBufSurface<'a>)`.
- In `koma-render::frame`: `GpuFrame<'a> { pub surface: HwSurface<'a>, pub sample_aspect: (u32, u32), pub colour: ColourDescription, pub hdr: HdrMetadata }`.

### 6.4 FFmpeg Linux hardware build (`xtask`) and `koma-ffmpeg`
- **Pinned `Vulkan-Headers` 1.4.341.0:** FFmpeg 9.1's `configure` (`configure:7714,7758,3517`, checked 2026-12-15)
  requires `vulkan >= 1.3.277` for `--enable-vulkan` and `vulkan >= 1.4.317` (`CONFIG_VULKAN_1_4`) for
  `vp9_vulkan_hwaccel`, whereas Ubuntu 24.04 (`ubuntu-latest` in CI) ships `libvulkan-dev` 1.3.275. `xtask/ffmpeg.toml`
  pins Khronos `Vulkan-Headers` `vulkan-sdk-1.4.341.0.tar.gz` (Apache-2.0, SHA-256 verified 2026-12-15; `xtask` gains
  `.tar.gz` unpacking alongside `.tar.xz`), installs `include/vulkan` and `include/vk_video` into
  `.ffmpeg/install/include` on Linux, and writes `.ffmpeg/install/lib/pkgconfig/vulkan.pc` (`Version: 1.4.341`), with
  zero C compilation and no compile-time `libvulkan.so` link.
- **Linux FFmpeg configure flags (`revision = 3`):** `configure.linux` adds `"--enable-vulkan"`, `"--enable-vaapi"` and
  `"--enable-libdrm"`. `xtask` verifies `CONFIG_VULKAN`, `CONFIG_VULKAN_1_4`, `CONFIG_VAAPI` and `CONFIG_LIBDRM` in
  `config.h`, and `CONFIG_{H264,HEVC,AV1,VP9}_{VULKAN,VAAPI}_HWACCEL` in `config_components.h`. Linux CI
  (`ci.yml`, `scheduled.yml`) installs `libva-dev` and `libdrm-dev`.
- **`koma_ffmpeg::HardwareDevice` (`Send + Sync`, cloned via `av_buffer_ref`):**
  - `HardwareDevice::vulkan(&VulkanDevice)` builds an `AVHWDeviceContext` (`AV_HWDEVICE_TYPE_VULKAN`), storing the
    extension pointer arrays and `VkPhysicalDeviceFeatures2` `pNext` chain (`Vulkan11`, `Vulkan12`, `Vulkan13`,
    `VideoMaintenance1`, `VideoMaintenance2`, `VideoDecodeVP9`) in a heap box attached to `ctx->user_opaque` and freed
    by `ctx->free` when the last FFmpeg reference drops (tracked by `live::{opened, closed}`; zero `Box::leak`).
  - `#[cfg(target_os = "linux")] HardwareDevice::vaapi(render_node: &Path)` opens `AV_HWDEVICE_TYPE_VAAPI` on the exact
    DRM render node.
- **`VideoDecoder::open_with_hardware` and transparent fallback:**
  - Accepts `hardware: Option<&HardwareDevice>` and `extra_hw_frames: u32` (`VideoDecoder::open` delegates with
    `None, 0`).
  - Pure decision helper `hw_decode_plan` enables hardware decoding only for codecs with Linux hwaccels (H.264, HEVC,
    VP9, AV1, MPEG-2, VC-1) whose probed pixel format is unknown or 8-/10-bit 4:2:0. For AV1 with hardware enabled it
    selects FFmpeg's native `"av1"` decoder (`avcodec_find_decoder_by_name`); otherwise `avcodec_find_decoder` picks
    `libdav1d`.
  - `get_format` callback (under `guard::guarded`): for Vulkan, allocates a custom `AVVulkanFramesContext` via
    `avcodec_get_hw_frames_parameters`, strips `STORAGE` and `VIDEO_ENCODE_SRC_KHR` from `usage`, sets `img_flags` to
    `MUTABLE_FORMAT | EXTENDED_USAGE` (avoiding `ALIAS`, which fails NVIDIA validation `VUID-06811`), and attaches a
    monotonic `AtomicU64` `pool_id` to `AVHWFramesContext.user_opaque`. If the hardware format is not offered on a
    non-AV1 decoder, `get_format` falls back to a software YUV format.
  - Because FFmpeg 9.1's native `"av1"` decoder has no software pixel path (`libavcodec/av1dec.c:710-712`),
    `VideoDecoder` retains the copied `AVCodecParameters`, `time_base` and `threads` until the first frame is decoded:
    if hardware decoding fails on `send_packet` / `receive_frame` before emitting any frame, `VideoDecoder` swaps to a
    fresh software decoder (`libdav1d` for AV1) and replays that packet transparently.
  - `VideoDecoder::set_skip_non_ref(&mut self, skip: bool)` toggles `AVCodecContext.skip_frame` between
    `AVDISCARD_NONREF` and `AVDISCARD_DEFAULT`.
- **`VideoFrame::hw_surface(&self) -> Option<HwSurface<'_>>`:**
  - Returns `None` for software frames (whose `pixel_format()` and `plane(i)` continue to work unchanged).
  - On `receive_frame` of a VA-API frame, calls `vaSyncSurface` on the decode thread and maps a reusable
    `AV_PIX_FMT_DRM_PRIME` `AVFrame` owned inside `VideoFrame` (allocated lazily once per `VideoFrame`, unreffed on
    refill/drop — zero per-frame allocation) with `AV_HWFRAME_MAP_READ`, exposing two `BorrowedFd<'_>` layers as
    `HwSurface::DmaBuf`. If a driver exports a single multi-plane DRM layer instead of two separate layers, both layers
    reference its `BorrowedFd<'_>` with their respective plane offsets and pitches, or `koma-render` imports each plane
    cleanly.
  - For a Vulkan Video frame (`AV_PIX_FMT_VULKAN`), exposes `HwSurface::Vulkan` borrowing `&self`, reading `(crop_left,
    crop_top)` and visible `(width - crop_left, height - crop_top)`.

### 6.5 Shared GPU setup, semi-planar convert pass, and zero-copy interop (`koma-render`)
- **`koma_render::open_device() -> Result<SharedGpu, RenderError>`:**
  - Enumerates adapters on the OS-native backend (`Vulkan` on Linux/Unix, `Dx12` on Windows, `Metal` on macOS). Pure
    selection logic filters by `WGPU_ADAPTER_NAME` when set, prefers hardware GPUs (`DiscreteGpu`, `IntegratedGpu`,
    `VirtualGpu`) in the system's adapter order (preserving `DRI_PRIME` and `VK_LAYER_MESA_device_select`), and falls
    back to `DeviceType::Cpu` (`lavapipe`, `WARP`) when no hardware GPU is present.
  - On Linux Vulkan hardware GPUs, opens the device through `wgpu-hal`'s `open_with_callback`, enabling available
    extensions (`VK_KHR_video_queue`, `VK_KHR_video_decode_queue`, `VK_KHR_video_decode_h264`,
    `VK_KHR_video_decode_h265`, `VK_KHR_video_decode_av1`, `VK_KHR_video_decode_vp9`, `VK_KHR_video_maintenance1`,
    `VK_KHR_video_maintenance2`, `VK_KHR_external_memory_fd`, `VK_EXT_external_memory_dma_buf`,
    `VK_EXT_image_drm_format_modifier`, `VK_KHR_external_semaphore_fd`, `VK_KHR_image_format_list`,
    `VK_EXT_queue_family_foreign`), dedicated compute and video-decode queues, and `wgpu::Features::TIMESTAMP_QUERY |
    TEXTURE_FORMAT_NV12 | TEXTURE_FORMAT_P010` where supported. Queries `VkPhysicalDeviceDrmPropertiesEXT` to map
    `(render_major, render_minor)` to `/dev/dri/renderD*`.
  - Pure capability rule: NVIDIA (`vendor == 0x10de`) with a Vulkan Video decode queue family and a compute queue family,
    both other than the family `wgpu-hal` creates its queue from (family 0; FFmpeg and wgpu submit without a common
    lock, 2026-12-18) →
    `HwDecodeCap::Vulkan(VulkanDevice)`; AMD/Intel/other hardware GPU with a resolved DRM render node and DMA-BUF
    modifier import extensions (or env override `KOMA_HW_DECODE=vulkan|vaapi|off` for testing both paths on AMD) →
    `HwDecodeCap::Vaapi(PathBuf)`; `Cpu` adapter or missing extensions → `HwDecodeCap::None`.
- **Semi-planar convert pipeline (`convert_semi.wgsl`) and crop bounds:**
  - Adds a second convert `RenderPipeline` in `Renderer::new` taking `texture_2d<f32>` luma (`R8Unorm` or `R16Unorm`)
    and `texture_2d<f32>` interleaved CbCr (`Rg8Unorm` or `Rg16Unorm`), sharing the exact same colour, transfer,
    tone-map and gamut WGSL logic as `convert.wgsl`.
  - `ConvertUniforms` adds `crop_origin: vec2<u32>`, `chroma_bounds: vec4<f32>` (`min_x, min_y, max_x, max_y` in chroma
    texels, clamped to the visible crop rectangle) and a `sample_scale: f32` factor (`255.0` for `R8Unorm`, `65535.0 /
    64.0` for `R16Unorm` P010 where the 10-bit code sits in bits `15..6`, `1.0` for integer planar textures), feeding
    the unchanged `normalise(full_range, bits)` scale and offset.
  - `Renderer::upload_semi_planar` (safe cross-OS entry point uploading synthetic `NV12`/`P010` planes into
    `R8Unorm`+`Rg8Unorm` / `R16Unorm`+`Rg16Unorm` textures) lets CI on `lavapipe`, `WARP` and `Metal` test every
    semi-planar branch, P010 bit scaling, crop offset and coded-padding edge clamp against `testing.rs`'s `f64` CPU
    reference ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).
- **Import cache and synchronisation (`Renderer::draw_gpu` / `Renderer::draw_gpu_timed`):**
  - Cache keyed by `(pool_id, surface_id)`, storing imported `wgpu::Texture`s, plane `wgpu::TextureView`s and bind
    groups. Whenever a frame arrives with a new `pool_id`, entries from previous pools are evicted so VRAM never grows
    across streams (caller ensures earlier submissions are retired or kept alive by wgpu's internal `Arc` until the
    submission completes).
  - **Vulkan Video:** locks `VulkanSurface`, imports `VkImage` once via `wgpu_hal::vulkan::Device::texture_from_raw`
    (`TextureMemory::External` and a no-op drop callback, so wgpu frees neither the memory nor the image, which FFmpeg's
    frame pool owns) + `create_texture_from_hal(..., TextureUses::RESOURCE)`, records a raw Vulkan image
    barrier from `AVVkFrame.layout` to `SHADER_READ_ONLY_OPTIMAL` via `encoder.as_hal_mut`, stages
    `add_wait_semaphore(sem, Some(wait_val), FRAGMENT_SHADER)` and `add_signal_semaphore(sem, Some(wait_val + 1))` on
    `queue.as_hal`, commits `(SHADER_READ_ONLY_OPTIMAL, SHADER_READ, wait_val + 1)` and unlocks, then runs the wgpu
    semi-planar convert, scale and output passes in the same `CommandEncoder`.
  - **VA-API DMA-BUF:** on first sight of `(pool_id, surface_id)`, creates two single-plane `VkImage`s (`R8_UNORM` +
    `R8G8_UNORM` or `R16_UNORM` + `R16G16_UNORM`) with `ImageTiling::DRM_FORMAT_MODIFIER_EXT`, duplicates each
    `BorrowedFd` (`libc::dup`), binds imported `VkDeviceMemory` (`ImportMemoryFdInfoKHR` +
    `MemoryDedicatedAllocateInfo`; owned and destroyed by the `DropCallback` passed to `texture_from_raw`), and caches
    their `wgpu::Texture`s and bind group. Each frame, records a `VK_QUEUE_FAMILY_FOREIGN_EXT` → `gfx_family` acquire
    barrier before the convert pass and a `gfx_family` → `VK_QUEUE_FAMILY_FOREIGN_EXT` release barrier after the convert
    pass in the same `CommandEncoder`.

### 6.6 `koma-player` and `koma-viewer` integration
- **Hardware frame lifetime (`SubmissionIndex`):** when `Player::frame_at` hands out a hardware `VideoFrame` (or
  `FrameQueue::take` replaces an earlier shown hardware frame), that `VideoFrame` is not returned to `FrameQueue`'s
  `spare` list until the GPU submission that sampled it finishes. `koma-player` provides an `InFlight` ring (no
  per-frame allocation): the UI thread tags the drawn frame with the `wgpu::SubmissionIndex` from `queue.submit` (or a
  monotonic ticket retired by `queue.on_submitted_work_done`), and completed frames return to `FrameQueue` for decoder
  reuse. `extra_hw_frames` is set to `14` (`ROOM` 6 + shown 1 + in-flight submissions 3 + the video thread's `frame` and
  `kept` 2 + safety margin 2; 2026-12-18, raised from 12, which left the video thread's two frames out).
- **Staged software fallback in `VideoWorker`:** when `Player` is configured with a `wgpu::Device` for rendering,
  `VideoWorker` lazily maintains a 8-slot `koma_render::Staging` ring for software-decoded frames (`hw_surface().is_none()`)
  and writes planes into a `Slot` on the video decode thread, handing the `Slot` through `FrameQueue` alongside the
  frame metadata so the UI thread calls `Renderer::upload_staged` (~0.28 ms p50 / 0.66 ms p99) instead of copying 25 MB
  on the UI thread. When `StagingFull` occurs transiently, the UI thread falls back cleanly to `Renderer::upload`.
- **Accurate-seek non-reference skipping:** while `VideoWorker`'s `from` is `Some(target)`, the decoding decides before
  sending each packet: while the latest packet time sent in the epoch, that packet included, lies more than `1 s` before
  `target` it calls `decoder.set_skip_non_ref(true)`, otherwise `set_skip_non_ref(false)`; once `from` is cleared
  skipping stops at once. A non-reference B-frame shown at the target is decoded after the later reference it depends
  on, whose time lies past the target, so it is never skipped however far apart the pictures are (2026-12-18: the first
  version decided by the previous packet's time, which could skip the target in a stream with fewer than two pictures a
  second). A non-reference P-frame shown at the target is still skipped if the pictures are more than `1 s` apart.
- **`koma-viewer` and `koma-player --example play --hw`:** `koma-viewer` replaces its `wgpu::Adapter::request_device`
  setup with `koma_render::open_device()`, builds `koma_ffmpeg::HardwareDevice` when `HwDecodeCap` is available, draws
  hardware frames via `Renderer::draw_gpu` (or `draw_gpu_timed` under `--measure`) and software frames via
  `upload_staged` + `draw`, and retires hardware frames on GPU submission completion. `play.rs` gains `--hw` to measure
  4K open, keyframe seek and accurate seek on both AMD VA-API and NVIDIA Vulkan Video.

### 6.7 Testing and measurements (5b)
- **Unit & mutation tests (all three CI OSes):** `koma-core::hw` token invariants, `CropRect` validation and lock-guard
  commit/rollback; `xtask` `.tar.gz` pins, `Vulkan-Headers` steps and Linux `config.h`/`config_components.h` checks;
  `koma-ffmpeg` `hw_decode_plan`, AV1 packet-1 software fallback, `set_skip_non_ref` on a multi-B-frame clip, and
  VA-API/Vulkan error paths; `koma-render` `device_select` pure rules + GPU `f64` reference tests of semi-planar `NV12`
  and `P010`, crop offsets, and `1920 × 1080`-in-`1920 × 1088` toxic-padding isolation on `lavapipe`, `WARP` and
  `Metal`; `koma-player` in-flight frame retirement, `Staging` software fallback, and accurate-seek `skip_non_ref`
  frame-exactness against unskipped seeks.
- **Linux GPU integration & performance benchmarks (owner's hybrid laptop, mains power):**
  - Decode & render H.264, HEVC 10-bit HDR10, VP9 and AV1 clips through VA-API on AMD Radeon 780M (`DRI_PRIME=0`) and
    Vulkan Video on NVIDIA RTX 4060 (`DRI_PRIME=1`), comparing read-back pixels against software decode within ±2 code
    values.
  - Re-measure the 4K HEVC 10-bit 120 Mb/s sample (`play --hw` and `koma-viewer --measure 8`) on both AMD 780M and RTX
    4060 against the open (≤ 500 ms), keyframe seek (≤ 150 ms), accurate seek (≤ 500 ms) and UI-thread (≤ 2 ms p99)
    budgets, plus software-GPU (`lavapipe`) fallback, and record all numbers in
    [performance](../../testing/performance.md).

## 7. Design of 5c — Dynamic peak, ambient light and the glass backdrop

### 7.1 Scope (owner decision, 2026-12-19: option A)
The outline of 5c listed six refinements. The roadmap puts Dolby Vision and HDR10+ in phase 2, beside HDR output, and
Advanced Upscaling (EWA-Lanczos, FSR 1) and Ambient Mode in phase 3. The owner chose on 2026-12-19 to keep the
roadmap: 5c builds what phase 1 needs, and the rest waits for its phase.

| Option | What 5c builds | Outcome |
|---|---|---|
| **A** | dynamic peak, the ambient-light copy and glow, the blurred glass backdrop | **chosen** |
| B | all six, Dolby Vision, HDR10+ and the two scalers included | rejected: pulls phase-2 and phase-3 work into phase 1 and delays steps 6 to 11 |
| C | the glass backdrop only, dynamic peak after the owner's tone-map check | rejected: the tone-map check is better done once, with dynamic peak on |

Ambient light is in 5c although the roadmap names Ambient Mode in phase 3: the player of the UI spec (§2.9) and the
mock-up already show the glow in phase 1, it is drawn into the same picture as the glass backdrop, and it shares a
pass with dynamic peak (7.4). The roadmap's phase-3 entry keeps what is left of Ambient Mode beyond the player's glow.

### 7.2 Goals, non-goals, anti-goals (5c)
**Goals**
- **Dynamic peak for PQ content.** The tone curve of 5.3 takes its source peak from the picture itself, scene by
  scene, instead of only from `MaxCLL` or the mastering display, so dark scenes keep their highlights uncompressed and
  bright scenes are compressed only as much as they need. Light below the knee (`KNEE` × SDR peak = 0.75 × 225.6 =
  169.2 cd/m²) passes unchanged whatever the peak. Above it the peak matters: HDR reference white (203 cd/m²) lands at
  0.900 when the tracked peak is at most 225.6 cd/m², 0.862 at 300, 0.845 at 1000 and 0.841 at 10 000 cd/m², so it
  moves by up to about 6.5 % (about 7 sRGB code values) between the darkest and brightest scenes, and highlights move
  more.
- **Ambient light.** The bars around a letterboxed picture glow with the colours of the current frame, from a 48 × 24
  copy of it, smoothly enlarged to the whole target under the picture, at the level the caller gives (Off, Subtle,
  Balanced, Vivid, Max in the UI spec), with the mock-up's blend.
- **Glass backdrop over video (ADR-0025).** On request, the finished picture (video, bars and glow) is reduced to a
  quarter of its width and height and blurred with a separable Gaussian of the mock-up's blur, into a second
  `Rgba8Unorm` texture the caller gives, which the glass component of `koma-ui` draws under its panels.
- **The owner can judge all three in `koma-viewer`** (7.7), and the tone-map check of 5.7 (`REFERENCE_WHITE`, `KNEE`)
  is done once, after 5c, with dynamic peak on.
- Every decision stays a pure Rust `f64` function, unit- and mutation-tested; the GPU passes only count, average,
  filter and apply, and are tested against an `f64` reference ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).

**Non-goals (5c)**: Dolby Vision and HDR10+ (phase 2); EWA-Lanczos and FSR 1 (phase 3); dynamic peak for HLG (HLG is
scene-referred and keeps its fixed 1000 cd/m² curve); a user setting for dynamic peak (the UI spec has none); the glass
component itself, its tint, hairline and the player shades over the backdrop (`koma-ui`, steps 7 and 11; V-70 stays
open); the default ambient level of the player (step 11, from the UI spec); fixing AMD's 4K bicubic GPU budget (see
[progress](../../progress.md#deferred-findings)).

**Anti-goals** (failure even if it works): highlights pumping within a scene, or flickering after a flash; a wait on
the GPU on the UI thread; per-frame allocation in Koma's code; banding in the glow or in the glass backdrop; glass
whose blur visibly differs from Slint's `backdrop-blur` over the interface; a glow that bleeds over the picture; any of
the three adding GPU work when it is switched off; a switch in `koma-viewer` that only takes effect at the next frame.

### 7.3 Approaches considered for dynamic peak (owner decisions, 2026-12-19: option 1, then 1b after review)
The options differ in what the GPU reads in addition to today's passes, where the decision is made, and whether it is
late. Costs are for a 4K PQ frame on the AMD 780M; the times are estimates from the rates measured in 5a, not
measurements.

| | Extra reading per frame | Estimated time | Peak delay | Decision tested by |
|---|---|---|---|---|
| **1b** (chosen) | about 0 MB: counted inside the convert pass | 0.1 to 0.2 ms | 1 to 2 frames, +1 at an upward cut | Rust unit and mutation tests |
| 1 | 66 MB: a separate pass over the converted picture | 0.4 to 0.9 ms | the same | the same |
| 2 | 25 MB pre-pass over the decoded planes, +66 MB with the glow on | 0.2 to 0.4 ms, +0.4 to 0.9 ms with the glow | none | only reference tests of WGSL |

**Option 1: the GPU counts in a separate pass, Rust decides.** The convert pass leaves each pixel's tone-mapping signal in the
   intermediate's alpha; one compute pass, shared with the ambient copy, reads the 4K `Rgba16Float` intermediate
   (3840 × 2160 × 8 bytes, about 66 MB) and counts the signal into a histogram; the histogram is read back without
   waiting; a pure Rust tracker turns it into the scene's peak, and later frames' curve uses it. Every decision stays in
   tested Rust. Cost: the peak arrives one to two frames late (41.7 to 83.3 ms at 24 frames per second), and the
   flash rule of 7.4 adds one more frame at an upward cut, so on a hard cut from a dark scene to a bright one the first
   two to three frames are mapped with the previous scene's peak and their brightest highlights clip; light below the
   knee is not affected. Chosen by the owner on 2026-12-19, then held as 1b's fallback until the first measurement
   kept 1b (2026-12-19); not built.

**Option 1b: the GPU counts inside the convert pass, Rust decides (chosen, owner, 2026-12-19).** As option 1, but the
   convert pass becomes a compute shader that writes the intermediate as a storage texture and counts the histogram and
   the ambient sums while it converts each pixel, so nothing is read twice; only the counting (in workgroup memory) is
   added. Its risk was that on AMD, writing a texture from a compute shader may leave it without the GPU's colour
   compression and slow the scale pass that reads it (V-89, closed). Measured on 2026-12-19 ([performance](../../testing/performance.md#compute-convert-with-histogram-counting-step-5c-2026-12-19)):
   the scale pass is no slower after the compute write on either GPU, and counting changes convert + scale at p99 by
   −0.37 to +0.04 ms against 5a's fragment convert, within the plan's 0.25 ms, so 1b is kept and option 1 is not built.
   Those AMD 780M figures are within its run-to-run noise of about ±0.5 ms, which is larger than the 0.25 ms threshold:
   the 5a PQ convert does the same work under both scalers yet measures 1.952 ms p50 (Bicubic) against 2.870 ms
   (Bilinear). At p50, convert + scale with counting differs from 5a's PQ draw by +0.27 ms (AMD Bicubic), −0.75 ms
   (AMD Bilinear) and +0.04 / +0.03 ms (RTX 4060 Bicubic / Bilinear), and with nothing counted by +0.30 ms (AMD
   Bicubic). 1b is still kept: option 1's extra pass is estimated at 0.4 to 0.9 ms (table above), more than any of
   these differences.
   The plan also compared the compute convert with nothing counted against the fragment convert, to keep the fragment
   convert for draws that count nothing if it were slower, so that the three features cost nothing when they are off
   (7.2). It is 0.25 to 0.77 ms faster at p99 on the AMD 780M and at most 0.06 ms slower on the RTX 4060, so every
   draw uses the compute convert (9).

**Option 2: all on the GPU.** A pre-pass reads the decoded planes before convert (about 25 MB for a 4K `P010` frame) and
   WGSL code holds the scene and smoothing state. No delay, but more to read once the glow is on, and the scene logic
   sits in shader code that coverage and mutation testing cannot measure, against the crate's rule that every decision
   is a tested Rust function; only reference tests would check it. Rejected.

Moving the counting ahead of the convert pass would not remove the delay of 1 and 1b: Rust still sees the counts only
after the GPU has finished the frame. Removing it would take either a decision on the GPU (option 2) or counting
frames ahead of their display time, which the player's queue would have to offer; neither is in 5c.

### 7.4 Dynamic peak
**Signal.** For PQ frames the convert shaders (planar and semi-planar) count `clamp(max(R', G', B'), 0, 1)` of the
PQ-encoded BT.2020 values. PQ is monotonic and the tone map works on the largest linear BT.2020 channel before the
gamut matrix (5.3), so this is exactly `pq(m)` of 5.3, needs no second transfer, and keeps the histogram tests exact.
SDR and HLG frames count nothing.

**Counting in the convert pass (1b).** Both convert shaders become compute shaders that write the `Rgba16Float`
intermediate as a write-only storage texture (`rgba16float` is a core WebGPU storage format, so lavapipe, WARP and
Metal take it; the intermediate gains `STORAGE_BINDING`). While converting, each workgroup:
- counts the signal into a workgroup-memory histogram of 1024 bins uniform in the PQ signal **[Call]** (one bin is
  about 0.9 % of light around 1000 cd/m², under 1 % from 100 cd/m² up), when the frame is PQ and dynamic peak is on;
- sums the tone-mapped linear colour of its pixels per cell of the 48 × 24 ambient copy (7.5), when the glow is on;
- converts a large tile (at least 64 × 64 pixels, each invocation several pixels **[Call]**) so that adding its
  histogram to the global one (only the non-zero bins) and writing its partial sums happen once per tile, not per
  pixel.
WGSL has no floating-point atomics, in workgroup memory either, so each workgroup adds its pixels' colour per cell
into fixed-point `u32` workgroup atomics at 2⁻¹⁶ per unit of light (a 64 × 64 tile of light up to about 1.02 stays
below 2³²), writes one partial sum per overlapped cell into a buffer, and a second, tiny pass adds the partial sums
per cell (7.5). The error of an average is at most 2⁻¹⁶. Each pixel belongs to exactly one cell, the cell
`floor(x · 48 / width)`, `floor(y · 24 / height)`, so a crop that is not a multiple of 48 × 24 needs no area weights.
The in-convert sums are used when every cell is at least 16 pixels in each direction (crops of at least 768 × 384), so
a tile overlaps at most 5 × 5 cells; for smaller crops the sum pass reads the intermediate itself, one invocation per
cell, which is cheap at that size, and a cell with no pixel of its own (crops below 48 × 24) takes the pixel at its
centre. Counting runs on a new frame and on the first draw after any reset of the tracker (a discontinuity, a stream change,
dynamic peak switched on), so a paused picture also converges; other repeated draws of the same frame convert without
counting. While a counted readback has not yet been applied, `Renderer::wants_redraw()` returns `true`, and the caller
draws once more when it lands, so a paused picture shows the tracked curve without waiting for the next frame.
Every pixel is counted **[Call]**; counting a subsampled grid saves only workgroup atomics.

**Hardware import.** The Linux import path records its own Vulkan acquire and release barriers for the decoded
images (`interop/linux_shim.rs:818`, `1058`, `1105`, checked 2026-12-19) with the fragment stage, and the semi-planar
bind-group layout is visible to the fragment stage only (`renderer.rs:686`, `699`). With a compute convert both move
to the compute stage (`COMPUTE_SHADER`, `ShaderStages::COMPUTE`), in the module allowed to hold `unsafe` code; without
that the convert would read a decoded image with no dependency on the decoder's write. The hardware tests run under the
Vulkan synchronisation validation layer.

**Fallback (option 1, not built).** This was the plan if the first measurement had shown the compute convert slower
than a fragment convert plus a separate pass; the measurement kept 1b on 2026-12-19. The convert shaders would have
stayed fragment shaders, write the signal into the intermediate's alpha (unused today:
the scale and output shaders read only `.rgb`, every pipeline has `blend: None`, and the output writes alpha 1; a
16-bit float keeps 11 significant bits, at least two values per bin in the upper half of the signal; checked
2026-12-19), and one compute pass reads the intermediate once per new frame and does both jobs with the same tiling.
The histogram, readback and tracker below would have been the same.

**Readback.** The 4 KiB histogram is copied into the next free buffer of a ring of three mappable buffers **[Call]**,
created once with the renderer, and mapped with `CommandEncoder::map_buffer_on_submit`
(`wgpu-30.0.2/src/api/command_buffer_actions.rs:103`, checked 2026-12-19). The mapping is requested when the encoder
is submitted (`queue.rs:280-291`), so it works the same for `draw` (the caller's encoder) and `draw_gpu` (which
submits itself), and the callback runs on whichever thread next polls or submits. At the start of each draw the
renderer polls the device without waiting (`Device::poll` with `PollType::Poll`, which checks once and returns), takes
every buffer whose callback has fired, oldest first, hands its counts to the tracker and unmaps it. If all three
buffers are in flight, the frame is not counted; the renderer never waits and never allocates. (The callback closure
is boxed by wgpu; that allocation is inside wgpu, not Koma's code.) The closure holds a guard whose `Drop` returns its
slot, so an encoder that is dropped without being submitted, or a failed map, frees the slot instead of filling the
ring for good; the slot states (free, in flight, ready) and these transitions are a pure state machine beside the thin
GPU part.

**Tracker (pure Rust, new module `peak`).**
- `FrameStats::from_histogram(counts) -> Option<FrameStats>` gives the frame's peak, the light below which
  99.99 % of the counted pixels lie **[Call]** (so a few specular pixels do not set the curve), and its mean PQ
  signal; an empty histogram gives `None`.
- `PeakTracker` starts from the static peak (`tonemap::source_peak`, 5a). For each frame's stats it compares the mean
  PQ signal with its running mean, with two thresholds **[Call]**: below the lower one the frame belongs to the scene;
  above the upper one it is a cut candidate; in between, the frame is averaged in but cannot start a cut.
- **Cuts and flashes [Call].** A downward cut (a darker scene) is taken at once: the peak jumps to the frame's peak
  and the running mean restarts from the frame's mean. An upward cut is taken only when the next frame's stats confirm
  it; a single bright frame (lightning, a muzzle flash) moves neither the peak nor the running mean. Without this rule
  the one-frame delay maps the dark frame after a flash with the flash's peak (with a 300 cd/m² scene and a
  2000 cd/m² flash, light at 300 cd/m² in that frame drops from 1.000 to 0.923, at 250 from 0.947 to 0.896), and a
  strobe flickers in anti-phase. The price is one more clipped frame at a real upward cut, and strobes clip their
  highlights instead of flickering.
- **Within a scene** the peak eases toward each frame's peak with an exponential average, faster when it rises (about
  0.2 s) than when it falls (about 1 s) **[Call]**, so a highlight that appears clips briefly and the picture brightens
  only slowly after one leaves. The periods are in seconds of media time: the caller passes the media time elapsed since the previous
  shown picture (7.7), so the behaviour is the same at 24 and 120 frames per second and when a frame is not counted.
- The tracked peak is clamped to `SDR_PEAK_NITS` below (where `Curve::new` stops compressing, and the curve stays
  continuous there) and to 10 000 cd/m² above. It is not capped by the static peak, so a stream whose `MaxCLL` is too
  low still gets its highlights back. Light above the tracked peak keeps rising through the shoulder past 1.0 (at twice
  a 1000 cd/m² peak, 1.0135) and is then soft-clipped toward luminance (5.3), so hue is kept.
- **Resets.** The tracker returns to the static peak, and every readback still in flight is dropped through a
  generation number, when the stream changes (transfer, static HDR metadata or frame size differ from the last
  frame's), when the caller marks a discontinuity (a seek or a track change: the player's epoch moved, 7.7), and when
  dynamic peak is switched back on. A seek to a scene of similar brightness is therefore not eased from the old peak.
- Until the first readback after a reset arrives, the curve uses the static peak, which is usually at or above the
  real peak, so the first frames are at most slightly dim, never clipped by the tracker.

**Applying the curve.** Each draw builds `Curve::new(tracker.peak())` (or the static peak when dynamic peak is off) in
Rust and writes its uniform values through the draw's own encoder (7.7), for planar, semi-planar, staged and hardware
frames alike, so a staged frame's uniforms packed on the video thread with the static peak are corrected at draw time.
For that, a staged slot also carries the frame's transfer and static peak (`SlotMeta`). The shaders do not change.

All thresholds, the percentile, the periods and the confirmation rule are named constants in `peak`, tuned with the
owner's check (7.8) and recorded in 9.

### 7.5 Ambient light
**Copy.** When the glow is on, the convert pass of 7.4 sums the tone-mapped linear picture (the visible crop at
source size) into 48 × 24 cells, and a second, tiny pass adds the partial sums and divides them into a 48 × 24 `Rgba16Float` texture, each
texel the exact average of the pixels that belong to it (7.4), so it does not shimmer as the picture moves **[Call]**. The whole
frame is squeezed into 48 × 24, as the mock-up's `drawImage` does. The copy is remade whenever it is out of date: on
a new frame, and on the first draw after the glow is switched on, so a paused picture gets its glow at once.

**Glow.** The scale pass fills the bars with the copy, enlarged with a cubic B-spline (smooth, no ringing, so no
banding before the dithered output) **[Call]**, at the caller's level; the picture covers the rest. When the glow is
off the bars stay black as in 5a. Both scalers draw the bars in one place (bilinear's single pass, bicubic's vertical
pass; checked 2026-12-19), so the glow is drawn there. The mock-up draws the canvas at the level's opacity over black
in sRGB-encoded values, so the glow's linear light is `decode(level · encode(c))`, with `c` the enlarged copy and
`encode`, `decode` the sRGB curves; this matches the mock-up's blend, while the averaging and enlarging happen in
linear light (the browser filters encoded values), a small difference Koma accepts because averaging light is correct.
A pure function `ambient::glow(level, rgb)` is the reference.

**Level.** The caller gives the level as a number from 0 (off) to 1; `koma-render` clamps it to that range and treats
NaN as 0. The mock-up's levels (Off 0, Subtle 0.3, Balanced 0.5, Vivid 0.75, Max 1) become theme tokens
(`ambient-subtle`, `ambient-balanced`, `ambient-vivid`, `ambient-max`) in [theme tokens](../../design/theme-tokens.md), in
the same change as this design; `koma-render` holds no level values.

### 7.6 Glass backdrop
**What.** When the caller asks for it, after the scale pass the renderer reduces the target-size linear picture (with
its bars and glow, before the output pass) to a quarter of the target's width and height, rounded up
(`glass_size(target)`, a pure function the caller uses to size its texture), by 4 × 4 box averages, blurs it with two
separable Gaussian passes through one more quarter-size texture, and encodes it to 8-bit sRGB with the output pass's
dither into the caller's `Rgba8Unorm` texture of that size (ADR-0025 rule 2: the caller owns the texture). The texture
is an SDR image for the interface, not a second video output, so ADR-0025 rule 1 (one output pass for the video) still
holds. Dither matters here: Slint enlarges the backdrop four times, which would show banding in dark gradients. With
no frame to draw, the glass texture is cleared to opaque black, as the picture is.

**Blur.** The caller gives the standard deviation in physical pixels of the target (the token's 24 logical pixels times
the window's scale factor, which is how Slint 1.19.1's Skia renderer turns `backdrop-blur` into a Gaussian standard
deviation: `i-slint-renderer-skia-1.19.1/itemrenderer.rs:949-955`, checked 2026-12-19); the renderer divides it by 4
for the quarter-size texture. The kernel is a pure function `blur::kernel(sigma) -> Kernel` of normalised weights out to
3 σ, folded into pairs of taps that the bilinear sampler reads in one fetch, with a fixed maximum length so the
uniform buffer is created once. The maximum is sized for scale factor 4 (quarter-size sigma 24, 72 taps per side,
37 weight and offset entries, 73 fetches per pass) so glass over video is never blurred less than Skia's glass over the interface; a larger
sigma is clamped and the clamp is tested. Edges clamp to the edge texel, as Slint leaves Skia's `backdrop_tile_mode` at its default,
believed to be clamp. The V-88 spike confirmed on Linux Vulkan for both GPUs that the white half stays 255 up to the window edge
(2026-12-20, [ADR-0051](../../adr/0051-slint-backdrop-blur-in-encoded-srgb.md); `skia-safe-0.157.0/src/core/canvas.rs:121-128`), which matters only at
the window's edges since the backdrop covers the whole window. Windows (DX12) and macOS (Metal) remain **[Verify]** ([V-94](../../verify-register.md)).

**Colour space.** Glass over the interface is Slint's `backdrop-blur`, drawn by Skia. For an 8-bit `UNORM` surface
Slint gives Skia `ColorSpace::new_srgb()`, so "Skia keeps working in gamma encoded sRGB and no conversion happens at
all" (`i-slint-renderer-skia-1.19.1/lib.rs:100-110`, `wgpu_30_surface.rs:26-32`), and Skia applies a backdrop filter in
the layer's colour space unless the save-layer record names another, which Slint does not (`itemrenderer.rs:960-963`;
`skia-safe-0.157.0/src/core/canvas.rs:129-135`; checked 2026-12-19). Glass over video must look the same, so the
backdrop is blurred in sRGB-encoded values too: the reduction to a quarter is done in linear light (it is an average of
light), the result is encoded, blurred, and dithered to 8 bits. Slint picks `Rgba8Unorm` or `Bgra8Unorm` and only
falls back to the surface's first format otherwise (`wgpu_30_surface.rs:104-113`). The V-88 spike confirmed on Linux
Vulkan for both GPUs that Skia blurs in sRGB-encoded values on `UNORM` targets (within 1 code of the encoded reference,
73 codes from the linear one) and clamps at the window edges (2026-12-20,
[ADR-0051](../../adr/0051-slint-backdrop-blur-in-encoded-srgb.md)); Windows (DX12) and macOS (Metal) stay open
**[Verify]** ([V-94](../../verify-register.md)).

**When.** Only when asked, so no glass costs nothing. It is computed on every draw that asks for it, since the picture
under it may change with a resize or a new frame.

### 7.7 API, `koma-viewer` and measurements
**Uniforms written per draw.** The curve (7.4), the ambient level and the glass kernel change while a frame stays on
screen, and `draw` has no queue. Each draw therefore writes the uniforms that changed through its own encoder with
`wgpu::util::StagingBelt` (`write_buffer`, then `finish_and_recall_on_submit`;
`wgpu-30.0.2/src/util/belt.rs:136,295`, checked 2026-12-19), whose chunks are reused in steady state; the output
and scale uniform buffers become `UNIFORM | COPY_DST` instead of mapped-at-creation buffers (the convert buffer already
is). The uniforms are written after validation; chunks return only when the encoder is submitted, so a dropped encoder
costs one chunk allocation. A switch in `koma-viewer` thus
shows on the next draw, also on a paused picture.

**`koma-render` API.** `Output` gains:
- `ambient: f32` (0 is off, clamped to 0 to 1);
- `glass: Option<Glass<'_>>` with `Glass { target: &wgpu::Texture, sigma_px: f32 }`;
- `dynamic_peak: bool`, a development switch so the owner can compare dynamic and static peak (7.8); the player of
  step 11 always passes `true`, and the UI gets no setting (7.2) **[Call]**;
- `frame: FrameTiming { new: bool, discontinuity: bool, elapsed: Duration }`: whether this draw shows a new frame
  (from `Picture::fresh`, so `draw_gpu` does not have to guess from a reused surface), whether the player's epoch moved
  since the last frame, and the media time elapsed since the previous shown picture (7.4); both are new
  `Picture` fields in `koma-player`.

`Renderer::wants_redraw() -> bool` (above) tells the caller to draw once more. `Output` loses its `Eq` derive (it holds an `f32`). `Renderer::draw`, `draw_timed`, `draw_gpu` and `draw_gpu_timed`
keep their signatures. A glass texture of the wrong size, format or usage returns a new `RenderError::GlassTarget`,
checked before anything is recorded, so nothing is drawn or submitted, as `draw` already does for a wrong target
**[Call]**: an `Err` means nothing was submitted, and `koma-viewer` retires a hardware frame only after a successful
`draw_gpu` (`window.rs:536-537`). The caller recreates the picture and glass textures together on a
resize. `TIMESTAMP_COUNT` grows by the sum pass of the ambient copy and the glass
passes; skipped passes still write their timestamps, so
`draw_timed`'s result stays meaningful. The exact shapes are the builder's (7.10).

**`koma-viewer`.** `A` cycles the ambient level (Off, Subtle, Balanced, Vivid, Max), starting at Off so the colour
check sees the plain picture **[Call]**; `D` switches dynamic peak off and on, shown in the window title; `G` shows or
hides a test panel, an `Image` of the glass texture over the right third of the window, placed with percentages over
the part of the picture it blurs (within two physical pixels, since `source-clip` counts whole quarter-size texels,
invisible under the blur), without tint, hairline or shades. The full glass look comes with `koma-ui`. The ambient
levels and the 24-pixel blur are theme tokens, and `crates/koma-ui/ui/theme/` does not exist before step 7; until it
does, the viewer keeps a copy of the four levels and the blur in Rust, each with a comment naming its token, as an
exception to AGENTS.md §1.7 that the owner approved on 2026-12-19 and that ends when the viewer reads the tokens
from `koma-ui` or is retired ([ADR-0046](../../adr/0046-development-viewer-crate.md)). `--measure` reports the new passes.

**Media.** The only 4K sample is SDR (the Jellyfish clip, [sample media](../../testing/sample-media.md)), and the HDR
clips are short and have no cuts. So:
- budgets are measured with the synthetic 4K PQ frame of `cargo run -p koma-render --example measure`, extended to the
  new passes (a uniform frame is the worst case for the histogram's atomics);
- `generate.sh` (`crates/koma-ffmpeg/tests/media/`) gains a short HDR10 clip with dark-to-bright and bright-to-dark
  cuts, a highlight that enters slowly, and single-frame flashes, for the tests and the owner's check;
- the owner may also judge with their own HDR films; their names stay out of the repository (AGENTS.md §1.10).

**Budgets.** On the AMD 780M, counting inside the convert pass adds no reading, only workgroup atomics (estimated 0.1
to 0.2 ms; option 1's separate pass would read about 66 MB), and the glass reduction reads about 33 MB (2560 × 1600
`Rgba16Float`). The rates measured there in 5a (output pass 0.29 ms for about 49 MB,
[performance](../../testing/performance.md)) suggest roughly 0.3 to 0.6 ms for the glass backdrop. These are estimates,
not measurements. The 780M already draws 4K bicubic at about 5.9 ms at p99 against
the 3 ms budget. The plan's first GPU task measured the compute convert against 5a's fragment convert on both GPUs
on 2026-12-19 (7.3, [performance](../../testing/performance.md#compute-convert-with-histogram-counting-step-5c-2026-12-19)): 1b is kept, every draw uses the compute convert, and the 5c budgets in 9 are set from
that measurement **[Call]**; the new passes are measured against them when they land; the UI thread stays within 2 ms at p99 (polling never waits). If the exact box average is too
slow, quality comes first: a cheaper reduction is chosen only if it shows no shimmer, and the outcome is recorded in 9.

### 7.8 Testing (5c)
- **Pure unit and mutation tests:** `peak` (percentile on synthetic histograms, empty and one-bin histograms, both
  thresholds on both sides, the confirmed upward cut and the immediate downward cut, a single-frame flash and a
  strobe, the running-mean restart, rise and fall periods in seconds at 24 and 120 frames per second, clamps at the SDR
  peak and 10 000 cd/m², each reset with its generation, the static peak until the first stats); the readback ring
  (oldest first, full ring skips, the guard frees a dropped or failed slot); `blur` (weights sum to 1, symmetry, folded
  taps equal the unfolded kernel, the sigma clamp at scale factor 4); `ambient` (`glow` at each level against the
  mock-up's encoded blend, clamping and NaN); `glass_size`.
- **GPU reference tests** on the first primary adapter, as in 5a and 5b. Each test waits for the GPU after every
  submit (`PollType::Wait`), so the readback delay is exactly one frame. The histogram of PQ ramps and impulses whose
  codes lie at least 10⁻⁴ from a bin edge (well above the `f32` error of the matrix; 2⁻¹¹, one 16-bit float step, would
  have applied to option 1's fallback) matches the `f64` count exactly, for planar and
  semi-planar frames; a sequence of dark, bright and flash frames through `draw` ends at the curve the `peak`
  reference gives; no histogram for SDR, HLG or with dynamic peak off, and none on a repeated draw; the 48 × 24 copy
  against the `f64` box average, also when the glow is switched on while paused; a paused frame converging after dynamic
  peak is switched on, with `wants_redraw()` true until the readback lands; the glow in the bars against
  `ambient::glow` of the B-spline-enlarged reference, and black bars at level 0; the glass texture against an `f64`
  reference (box reduction, encoding, Gaussian, dither tolerance, plus the 8-bit sub-texel precision of bilinear
  sampling on lavapipe, D3D12 and Apple GPUs for the folded taps), including odd target sizes and the black clear with
  no frame; `GlassTarget` for each wrong size, format and usage, with nothing submitted; output with glow off and no
  glass unchanged from 5a.
- **Owner's check (after 5c, on both displays):** the 5.7 visual check with dynamic peak on (`REFERENCE_WHITE`,
  `KNEE`), dynamic against static peak with `D`, the generated clip's cuts, slow highlight and flashes, and their own HDR
  films; the glow at each level against the mock-up; the glass test panel's blur against the mock-up's.

### 7.9 Order of work and pull requests
About five pull requests are expected, each well under the macOS mutation budget (at #61's rate of 13 to 16 s per
mutant, under about 70 mutants; [progress](../../progress.md#now)); the plan sets the exact split:
1. the `peak` tracker and the readback ring's state machine (pure Rust);
2. the compute convert with the histogram counted inside it (the first measurement kept it over option 1's fallback),
   the readback ring's GPU part, per-draw uniforms through `StagingBelt`, the `Output` timing fields and the
   `koma-player` epoch flag, and the first measurement of the new passes;
3. ambient light: the partial sums in the convert pass, the copy, the glow and `ambient`;
4. the glass backdrop: `blur`, `glass_size`, the reduction, the Gaussian passes and `GlassTarget`;
5. `koma-viewer`: the keys, the test panel, `--measure`, the generated HDR clip, the budgets and docs; then the
   owner's check.

### 7.10 Left to the builder (5c)
Module and file names; the exact uniform and storage layouts; the workgroup and tile sizes within 7.4's bounds;
whether the glass reduction is one pass or two; how the readback ring's pure state and its GPU buffers are split; the
exact `Output`, `Glass` and `FrameTiming` shapes, as long as the renderer keeps no Slint calls and the caller owns
every target.

## 8. Left to the builder (5a)
Module and file names; the exact uniform layouts; the bicubic kernel's implementation detail as long as it is
Catmull-Rom; whether chroma upsampling happens in the convert pass or a separate one, if measurements favour it; the
staging ring's shape if 5.5 needs it; how the probe job of 5.7 is written.

## 9. Open items
- **[Call]** the default GPU (5.6), the window without a colour (5.6), uniform-driven shaders (5.3), the tone-map
  reference white and knee (5.3), the gamut soft clip, the GPU-test tolerance, the GPU budget; each can change after measurement, with the
  change recorded here.
- **[Call]** 5c (section 7): the compute convert (1b) for every draw, chosen by measurement on 2026-12-19 (7.3 and
  the next item); the fixed-point ambient sums and the 768 × 384 threshold (7.4); the histogram's bins,
  grid and tile size, the readback ring's size, the percentile, both
  cut thresholds, the confirmed upward cut, the rise and fall periods (7.4); the exact box average, the B-spline glow
  and the mock-up's encoded blend (7.5); the comparison switch, refusing the whole draw on a wrong glass texture, the
  viewer's ambient level at start, and the 5c GPU budgets set by the first measurement (7.7). Each is tuned with the
  owner's check (7.8) and the change recorded here.
- **[Call]** compute convert for every draw (controller decision 2026-12-19, for the owner's review after 5c). The
  first measurement ([performance](../../testing/performance.md#compute-convert-with-histogram-counting-step-5c-2026-12-19))
  kept 1b: with counting, convert + scale at p99 differs from 5a's by −0.097 / −0.370 ms on the AMD 780M and +0.040 /
  +0.032 ms on the RTX 4060 (Bicubic / Bilinear), within the plan's 0.25 ms. The AMD figures are within its run-to-run
  noise of about ±0.5 ms (5a's PQ convert, the same work under both scalers, measures 1.952 against 2.870 ms p50); at
  p50 counting adds +0.27 ms (AMD Bicubic), −0.75 ms (AMD Bilinear) and +0.04 / +0.03 ms (RTX 4060), and nothing
  counted +0.30 ms (AMD Bicubic). 1b stays, as option 1's extra pass is estimated at 0.4 to 0.9 ms (7.3). With nothing counted the compute convert is
  0.25 to 0.77 ms faster at p99 than 5a's fragment convert + scale on the 780M but 0.009 to 0.060 ms slower on the
  RTX 4060. The plan's rule ("slower on either GPU") would keep the fragment convert for draws that count nothing; it
  is not kept, because 7.3's intent is that the features cost nothing when off, the 780M (the GPU over its 3 ms budget)
  gains, and at most 0.06 ms on the 4060, near run-to-run noise and far inside its budget, does not justify a second
  pipeline.
- **[Call]** 5c GPU budgets (4K synthetic frame into 2560 × 1600, p99, set from the first measurement on 2026-12-19):
  counting the histogram adds at most 0.25 ms to convert + scale over 5a's on each GPU (measured at most +0.04 ms at p99, within the AMD 780M's run-to-run noise of about ±0.5 ms); the
  ambient sums and their sum pass add at most 0.25 ms more with the glow on, and the glow in the scale pass at most
  0.1 ms; the glass backdrop (reduction, two blur passes, encode) costs at most 0.6 ms on the AMD 780M and 0.3 ms on
  the RTX 4060 (7.7 estimates 0.3 to 0.6 ms on the 780M); with the glow, glass and dynamic peak off a draw is no slower
  than the measured compute convert (780M 4K Bicubic GPU sum 4.743 ms PQ, 3.913 ms SDR). The 3 ms whole-draw budget
  stays; the 780M still misses it on 4K (4.898 ms with counting), as in 5a. The UI thread stays within 2 ms.
  *Outcome (2026-12-20, [performance](../../testing/performance.md#step-5c-passes-ambient-light-glass-and-the-viewer-2026-12-20)):*
  the glass backdrop is within budget on both GPUs (AMD 780M 0.490 to 0.576 ms, RTX 4060 0.239 to 0.246 ms); the
  ambient glow is within budget on the AMD 780M synthetic frame after the per-lane ambient sums (convert + scale p99
  rise 0.23 to 0.25 ms, was 1.10 to 1.43 ms); on the AMD 780M with real VA-API frames it raises convert p50 by
  0.69 ms and convert p99 by 0.39 to 0.87 ms across three runs (over budget); and on the RTX 4060 it misses the
  0.25 + 0.1 ms per-feature budget at p99 too (convert + scale p99 rises about 0.7 ms; convert p99 about 1.2 ms in most
  runs against 0.52 ms off), even though the whole draw stays at 1.8 ms p99 within 3 ms (the cause is not known, a
  clock or power-state effect is suspected, then open as V-93; the before/after A/B of the per-lane change only shows that
  change did not cause it). With glow, glass and dynamic peak off a draw on the final shader is no slower than the
  measured compute convert within the 780M's run-to-run noise: GPU sum p99 is 4.525 ms PQ (budget no slower than
  4.743 ms) and 4.083 ms SDR against 3.913 ms (+0.17 ms, within noise); the RTX PQ peak-off GPU sum p99 of 1.449 ms
  was one run's scale spike. The UI thread stays within 2 ms. The per-feature glow costs on both GPUs and the
  ambient-sum cost with real frames on the AMD 780M are owner items (7.7: keep the exact box average or accept a
  cheaper reduction only if it shows no shimmer).
- *Outcome (2026-12-20, glow cost follow-up, [performance](../../testing/performance.md#glow-cost-follow-up-2026-12-20),
  decided by Claude under the owner's delegation of 2026-12-20):* the exact box average is kept. Quarter sampling was
  rejected: measured error up to 6 codes on 4K footage with up to 4 codes of frame-to-frame change (about 2 to 3 codes
  after the Balanced level 0.5), 23 codes on SD footage and up to about 105 codes on synthetic 320 × 240 test clips,
  visible as flicker in the bars, so the "not noticeable" condition fails; it would have cut the real-frame glow-on GPU
  sum p50 cost to about +0.06 ms. The per-row/column ambient cell hoist is kept: with real 4K VA-API frames on the AMD
  780M at p50 the glow cost falls from +0.52 to +0.43 ms in table C (convert 2.548 → 2.464 ms) and a later session
  (table D) gives +0.63 ms (hoist off 1.833, hoist balanced 2.461), so the cost is quoted as +0.43 to +0.63 ms p50;
  glow off is unchanged (convert p50 2.029 → 2.030 ms). That is over the 0.25 ms per-feature budget and is accepted
  because the only cheap reduction, quarter sampling, flickers; its cause is not known. GPU sum p99 with glow is
  7.47 ms, above the 6.06 ms period of the 165 Hz AMD panel (a redraw at every refresh can miss there) and far inside
  the 33.4 ms period of the 29.97 fps video. V-92 stays open: in the A2 session the cost reproduces on the synthetic
  P010 SDR frame (+0.83 ms convert p50) but not on NV12 SDR (section B) or on P010 PQ in the A2 session, and the `semi-pq` baseline moved between
  sessions (convert p50 1.182 ms in table B, 2.328 ms in A2), so the P010 PQ no-rise result is qualified as in the A2
  session; RADV shader statistics rule out register pressure (32 VGPRs, no spills), and the cause is not known. The
  RTX 4060 is within the 0.25 + 0.1 ms per-feature budget in 28 runs with clocks logged (P0, 2010 MHz; with glow, glass
  and dynamic peak on, convert p99 +0.11 ms, convert + scale p99 about +0.18 ms); V-93 was not reproduced and is
  closed, the cause of the earlier runs unknown. FXC stays the DX12 shader compiler: DXC saved about 27 s of 107–111 s
  on Windows CI, and CI is inside the 900 s budget; it is revisited when a Windows shard nears 900 s or when
  first-frame shader compilation is measured on the owner's Windows PC.
- V-89 is closed (2026-12-19): the scale pass is no slower after the compute write on either GPU (7.3,
  [verify register](../../verify-register.md)).
- V-88 is closed for Linux (2026-12-20): reading Slint's source (2026-12-19) shows Slint picks a `UNORM` surface on
  Linux (`wgpu_30_surface.rs:104-113`); on Linux Vulkan for both GPUs the spike measured that Skia blurs in
  sRGB-encoded values on `Rgba8Unorm` and `Bgra8Unorm` within 1 code of the encoded reference (73 codes from linear)
  and clamps the backdrop at the window edge ([ADR-0051](../../adr/0051-slint-backdrop-blur-in-encoded-srgb.md)).
  Windows (DX12) and macOS (Metal) were not run and remain **[Verify]** ([V-94](../../verify-register.md)).
