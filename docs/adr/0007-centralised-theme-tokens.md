# ADR-0007: Centralised theme tokens as Slint globals

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The owner wants one centralised, reusable theme/design store so the colour scheme can be swapped easily; the approach was delegated to Claude.

## Decision
- Single source of truth: Slint globals in `crates/koma-ui/ui/theme/`: `Palette` (semantic colours), `Type`, `Space`, `Size`, `Radius`, `Elevation`, `Motion`, `Icons`.
- Components and screens reference tokens only. `cargo xtask lint-tokens` rejects colour literals, raw lengths (except 0) and raw durations outside `ui/theme/`.
- Swapping the colour scheme = editing `palette.slint`. Token properties are `in-out` so runtime theming can be added later without refactoring.
- Catalogue and default palette: `docs/design/theme-tokens.md`.

## Consequences
- Consistency enforced mechanically; the look changes in one place.

## Alternatives considered
- TOML theme files loaded at runtime: rejected for now (extra machinery, no current need).
- Per-component styles: rejected — scatters design values.
