# ADR-0036: Review requirement with one maintainer

- **Status:** Accepted (2026-12-06)
- **Date:** 2026-12-06
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-06
- **Supersedes:** [ADR-0011](0011-trunk-based-development.md) in part (the code-owner review ruleset)
- **Related:** [CONTRIBUTING.md](../../CONTRIBUTING.md), [CODEOWNERS](../../.github/CODEOWNERS)

## Context
The "code owner review" ruleset required one approval on every pull request (from a code owner on paths in CODEOWNERS)
and let repository admins bypass it on pull requests ([ADR-0011](0011-trunk-based-development.md)). GitHub does not let
the author of a pull request approve it, and one person has write access. A ruleset bypass has to be used explicitly on
each merge (`gh pr merge --admin`), which Claude Code's auto mode refuses as bypassing oversight. So pull requests could
not be merged unless the owner merged each one by hand.

## Decision
- The "code owner review" ruleset (id 28830150) is set to `disabled`. Its definition stays in
  `.github/rulesets/code-owner-review.json` so it can be enabled again.
- "main protection" is unchanged: pull requests only, squash merges, linear history, resolved review threads, the three
  required checks, no bypass.
- The independent review (a human or a separate AI reviewer) is still recorded on every pull request before it is
  merged ([ADR-0011](0011-trunk-based-development.md)). This is a process rule; GitHub does not enforce it.
- When a second person gets write access, set the ruleset back to `active`.

## Consequences
- Anyone with write access (today only the owner) can merge once the required checks pass.
- Contributors without write access still need the owner to merge their pull requests.
- The CODEOWNERS paths (`unsafe` modules, CI and release workflows, `deny.toml` and licence policy, security files)
  are no longer gated by GitHub; the recorded independent review is the only control until the ruleset is active again.

## Alternatives considered
- Keep the bypass and have the owner merge every pull request by hand: rejected by the owner.
- Zero required approvals inside an active ruleset: same effect, but it hides the intent.
- A second account or bot that approves: a reviewer in name only.
