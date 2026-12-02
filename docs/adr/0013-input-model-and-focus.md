# ADR-0013: All input methods, one focus engine, desktop layout

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Owner: all input models from day one; desktop layout only; TV layout later if needed.

## Decision
- A Rust focus engine with spatial navigation serves keyboard arrows, D-pad/gamepad (`gilrs`) and remotes that emit keys.
- Mouse/hover, touch and trackpad gestures, and OS media keys map to the same command set.
- Visible focus ring (accent outline) on every focusable element; every action reachable without a mouse.
- Slint offers no API that lists focusable items or their geometry, so each focusable component registers its id and rectangle with the focus engine and reacts to "focus id X" (absolute position from `absolute-position`, `i-slint-compiler-1.19.1/typeregister.rs:431`). Virtualised lists and grids only instantiate visible items, so navigation inside them works on model indices and scrolls the target into view before focusing it. Slint's own Tab order stays active and must agree with the engine.
- Window caption buttons, menus and sheets carry accessible roles and labels like every other control ([accessibility](../accessibility.md)).
- A TV layout, if it is ever needed, gets its own ADR; nothing is built for it now.

## Consequences
- Every component declares focusability and an accessible label (also used by UI tests).

## Alternatives considered
- Rely only on Slint's built-in tab-order focus: rejected — no directional navigation for gamepads/remotes.
- Separate TV layout now: rejected by the owner (later, if needed).
