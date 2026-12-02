# ADR-0008: Testing: 100% functional coverage via coverage + mutation gates

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner requires 100% functional unit coverage from the first commit — "not just line coverage for the sake of it" — with exclusions only for genuinely untestable code.

## Decision
- Test-first; tests named after behaviours.
- Gate 1: `cargo llvm-cov` 100% lines + regions on testable code.
- Gate 2: `cargo mutants` — zero missed mutants on changed code (full run scheduled).
- Humble-object rule: code touching FFI/OS/GPU/network is split into pure logic (fully tested) and thin adapters with no branching. Only adapters may be excluded, each file listed with its reason in `docs/testing/coverage-exclusions.md`; `xtask` verifies the list matches the exclusion regex.
- Generated code (Slint build output in `OUT_DIR`, bindgen bindings) is excluded by path and listed.
- Exclusions work per file on stable Rust (function-level `#[coverage(off)]` is unstable; cargo-llvm-cov README, checked 2026-12-01 in the docs review), so every humble object lives in its own file.
- UI: view-models in Rust; Slint components via the headless testing backend. `.slint` files hold no decision logic beyond binding view-model properties, because llvm-cov cannot measure it; reviews enforce this.
- Coverage is enforced per OS: each CI runner gates the code compiled for its OS, so `cfg(target_os)` code is measured where it runs.
- "Changed code" for mutation testing is the diff of the change being committed against `HEAD`; `xtask` writes it to a file for `cargo mutants --in-diff` (which takes a diff file, mutants.rs, checked 2026-12-01 in the docs review) and enforces a time budget; full runs are scheduled ([ADR-0030](0030-supply-chain-and-release-engineering.md)).
- Parsers of untrusted input also get fuzz targets ([ADR-0026](0026-security-model.md)); fuzzing runs on a schedule and does not count toward coverage.
- Integration tests (real FFmpeg, sample media, GPU) run separately and don't count toward unit coverage.
- Spike code is outside the gates (ADR-0022).

## Consequences
- Mutation testing makes assertion-free tests fail the gate.
- Slower commits; mitigated by diff-scoped mutation runs.

## Alternatives considered
- Line coverage alone: rejected — the owner explicitly asked for functional coverage.
- Lower thresholds (e.g. 90%): rejected — owner requirement is 100% of testable code.
