# ADR-0016: Motion system

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
Animations and transitions are a top priority; reference timings were measured from a private reference recording (20 fps sampling, ±50 ms).

## Decision
- All durations/easings are `Motion` tokens (ADR-0007) seeded from measurements: navigate forward ≈ 200–250 ms ease-out (outgoing page shifts left and dims), artwork settle ≈ +200 ms, navigate back uses the same token (only its start was captured), player open ≈ 450 ms, sheets 150–300 ms fade + scale from ~0.9, menus ≈ 100 ms, artwork crossfade ≤ 100 ms.
- Slint animations/states implement declarative motion; interruptible, velocity-based motion (fling, drag) is driven from Rust.
- A reduced-motion setting follows the OS preference where available.

## Consequences
- Motion is tunable in one place; UI tests advance mocked time to assert end states.

## Alternatives considered
- Per-component hard-coded durations: rejected (ADR-0007).
