# ADR-0013: All input methods, one focus engine, desktop layout

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
Owner: all input models from day one; desktop layout only; TV layout later if needed.

## Decision
- A Rust focus engine with spatial navigation serves keyboard arrows, D-pad/gamepad (`gilrs`) and remotes that emit keys.
- Mouse/hover, touch and trackpad gestures, and OS media keys map to the same command set.
- Visible focus ring (accent outline) on every focusable element; every action reachable without a mouse.
- Layout scale tokens allow a future TV mode without component rewrites.

## Consequences
- Every component declares focusability and an accessible label (also used by UI tests).

## Alternatives considered
- Rely only on Slint's built-in tab-order focus: rejected — no directional navigation for gamepads/remotes.
- Separate TV layout now: rejected by the owner (later, if needed).
