# ADR-0001: Record architecture decisions

- **Status:** Accepted
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)

## Context
The owner wants a knowledge base so any human or AI agent can continue the work without reading the whole codebase.

## Decision
- Significant decisions are recorded as ADRs in `docs/adr/NNNN-slug.md` with: Status, Date, Proposed by and Approval, an optional **Related** line (linked ADRs and documents), Context, Decision, Consequences, Alternatives considered. A spike-gated ADR also has a **Spike results** section.
- Lifecycle: **Proposed** → **Accepted** (owner approval, or spike outcome where the ADR says so) → optionally **Superseded by ADR-XXXX**.
- A Proposed ADR may be edited freely. An Accepted ADR is never rewritten; changing it means writing a new ADR that supersedes it, and both get links to each other.
- The index lives in `docs/adr/README.md`.

## Consequences
- Any change that alters architecture or a policy, or adds a notable dependency, adds a new ADR (or supersedes one) in the same commit (the same trigger as AGENTS.md §2.2). Public crate APIs are documented in each crate's `README.md`.
- Agents read the ADR index before designing anything.

## Alternatives considered
- Decisions only in commit messages or chat: rejected — not discoverable.
