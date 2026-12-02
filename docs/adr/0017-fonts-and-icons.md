# ADR-0017: Fonts and icons

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The [Marquee design](0024-marquee-visual-design.md) needs a tall condensed display face for marquee-style titles and a clear text face for the interface, both bundled and MIT-compatible. Apple's SF Pro and SF Symbols are licensed for Apple platforms only.

## Decision
- Fonts, bundled: **Big Shoulders Display** (Patric King; titles, headings, numbers) and **Instrument Sans** (Rodrigo Fuenzalida, Jordan Egstad; interface and text), both SIL OFL-1.1 (Google Fonts metadata, checked 2026-12-01). Sizes, weights and line heights per [theme tokens §5](../design/theme-tokens.md#5-typography).
- Icons: **Phosphor** (MIT); weights per use (regular/bold/fill) defined in theme tokens.
- Third-party brand marks (TMDB, IMDb, Rotten Tomatoes, Dolby, DTS) only as their terms permit (TMDB approved logos; others named in text unless licensed).
- Scripts the bundled fonts do not cover (titles, names and languages from metadata, such as Japanese or Malayalam) fall back to system fonts through Slint's font fallback (`i-slint-common-1.19.1/sharedfontique.rs:221-222`); the rules and tests are in [i18n](../i18n.md).

## Consequences
- A distinctive identity without licensing risk. Variable-font weights work in Slint 1.19.1 (fontique supplies the `wght` variation and Skia applies it, `i-slint-renderer-skia-1.19.1/font_cache.rs:29-70`, checked 2026-12-01), so no static instances are needed.
- Non-Latin text looks different from the display face; accepted.

## Alternatives considered
- Inter: the earlier choice; superseded with the Marquee design (too neutral for the identity).
- SF Pro / SF Symbols: rejected — licence restricted to Apple platforms.
- Platform-native fonts per OS: rejected — inconsistent look.
