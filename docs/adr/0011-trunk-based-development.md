# ADR-0011: Trunk-based development on main

- **Status:** Proposed — merge model: **owner decision pending** (below)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)
- **Related:** [ADR-0030](0030-supply-chain-and-release-engineering.md), [CONTRIBUTING.md](../../CONTRIBUTING.md)

## Context
Owner requirement: trunk-based development on `main`; "each commit should be production ready. the quality must
be maintained at high standards" ([owner requirements §5](../requirements/owner-requirements.md#5-engineering-process)).
Whether that rules out short-lived pull requests was not discussed; an earlier version of this ADR recorded pull
requests as "rejected by the owner", which the owner requirements do not show. Trunk-based development, as
described at trunkbaseddevelopment.com, includes short-lived feature branches when they are integrated after
review (https://trunkbaseddevelopment.com/short-lived-feature-branches/, cited in the 2026-12-01 docs review).
Today the local gate runs on one OS before a commit, and CI checks the other two only after the push.

## Decision (in force until the owner decides)
- Small, complete commits on `main`; no long-lived branches.
- Every commit passes `cargo xtask ci` before it is made: fmt, clippy, tests, coverage, mutants on diff, coverage-exclusions check, token lint, `cargo deny`, docs checks — and updates the docs/ADRs it affects.
- CI on **GitHub-hosted runners** (Linux, Windows, macOS; free for public repositories) re-runs the gate on every push; GPU/HDR/audio checks that hosted runners can't do run locally on the owner's machines; a red `main` is fixed immediately (fix-forward or revert).
- Conventional Commits messages, crisp per AGENTS.md §6 (subject + at most 5 short bullets); `Cargo.lock` committed.
- Spikes never land on `main` as code (ADR-0022).

## Proposal: merge model (owner decision pending)
**Status: owner decision pending (raised 2026-12-01).** Recommended change, still trunk-based:
- Every change goes through a short-lived branch and a pull request that is merged the same day where possible.
- A ruleset on `main`: no direct pushes, linear history, and required checks — `cargo xtask ci` on Linux, Windows
  and macOS — so no commit reaches `main` untested on any tier-1 OS.
- [CODEOWNERS](../../.github/CODEOWNERS) requires the owner's approval for changes to `unsafe` modules, CI and
  release workflows, licence policy (`deny.toml`, [ADR-0010](0010-licensing-policy.md)) and security files ([SECURITY.md](../../SECURITY.md), [ADR-0026](0026-security-model.md)).
- An independent review (human or a separate AI reviewer) is recorded on each pull request.

If the owner keeps direct pushes instead, this ADR adds an explicit rule — a red `main` is reverted within one
hour — and records the remaining risk (two of three tier-1 OSes are checked only after the push; `unsafe` code is
not reviewed by a second party).

## Consequences
- Today: fast integration; discipline enforced by the local gate on one OS.
- With the proposal: every commit on `main` has passed the gate on all three OSes; merges wait for CI (about the
  30-minute budget of [ADR-0030](0030-supply-chain-and-release-engineering.md)).

## Alternatives considered
- Long-lived feature branches: rejected — conflicts with trunk-based development.
- Direct commits without CI gating: the current model; see the proposal above.
