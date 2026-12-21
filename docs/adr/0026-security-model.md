# ADR-0026: Security model

- **Status:** Accepted; superseded in part by [ADR-0052](0052-subtitles-rendered-through-libass.md) (2026-12-20)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [SECURITY.md](../../SECURITY.md), [ADR-0029](0029-network-tls-and-credentials.md), [ADR-0030](0030-supply-chain-and-release-engineering.md), [ADR-0032](0032-ffmpeg-build-and-shipping.md)

## Context
Koma parses untrusted input (media containers, subtitles, NFO files, images, JSON from more than ten services and
from LAN servers) and ships C/C++ libraries with a steady history of security advisories (FFmpeg, dav1d, libass,
FreeType, HarfBuzz, FriBidi, SQLite, Skia). `cargo deny` covers RustSec advisories only. A public repository
that publishes binaries also distributes any exploitable decoder bug they contain.

## Decision
- **Threat model.**
  - *Assets:* the user's computer, credentials and tokens, the user's library and watch history.
  - *Attackers in scope:* crafted media, subtitle, NFO or image files (local or on a share); hostile or
    compromised LAN servers and shares; network attackers between Koma and a service; malicious or malformed
    responses from metadata services.
  - *Out of scope:* an attacker who already runs code as the user; physical access.
  - *Accepted risks:* demuxing and decoding run in-process, because zero-copy GPU frames need it
    ([ADR-0005](0005-zero-copy-hw-decode-into-wgpu.md)); API keys in binaries are extractable
    ([ADR-0009](0009-api-keys.md)).
- **Input limits** (values **[Call]**, tuned with real data; exceeding one is a handled error, never a panic):

  | Input | Handling and limit |
  |---|---|
  | Media containers and streams | FFmpeg with a minimal configuration and no network protocols ([ADR-0032](0032-ffmpeg-build-and-shipping.md)); probe results bounded (at most 256 streams, 1,000 chapters) |
  | Text subtitles (SRT, WebVTT, SSA/ASS, TTML, MicroDVD) | Koma's Rust parsers; at most 16 MiB per file; ASS rendering through libass |
  | XML (TTML, NFO) | no DTDs and no entity expansion; nesting depth at most 64; NFO at most 1 MiB |
  | Images (artwork, local poster files) | dimensions read from the header before decoding; at most 8,192 × 8,192 px and 32 MiB |
  | JSON from services and servers | at most 8 MiB per response; parsed into typed structs |
  | File names and paths | never passed to a shell; downloaded file names sanitised (no separators, no traversal) |
  | URLs from servers | only `https` and `http` are followed ([ADR-0029](0029-network-tls-and-credentials.md)) |

- **Fuzzing.** Every parser of untrusted input gets a `cargo-fuzz` target when it is written (filename parser,
  subtitle parsers, NFO, IEC 61937 packer input, probe-result mapping). A scheduled CI job runs them on a
  nightly toolchain outside the blocking gates; the corpus is seeded from synthetic samples; every crash becomes a
  regression test ([testing strategy](../testing/strategy.md)).
- **Patch deadline for bundled C/C++ libraries.** Their security advisories are checked weekly (scheduled CI job
  plus the projects' own security pages). A critical or high-severity issue reachable from untrusted input ships
  in a patch release within **14 days** of the upstream fix **[Call]**; others ship with the next release. RustSec
  advisories are checked daily ([ADR-0030](0030-supply-chain-and-release-engineering.md)).
- **Reaching users.** From phase 1 the "Check for updates" setting ([UI spec §2.8](../design/ui-spec.md#28-settings---settings-ctrl))
  asks GitHub Releases for a newer version and shows a notice; it installs nothing (self-update stays in phase 3).
  It is on by default, listed in the [privacy statement](../privacy.md), and off in offline mode **[Call]**.
- **Vulnerability disclosure.** [SECURITY.md](../../SECURITY.md): reports go through GitHub private vulnerability
  reporting (the "Report a vulnerability" button on the repository's Security → Advisories page; the owner enables
  it under Settings → Advanced Security, per GitHub Docs checked 2026-12-01). Acknowledgement within 7 days
  **[Call]**; coordinated disclosure; a GitHub security advisory is published with the fix.
- **Hardening rules.** `unsafe` only where [ADR-0019](0019-workspace-and-crate-boundaries.md) allows; FFI callbacks
  never unwind ([ADR-0031](0031-concurrency-and-lifecycle.md)); secrets and personal data are never logged
  ([ADR-0028](0028-diagnostics-without-telemetry.md)); credentials live in the OS store
  ([ADR-0029](0029-network-tls-and-credentials.md)); macOS builds use the hardened runtime
  ([ADR-0023](0023-release-signing-readiness.md)).

## Consequences
- Every parser ships with limits, a fuzz target and regression tests.
- Releases can be driven by upstream advisories, not only by features; the release process must allow a patch
  release from `main` at any time.

## Alternatives considered
- **Demux and decode in a separate sandboxed process:** stronger isolation, but it breaks zero-copy frame sharing
  and adds IPC per frame. Rejected for now; revisit if a decoder exploit appears in the wild.
- **No update notice until self-update (phase 3):** users of phase 1 and 2 builds would never hear about security
  fixes. Rejected.
