# ADR-0010: Licensing and dependency policy

- **Status:** Accepted — official binaries keep Slint's Royalty-free 2.0 terms (owner decision 2026-12-03, below);
  superseded in part by [ADR-0033](0033-ffmpeg-raw-bindings.md) (crate-level WTFPL exception for `ffmpeg-sys-next`)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0003](0003-slint-ui-with-skia-wgpu.md), [ADR-0030](0030-supply-chain-and-release-engineering.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
Koma is MIT. Linking GPL code would make distributed binaries GPL. Slint is offered as
`GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` (`slint-1.19.1/Cargo.toml:42`,
the names `cargo deny` sees).

## Decision
- Allowed: MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0/DFS, CC0, MPL-2.0 (file-level), OFL-1.1 (fonts), FTL (FreeType), LGPL **only** when dynamically linked (FFmpeg, FriBidi), CDLA-Permissive-2.0 (e.g. webpki-roots data, **[Verify]** when it appears).
- **Explicit exception:** Slint crates under `LicenseRef-Slint-Royalty-free-2.0`. Never "fix" a `cargo deny` failure by allowing GPL-3.0.
- Forbidden: GPL, AGPL, SSPL, non-commercial licences; FFmpeg `--enable-gpl`/`--enable-nonfree`.
- Enforced by `cargo deny check licenses` in the commit gate; C/C++ libraries checked manually when added.
- Notices: generated third-party notices plus C/C++ licence texts shown in Settings → About → Licenses; FFmpeg source and configure flags published with every release ([ADR-0032](0032-ffmpeg-build-and-shipping.md)).
- Slint attribution uses the licence's option §2(a): the `AboutSlint` widget in Settings → About, reachable from a top-level menu ([ADR-0003](0003-slint-ui-with-skia-wgpu.md)).
- Koma offers no plugin or scripting API: Slint's Royalty-free licence §3 does not permit distributing an application "that exposes the APIs, in part or in total, of the Software".
- Known consequences: `alass` (GPL-3.0) not usable; `libdvdread`/`libdvdnav` (GPL) not usable (DVD dropped anyway); TMDB attribution (logo + disclaimer) in About.

## Binaries under Slint's Royalty-free licence
**Owner decision (2026-12-03): option 1 — keep Royalty-free 2.0** (raised 2026-12-01). Koma's source code is MIT, but official binaries also
contain Slint under its Royalty-free 2.0 terms. Those terms do "not permit the use of the Software within Embedded
Systems" and forbid distributing an application that exposes Slint's APIs (§3, `slint-1.19.1/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md`).
A field-of-use restriction does not meet criterion 6 of the Open Source Definition ("must not restrict anyone from
making use of the program in a specific field of endeavor", https://opensource.org/osd, cited in the 2026-12-01
docs review). So the official binaries, taken as a whole, are not under an OSI-approved licence. This affects:
- eligibility for SignPath Foundation code signing, which requires an OSI-approved licence ([signing runbook](../release/signing.md); **[Verify]** with SignPath);
- packaging by Linux distributions with OSI or DFSG rules **[Verify]** per distribution;
- how Koma describes itself ("open-source player").

| Option | What it means | Cost |
|---|---|---|
| **1. Keep Royalty-free 2.0 (recommended)** | Source stays MIT; official binaries are MIT plus Slint's Royalty-free terms; Koma is described as "open-source (MIT) code" and the README states the binary terms | SignPath may refuse (then a paid signing option); some distributions may not package it |
| 2. Ship binaries with Slint under GPL-3.0 | Source stays MIT; official binaries become GPL-3.0 as a whole; every bundled component must be GPL-3.0-compatible (FFmpeg's LGPL "2.1 or later" **[Verify]**) | Reverses the "never allow GPL-3.0" rule above and AGENTS.md §1.8 |
| 3. Commercial Slint licence (`LicenseRef-Slint-Software-3.0`) | Proprietary terms from Slint's vendor | Cost and terms **[Verify]**; does not make binaries OSI either |

**Why option 1:** it matches the owner's choices so far (MIT, no GPL in any artefact), needs no
change of rules, and its costs only appear at signing or distribution time, where they can be handled then.

## Consequences
- Some functionality is reimplemented in Rust (subtitle auto-sync, Blu-ray parsing later).

## Alternatives considered
- Relicensing Koma as GPL to use GPL libraries: rejected — owner chose MIT.
