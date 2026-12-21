# koma-sources

Koma's media sources: where media files are read from, behind the `RandomAccess` stream of `koma-core`
([ADR-0026, security model](../../docs/adr/0026-security-model.md)). It depends only on `koma-core`. It grows step by step; so far it
holds the local file source and its safe path joining.

## Public API
- `check_windows_component(component) -> Result<(), SourceError>` — `Err(InvalidPath)` for a colon, one of
  `< > " | ? *`, a control character (U+0000 to U+001F), a trailing dot or space, or a reserved device name
  (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `COM¹ COM² COM³`, `LPT1`-`LPT9`, `LPT¹ LPT² LPT³`) with any
  extension, compared case-insensitively. Source: Microsoft "Naming Files, Paths, and Namespaces" (updated
  2025-04-11, checked 2026-12-10).
- `LocalSource::new(root)` and `open(&VPath, Interrupt) -> Result<LocalFile, SourceError>` — a missing file (also when a
  folder name in the path is a file) or one that is not a regular file is `NotFound`; on Windows an unsafe name is `InvalidPath`. Choosing the source by
  `path.source()` is the caller's job.
- `EntryKind` (`File` or `Folder`) and `Entry { name, kind }`.
- `LocalSource::list(&self, dir: Option<&VPath>) -> Result<Vec<Entry>, SourceError>` — `None` lists the source
  root (a `VPath` cannot name the root) and `Some(dir)` lists that directory below the root. Entries are sorted
  by byte-wise name order; non-UTF-8 names are skipped. Joining and the Windows component check match `open`: an
  unsafe Windows name is `InvalidPath`, and a missing or non-directory path (including a path below a file) is
  `NotFound`. Errors carry no paths.
- `LocalFile` implements `RandomAccess` with positional reads (`FileExt::read_at` on Unix, `seek_read` on Windows)
  and reports the current size from the file's metadata.
- `read_retrying(interrupt, read)` — checks the flag before each attempt, retries the system's `Interrupted`,
  maps other errors with `SourceError::from`.

## Invariants
- Joining a `VPath` appends one component at a time and never leaves the root: `VPath` already excludes `..`,
  `.`, empty components, backslashes and a leading `/`. On Windows each component is also checked.
- Symbolic links are not followed while listing: `DirEntry::file_type()` reports the link itself, so a
  symbolic link to a folder is listed as `EntryKind::File`. The step 6d caller must therefore attempt
  `list` on any entry whose name equals `Subs` case-insensitively, regardless of `EntryKind`, listing it
  by the entry's own name, so a symbolic link to a `Subs` folder is still discovered; listing that path
  directly resolves the link and returns its entries.
- Known limit: a call (open, read or size) that hangs inside the operating system (a dead mount) cannot be
  interrupted, so ADR-0031's bound does not hold for it; the same applies to `list` and reading a directory.
  `koma-player` must not block stop, seek or shutdown on a local open, read, size or directory-listing call.
- Error messages carry no paths or other user data (ADR-0028).
- No `unsafe`, no panics in non-test code.

## How to test
`cargo test -p koma-sources`. The Windows rules are tested on every system because the check is a plain function
and `join` takes the `windows` flag as a parameter.
