# Koma knowledge base

Start here. Read in this order when picking up work:

1. [Owner requirements](requirements/owner-requirements.md) — what the owner asked for (authoritative).
2. [Design doc](superpowers/specs/2026-12-01-koma-design.md) — the system design and scope.
3. [ADR index](adr/README.md) — every significant decision and why.
4. [Architecture overview](architecture/overview.md) — crates, threads, flows (living).
5. [Roadmap](roadmap.md) — phases and spikes.

| Area | Docs |
|---|---|
| Look & feel | [UI spec](design/ui-spec.md) · [Theme tokens](design/theme-tokens.md) · [Mockups](design/mockups/README.md) |
| Testing | [Strategy](testing/strategy.md) · [Coverage exclusions](testing/coverage-exclusions.md) · [Hardware matrix](testing/hardware-matrix.md) · [Sample media](testing/sample-media.md) |
| Integrations | [Third-party services](integrations/third-party-services.md) |
| Release | [Signing runbook](release/signing.md) |
| Vocabulary | [Glossary](glossary.md) |
| Rules for agents | [AGENTS.md](../AGENTS.md) |

Every crate also has its own `README.md` (purpose, public API, invariants, how to test).
