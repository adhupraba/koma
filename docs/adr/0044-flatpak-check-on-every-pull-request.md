# ADR-0044: The Flatpak check runs on every pull request and is required

- **Status:** Accepted
- **Date:** 2026-12-13
- **Proposed by:** project owner · **Approval:** project owner, 2026-12-13
- **Related:** supersedes the Flatpak trigger in [ADR-0034](0034-packaging-and-installers.md) (Consequences: "Flatpak
  builds when packaging inputs change and on `main`"); refines [ADR-0011](0011-trunk-based-development.md) (required
  checks)

## Context
`flatpak.yml` ran on pull requests only when they changed `packaging/flatpak/**`, `crates/koma-app/**`,
`Cargo.toml`, `Cargo.lock` or the workflow, and on every push to `main`. A path-filtered workflow cannot be a
required check: on a pull request that it skips, the check never reports, and the merge would wait for it forever.
So a change that broke the bundle in a way the filter did not foresee, such as a new file the app needs at run time
in another crate, was found only after it reached `main`. The owner asked on 2026-12-13 for the check on every pull
request and for it to be required. It takes about 2 minutes on one Linux runner (#35: 1 min 48 s), less than the
other required checks, so it does not slow a merge.

## Decision
- `flatpak.yml` runs on every pull request, without a path filter, and still on every push to `main`.
- The ruleset "main protection" requires the check `flatpak` (GitHub Actions, app 15368), next to `gate`,
  `mutants` and `package` on each OS: ten required checks.

## Consequences
- A bundle that does not build, validate or start blocks the merge.
- Each pull request uses one more Linux runner for about 2 minutes.
