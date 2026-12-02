# ADR-0003: Slint UI with the Skia renderer on wgpu

- **Status:** Proposed — accepted only if spike S2 passes
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner approved the design 2026-12-03; this ADR is accepted when spike S2 passes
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
- Skia is chosen for its text and anti-aliasing quality. Frosted glass uses `backdrop-blur`, over the
  interface and, in phase 1, over video ([ADR-0025](0025-video-and-ui-composition.md)). Declarative motion uses Slint
  animations, including `spring()`; scrolling uses `Flickable`'s own fling; custom velocity-driven motion is
  driven from Rust only if S2 shows a need.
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
- **Gate (S2, design doc §14):** pass = zero missed vsyncs at native refresh (165/240 Hz) on the owner's
  high-refresh displays plus a visual check of text and anti-aliasing against the [design mock-up](../design/mockup/README.md)
  stills and the private reference captures; zero missed only at 120 Hz → owner decides; misses at 120 Hz → fail,
  and a superseding ADR moves to a custom wgpu UI.

## Consequences
- Declarative UI, good tooling, headless UI tests.
- Unstable features → version pin, deliberate upgrades together with the toolchain ([ADR-0030](0030-supply-chain-and-release-engineering.md)).
- Larger binary (Skia); Skia's prebuilt-binary download needs pinning for releases and special handling for
  offline (Flatpak) builds.
- Slint renders on the UI thread only; heavy UI work competes with animation (measured in S2).

## Alternatives considered
- Custom wgpu UI (Vello/taffy/cosmic-text): fallback; estimated +6 months.
- Slint with FemtoVG renderer: lower text/AA quality per Slint docs (it does implement backdrop blur).
- GPUI, Iced, egui, Dioxus: rejected (design doc §4.2).
- Another framework instead of Slint: the owner chose to keep Slint on 2026-12-01.
