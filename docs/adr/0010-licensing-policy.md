# ADR-0010: Licensing and dependency policy

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
Koma is MIT. Linking GPL code would make distributed binaries GPL.

## Decision
- Allowed: MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0/DFS, CC0, MPL-2.0 (file-level), OFL-1.1 (fonts), FTL (FreeType), LGPL **only** when dynamically linked (FFmpeg, FriBidi), CDLA-Permissive-2.0 (e.g. webpki-roots data, **[Verify]** when it appears).
- **Explicit exception:** Slint crates under `LicenseRef-Slint-Royalty-free-2.0` (chosen from its GPL-3.0 OR Royalty-free OR commercial options). Never "fix" a `cargo deny` failure by allowing GPL-3.0.
- Forbidden: GPL, AGPL, SSPL, non-commercial licences; FFmpeg `--enable-gpl`/`--enable-nonfree`.
- Enforced by `cargo deny check licenses` in the commit gate; C/C++ libraries checked manually when added.
- Notices: generated third-party notices plus C/C++ licence texts shown in Settings → About → Licenses; FFmpeg source and configure flags published with every release.
- Known consequences: `alass` (GPL-3.0) not usable; `libdvdread`/`libdvdnav` (GPL) not usable (DVD dropped anyway); TMDB attribution (logo + disclaimer) in About.

## Consequences
- Some functionality is reimplemented in Rust (subtitle auto-sync, Blu-ray parsing later).

## Alternatives considered
- Relicensing Koma as GPL to use GPL libraries: rejected — owner chose MIT.
