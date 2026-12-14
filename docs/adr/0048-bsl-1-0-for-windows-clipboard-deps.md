# ADR-0048: Boost Software License 1.0 for Slint's Windows clipboard crates

- **Status:** Accepted (2026-12-14)
- **Date:** 2026-12-14
- **Proposed by:** Gemini, from the whole-branch review of phase 1 step 5a (PR 5a-4) · **Approval:** delegated per ADR-0010 / AGENTS.md §1.8
- **Related:** [ADR-0003](0003-slint-ui-with-skia-wgpu.md), [ADR-0010](0010-licensing-policy.md), [ADR-0033](0033-ffmpeg-raw-bindings.md), [ADR-0039](0039-ncsa-for-the-fuzz-crate.md)

## Context
Slint 1.19.1 (`i-slint-backend-winit 1.19.1`) depends on `arboard 3.7.0` for clipboard integration, which on Windows
pulls in `clipboard-win 5.5.0` and `error-code 3.4.0` (checked in the published crate sources in Cargo's registry cache
on 2026-12-14). Both crates declare `license = "BSL-1.0"` (Boost Software License 1.0).

- `BSL-1.0` is an OSI-approved, FSF-approved permissive licence compatible with Koma's MIT source (it does not even
  require reproducing the licence notice in binary-only redistributions, though Koma includes all Rust crate licences in
  its generated third-party notices).
- `BSL-1.0` is not in [ADR-0010](0010-licensing-policy.md)'s enumerated allow list, so `cargo deny check licenses`
  rejects `clipboard-win` and `error-code` without an explicit exception.

## Decision
- Add crate-scoped `BSL-1.0` exceptions in `deny.toml` for `clipboard-win` and `error-code` only:
  `{ crate = "clipboard-win", allow = ["BSL-1.0"] }` and `{ crate = "error-code", allow = ["BSL-1.0"] }`.
- Keep ADR-0010's global allow list unchanged so any unrelated crate bringing `BSL-1.0` still goes through review.

## Consequences
- `cargo deny check` passes across Linux, Windows and macOS with Slint 1.19.1's `backend-winit` dependency tree.
- Third-party licence notices generated for Windows releases include `BSL-1.0` for `clipboard-win` and `error-code`.

## Alternatives considered
- Allowing `BSL-1.0` globally in `deny.toml`: broader than needed while only these two transitive Windows crates use it.
- Disabling clipboard support in Slint: `i-slint-backend-winit` does not expose a feature flag to drop `clipboard-win`
  on Windows without forking Slint.
