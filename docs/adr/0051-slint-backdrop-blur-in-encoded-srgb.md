# ADR-0051: Slint backdrop blur in encoded sRGB on UNORM window surfaces

- **Status:** Accepted (2026-12-20)
- **Date:** 2026-12-20
- **Proposed by:** Claude · **Approval:** owner delegation, 2026-12-20 ("you take the call")
- **Related:** [ADR-0025](0025-video-and-ui-composition.md) (video and UI composition), [ADR-0022](0022-spikes-outside-the-gated-workspace.md)
  (spikes outside the gated workspace), [step 5 design §7.6](../superpowers/specs/2026-12-13-koma-render-step5-design.md#76-glass-backdrop),
  [verify register](../verify-register.md)

## Context
Step 5c's glass backdrop ([step 5 design §7.6](../superpowers/specs/2026-12-13-koma-render-step5-design.md#76-glass-backdrop))
must look like Slint's `backdrop-blur` over the interface, which Skia draws. The design says that for an 8-bit `UNORM`
surface Slint gives Skia an sRGB colour space and that Skia applies the backdrop filter in the layer's colour space, so
glass over video blurs sRGB-encoded values too; but whether every tier-1 surface Slint picks is `UNORM` and whether
Skia's default backdrop tile mode clamps at the edges were open as V-88. The earlier attempt on 2026-12-20 could not
read back a `koma-viewer` window on GNOME Wayland (it needs the interactive screenshot portal, and Slint's headless
testing backend uses its software renderer, not Skia), so V-88 stayed open for the owner's visual check.

## Spike
A throwaway spike in the git-ignored `spikes/v88-backdrop-blur` (code not committed, per [ADR-0022](0022-spikes-outside-the-gated-workspace.md))
asked: which colour space does Slint 1.19.1's Skia renderer blur `backdrop-blur` in on the window formats it picks, and
does it clamp the backdrop at the window edges? It called `SkiaWGPU30Renderer::render_to_texture` with a custom
`Platform`/`WindowAdapter` on a 512 × 64 window at scale 1: black left half, white right half, a full-window
`Rectangle { backdrop-blur: 8px; }`, rendered into `Rgba8Unorm`, `Bgra8Unorm` and `Rgba8UnormSrgb` textures (each
pre-cleared by a wgpu pass, because wgpu's initialisation tracking otherwise zeroes a fresh texture before the copy).
Row 32 was read back and compared with `f64` Gaussian references (sigma 8, ±4 sigma) blurred in encoded values and in
linear light. Measurements on the RTX 4060 and the AMD 780M (Vulkan) were identical:

| Target | Distance from encoded reference | Distance from linear reference |
|---|---|---|
| `Rgba8Unorm` | within 1 code | 73 codes |
| `Bgra8Unorm` | within 1 code | 73 codes |
| `Rgba8UnormSrgb` | 73 codes | 8 codes |

- Skia blurs in sRGB-encoded values on `UNORM` targets. `Rgba8UnormSrgb` is closer to linear, and Slint does not pick
  it for windows.
- Edges: the white right half stays 255 up to x = 511 with the blur on, so the backdrop is clamped at the window edge
  (a transparent or black tile mode would darken it).
- Without the blur (blur 0 px) the edge is sharp (x255 = 0, x256 = 255): the readback is valid.

Outcome: V-88 is closed for Linux: reading Slint's source on 2026-12-19 shows Slint picks a `UNORM` surface on Linux
(`wgpu_30_surface.rs:104-113`), and on Linux Vulkan for both GPUs the spike measured the blur colour space per format
(encoded within 1 code, 73 codes from linear) and the edge clamp. Windows (DX12) and macOS (Metal) were not run (no
machines here) and are tracked as V-94.

## Decision
- `koma-render`'s glass keeps blurring the encoded backdrop, matching Skia's `backdrop-blur` on `UNORM` window surfaces.
- Koma relies on Slint's `UNORM` (not sRGB) window format choice; if it changes, reopen.
- Re-check the same probe on Windows (DX12) and macOS (Metal) ([V-94](../verify-register.md)).

## Consequences
- The glass over video matches Slint's `backdrop-blur` on all surfaces Slint picks as `UNORM`, without changing
  `koma-render`'s pipeline.
- If a future Slint version or window format changes the renderer to an sRGB target, the glass and interface blur would
  diverge; V-94 and the Linux probe are the check.
- The spike code is not part of the workspace or the gates; the measurement is recorded here.
