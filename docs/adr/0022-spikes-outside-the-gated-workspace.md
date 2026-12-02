# ADR-0022: Spikes outside the gated workspace

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
Phase 0 spikes are throwaway experiments (GPU interop, UI performance, HDR, audio). The owner requires every commit on `main` to be production-ready with 100% coverage.

## Decision
- Spike code lives in a git-ignored `spikes/` folder outside the Cargo workspace and the gates; it is never committed. The root `Cargo.toml` declares `exclude = ["spikes"]` (and each spike may declare its own empty `[workspace]`) so Cargo doesn't treat spikes as workspace members.
- Each spike ends with an ADR (or ADR update while Proposed) recording the question, setup, measurements and outcome; artefacts worth keeping (e.g. measurement tables) go into docs.
- Production code is rewritten test-first in the workspace; spike code is not copied in wholesale.

## Consequences
- `main` stays production-grade; spike knowledge is preserved in ADRs.

## Alternatives considered
- Spike branches: rejected — trunk-based, no long-lived branches.
- Spikes inside the workspace under the gates: rejected — multiplies cost of throwaway work.
