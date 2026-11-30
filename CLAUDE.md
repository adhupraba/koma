# CLAUDE.md

@AGENTS.md

## Claude-specific notes
- AGENTS.md (imported above) is the canonical rulebook; this file only adds Claude Code specifics.
- New features follow brainstorm → spec (`docs/superpowers/specs/`) → plan (`docs/superpowers/plans/`) →
  test-driven implementation → verification before claiming completion.
- Code, commit messages, docs and ADRs are written in normal, complete English (terse chat styles do not
  apply to repository content).
- Commit messages follow AGENTS.md §6 exactly (short subject, at most 5 short bullets, then the required
  attribution trailer).
- Before claiming anything is done, run `cargo xtask ci` and report its actual output.
- When facts are uncertain (crate APIs, licences, provider terms), check sources and record them with a date.
