# Koma

An open-source (MIT), Rust-first desktop video player for Windows, macOS and Linux — beautiful library,
top-quality playback, fluid UI. *Koma* (コマ) is Japanese for a single frame of film.

**Status:** design phase — only a minimal `koma-app` binary and the packaging pipeline exist so far. See the [knowledge base](docs/README.md).
Repository: https://github.com/adhupraba/koma

- Test builds: the `koma-<label>` and `koma-flatpak` artefacts of the `package` and `flatpak` workflow runs on GitHub Actions (kept 14 days; unsigned). Releases are drafted by `release.yml` ([ADR-0034](docs/adr/0034-packaging-and-installers.md)).
- Design: [docs/superpowers/specs/2026-12-01-koma-design.md](docs/superpowers/specs/2026-12-01-koma-design.md)
- Look and feel: [design source](docs/design/README.md) (UI spec, theme tokens, interactive mock-up)
- Decisions: [docs/adr/](docs/adr/README.md)
- Progress: [docs/progress.md](docs/progress.md) · Roadmap: [docs/roadmap.md](docs/roadmap.md)
- Contributing (humans and AI agents): [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md)
- Security: [SECURITY.md](SECURITY.md) · Privacy: [docs/privacy.md](docs/privacy.md) · [Code of Conduct](CODE_OF_CONDUCT.md)

## License
Koma's source code is MIT — see [LICENSE](LICENSE). Third-party components keep their own licences (FFmpeg LGPL, dynamically
linked; Slint Royalty-free 2.0; Big Shoulders Display and Instrument Sans OFL-1.1; Phosphor MIT; others listed in the app's About → Licenses).
Metadata attribution (TMDB etc.) appears in the app's About screen.

**Note on binaries and forks:** Koma uses Slint under its Royalty-free 2.0 licence, which requires the "About
Slint" attribution to stay reachable from a top-level menu, does not cover embedded devices, and does not allow
distributing an application that exposes Slint's APIs. Official binaries therefore carry those terms next to
Koma's MIT licence: Koma's code is open source (MIT), and the binaries' extra terms are stated here (see
[ADR-0010](docs/adr/0010-licensing-policy.md#binaries-under-slints-royalty-free-licence)).
Forks must keep the attribution or obtain another Slint licence.
