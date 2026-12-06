# ADR-0025: Video and UI composition

- **Status:** Accepted for phase 1 (one layer, SDR output), 2026-12-06, with ADR-0003 after spike S2; HDR output is
  decided in phase 2 by a superseding ADR
- **Date:** 2026-12-01; revised 2026-12-03 (HDR output deferred to phase 2); revised 2026-12-06 (glass over playing video, from S2)
- **Proposed by:** Claude, from the owner's decisions of 2026-12-01 and 2026-12-03 · **Approval:** project owner approved the design 2026-12-03; phase 1 accepted by Claude, with the owner's delegation, 2026-12-06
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
  Which backends implement which colour spaces is **[Verify]** in phase 2 (Linux Vulkan: PQ in `Rgb10a2Unorm`, S7).

**Owner decision (2026-12-01):** keep Rust and Slint; HDR video uses two layers (Koma's own video layer under a
transparent Slint window that draws the controls); glass over video is "fake glass". Spike S7 tested this on Linux
(results below): the two layers work, but on GNOME the Slint layer then missed about 21 % of its animation frames,
while the single layer met the refresh rate and cannot output HDR.

**Owner decision (2026-12-03):** start development without HDR output. Phase 1 uses one layer; HDR output and the
composition it needs are decided in phase 2.

## Decision

### Phase 1: one layer, SDR output
- **Video inside the Slint scene.** `koma-render` renders the picture (video, player subtitles and ambient light)
  into an `Rgba8Unorm` texture, and Slint draws it as an `Image` (`slint::Image::try_from(wgpu::Texture)`). HDR
  content is tone-mapped to SDR (design doc §7.4). Every platform, X11 included, uses this composition.
- **Where it runs.** `koma-render` records its work on the UI thread in Slint's before-rendering notifier. Skia
  submits through the backend's raw queue, outside wgpu's tracking (`i-slint-renderer-skia-1.19.1/wgpu_30_surface.rs:455`),
  so no other thread may submit on the graphics queue that wgpu and Skia use. FFmpeg's decoder submits on its own
  video-decode and compute queues of the same device; the graphics family is listed to FFmpeg only to share images and
  is flagged so that FFmpeg never submits there (S1, [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md#spike-results)). While video plays, every video frame repaints the whole
  interface, so the UI-thread budget ([performance](../testing/performance.md)) protects video cadence as well.
- **Glass.** Slint's `backdrop-blur` over the interface. Over playing video, glass shows the video frame blurred once
  per video frame: `koma-render` downsamples the picture to a quarter of its width and height and applies a separable
  Gaussian with the mock-up's blur (standard deviation 24 logical pixels); the glass component draws that image under
  its rounded clip, aligned with the video, with the mock-up's tint, hairline and radius (rule 6). Live
  `backdrop-blur` over playing video re-filters every glass element on every UI frame: in S2 a sheet with live blur
  over the video made the AMD panel miss about 140 of ≈ 740 vsyncs in 4.5 s ([ADR-0003](0003-slint-ui-with-skia-wgpu.md#spike-results)).
  The glass component draws the player shades over the blurred image where they lie in the player, so the backdrop
  keeps the mock-up's look; a visual check against the mock-up is open (V-70 in the [verify register](../verify-register.md)).
- **One wgpu device.** `koma-app` creates the device and hands it to Slint with
  `WGPUConfiguration::Manual { instance, adapter, device, queue }` (`i-slint-core-1.19.1/graphics/wgpu_30.rs:96-112`),
  so hardware frames and the video texture share it ([ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md)).

### Rules that keep HDR output affordable
They apply from the first line of `koma-render`, so phase 2 changes the output and the surface, not the pipeline:
1. The colour pipeline works in linear light (`Rgba16Float` intermediates) and ends in **one output pass** whose
   target is a parameter: 8-bit sRGB in phase 1; PQ, scRGB or extended range later.
2. The video renderer draws into a texture it is given and makes no Slint calls; the Slint import is one consumer
   of its output.
3. Playback timing comes from presentation feedback (the predicted display time of the next frame), not from
   Slint's render callback, so drawing can later move to another thread or surface. The frame scheduler stays pure
   logic.
4. Subtitles and on-screen information drawn by `koma-render` are composited in linear light at an explicit
   SDR-white level before the output pass, never onto an 8-bit picture.
5. Colour metadata travels with every frame ([ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md)).
6. Glass is one Slint component whose backdrop can be switched between live blur and a supplied image.

### Phase 2: HDR output
- Slint presents 8-bit only, so HDR output needs a surface that Koma presents itself. Phase 2 picks one of two
  candidates by spike:
  - **Two layers** (spike S7): `koma-render` presents a video layer below Slint's transparent window; native layer
    creation lives in `koma-platform` (`unsafe` allowed by [ADR-0019](0019-workspace-and-crate-boundaries.md)).
    Open: the GNOME animation misses, clipping and resize alignment (S7 results), whether layer geometry changes
    apply atomically with the UI frame and whether the video layer can be presented from its own thread on each OS
    **[Verify]**, and the Windows and macOS runs.
  - **One Koma-owned HDR swap chain** (spike S8): Koma presents one HDR swap chain and composites Slint's interface,
    rendered off-screen (`SkiaWGPU30Renderer::render_to_texture`), into it. Needs a public renderer hook in
    Slint's winit backend, which 1.19.1 lacks (the renderer trait is private and chosen by a fixed match,
    `i-slint-backend-winit-1.19.1/lib.rs:74-110, 1339-1421`), or a maintained patch of that backend that keeps
    accessibility, IME and window chrome unchanged; plus Koma's own pacing for UI frames.
- HDR output per OS, for either candidate:

  | OS | HDR output |
  |---|---|
  | Linux, Wayland | HDR10 PQ through the colour-management protocol where the compositor offers it **[Verify]** (GNOME 50.1: yes, S7) |
  | Windows 11 | scRGB (FP16) or HDR10 swap chain when Windows HDR is on **[Verify]** |
  | macOS | EDR with a 16-bit float, extended-range layer **[Verify]** |
  | Linux X11 | none: one layer, tone-mapped SDR |

- The SDR interface must appear at the display's SDR reference white over HDR video **[Verify]** per OS.
- Glass over HDR video is decided with the composition (a blurred copy of the frame, or blur by Koma). Glass may
  then look different in SDR and HDR; the owner accepted this on 2026-12-03, to be revisited in phase 2.
- The one-layer composition stays as the fallback on X11 and in safe mode
  ([ADR-0028](0028-diagnostics-without-telemetry.md)).

### Relation to ADR-0024 (Accepted)
The Marquee look is unchanged; in phase 1 glass over video is a real blur of the video frame at the mock-up's blur
level, computed once per video frame. ADR-0024's remark that
backdrop blur is Skia-only is out of date: the FemtoVG renderer implements it too and only the software renderer
lacks it (see [ADR-0003](0003-slint-ui-with-skia-wgpu.md)).

## Spike results
**Phase 1, Linux, spike S2 (2026-12-06):** full results in [ADR-0003](0003-slint-ui-with-skia-wgpu.md#spike-results); the S2 gate was
not met and ADR-0003's [decision](0003-slint-ui-with-skia-wgpu.md#decision) explains why the composition is accepted anyway.
The one-layer composition played 4K HEVC 10-bit with no dropped video frames while the scripted interface scenario ran
at native refresh. After the fixes listed there, 0.17 % (NVIDIA, 240 Hz) and 0.9 % (AMD, 165 Hz) of UI frames missed
their vsync, and 1–5 (NVIDIA) and 13–16 (AMD) of 1 813 video frames per pass were shown late. Glass over playing video
uses the blurred frame (Decision above).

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


**Linux HDR session, 2026-12-02** (the Odyssey in GNOME's HDR mode; same machine, builds and configurations):

| Check | Result |
|---|---|
| HDR signal | The kernel sends HDR10 to the monitor (BT.2020 colorimetry, PQ in the HDR infoframe) with all static metadata zero, on the idle desktop and with the PQ video layer full screen. |
| Compositor data | GNOME 50.1's colour management describes the HDR output as BT.2020 / PQ, 0.005–10 000 cd/m², reference white 142 cd/m²; the monitor's 400 cd/m² peak (EDID) is not exposed, so Koma cannot tone-map to the panel's peak from protocol data on GNOME. |
| Formats | Unchanged from SDR mode: PQ only in `Rgb10a2Unorm`, no scRGB; wgpu reports no HDR display data on Linux. |
| Pacing | Unchanged by HDR mode: two-layer Slint misses ≈ 21 % (FIFO) and ≈ 3 % (Mailbox, sync while sliding); one layer ≤ 1 miss in 30 s at 240 Hz and 165 Hz; UI-thread CPU 1.2–1.5 ms per frame (p50). |
| Switching | Reconfiguring the video swap chain between PQ and SDR at run time cost at most ≈ 2 vblanks (16 switches). |
| Screen capture | GNOME's screencast of an HDR output is a separate 8-bit SDR render, so it cannot verify HDR on the panel. |
| Picture | Unmeasured: the owner's visual check of highlights and of where SDR-level video white sits in PQ (80 or 203 cd/m²) was not done; deferred with HDR output. |

**Outcome (Linux):** the two-layer design is feasible but **does not yet meet the zero-miss gate of ADR-0003**,
because of the Slint-layer misses on GNOME. The single layer meets the refresh rate but cannot output HDR; it is the
phase-1 composition. Open for phase 2: the GNOME two-surface scheduling problem (the spike suggests presenting both
layers from one thread in the same vblank, or commit-timing targets for both surfaces); the owner's judgement of fake
glass and of HDR on the panel; Windows (DirectComposition) and macOS (Core Animation) runs; spike S8.

## Consequences
- Phase 1 has one composition path on every OS and no per-OS layer code; glass looks as in the mock-up; X11 is not a
  special case.
- No HDR output in phase 1: HDR content is tone-mapped to SDR, also on HDR displays.
- Video smoothness depends on the UI thread. In S7 a 30 ms UI stall every 500 ms caused 21 missed frames in 20 s with
  one layer, while the two-layer video layer stayed smooth. The UI-thread budget is therefore a playback budget,
  enforced by the performance gate.
- Every video frame repaints the whole interface; glass over the interface is re-filtered each time, while glass over
  playing video only samples the frame blurred once per video frame (S2).
- If the six rules hold, phase 2 changes stay inside `koma-render`, `koma-platform` and `koma-app`; screens,
  view-models, decoding, audio and subtitles do not change.
- Glass over video may differ between SDR and HDR from phase 2.

## Alternatives considered
- **Two layers from phase 1** (the plan of 2026-12-01): HDR output and video pacing independent of the UI thread,
  but on GNOME the Slint layer missed ≈ 21 % of its animation frames, it needs three native compositing paths, and
  glass over video becomes fake glass. Deferred to phase 2 as a candidate.
- **One Koma-owned HDR swap chain with Slint rendered off-screen:** the best possible picture and real blur over HDR
  video, but it needs Slint's renderer hook or a maintained backend patch, Koma's own UI frame pacing, and
  synchronisation if Slint and the video use separate devices. Deferred to phase 2 as a candidate (S8).
- **Add HDR swap-chain formats to Slint upstream:** not something Koma can schedule; may be revisited.
- **Fake glass everywhere from phase 1,** so that SDR and HDR glass match later: rejected for now; real blur matches
  the mock-up, and the phase-2 composition may blur HDR video itself.
