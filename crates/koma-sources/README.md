# koma-sources

Koma's media sources: where media files are read from, behind the `RandomAccess` stream of `koma-core`
([ADR-0026, security model](../../docs/adr/0026-security-model.md)). It depends only on `koma-core`. It grows step by step; so far it
holds the local source's safe path joining.

## Public API
- `check_windows_component(component) -> Result<(), SourceError>` — `Err(InvalidPath)` for a colon, one of
  `< > " | ? *`, a control character (U+0000 to U+001F), a trailing dot or space, or a reserved device name
  (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `COM¹ COM² COM³`, `LPT1`-`LPT9`, `LPT¹ LPT² LPT³`) with any
  extension, compared case-insensitively. Source: Microsoft "Naming Files, Paths, and Namespaces" (updated
  2025-04-11, checked 2026-12-10).

## Invariants
- Joining a `VPath` appends one component at a time and never leaves the root: `VPath` already excludes `..`,
  `.`, empty components, backslashes and a leading `/`. On Windows each component is also checked.
- Error messages carry no paths or other user data (ADR-0028).
- No `unsafe`, no panics in non-test code.

## How to test
`cargo test -p koma-sources`. The Windows rules are tested on every system because the check is a plain function
and `join` takes the `windows` flag as a parameter.
