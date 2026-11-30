# ADR-0008: Testing: 100% functional coverage via coverage + mutation gates

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The owner requires 100% functional unit coverage from the first commit — "not just line coverage for the sake of it" — with exclusions only for genuinely untestable code.

## Decision
- Test-first; tests named after behaviours.
- Gate 1: `cargo llvm-cov` 100% lines + regions on testable code.
- Gate 2: `cargo mutants` — zero missed mutants on changed code (full run scheduled).
- Humble-object rule: code touching FFI/OS/GPU/network is split into pure logic (fully tested) and thin adapters with no branching. Only adapters may be excluded, each file listed with its reason in `docs/testing/coverage-exclusions.md`; `xtask` verifies the list matches the exclusion regex.
- Generated code (Slint build output in `OUT_DIR`, bindgen bindings) is excluded by path and listed.
- UI: view-models in Rust; Slint components via the headless testing backend.
- Integration tests (real FFmpeg, sample media, GPU) run separately and don't count toward unit coverage.
- Spike code is outside the gates (ADR-0022).

## Consequences
- Mutation testing makes assertion-free tests fail the gate.
- Slower commits; mitigated by diff-scoped mutation runs.

## Alternatives considered
- Line coverage alone: rejected — the owner explicitly asked for functional coverage.
- Lower thresholds (e.g. 90%): rejected — owner requirement is 100% of testable code.
