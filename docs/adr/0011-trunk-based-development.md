# ADR-0011: Trunk-based development on main

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
Owner decision: work directly on `main`; each commit production-ready; high quality standards.

## Decision
- Small, complete commits directly on `main`; no long-lived branches.
- Every commit passes `cargo xtask ci` before it is made: fmt, clippy, tests, coverage, mutants on diff, coverage-exclusions check, token lint, `cargo deny`, docs checks — and updates the docs/ADRs it affects.
- CI on **GitHub-hosted runners** (Linux, Windows, macOS; free for public repositories) re-runs the gate on every push; GPU/HDR/audio checks that hosted runners can't do run locally on the owner's machines; a red `main` is fixed immediately (fix-forward or revert).
- Conventional Commits messages, crisp per AGENTS.md §6 (subject + at most 5 short bullets); `Cargo.lock` committed.
- Spikes never land on `main` as code (ADR-0022).

## Consequences
- Fast integration; discipline enforced by the local gate.

## Alternatives considered
- Feature branches + pull requests: rejected by the owner (trunk-based).
