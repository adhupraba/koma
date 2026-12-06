# Koma knowledge base

Start here. Read in this order when picking up work:

1. [Progress](progress.md) — where work stands and where to pick up.
2. [Owner requirements](requirements/owner-requirements.md) — what the owner asked for (authoritative), including pending decisions.
3. [Design doc](superpowers/specs/2026-12-01-koma-design.md) — the system design and scope.
4. [ADR index](adr/README.md) — every significant decision and why.
5. [Architecture overview](architecture/overview.md) — crates, layers, threads, flows (living).
6. [Roadmap](roadmap.md) — phases and spikes.

| Area | Docs |
|---|---|
| Look & feel | [Design source](design/README.md): [UI spec](design/ui-spec.md) · [Theme tokens](design/theme-tokens.md) · [Interactive mock-up](design/mockup/README.md) · [Slint mapping](design/slint-mapping.md) |
| Product qualities | [Platform requirements](platforms.md) · [Accessibility](accessibility.md) · [Internationalisation and fonts](i18n.md) · [Privacy and data flows](privacy.md) |
| Testing | [Strategy](testing/strategy.md) · [Performance budgets](testing/performance.md) · [Coverage exclusions](testing/coverage-exclusions.md) · [Hardware matrix](testing/hardware-matrix.md) · [Sample media](testing/sample-media.md) |
| Integrations | [Third-party services](integrations/third-party-services.md) |
| Release | [Signing runbook](release/signing.md) · [Supply chain and releases (ADR-0030)](adr/0030-supply-chain-and-release-engineering.md) |
| Open assumptions | [Verify register](verify-register.md) |
| Vocabulary | [Glossary](glossary.md) |
| Rules and community | [AGENTS.md](../AGENTS.md) · [CONTRIBUTING.md](../CONTRIBUTING.md) · [SECURITY.md](../SECURITY.md) · [Code of Conduct](../CODE_OF_CONDUCT.md) |

Every crate also has its own `README.md` (purpose, public API, invariants, how to test). Living documents are
dated where they state external facts; the [Verify register](verify-register.md) tracks what is still unconfirmed.
