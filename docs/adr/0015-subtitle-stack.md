# ADR-0015: Subtitle stack

- **Status:** Superseded by [ADR-0052](0052-subtitles-rendered-through-libass.md) (2026-12-20)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Local and online subtitles are required; ASS styling fidelity matters; MIT constraint.

## Decision
- Own Rust parsers for text formats; bitmap formats decoded via FFmpeg.
- Text rendering with `cosmic-text`/`swash`; full ASS rendering through libass (ISC) FFI behind a renderer trait. libass dependencies: FriBidi (LGPL-2.1 → dynamic), FreeType (FTL, credited), HarfBuzz, fontconfig on Linux — licences **[Verify]** at integration.
- Sidecar matching rules derived from real file layouts (see sample media doc).
- Online: OpenSubtitles REST API; its client lives in `koma-metadata`, so `koma-subs` (on the playback path) does not depend on `koma-net`.
- Player subtitles are drawn by `koma-render` into the video picture ([ADR-0025](0025-video-and-ui-composition.md)); the Settings preview uses Slint `Text` with an outside stroke.
- Automatic sync: no GPL code (alass rejected); own algorithm later or not at all.

## Consequences
- libass is a C dependency (accepted under ADR-0002) and can be replaced later.

## Alternatives considered
- Own Rust ASS renderer from day one: rejected for now — large effort; revisit later.
- alass for auto-sync: rejected — GPL-3.0.
