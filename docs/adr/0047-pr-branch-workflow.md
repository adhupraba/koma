# ADR-0047: Pull-request branch workflow

- **Status:** Accepted (2026-12-14)
- **Date:** 2026-12-14
- **Proposed by:** Gemini · **Approval:** project owner, 2026-12-14
- **Supersedes:** [ADR-0011](0011-trunk-based-development.md) (Trunk-based development on main)
- **Related:** [ADR-0022](0022-spikes-outside-the-gated-workspace.md), [ADR-0030](0030-supply-chain-and-release-engineering.md), [ADR-0036](0036-review-requirement-with-one-maintainer.md), [ADR-0041](0041-mutation-gate-shards.md), [ADR-0042](0042-mutation-tests-with-nextest.md), [ADR-0044](0044-flatpak-check-on-every-pull-request.md), [CONTRIBUTING.md](../../CONTRIBUTING.md), [AGENTS.md](../../AGENTS.md)

## Context
[ADR-0011](0011-trunk-based-development.md) described Koma's workflow as trunk-based development on `main` with
short-lived pull requests and commit-level updates to `docs/progress.md`. In practice (December 2026), Koma does not
use trunk-based development: all work happens on pull-request branches, and `main` accepts changes only through
squash-merged pull requests.

Practice also established several rules that were only recorded in plans or agent memory:
- Plans split work into PR-sized batches bounded by the 600 s per-shard macOS mutation budget
  ([ADR-0041](0041-mutation-gate-shards.md) and [ADR-0042](0042-mutation-tests-with-nextest.md)) instead
  of pushing tiny 2–3 commit PRs.
- `main` requires ten GitHub Actions checks (`gate`, `mutants`, `package` on Linux, Windows and macOS, plus
  `flatpak`, [ADR-0044](0044-flatpak-check-on-every-pull-request.md)), resolved review threads and linear squash history.
- Each plan task is reviewed after completion, and every pull request gets an independent whole-branch review recorded as
  a PR comment ([ADR-0036](0036-review-requirement-with-one-maintainer.md)); deferred findings and status are updated in
  [`docs/progress.md`](../progress.md) per pull request rather than on every intermediate commit.
- On 2026-12-06 (restated 2026-12-10), the owner authorised AI agents to open and squash-merge pull requests directly
  once all required checks pass and the independent review is recorded on the PR.

## Decision
- **PR-branch development only.** Every change (code, docs, CI, configuration) is developed on a branch created from
  `main` (or in a sibling git worktree outside `/tmp`) and reaches `main` only through a squash-merged pull request.
- **Batched, budget-sized PRs.** Group related plan tasks onto one branch and push in batches sized to stay within the
  per-shard mutation budget (`cargo mutants --list --in-diff` when estimating size). Avoid force-pushes on open PRs.
- **Per-commit and per-PR gates.** Stage new `.rs` files (`git add`) and run `cargo xtask ci` before every branch
  commit; run `cargo xtask ci --base origin/main` before opening or updating the PR and paste the gate summary into
  [the PR template](../../.github/PULL_REQUEST_TEMPLATE.md).
- **Two-tier review and progress tracking.** Review each completed task for spec and quality compliance, then run an
  independent whole-branch review and post the review record as a comment on the PR. Update
  [`docs/progress.md`](../progress.md) (status and any deferred findings), affected crate `README.md` files, ADRs and
  [`docs/verify-register.md`](../verify-register.md) in the PR.
- **Squash commit hygiene.** Both branch commits and the PR squash commit message follow `AGENTS.md §6`. Never include
  AI chat session links (`claude.ai/code/session_…`, `Claude-Session:` trailers or equivalent) in commit messages, PR
  descriptions or comments.
- **Merge delegation.** Once all ten required CI checks are green, review threads are resolved and the independent review
  comment is posted, the agent may squash-merge the PR directly. Publishing release tags or non-draft releases still
  requires owner confirmation.

## Consequences
- `AGENTS.md`, `CLAUDE.md`, `GEMINI.md` and `CONTRIBUTING.md` describe PR-branch development rather than trunk-based
  development.
- Any human or AI contributor can follow the complete branch, review, gate and merge workflow from repository docs alone,
  without relying on agent-local memory.

## Alternatives considered
- Keep "trunk-based development" wording in `AGENTS.md` and `ADR-0011`: rejected by the owner (2026-12-14) —
  misleading because every change uses feature/PR branches and squash-merged pull requests.
