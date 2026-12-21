# ADR-0052: Subtitles rendered through libass

- **Status:** Accepted (2026-12-20)
- **Date:** 2026-12-20
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-20 ("go ahead with step 6")
- **Supersedes:** [ADR-0015](0015-subtitle-stack.md) (Subtitle stack)
- **Supersedes in part:** [ADR-0026](0026-security-model.md) (Security model: the text-subtitle row of the input table)
- **Related:** [ADR-0017](0017-fonts-and-icons.md), [ADR-0010](0010-licensing-policy.md), [ADR-0002](0002-rust-first-ffi-policy.md),
  [ADR-0019](0019-workspace-and-crate-boundaries.md), [ADR-0025](0025-video-and-ui-composition.md),
  [ADR-0032](0032-ffmpeg-build-and-shipping.md), [ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md),
  [step 6 design](../superpowers/specs/2026-12-20-koma-subs-step6-design.md), [i18n](../i18n.md)

## Context
ADR-0015 chose Koma's own Rust parsers for text subtitle files, a `cosmic-text`/`swash` renderer for plain text and
libass for ASS behind a renderer trait. The step 6 design (2026-12-20) revisited that split against the quality bar:
every text subtitle, not only ASS, must be sharp at the output resolution, shaped and ordered correctly, and fall
back per glyph through the OS font provider for scripts the bundled face does not cover. Two renderers would mean
keeping two fallback systems and two rasterisers visually identical, and a glyph atlas and outline rasteriser to
build and test for plain text; libass already draws both plain events and full ASS with FreeType, HarfBuzz, FriBidi
and the OS font provider. libass 0.17.5 (ISC, 2026-06-24) was the newest release when checked on 2026-12-20; it has no internal locking, so one
library, renderer and its tracks belong to one thread, and libass 0.17 selects no instance of a variable font (upstream
issue 386, checked 2026-12-20). The
owner approved this change of approach with the step 6 design ("go ahead with step 6", 2026-12-20).

## Decision
- Every text subtitle is rendered by libass. Koma's Rust parsers handle sidecar SRT, WebVTT, TTML and MicroDVD;
  SSA/ASS sidecars are parsed and rendered by libass after UTF-8 decoding; embedded text goes through FFmpeg's
  subtitle decoders into ASS events. Bitmap formats (PGS, VobSub, DVB) stay with FFmpeg decoders and are not drawn
  by libass.
- On Linux the system's fontconfig, FreeType, HarfBuzz and FriBidi are used and only libass is built. On Windows
  and macOS the whole stack is bundled as shared libraries, with FriBidi dynamically linked
  (LGPL-2.1-or-later, [ADR-0010](0010-licensing-policy.md)). No GPL or nonfree code.
- ASS tracks keep their authored styles; non-ASS text uses `TextStyle` and the bundled default face, Instrument
  Sans Medium with its Medium Italic, Bold and Bold Italic static instances. Static instances are shipped because
  libass 0.17 picks no instance from a variable font.
- One renderer, with no renderer trait. Koma keeps from ADR-0015: own Rust parsers for text files; bitmap formats
  through FFmpeg; sidecar matching from real layouts; OpenSubtitles in `koma-metadata`; drawing by `koma-render`;
  the Settings preview with Slint `Text`; and no GPL auto-sync.
- **[Call]** Koma performs the full matrix/range conversion for every `YCbCrMatrix` header and video pair (the
  complete conversion), rather than only BT.601 TV to BT.709 TV. The two affine maps are composed in `f64` and
  rounded once; the result differs from a conversion with an 8-bit intermediate step by at most 1 code.
- **[Call]** ASS `[Fonts]` sections are not extracted (`ass_set_extract_fonts(lib, 0)`): extracted fonts accumulate
  in the library for its lifetime across `load_script` calls and have no removal API. Matroska font attachments are
  added explicitly with `ass_add_font`; revisit if a track needs ASS-embedded fonts.
- ADR-0026's text-subtitle row is amended: SSA/ASS files are parsed and rendered by libass, while the other text
  formats stay with Koma's parsers. The 16 MiB limit applies before libass sees sidecar, chunk or codec-private
  bytes, and the bridge is fuzzed.

## Consequences
- ADR-0017's "no static instances are needed" holds for the Slint interface but has an exception for subtitles:
  static Instrument Sans instances ship because libass 0.17 picks no variable-font instance.
- libass is a C dependency (accepted under [ADR-0002](0002-rust-first-ffi-policy.md)) with its FFI confined to
  `koma-subs`'s allowed `unsafe` module ([ADR-0019](0019-workspace-and-crate-boundaries.md)). The stack joins
  FFmpeg's pinned native build ([ADR-0032](0032-ffmpeg-build-and-shipping.md)) and CI and mutation gates
  ([ADR-0050](0050-mutation-budget-900-s-and-in-place-ci.md)).
- Three upstream libass patches are carried until 0.17.6 ships: commit `89cc0f4e45`, the likely fix for the
  denial of service in `ass_outline_construct` (CVE-2026-95127; the match is inferred from the commit message, see
  [step 6 design §11](../superpowers/specs/2026-12-20-koma-subs-step6-design.md#11-open-items)), and the two
  double-free fixes `be773a5a24` and `587bec5202`, all after 0.17.5.
- Flatpak gets libass as a manifest module built against the runtime's libraries; the phase 1 cargo-packager installers still bundle no native library (V-44).
- Plain text subtitles depend on the libass stack building on every OS; it is pinned and verified like FFmpeg, so
  the risk is the same kind Koma already carries.
- Linux loads the system libraries (and Koma keeps one FreeType in the process); Windows and macOS carry the
  bundled stack. Per-glyph fallback works through the OS provider on each platform.

## Alternatives considered
- **Own Rust plain-text renderer plus libass for ASS** (ADR-0015 as written): rejected — two renderers to keep
  visually identical, a glyph atlas and outline rasteriser to build and test, and a second font-fallback system
  next to libass's; nothing it draws is better than libass for subtitles.
- **Own Rust renderer for everything, ASS included:** rejected — no mature pure-Rust ASS renderer exists, and
  ADR-0015 already rejected writing one now.
- **ADR-0015's `cosmic-text`/`swash` renderer trait:** superseded — with one renderer the trait has no second
  implementation.
