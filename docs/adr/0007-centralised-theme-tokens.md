# ADR-0007: Centralised theme tokens as Slint globals

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner wants one centralised, reusable theme/design store so the colour scheme can be swapped easily; the approach was delegated to Claude.

## Decision
- Single source of truth: Slint globals in `crates/koma-ui/ui/theme/`: `Palette` (semantic colours), `Type`, `Space`, `Size`, `Radius`, `Elevation`, `Motion`, `Icons`.
- Components and screens reference tokens only. `cargo xtask lint-tokens` rejects colour literals, raw lengths (except 0) and raw durations outside `ui/theme/`.
- Swapping the colour scheme = editing `palette.slint`. Tokens are constants, except those that change at run time today: the `Motion` durations (set to 0 for reduced motion, [ADR-0016](0016-motion-system.md)) and `Palette.room` (the page colour target, [theme tokens §2](../design/theme-tokens.md#2-page-colour-from-artwork-room)), which are `in-out`. No other runtime theming is built.
- Catalogue and default palette (Marquee, [ADR-0024](0024-marquee-visual-design.md)): `docs/design/theme-tokens.md`.

## Consequences
- Consistency enforced mechanically; the look changes in one place.

## Alternatives considered
- TOML theme files loaded at runtime: rejected for now (extra machinery, no current need).
- Per-component styles: rejected — scatters design values.
