# ADR-0025: Video and UI composition

- **Status:** Proposed — accepted only if spike S7 passes
- **Date:** 2026-12-01
- **Proposed by:** Claude, from the owner's decision of 2026-12-01 · **Approval:** project owner (pending)
- **Related:** [ADR-0003](0003-slint-ui-with-skia-wgpu.md), [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md), [ADR-0024](0024-marquee-visual-design.md), [ADR-0031](0031-concurrency-and-lifecycle.md)

## Context
The design doc assumed that Slint owns the window surface, that video is drawn as an underlay from Slint's
rendering notifier, that Slint can present HDR, and that glass panels blur the video with `backdrop-blur`. The
published Slint 1.19.1 sources (checked 2026-12-01; paths are inside the crates) show that these cannot all hold:

- The Skia renderer's wgpu window surface picks only `Rgba8Unorm` or `Bgra8Unorm` and always uses
  `PresentMode::AutoVsync` (`i-slint-renderer-skia-1.19.1/wgpu_30_surface.rs:105-125`). Slint cannot present HDR.
- The rendering notifier receives the wgpu instance, device and queue but never the frame texture
  (`i-slint-core-1.19.1/api.rs:306-313`; `wgpu_30_surface.rs:413-519`), so nothing can be drawn underneath Skia's
  output. A video can only enter the Slint scene as an `Image` made from a wgpu texture, which must be
  `Rgba8Unorm`/`Rgba8UnormSrgb` (`i-slint-core-1.19.1/graphics/wgpu_30.rs:120-139`): 8-bit, SDR only.
- Registering a rendering notifier turns off partial rendering (`i-slint-renderer-skia-1.19.1/lib.rs:1017-1020`),
  and the wgpu surface repaints fully anyway (buffer age 0, `wgpu_30_surface.rs:487`). With video inside the
  scene, every video frame repaints the whole interface on the UI thread.
- `backdrop-blur` reads back Slint's own render target only, so it cannot see pixels that another surface draws.
- Slint supports transparent windows: when the window background is transparent, the wgpu surface asks for a
  `PreMultiplied` or `PostMultiplied` alpha mode (`wgpu_30_surface.rs:57-65, 117-119`). On D3D12 the alpha mode
  cannot change after the swap chain exists (`wgpu_30_surface.rs:603-606`), so the window must be transparent
  from creation.
- wgpu 30 itself offers HDR surface colour spaces (`SurfaceColorSpace`: `Bt2100Pq`, `Bt2100Hlg`,
  `ExtendedSrgbLinear` and others, `wgpu-types-30.0.2/src/surface.rs:242-430`) and a D3D12 swap chain built on a
  DirectComposition visual (`Dx12SwapchainKind::DxgiFromVisual`, `wgpu-types-30.0.2/src/backend.rs:675-691`).
  Which backends implement which colour spaces is **[Verify]** in S7.

**Owner decision (2026-12-01):** keep Rust and Slint; HDR video uses two layers (Koma's own video layer under a
transparent Slint window that draws the controls); glass over video is "fake glass".

## Decision
- **Two layers in one window.** The **video layer** (bottom) is a surface that `koma-render` creates, renders
  and presents with wgpu: video, player subtitles and ambient light. The **UI layer** (top) is Slint's window,
  created transparent; the player page leaves the video area transparent, library pages stay opaque `house`.
  The UI layer receives all input; the video layer takes none.
- **Per operating system** (native layer creation lives in `koma-platform`'s `video_layer` module, which is
  allowed `unsafe` by [ADR-0019](0019-workspace-and-crate-boundaries.md); `koma-render` creates the wgpu surface on it):

  | OS | Video layer | HDR output |
  |---|---|---|
  | Linux, Wayland | `wl_subsurface` of the window's surface, placed below it, empty input region | colour management protocol where the compositor offers it **[Verify]** |
  | Windows 11 | DirectComposition visual below the UI's visual in the same window | scRGB (FP16) or HDR10 swap chain when Windows HDR is on **[Verify]** |
  | macOS | `CAMetalLayer` below Slint's layer in the window's layer tree | EDR with a 16-bit float, extended-range layer **[Verify]** |
  | Linux X11, or any OS where S7 fails | single-layer fallback (below) | none (tone-mapped SDR) |

- **Independent presentation.** The video layer is presented on its own cadence; the UI layer repaints only
  when the interface changes. Layer geometry changes (player slide-in, window resize, letterbox, picture in
  picture) are applied atomically with the UI frame (Wayland synchronised subsurface commit, DirectComposition
  commit, Core Animation transaction) **[Verify]** in S7.
- **Frame scheduling.** In two-layer mode the frame scheduler runs on the video presenter and is paced by the
  video layer's own vsync, not by Slint's render callback. A dedicated presenter thread is preferred so UI-thread
  work cannot delay video **[Call]**; whether every OS allows presenting from it is **[Verify]** in S7.
- **HDR path.** When the display is in HDR mode, the video layer uses an HDR colour space and `koma-render` outputs
  PQ/HLG or extended-range values; otherwise it tone-maps to SDR. The UI layer stays 8-bit sRGB, and the OS
  compositor places it at the user's SDR reference white, so Koma does not composite SDR UI into HDR itself
  **[Verify]** per OS in S7/S3.
- **Fake glass over video.** `koma-render` produces a blurred 48 × 24 copy of the current frame (the same source as
  ambient light) and hands it to Slint as a CPU `SharedPixelBuffer` image. Every glass element over the video
  (player chips, menus, sheets, chapters panel, Up next, stats, tooltips, toasts) draws that image stretched to
  the video rectangle and clipped to its own shape, then the material tint and hairline of
  [theme tokens §3](../design/theme-tokens.md#3-materials-shades-and-scrims). Glass over the interface (scrolled
  top bar, menus and sheets on library pages) keeps Slint's real `backdrop-blur`. How often the copy is refreshed
  while glass is visible is measured in S7.
- **Single-layer 8-bit fallback.** Used on X11, where S7 fails, and in safe mode
  ([ADR-0028](0028-diagnostics-without-telemetry.md)): `koma-render` renders the tone-mapped frame into an `Rgba8`
  texture in Slint's before-rendering notifier and Slint draws it as an `Image`. Real backdrop blur then sees the
  video; every video frame repaints the whole UI (cost measured in S2).
- **One wgpu device.** `koma-app` creates the device and hands it to Slint with
  `WGPUConfiguration::Manual { instance, adapter, device, queue }` (`i-slint-core-1.19.1/graphics/wgpu_30.rs:96-112`),
  so hardware frames and the fallback's texture import share it ([ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md)).
- **Relation to ADR-0024 (Accepted).** The Marquee look is unchanged. Over video, its glass is rendered as fake
  glass. ADR-0024's remark that backdrop blur is Skia-only is out of date: the FemtoVG renderer implements it too
  and only the software renderer lacks it (see [ADR-0003](0003-slint-ui-with-skia-wgpu.md)).

## Spike results
**Linux / Wayland part, 2026-12-01 to 2026-12-02** (GNOME 50.1 on Wayland; NVIDIA RTX 4060 Laptop driving the Odyssey G40B over
HDMI at 239.76 Hz; AMD Phoenix iGPU driving the built-in 2560 × 1600 panel at 165 Hz; Slint 1.19.1 with Skia on
wgpu; video layer = a wgpu `wl_subsurface` below the transparent Slint window; synthetic animated test pattern;
32 s per run, timings from Wayland presentation feedback). Spike code is throwaway and not in the repository
(ADR-0022).

| Question | Result |
|---|---|
| Q1 layering | **Works.** The transparent Slint window shows the subsurface through it, and layer positions matched in every captured frame of the 450 ms slide (0–1 px; captured at 37–74 fps, so not every compositor frame). Needed in production: clip or unmap the video layer when it leaves the window (subsurfaces are not clipped and spilled onto the other monitor; cropping with `wp_viewport` hides it only when sync mode is on during the slide), a size handshake on resize (one stale frame per resize otherwise), no subsurface sync mode with FIFO presentation (mutter kills the connection with a `wp_commit_timer_v1` error on NVIDIA and AMD; Mailbox works), and a 36–89 ms scale-change transition between monitors. Tearing was not measured. |
| Q2 HDR | The video layer can use **HDR10 PQ in `Rgb10a2Unorm`** on this stack and presented it at full rate on NVIDIA and AMD; scRGB was not offered (GNOME lacks `windows_scrgb`). **Real HDR output is unverified** because the monitor's HDR mode was off (mutter tone-mapped the PQ output to SDR). Peak and reference luminance must come from `wp_color_management`; wgpu reports none on Linux. |
| Q3 performance | **Single layer** (video as an 8-bit Slint image) meets the refresh rate: 7 missed animation frames of 2 810 at 240 Hz, 2 of 1 914 at 165 Hz; with real 24 px backdrop blur 1 and 6, at ≈ 0.3 ms extra UI CPU per frame (UI-thread CPU ≈ 1.2–1.6 ms per frame). **Two layers** keep the video layer smooth even with 30 ms UI-thread stalls (9–12 missed of 7 100 at 240 Hz, 4–5 of 4 900 at 165 Hz), **but the Slint layer then misses ≈ 21 % of its animation frames** at both refresh rates when the video presents every vblank with FIFO. Mailbox video with sync during slides reduced this to 2.5 % (240 Hz) and 4.9 % (165 Hz); 24 fps video gave 3.7 %. Diagnostic runs ruled out fake-glass updates and Slint's redraw scheduling; the cause lies in how mutter schedules two surfaces that both commit every frame and was not isolated within the time-box. |
| Q4 fake glass | Compared on still frames (side-by-side crops in the spike results). At the 62 % tint fake glass is close to real blur: softer (one 48 × 24 texel covers ≈ 40 × 45 px of a 1080p frame) and it pulls in bright content from further away, while real blur keeps more structure; no bilinear creases were visible. Fake glass needs a per-frame 48 × 24 GPU read-back (sharing a texture with Slint's device instead is unsafe across threads because Skia uses the raw queue) and makes Slint redraw at video rate while glass is visible. Glass in motion was not compared. **Owner to judge** the comparisons. |

**Outcome (Linux):** the two-layer design is feasible but **does not yet meet the zero-miss gate of ADR-0003**,
because of the Slint-layer misses on GNOME. The single-layer path meets it but cannot output HDR. Open: real HDR
output with the monitor's HDR mode on; the GNOME two-surface scheduling problem (the spike suggests presenting both
layers from one thread in the same vblank, or commit-timing targets for both surfaces); the owner's judgement of
fake glass; Windows (DirectComposition) and macOS (Core Animation) runs.

## Consequences
- HDR output becomes possible without changing Slint, and video pacing no longer depends on UI repaints.
- Three native compositing paths (Wayland, DirectComposition, Core Animation) to build and test, plus the
  single-layer fallback.
- Two presentation clocks must stay aligned during transitions; misalignment is a visible defect.
- Fake glass blurs a 48 × 24 copy of the whole frame, not the exact pixels under each panel; the difference shows
  only at sharp edges behind small panels. The owner judges it against the mock-up in S7.
- X11 is SDR only.

## Alternatives considered
- **Single 8-bit layer everywhere** (video as an imported texture): simplest and real blur works, but no HDR
  output and a full UI repaint per video frame. Kept as the fallback.
- **Koma owns an HDR swap chain and Slint renders off-screen** (`SkiaWGPU30Renderer::render_to_texture` under a
  custom `slint::platform::Platform`): Koma would have to write its own window adapter, input and accessibility
  plumbing (effort unverified). Rejected for now.
- **Add HDR swap-chain formats to Slint upstream:** not something Koma can schedule; may be revisited.
- **Real blur over the video layer:** impossible, because the UI layer cannot read the video layer's pixels.
