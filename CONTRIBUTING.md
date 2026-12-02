# Contributing to Koma

Thank you for your interest. Koma is in its **design phase**: there is no application code yet, and the first
code lands as phase 1 of the [roadmap](docs/roadmap.md).

## Read first
- [AGENTS.md](AGENTS.md) is the rulebook for every contributor, human or AI: non-negotiables, workflow, Rust and UI
  rules, commit messages.
- [docs/README.md](docs/README.md) is the knowledge base: owner requirements, design doc, ADRs, design source.
- [Code of Conduct](CODE_OF_CONDUCT.md).

## Licence of contributions
Koma is MIT-licensed. By contributing you agree that your contribution is licensed under the same
[MIT licence](LICENSE). Do not add code or assets under other licences except dependencies allowed by
[ADR-0010](docs/adr/0010-licensing-policy.md).

## Development setup
- Rust: install `rustup`; the toolchain will be pinned in `rust-toolchain.toml` (created with the workspace), and
  `rustup` installs that version automatically.
- FFmpeg development libraries per OS and other native dependencies: documented in the `koma-ffmpeg` README when
  that crate exists ([ADR-0032](docs/adr/0032-ffmpeg-build-and-shipping.md)).
- API keys for local builds: copy `.env.example` to `.env` and fill in your own keys; never commit them
  ([ADR-0009](docs/adr/0009-api-keys.md)). Without keys, only the online features are disabled.
- Before every commit: `cargo xtask ci` (format, lint, tests, coverage, mutation testing on the diff, token lint,
  licence and advisory checks, docs checks). All gates must pass.

## Making a change
1. Read the relevant docs and ADRs; for an architecture or policy change, write or supersede an ADR first.
2. Write failing tests, then the code (100 % functional coverage, [ADR-0008](docs/adr/0008-testing-and-coverage.md)).
3. Update the docs in the same change.
4. Commit messages follow AGENTS.md §6.
5. Every change, the maintainers' included, reaches `main` through a short-lived pull request; the template lists
   the checks, and CI runs the gate on Linux, Windows and macOS ([ADR-0011](docs/adr/0011-trunk-based-development.md)).

## Please never
- commit personal data, reference screenshots, third-party artwork or media files;
- name or imitate other products in code, docs or commit messages;
- add GPL or AGPL code.

## Reporting problems
- Bugs and feature ideas: use the issue templates. For bugs, attach the diagnostics bundle from Settings → About
  once it exists, and check it first.
- Security problems: follow [SECURITY.md](SECURITY.md), never a public issue.
