# ADR-0019: Workspace layout and crate boundaries

- **Status:** Accepted; superseded in part by [ADR-0075](0075-interface-logic-without-slint.md) (2026-12-30)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Owner: "build pieces and integrate them together"; don't over-engineer.

## Decision
- Cargo workspace with the crates listed in design doc §6.1 plus `xtask`; planned crates (`koma-servers`, `koma-cast`, `koma-sync`) are created only when their phase starts.
- Dependencies: `koma-core` has no IO and no Koma dependencies; adapters depend on core (+ stated helpers); `koma-library` reaches DB/metadata/sources through core traits; `koma-ui` → core + render; `koma-app` wires everything.
- `unsafe`: allowed only in `koma-ffmpeg`, `koma-render` (interop module), `koma-audio` (passthrough module), `koma-subs` (libass module), `koma-platform`, and `koma-app`'s GPU-setup module if required. Those crates use `#![deny(unsafe_code)]` with a justified `#[allow(unsafe_code)]` on the specific module; all others `#![forbid(unsafe_code)]`.
- `koma-platform` holds the native per-OS modules that neither Slint nor winit provide: window chrome ([ADR-0020](0020-window-chrome-and-resizing.md)), a video layer if phase 2 adopts one ([ADR-0025](0025-video-and-ui-composition.md)), the reduced-motion preference on macOS and Linux ([ADR-0016](0016-motion-system.md)), credentials and media keys. Per-OS modules share a function signature under `cfg`; that is not a trait and needs no second implementation.
- A trait is introduced only with ≥2 implementations (a needed test fake counts).
- Each crate has a `README.md`: purpose, public API, invariants, how to test.

## Consequences
- Pieces can be built and tested independently, then wired in `koma-app`.

## Alternatives considered
- Single crate: rejected — weak boundaries, slow builds, unsafe not isolatable.
- Many micro-crates per feature: rejected — over-engineering.
