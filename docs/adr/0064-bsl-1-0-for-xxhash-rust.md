# ADR-0064: Boost Software License 1.0 for `xxhash-rust`

- **Status:** Accepted (2026-12-24)
- **Date:** 2026-12-24
- **Proposed by:** Gemini, during phase 1 step 8-8 (`feat/library-watch-and-probe`) · **Approval:** delegated per ADR-0010 / AGENTS.md §1.8
- **Related:** [ADR-0010](0010-licensing-policy.md), [ADR-0048](0048-bsl-1-0-for-windows-clipboard-deps.md)

## Context
`notify 9.0.1` (`CC0-1.0`, used by `koma-library::watch` for local folder watching) unconditionally depends on
`xxhash-rust 0.8.21` with feature `xxh3` (verified in Cargo's registry cache on 2026-12-24). `xxhash-rust` declares
`license = "BSL-1.0"` (Boost Software License 1.0).

- `BSL-1.0` is an OSI-approved, FSF Free/Libre permissive licence compatible with Koma's MIT source (matching the
  precedent established in [ADR-0048](0048-bsl-1-0-for-windows-clipboard-deps.md) for Slint's Windows clipboard
  crates).
- `BSL-1.0` is not in [ADR-0010](0010-licensing-policy.md)'s global allow list, so `cargo deny check licenses`
  rejects `xxhash-rust` without a crate-scoped exception.

## Decision
- Add a crate-scoped exception in `deny.toml` for `xxhash-rust` only:
  `{ crate = "xxhash-rust", allow = ["BSL-1.0"] }`.
- Keep ADR-0010's global allow list unchanged so any unrelated crate bringing `BSL-1.0` still requires review.

## Consequences
- `cargo deny check` passes across Linux, Windows and macOS with `notify 9.0.1`.
- Generated third-party licence notices include `BSL-1.0` for `xxhash-rust`.

## Alternatives considered
- Allowing `BSL-1.0` globally in `deny.toml`: broader than needed while only three specific crates use it.
- Disabling `xxhash-rust` via features: `notify 9.0.1` does not expose a feature flag to make `xxhash-rust` optional.
- Pinning an older `notify` release: would diverge from the current maintained release line.
