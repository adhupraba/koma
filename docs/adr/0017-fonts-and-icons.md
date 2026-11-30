# ADR-0017: Fonts and icons

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The natural fit for a macOS-style media UI is Apple's SF Pro and SF Symbols, which are licensed for Apple platforms only.

## Decision
- Font: **Inter** (SIL OFL-1.1), bundled; sizes per the UI spec's type scale.
- Icons: **Phosphor** (MIT); weights per use (regular/bold/fill) defined in theme tokens.
- Third-party brand marks (TMDB, IMDb, Rotten Tomatoes, Dolby, DTS) only as their terms permit (TMDB approved logos; others named in text unless licensed).

## Consequences
- Close visual match without licensing risk.

## Alternatives considered
- SF Pro / SF Symbols: rejected — licence restricted to Apple platforms.
- Platform-native fonts per OS: rejected — inconsistent look.
