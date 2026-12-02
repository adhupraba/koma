# ADR-0020: Window chrome and resizing

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0019](0019-workspace-and-crate-boundaries.md), [UI spec §1](../design/ui-spec.md#1-global-structure)

## Context
The UI spec ([Marquee](0024-marquee-visual-design.md)) calls for a unified title bar: the top bar with the KOMA
mark, tabs and tools floats over the page and doubles as the title bar. Windows and Linux have no equivalent
native style. Facts checked 2026-12-01 (crate sources; Microsoft Learn as cited in the Slint review):
- Slint offers `no-frame`, `minimized`, `maximized`, `full-screen`, `close()` and `WindowMoveArea`
  (`i-slint-core-1.19.1/items/input_items.rs:295`; `api.rs:573-598`), plus resize borders on winit.
  `WindowMoveArea` only moves: double-click to maximise and the system window menu are Koma's to add.
- winit 0.30.13 offers a transparent title bar, full-size content view and hidden title on macOS, but no API to
  position the window buttons (`winit-0.30.13/src/platform/macos.rs:275-341`). Slint's winit backend reports
  safe-area insets only on iOS.
- Neither winit nor Slint answers the Windows hit-test that Windows 11 snap layouts need: an app shows snap
  layouts on its own maximise button by answering `WM_NCHITTEST` with `HTMAXBUTTON` (Microsoft Learn, "Support
  snap layouts for desktop apps on Windows 11", read 2026-12-01). The same page asks apps to allow a minimum width
  of at most 500 effective pixels (330 recommended) so they fit the snap zones.
- Slint's winit backend reads only colour scheme, accent, font, cursor blink and double-click settings on Linux,
  not the desktop's button layout (`i-slint-backend-winit-1.19.1/xdg_desktop_settings.rs:76-100`).

## Decision
- **Native window module.** A small per-OS module in `koma-platform` (allowed `unsafe` per
  [ADR-0019](0019-workspace-and-crate-boundaries.md)) does what Slint and winit cannot; it reaches the native window
  through the `unstable-winit-030` accessor and window-attributes hook ([ADR-0003](0003-slint-ui-with-skia-wgpu.md)).
- **macOS:** not frameless. Transparent title bar with full-size content through the winit attributes hook; the
  system's own window buttons sit at the left, vertically centred in the 68 px top bar by native `NSWindow` code
  that is re-applied on resize, full-screen transitions and display changes (stability **[Verify]** in S2's window-chrome
  check); the top bar starts 100 px in (`mac-buttons-inset`, a constant).
- **Windows:** frameless window (`no-frame`) with Koma-drawn window buttons at the right and the top bar as the
  drag region (`WindowMoveArea`); flat buttons 46 px wide, the height of the top bar, close red on hover. The native
  module subclasses the window and answers `WM_NCHITTEST` with `HTMAXBUTTON` over Koma's maximise button so snap
  layouts appear; over that rectangle the button's hover, press and click then arrive as non-client messages and
  are handled natively **[Verify]** in S2's window-chrome check.
- **Linux:** frameless window with round 24 px buttons in the desktop's order; the native module reads GNOME's
  `button-layout` setting (directly, or through the desktop settings portal inside Flatpak **[Verify]**) and falls
  back to minimise, maximise, close. How a frameless window looks on GNOME Wayland (shadow, corners) is checked in
  S2's window-chrome check **[Verify]**.
- The window buttons sit on a layer above pages, the player and modal sheets; they fade with the player controls
  and are hidden in full screen ([UI spec §1](../design/ui-spec.md#1-global-structure)). They carry accessible roles
  and names.
- Fall back to native decorations on a platform that cannot support this well.
- Minimum window 960 × 600; grid columns from available width; rows scroll horizontally; the hero title scales with
  the window width; the detail page uses a smaller poster and title below 1240 px; window size/position remembered
  per display.

## Consequences
- Spec-conformant chrome everywhere; custom caption buttons must follow each OS's conventions (order, hover,
  accessibility).
- Native code per OS to maintain and test by hand on the hardware matrix.
- **Open owner question:** with a 960 px minimum width, Windows 11 offers fewer snap zones (half and third zones
  need a narrower minimum on common screens). The design keeps 960 px; lowering it is the owner's call.

## Alternatives considered
- Native decorations everywhere: rejected as default — breaks the specified look; kept as fallback.
- Frameless on macOS too, with Koma-drawn buttons: rejected — macOS users expect the system's buttons.
