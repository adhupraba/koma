# ADR-0001: Record architecture decisions

- **Status:** Proposed
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner (pending)

## Context
The owner wants a knowledge base so any human or AI agent can continue the work without reading the whole codebase.

## Decision
- Significant decisions are recorded as ADRs in `docs/adr/NNNN-slug.md` with: Status, Date, Context, Decision, Consequences, Alternatives considered.
- Lifecycle: **Proposed** → **Accepted** (owner approval, or spike outcome where the ADR says so) → optionally **Superseded by ADR-XXXX**.
- A Proposed ADR may be edited freely. An Accepted ADR is never rewritten; changing it means writing a new ADR that supersedes it, and both get links to each other.
- The index lives in `docs/adr/README.md`.

## Consequences
- Any change that alters architecture, a policy, a public crate API or adds a notable dependency adds a new ADR (or supersedes one) in the same commit.
- Agents read the ADR index before designing anything.

## Alternatives considered
- Decisions only in commit messages or chat: rejected — not discoverable.
