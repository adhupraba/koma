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
- `Entry { name, kind }` with `EntryKind`: `File`, `Folder`, `LinkedFolder` or `Other` (a link that leads nowhere, a
  socket or device, or an entry whose type cannot be read).
- `LocalSource::list(&self, dir: Option<&VPath>) -> Result<Vec<Entry>, SourceError>` — `None` lists the source
  root (a `VPath` cannot name the root) and `Some(dir)` lists that directory below the root. Entries are sorted
  by byte-wise name order; non-UTF-8 names are skipped. Joining and the Windows component check match `open`: an
  unsafe Windows name is `InvalidPath`, and a missing or non-directory path (including a path below a file) is
  `NotFound`. Errors carry no paths.
- `LocalSource::list_with_stat(dir) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError>` — the same listing with
  `FileStat { size, modified }` of every `File`, for detecting changes. It is `None` for other kinds and for a file
  whose metadata cannot be read. It is separate from `list` because it costs a system call per file on Unix, which
  looking for sidecars does not need. Both block, so call them off the UI thread.
- `LocalFile` implements `RandomAccess` with positional reads (`FileExt::read_at` on Unix, `seek_read` on Windows)
  and reports the current size from the file's metadata.
- `read_retrying(interrupt, read)` — checks the flag before each attempt, retries the system's `Interrupted`,
  maps other errors with `SourceError::from`.

## Invariants
- Joining a `VPath` appends one component at a time and never leaves the root: `VPath` already excludes `..`,
  `.`, empty components, backslashes and a leading `/`. On Windows each component is also checked.
- A link (a symbolic link, or a junction on Windows) counts as what it leads to, and its size and time are those of the
  target. A link to a folder is `LinkedFolder` and not `Folder`, because following such links while walking a tree can
  go in circles; listing its path returns the folder's entries.
- One entry never fails a listing: if its type or metadata cannot be read, it stays in the list as `Other` or without a
  `FileStat`. If reading the directory itself fails, the listing fails, so a name missing from a listing is really
  gone (or not valid UTF-8).
- On Windows the size and time of a file that is no link come from the directory listing. In rare cases or on a heavily
  loaded system NTFS may give values there that are not current. Source: Microsoft "FindFirstFileW function" (updated
  2025-07-01, checked 2026-12-24).
- Known limit: a call (open, read or size) that hangs inside the operating system (a dead mount) cannot be
  interrupted, so ADR-0031's bound does not hold for it; the same applies to `list` and `list_with_stat`, also when
  a link in the directory leads to a dead mount.
  `koma-player` must not block stop, seek or shutdown on a local open, read, size or directory-listing call.
- Error messages carry no paths or other user data (ADR-0028).
- No `unsafe`, no panics in non-test code.

## How to test
`cargo test -p koma-sources`. The Windows rules are tested on every system because the check is a plain function
and `join` takes the `windows` flag as a parameter.
