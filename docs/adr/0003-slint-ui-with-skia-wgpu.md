# ADR-0003: Slint UI with the Skia renderer on wgpu

- **Status:** Proposed — accepted only if spike S2 passes
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The owner requires premium polish: best anti-aliasing, fluid transitions/animations, 120+ fps, and video composited with the UI. Facts from Slint docs (checked 2026-12-01; latest seen 1.19.1): Skia renderers that render into wgpu exist behind `unstable-wgpu-29`/`unstable-wgpu-30` features (tilde pin recommended); `slint::Image::try_from(wgpu::Texture)` imports external textures; `Window::set_rendering_notifier` supports wgpu underlays/overlays; a `WGPUConfiguration` type configures the wgpu setup; FemtoVG text/path quality is described as "sometimes sub-optimal"; easing includes cubic-bezier, elastic and bounce; states have in/out transitions; headless testing backend with mocked time. No spring physics or backdrop-blur primitive found. Licences: GPL-3.0 / Royalty-free 2.0 / commercial.

## Decision
- Use **Slint** with the **Skia renderer rendering into wgpu**, sharing one wgpu device with the video pipeline (device creation details are **[Verify]** in S1/S2).
- Slint owns the window surface and presentation; video is drawn as an underlay in the rendering notifier (design doc §6.2).
- Pin Slint with a tilde requirement while using unstable wgpu features.
- Licence: **Royalty-free 2.0**. `AboutSlint` is shown in Settings → About, reachable from the sidebar ⋮ menu and the macOS app menu (the licence requires it to be accessible from a top-level menu). The README tells fork maintainers that this licence excludes embedded use.
- Frosted glass and spring/fling motion are implemented by Koma (wgpu pass; Rust-driven animation).
- **Gate (S2, design doc §14):** pass = zero missed vsyncs at native refresh (165/240 Hz) on the owner's high-refresh displays plus a visual text/anti-aliasing check against the private reference captures; zero missed only at 120 Hz → owner decides; misses at 120 Hz → fail, and a superseding ADR moves to a custom wgpu UI.

## Consequences
- Declarative UI, good tooling, headless UI tests.
- Unstable wgpu features → version pin, deliberate upgrades.
- Larger binary (Skia); Skia's prebuilt-binary download needs special handling for offline (Flatpak) builds.

## Alternatives considered
- Custom wgpu UI (Vello/taffy/cosmic-text): fallback; estimated +6 months.
- Slint with FemtoVG renderer: lower text/AA quality per Slint docs.
- GPUI, Iced, egui, Dioxus: rejected (design doc §4.2).
