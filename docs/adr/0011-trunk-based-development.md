# ADR-0011: Trunk-based development on main

- **Status:** Accepted — merge model: short-lived pull requests (owner decision 2026-12-03); superseded in part by [ADR-0036](0036-review-requirement-with-one-maintainer.md) (code-owner review ruleset)
- **Date:** 2026-12-01; merge model decided 2026-12-03
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03
- **Related:** [ADR-0030](0030-supply-chain-and-release-engineering.md), [CONTRIBUTING.md](../../CONTRIBUTING.md)

## Context
Owner requirement: trunk-based development on `main`; "each commit should be production ready. the quality must
be maintained at high standards" ([owner requirements §5](../requirements/owner-requirements.md#5-engineering-process)).
Whether that rules out short-lived pull requests was not discussed; an earlier version of this ADR recorded pull
requests as "rejected by the owner", which the owner requirements do not show. Trunk-based development, as
described at trunkbaseddevelopment.com, includes short-lived feature branches when they are integrated after
review (https://trunkbaseddevelopment.com/short-lived-feature-branches/, cited in the 2026-12-01 docs review).
With direct commits, the local gate runs on one OS before a commit, and CI checks the other two only after the
push. On 2026-12-03 the owner chose short-lived pull requests.

## Decision
- `main` is the only long-lived branch. Every change, the owner's and Claude's included, goes through a short-lived
  branch and a pull request that is merged the same day where possible.
- Every commit passes `cargo xtask ci` before it is made: fmt, clippy, tests, coverage, mutants on diff, coverage-exclusions check, token lint, `cargo deny`, docs checks — and updates the docs/ADRs it affects.
- CI on **GitHub-hosted runners** (Linux, Windows, macOS; free for public repositories) runs the gate on every pull request and every push to `main`; GPU/HDR/audio checks that hosted runners can't do run locally on the owner's machines; a red `main` is fixed immediately (fix-forward or revert).
- Two rulesets on `main`, created together with CI in phase 1 step 1:
  1. **Main protection** (no bypass): changes only through pull requests; required checks — `cargo xtask ci` on
     Linux, Windows and macOS; linear history; no force pushes or deletion.
  2. **Code-owner review** (the owner may bypass it, for pull requests only): approval from
     [CODEOWNERS](../../.github/CODEOWNERS) for `unsafe` modules, CI and release workflows, licence policy
     (`deny.toml`, [ADR-0010](0010-licensing-policy.md)) and security files ([SECURITY.md](../../SECURITY.md),
     [ADR-0026](0026-security-model.md)). GitHub does not let the author of a pull request approve it, so without
     the bypass the owner's own pull requests could never merge; the bypass skips only this ruleset, never the
     required checks (V-62, confirmed 2026-12-06).
- An independent review (human or a separate AI reviewer) is recorded on each pull request.
- Conventional Commits messages, crisp per AGENTS.md §6 (subject + at most 5 short bullets); `Cargo.lock` committed.
- Spikes never land on `main` as code (ADR-0022).
- Until CI and the rulesets exist, changes still go through pull requests, with the local gate output (once
  `xtask` exists) pasted into the pull request.

## Consequences
- Once the rulesets are in place, every commit on `main` has passed the gate on all three tier-1 OSes.
- Merges wait for CI (about the 30-minute budget of [ADR-0030](0030-supply-chain-and-release-engineering.md));
  small pull requests keep the wait short.
- Contributors' changes to `unsafe`, CI, licence and security files need the owner's review.

## Alternatives considered
- Direct commits to `main`, with CI after the push: rejected by the owner (2026-12-03) — two of three tier-1 OSes
  would be checked only after the push, and `unsafe` code would get no second reviewer.
- Long-lived feature branches: rejected — conflicts with trunk-based development.
