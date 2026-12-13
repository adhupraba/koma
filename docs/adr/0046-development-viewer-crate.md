# ADR-0046: A development viewer crate, `koma-viewer`, until step 11

- **Status:** Accepted
- **Date:** 2026-12-13
- **Proposed by:** Claude · **Approval:** project owner approved the step 5 design 2026-12-13
- **Related:** refines [ADR-0019](0019-workspace-and-crate-boundaries.md) (workspace and crate boundaries);
  [ADR-0003](0003-slint-ui-with-skia-wgpu.md), [ADR-0025](0025-video-and-ui-composition.md),
  [step 5 design §5.6](../superpowers/specs/2026-12-13-koma-render-step5-design.md)

## Context
Step 5a needs a window so the owner can judge the picture. `koma-app` does not ship FFmpeg or sound yet: no package format
carries Koma's FFmpeg build (ADR-0038), the `.deb` lacks `libasound2t64` and the Flatpak lacks `--socket=pulseaudio`.
Wiring the player into `koma-app` would need all of that first, and would change the installers in a step about rendering.

## Decision
- A new binary crate `koma-viewer` (`publish = false`) in the workspace, run as `cargo run -p koma-viewer -- <file>`. It
  shows one window with only the picture, plays with sound and answers a few keys.
- It depends on `koma-player`, `koma-render`, Slint (`~1.19.1`; Skia renderer, winit backend, `unstable-wgpu-30`,
  `unstable-winit-030`) and wgpu 30, the version Slint uses, so one device serves both. A GPU-setup file hands the
  instance, adapter and device to Slint with `WGPUConfiguration::Manual`.
- No package builds it: the installers, the Flatpak check and the packaging of FFmpeg and sound stay untouched.
- It follows the unsafe policy of ADR-0019: `#![forbid(unsafe_code)]`.
- Its decisions live in a unit-tested view-model; the GPU-setup file and the Slint window wiring are humble files listed in
  the coverage exclusions.
- Step 11 moves the window into `koma-app`, after the FFmpeg and sound packaging, and removes `koma-viewer` in the same
  pull request.

## Consequences
- The owner can judge colour, tone mapping and motion from step 5a without changing any package.
- One temporary crate in the workspace, with its end dated by the roadmap; Slint's dependency tree enters the workspace
  one step earlier than the packages do.
