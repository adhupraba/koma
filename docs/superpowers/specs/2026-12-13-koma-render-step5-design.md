# Phase 1 step 5: `koma-render` and hardware decoding — design

- **Date:** 2026-12-13 (amended 2026-12-15: section 6, step 5b Linux zero-copy hardware decoding, designed in full)
- **Status:** approved; owner decisions of 2026-12-13: option A (section 2), the window in a development program (5.6),
  HDR as bright as SDR (5.3); owner direction of 2026-12-15: implement the highest-performance, zero-late-refactoring
  step 5b architecture now ([ADR-0049](../../adr/0049-unforgeable-hardware-tokens-in-core.md))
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
| **5c** | Dynamic peak detection, HDR10+, Dolby Vision, the advanced scalers, ambient light and the blurred frame for glass. | Refinements on a pipeline that already works end to end. |

Approaches considered: **B** (hardware decoding first) gives fast 4K seeks sooner, but decoded frames would have no
correct way to the screen until the render core exists; **C** (render core without a window until step 11) is less
code now, but the owner could not see the picture for many steps, and the composition with Slint (shared device,
texture import, rendering notifier) would stay unproven until integration. This document designs 5a in full and
outlines 5b and 5c; each of those gets its own design section update before its plan.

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

**Non-goals (5a)**: hardware decoding (5b); dynamic peak detection, HDR10+, Dolby Vision, EWA-Lanczos and FSR,
ambient light, glass blur (5c); subtitles (step 6); any interface beyond the bare window (steps 7 and 11); HDR output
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
checked 2026-12-15; Wayland PRIME composites across displays); dynamic peak / HDR10+ / Dolby Vision / glass blur (5c).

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

## 7. Outline of 5c
Dynamic peak from a compute histogram of each frame (BT.2390 with a per-scene peak); HDR10+ dynamic metadata; Dolby
Vision profiles 5 and 8 (RPU parsed by `dolby_vision`, reshaping in Koma's shaders); EWA-Lanczos and FSR 1 for
"Advanced Upscaling"; the 48 × 24 ambient-light copy; the quarter-size blurred frame for glass over video (ADR-0025).

## 8. Left to the builder (5a)
Module and file names; the exact uniform layouts; the bicubic kernel's implementation detail as long as it is
Catmull-Rom; whether chroma upsampling happens in the convert pass or a separate one, if measurements favour it; the
staging ring's shape if 5.5 needs it; how the probe job of 5.7 is written.

## 9. Open items
- **[Call]** the default GPU (5.6), the window without a colour (5.6), uniform-driven shaders (5.3), the tone-map
  reference white and knee (5.3), the gamut soft clip, the GPU-test tolerance, the GPU budget; each can change after measurement, with the
  change recorded here.
