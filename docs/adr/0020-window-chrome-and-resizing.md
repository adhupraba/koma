# ADR-0020: Window chrome and resizing

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The UI spec calls for a unified title bar (sidebar runs to the top; macOS window buttons over it). Windows and Linux have no equivalent native style.

## Decision
- macOS: transparent title bar, window buttons over the sidebar.
- Windows/Linux: frameless window with Koma-drawn caption buttons and drag regions (sidebar top, top bar); support for OS snap/resize behaviour where the backend allows.
- Both via Slint's winit backend **[Verify]**; fall back to native decorations on a platform that can't support it well.
- Minimum window 960 x 600; sidebar fixed 250 pt; grid columns from available width; shelves scroll horizontally; detail page reflows below a breakpoint; window size/position remembered per display.

## Consequences
- Spec-conformant chrome everywhere; custom caption buttons must follow each OS's conventions (order, hover, accessibility).

## Alternatives considered
- Native decorations everywhere: rejected as default — breaks the specified look; kept as fallback.
