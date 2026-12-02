# ADR-0012: Segment-based Playable model

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Owner: Blu-ray is deferred but must be addable later "without any friction or lots of refactoring". Multi-part files (CD1/CD2) need sequential playback now. Blu-ray specifics learned during design: playlists (MPLS) reference multiple clips (M2TS/CLPI); some studio discs ship many decoy playlists, so main-title detection needs heuristics; ISOs need a UDF reader; encrypted discs and menus are out of scope.

## Decision
The engine plays a `Playable`: ordered segments (byte source + time range), chapters and a track map. Title resolvers produce Playables: single file and stacked multi-part now; Blu-ray (BDMV/MPLS/CLPI, UDF for ISO, decoy-robust main-title selection) later as a new resolver.

## Consequences
- Blu-ray later = new resolver + UDF reader; engine, UI and library unchanged.
- Seeking and the clock work in Playable time, mapped to segment time.

## Alternatives considered
- Engine plays single files only; Blu-ray handled by concatenating streams in FFmpeg: rejected — would force engine changes later and complicate seeking/chapters.
