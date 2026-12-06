# ADR-0003: Slint UI with the Skia renderer on wgpu

- **Status:** Accepted (2026-12-06) — the Linux run of spike S2 did not meet the zero-miss gate; Slint stays and the
  bar moves to `koma-ui` as a phase 1 exit criterion (see Decision after the spike)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner approved the design 2026-12-03; accepted after spike S2 by Claude, with the owner's delegation, 2026-12-06
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0016](0016-motion-system.md), [ADR-0025](0025-video-and-ui-composition.md), [Slint mapping](../design/slint-mapping.md)

## Context
The owner requires premium polish: best anti-aliasing, fluid transitions and animations, 120+ fps, and video
composited with the UI. The owner confirmed Rust and Slint on 2026-12-01. Facts from the published Slint 1.19.1
crate sources (checked 2026-12-01; paths inside the crates; full list in the [Slint mapping](../design/slint-mapping.md)):
- Skia renderers that render into wgpu exist behind the `unstable-wgpu-29`/`unstable-wgpu-30` features; a tilde
  version requirement is recommended (`slint-1.19.1/lib.rs:600`).
- `WGPUConfiguration::Manual { instance, adapter, device, queue }` accepts an application-created device
  (`i-slint-core-1.19.1/graphics/wgpu_30.rs:96-112`).
- `slint::Image::try_from(wgpu::Texture)` imports `Rgba8Unorm`/`Rgba8UnormSrgb` textures only
  (`graphics/wgpu_30.rs:120-139`).
- The rendering notifier exposes the device and queue but not the frame texture, so video cannot be drawn as an
  underlay beneath Skia; the window surface is 8-bit and always `AutoVsync`
  (`i-slint-renderer-skia-1.19.1/wgpu_30_surface.rs:105-125`). How video and UI are combined is decided in
  [ADR-0025](0025-video-and-ui-composition.md).
- `backdrop-blur` on `Rectangle` is implemented by the Skia and FemtoVG renderers
  (`i-slint-renderer-skia-1.19.1/itemrenderer.rs:943`, `i-slint-renderer-femtovg-1.19.1/itemrenderer.rs:669`); only the
  software renderer draws it without blur. The compiler's doc comment still says "Skia only"
  (`i-slint-compiler-1.19.1/builtin_elements.rs:720`).
- Easing includes the named curves, `cubic-bezier`, `elastic`, `bounce` and `spring(bounce)`
  (`i-slint-compiler-1.19.1/lookup.rs:955-995`); states have in/out transitions; `Flickable` has built-in fling with
  per-OS velocity tracking (`i-slint-core-1.19.1/items/flickable.rs:63-89`).
- The winit backend reads the OS reduced-motion preference on Windows only and then turns every animation off
  (`i-slint-backend-winit-1.19.1/windows_settings.rs:13-34`); see [ADR-0016](0016-motion-system.md).
- Headless testing backend with mocked time and element queries by accessible label.
- FemtoVG's text and path quality is described as "sometimes sub-optimal" in Slint's docs; Skia is the
  high-quality renderer with a larger footprint.
- Licence expression: `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`
  (`slint-1.19.1/Cargo.toml:42`).

## Decision
- Use **Slint** with the **Skia renderer rendering into wgpu**, on a wgpu device that `koma-app` creates and
  passes in with `WGPUConfiguration::Manual`; whether Skia works on a device created with the external-memory
  features is checked in S1.
- Video and UI are combined as [ADR-0025](0025-video-and-ui-composition.md) decides: in phase 1 the video is
  imported into the Slint scene as an `Image` (SDR output); HDR output in phase 2 needs a surface of Koma's own.
- Pin Slint with a tilde requirement while using unstable features. Unstable features in use: `unstable-wgpu-30`
  and `unstable-winit-030` (needed for the winit window-attributes hook and the cursor workaround,
  `i-slint-backend-selector-1.19.1/api.rs:176-186`, [ADR-0020](0020-window-chrome-and-resizing.md)).
- Skia is chosen for its text and anti-aliasing quality. Frosted glass uses `backdrop-blur` over the
  interface; over playing video it shows the video frame blurred once per video frame ([ADR-0025](0025-video-and-ui-composition.md)). Declarative motion uses Slint
  animations, including `spring()`; scrolling uses `Flickable`'s own fling; custom velocity-driven motion is
  driven from Rust only if `koma-ui` shows a need.
- Menus, sheets, tooltips and toasts are Koma-drawn in-window overlays, not `PopupWindow`, `ContextMenuArea` or
  `Tooltip` **[Call]**: `PopupWindow` closes instantly, `ContextMenuArea` shows native OS menus on Windows and
  macOS, and the built-in tooltip has a fixed 500 ms delay at the pointer (details in the
  [Slint mapping](../design/slint-mapping.md)).
- Licence: **Royalty-free 2.0** ([ADR-0010](0010-licensing-policy.md)). `AboutSlint` is shown in Settings → About,
  reachable from the top bar ⋯ menu (About Koma) and the macOS app menu: the licence's §2(a) requires it in an
  "About" screen "accessible from the top level menu of the Application". The README tells fork maintainers about
  the licence's limits.
- **Consequence of the Royalty-free licence (owner decision 2026-12-03).** Official binaries carry Slint's
  Royalty-free terms next to Koma's MIT source. Those terms exclude use "within Embedded Systems" and forbid
  distributing an application "that exposes the APIs, in part or in total, of the Software" (§3). The owner keeps
  Royalty-free 2.0; the options considered are in [ADR-0010](0010-licensing-policy.md#binaries-under-slints-royalty-free-licence).
- **Gate (S2, design doc §14): not met on Linux on 2026-12-06; replaced by the phase 1 step 11 exit criterion.** The
  original gate was zero missed vsyncs at native refresh plus a visual check of text, anti-aliasing and motion smoothness, against the mock-up and the private reference captures ([ADR-0024](0024-marquee-visual-design.md));
  zero missed only at 120 Hz → owner decides; misses at 120 Hz → fail and a superseding ADR moves to a custom wgpu UI.
  After the spike (see "Decision after the spike" below) Slint is kept and the bar is kept, not lowered. Zero missed
  vsyncs at native refresh in the S2 scenario is the UI frame-pacing budget of
  [performance](../testing/performance.md):
  - **When it is measured:** in phase 1 step 11 of the
    [roadmap](../roadmap.md#phase-1--core-player-and-library-local--smb), the first step where the library grid and the
    player UI exist: the S2 scenario is rerun on `koma-ui` and `koma-app` with zero missed vsyncs at native refresh
    on each tier-1 machine's display: the 165 Hz panel and the 240 Hz Odyssey on Linux, the Windows PC's display
    (recorded in the [hardware matrix](../testing/hardware-matrix.md) before then, V-75) and the MacBook Air's panel
    (V-03). Earlier steps measure parts of it (UI-thread time, V-67, V-69), so problems surface before step 11.
  - **If it is missed:** profile and fix, starting with the open causes (V-65, V-66). If the bar is still missed when
    phase 1 should end, a new ADR decides, for example accepting a measured bar with its numbers, or changing
    renderer or toolkit (the custom wgpu UI). Phase 1 is not declared done with the bar silently missed.
  - **Visual check (V-72):** text, anti-aliasing and motion smoothness, against the mock-up and the private reference captures ([ADR-0024](0024-marquee-visual-design.md)); window resize during playback on the hybrid laptop and cursor hiding are checked in
    the same step.

## Spike results
**Linux part, 2026-12-06** (machine, drivers and versions as in [ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md#spike-results);
window full screen at native resolution and refresh: NVIDIA to the Odyssey G40B, 1920 × 1080 at 239.76 Hz, scale 1;
AMD to the built-in panel, 2560 × 1600 at 165 Hz, scale 1.33. The scripted 60 s scenario of the
[roadmap](../roadmap.md#phase-0--spikes): 5,000-poster grid as a `ListView` of rows, scripted shelf scrolls, push and
pop of a freshly built page, tab crossfade, menus, sheets and toasts, then the player with HUD, menus and chapters, all
over playing 4K HEVC 10-bit decoded with Vulkan Video; screens and glass follow the mock-up; redraw forced every vsync; missed vsyncs from Wayland
presentation feedback. Spike code is throwaway ([ADR-0022](0022-spikes-outside-the-gated-workspace.md)).)

Missed vsyncs per 60 s pass:

| Configuration | NVIDIA, 240 Hz (≈ 14 300 frames) | AMD, 165 Hz (≈ 9 700 frames) |
|---|---|---|
| First build, glass on (2 runs of 2 passes) | 65–98 (0.45–0.69 %) | 291–311 (3.1–3.3 %) |
| First build, glass off (reference, 1 pass) | 33 | 185 |
| Fixes 1, 2 and 4 with the HUD and scrim fades (1 pass) | 24 | 93 |
| Final build, all fixes below | 25 (1 pass, 0.17 %) | 83 and 90 (2 passes, 0.85–0.92 %) |

Video: no frame dropped; frames shown late per pass went from ≈ 3 (NVIDIA) and ≈ 20 (AMD) to 1–5 and 13–16, of
1 813. UI-thread CPU per frame after the fixes, p50 / p99: 1.6 / 3.3 ms (NVIDIA), 2.0 / 3.4 ms (AMD), above the budget of
≤ 2 ms at p99 at 240 Hz in [performance](../testing/performance.md).

Fixes, meant to keep the mock-up's look and blur levels (a visual check against the mock-up is open, V-70):
1. Glass exactly as the mock-up: the player's round buttons are `house` at 55 % without blur (the first build blurred
   them).
2. Glass over playing video samples the video frame blurred once per video frame instead of live `backdrop-blur`
   ([ADR-0025](0025-video-and-ui-composition.md)).
3. Fades by colour alpha instead of `opacity` on groups, so no offscreen layers: HUD, menus, toasts, sheet scrim.
4. Tab crossfade with one layer (the incoming page fades over the opaque outgoing one) and the push dim by an overlay
   instead of page opacity ([Slint mapping](../design/slint-mapping.md)).

Tried without a reliable gain: `cache-rendering-hint` on fading pages (AMD worse: tab misses 5 → 12); VA-API instead
of Vulkan Video on AMD (86); converting the next video frame right after each UI frame is submitted (NVIDIA 13 and 23,
AMD 98 and 106).

Blur cost (first build; the player with menu, chapters, toast, chip and HUD glass open over playing video; UI-thread
render CPU p50, 5 s per configuration with the first 0.5 s skipped): glass without blur 0.80 ms (NVIDIA) and 0.75 ms (AMD); blur 12 1.34 and
1.43 ms; blur 24 1.46 and 1.55 ms; adding a sheet with blur 24 over the video 1.76 and 2.15 ms, with 6 of ≈ 1 070 and
about 140 of ≈ 740 vsyncs missed. GPU time per element was not measured.

Remaining misses: NVIDIA ≈ 20 per pass while browsing (scrolls and page animations) and ≈ 5 in the player. On AMD they
come about every 33 ms, the video frame interval, during scrolls and animations (cause open, V-66 in the
[verify register](../verify-register.md)). Both GPUs show one hitch every 10 s in every run, cause unknown (V-65).

Not yet checked: the 120 Hz run (switching the display mode during the run hung the desktop twice; V-64), the owner's
visual check of text and anti-aliasing, a screen reader, window resize during playback, reduced motion, cursor hiding,
the window-chrome check, Windows and macOS.

**Outcome (Linux):** the gate is **not met**: at native refresh 0.17 % (NVIDIA) and 0.9 % (AMD) of frames miss, and the UI thread's p99 is above its 2 ms budget.
Under the gate, the 120 Hz run decides between "owner decides" and "fail"; it has not been run. The owner time-boxed the
fixes on 2026-12-06 and directed that development start afterwards.

**Decision after the spike (2026-12-06, Claude, with the owner's delegation):** accept Slint although the gate was
not met. This is a judgement, not a measured result. What the spike supports: the fixes above cut the misses (NVIDIA
from 65–98 to 25 per pass, AMD from 291–311 to 83–90). Only UI-thread CPU time was measured, not GPU
time, and no UI-thread figures from before the fixes are recorded. What it does not support: none of the remaining
misses has a confirmed cause. The cause of the 10 s hitch is unknown (V-65); the AMD misses at the video frame interval are a hypothesis about the shared integrated GPU
(V-66); the NVIDIA misses while browsing and the UI thread's p99 above its budget were not analysed further. Two items
are known work for production code but were not shown to cause the misses: the wgpu command-encoder allocation per
video frame (V-67), and the frame scheduler's lead, which left 21 of 834 video frames late on NVIDIA (V-69). So the
misses may not all be removable in `koma-ui`, `koma-render` and `koma-player`: **accepting Slint takes the risk that an
open cause lies in Slint or Skia themselves.** The spike code was throwaway.

**Why Slint is kept over the alternatives:** the options are in "Alternatives considered". A custom wgpu UI is the
only option not already rejected that would remove the risk. It was estimated at about six months more work and builds
widgets, text input and accessibility from scratch, and it was not measured, so there is no evidence it would miss
fewer vsyncs. Slint with
FemtoVG implements backdrop blur, but Slint's own docs describe its text and path quality as "sometimes sub-optimal",
and this ADR records no FemtoVG measurement. The other frameworks were rejected earlier (design doc §4.2) and the owner
chose Slint on 2026-12-01. Keeping Slint over the custom UI is Claude's call, made on cost and the size of the
remaining misses (0.17 % and 0.9 % of frames); it is not a finding that no alternative could meet
[ADR-0002](0002-rust-first-ffi-policy.md)'s requirements.

**The bar is kept, not lowered:** see the gate bullet in the Decision section for the exit criterion and its consequence.

The 120 Hz run (V-64) is withdrawn: it only chose between "owner decides" and "fail", and the decision no longer depends
on it.

## Consequences
- Declarative UI, good tooling, headless UI tests.
- Unstable features → version pin, deliberate upgrades together with the toolchain ([ADR-0030](0030-supply-chain-and-release-engineering.md)).
- Larger binary (Skia); Skia's prebuilt-binary download needs pinning for releases and special handling for
  offline (Flatpak) builds.
- Slint renders on the UI thread only; heavy UI work competes with animation (measured in S2).
- The zero-miss bar is an exit criterion of phase 1 step 11; if `koma-ui` misses it, a new ADR decides (see the
  Decision section).

## Alternatives considered
- Custom wgpu UI (Vello/taffy/cosmic-text): fallback; estimated +6 months.
- Slint with FemtoVG renderer: lower text/AA quality per Slint docs (it does implement backdrop blur).
- GPUI, Iced, egui, Dioxus: rejected (design doc §4.2).
- Another framework instead of Slint: the owner chose to keep Slint on 2026-12-01.
