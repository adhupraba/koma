# Koma

An open-source (MIT), Rust-first desktop video player for Windows, macOS and Linux — beautiful library,
top-quality playback, fluid UI. *Koma* (コマ) is Japanese for a single frame of film.

**Status:** design phase — no application code yet. See the [knowledge base](docs/README.md).
Repository: https://github.com/adhupraba/koma

- Design: [docs/superpowers/specs/2026-12-01-koma-design.md](docs/superpowers/specs/2026-12-01-koma-design.md)
- Decisions: [docs/adr/](docs/adr/README.md)
- Roadmap: [docs/roadmap.md](docs/roadmap.md)
- Contributing (humans and AI agents): [AGENTS.md](AGENTS.md)

## License
MIT — see [LICENSE](LICENSE). Third-party components keep their own licences (FFmpeg LGPL, dynamically
linked; Slint Royalty-free 2.0; Inter OFL-1.1; Phosphor MIT; others listed in the app's About → Licenses).
Metadata attribution (TMDB etc.) appears in the app's About screen.

**Note for forks:** Koma uses Slint under its Royalty-free 2.0 licence, which requires the "About Slint"
attribution to stay reachable from a top-level menu and does not cover embedded devices. Forks must keep
the attribution or obtain another Slint licence.
