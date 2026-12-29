# Library scanner: design

Status: built on `feat/library-scan` under the owner's delegation, 2026-12-24. Part 8-6 of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [ADR-0012](../../adr/0012-segment-based-playable-model.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md),
[ADR-0026](../../adr/0026-security-model.md), [ADR-0027](../../adr/0027-data-lifecycle.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0062](../../adr/0062-item-keys-and-file-identity.md),
[ADR-0063](../../adr/0063-watch-history-follows-the-content.md), and [tables of library.db](2026-12-24-library-db-tables-design.md).

> **Note, 2026-12-29:** since step 11, pull request 7b, `scan_folder` is `scan_folders`, which scans several folders of one
> source and reads its files once, and a scan remembers at most 500,000 entries (files and folders of any kind)
> ([plan of pull request 7](../plans/2026-12-29-phase1-step11-7-sources-and-scans.md), Task 7 and D21).

## 1. Scope
`koma-core` gets the blocking traits `MediaSource`, `LibraryStore` and `LibraryWrite`, plus `Entry`, `EntryKind` and
`fakes::MemorySource`. `koma-sources` implements `MediaSource` for `LocalSource`. `koma-db` adds `film_for_part` and
implements `LibraryStore` and `LibraryWrite`. `koma-library` gets the scanner that walks a source or a single folder,
compares listings with known files, marks missing files before saving changes, classifies new video files and stores
them in batches.

| Not here | Where |
|---|---|
| Reading files for fingerprints, media probing, persistent job queue, matcher worker | jobs (8-7) |
| Live folder watching (`notify`), example program, scan speed measurement | watching (8-8) |
| SMB and other network sources | step 10 (after spike S6) |
| Screen wiring, progress events, playback guard | step 11 |

## 2. Interface
In `koma-core`:
- `EntryKind` and `Entry` (moved from `koma-sources`, re-exported there for compatibility).
- `MediaSource`: `list_with_stat(Option<&VPath>) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError>` and
  `open(&VPath, Interrupt) -> Result<Box<dyn RandomAccess>, SourceError>`.
- `StoreError` (`Damaged`, `Failed`), `LibraryStore`: `source_folders(SourceId)`, `files(SourceId)`, `write(now, change)`.
- `LibraryWrite`: `save_file`, `file_gone`, `listed`, `add_show`, `add_item`, `add_part`, `film_for_part`.

In `koma-db`:
- `LibraryBatch::film_for_part(file, part) -> Result<Option<ItemId>, DbError>` finds an existing film item that has
  `file` and can accept `part` (either a gone part with that number, or no part with that number in version 1).

In `koma-library::scan`:
```rust
pub fn is_video_file(name: &str) -> bool
pub fn is_ignored_folder(name: &str) -> bool
pub struct ScanReport {
    pub available: bool,
    pub complete: bool,
    pub added: usize,
    pub changed: usize,
    pub returned: usize,
    pub gone: usize,
    pub unavailable: usize,
    pub folder_errors: usize,
}
pub fn scan_source(
    source_id: SourceId,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError>
pub fn scan_folder(
    folder: &VPath,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError>
```

## 3. Rules
**Availability.** A source whose root listing fails, or returns empty although `library.db` already knows files in it
(such as an unmounted drive whose mount point is an empty directory), is unavailable: no file is marked gone, nothing is
written, and `listed` is not called. An empty root with no known files is available and complete.

**Walking [Call].**
- Walk iteratively (never recursively) up to `MAX_DEPTH = 64` folder levels (files directly inside a level-64 folder
  have 65 path components). Reaching the depth limit marks the scan incomplete so deeper known files stay untouched.
- Ignore hidden folders (names starting with `.`) and system folders (`$recycle.bin`, `system volume information`,
  `lost+found`, `@eadir`, `#recycle`, `@recycle`, `recycler`), compared ASCII case-insensitively.
- Skip folders left out by `source_folders`, comparing whole path components via `VPath::is_in`.
- Do not filter bonus folders such as `Extras` during the walk, because a show can be named `Extras` (`parse` sets
  `extra` only when the immediate parent matches and is not overridden).
- Ignore hidden files (names starting with `.`, including macOS AppleDouble `._*` files). Accept video files by ASCII
  case-insensitive extension **[Call]**: `mkv`, `mp4`, `m4v`, `mov`, `avi`, `webm`, `ts`, `m2ts`,
  `mts`, `mpg`, `mpeg`, `vob`, `wmv`, `asf`, `flv`, `f4v`, `ogv`, `3gp`, `3g2`, `mxf`, `rmvb`, `divx`, `wtv`.
- Never descend into `Link` or `LinkedFolder`, and never treat `Other`, `Link` or `LinkedFolder` as deleted. A known
  file below a `LinkedFolder`, or at or below a `Link` or `Other` entry, counts as unavailable and marks the scan
  incomplete. Unrelated `Other`, `Link` or `LinkedFolder` entries with no known file affected do not mark the scan
  incomplete.
- A known file that still exists on disk as a regular file but no longer matches `is_video_file` (or is hidden) is
  treated as unavailable rather than deleted, so existing rows are never dropped while their file is still present.
- A video file listed with `stat == None` marks the scan incomplete and counts as unavailable once (never marked gone).
- A failed subfolder listing increments `folder_errors`, marks the scan incomplete, and leaves every known file inside
  it untouched.
- Check `interrupt` before listing each subfolder and before each write batch.

**Diff and batching order.**
- Known files still present with the same `FileStat` are untouched and not re-parsed.
- Known files that were `gone` and appear again are marked returned and saved (`save_file`).
- Known files with a changed `FileStat` are saved (`save_file`, which clears their fingerprint hash).
- Missing files (whose full ancestor chain was listed without errors and where the component is absent, an intermediate
  component became a file, or the final component became a folder or linked folder) are marked gone (`file_gone`) **in
  batches first**, before any returned, changed or new files are written. That lets subsequent fingerprinting see moved
  files as gone rather than copies, and lets a replacing multi-part file take the gone part's slot.
- Write in batches of `BATCH_SIZE = 64` files **[Call]**.
- Call `listed(source_id, now)` only at the end of a complete, uninterrupted `scan_source`. `scan_folder` never calls
  `listed`.

**Classification of new files [Call].**
- Parse each new file with `koma_library::name::parse`.
- Bonus files and samples (`parsed.extra`) are ignored and not stored.
- Files with episodes attach to the show identified by `ItemKey::unmatched_show(&title::plain(&parsed.title), parsed.year)`.
  At most `MAX_EPISODES_PER_FILE = 16` episodes are created per file (clamped range). If the show title has no plain
  key, the file falls back to `ItemKind::Other` with its base file name.
- Files without episodes are classified as `ItemKind::Film` when the name is clear: `year.is_some()`, `part.is_some()`,
  or any release tag is present (`parsed.tags != Tags::default()`).
- Multi-part films (`part.is_some()`) group by `(group_folder, title::plain(&parsed.title), parsed.year)`, where
  `group_folder` is the parent folder or, when the immediate parent is a part folder such as `CD1`, the grandparent
  folder. Group lookup seeds from all known files in the source (even in `scan_folder`) and calls `film_for_part`.
- All other files are `ItemKind::Other` with their base file name as title.

**Single-folder scans (`scan_folder`).**
- Excluded or ignored folders return `available: true, complete: true` without touching the database.
- Gone detection applies only to known files inside the target folder.
- `scan_folder` checks the source root and every ancestor component (including the target folder itself) before calling
  `list_with_stat(Some(folder))`, so it never descends into a live `LinkedFolder` or a subfolder beneath one.

## 4. Known limits
- On Windows a drive mounted in a folder looks like a junction and is reported as `LinkedFolder`; the scanner does not
  descend into it.
- On Windows directory-listing size and time can be stale for hard links updated through another link.
- A symlink pointing to a dead network mount can hang `list_with_stat` inside the operating system; the scanner runs
  calls synchronously where callers isolate them off the UI thread.
- `koma-library` depends on `koma-core`, and its tests also use `koma-db` and `koma-sources` as dev-dependencies.
- A source whose files are moved from one path to another is recorded as gone + added by the scanner; recognising the
  move by fingerprint happens when job 8-7 stores fingerprints.

## 5. Tests
Unit tests in `koma-core` (`MemorySource`), `koma-sources` (`MediaSource` trait forwarding), `koma-db` (`film_for_part`,
trait forwarding, authorizer failure injection, decomposed Korean show title in `queries/tests.rs`), and
`koma-library::scan` (availability, empty root, recursion limit, ignored and excluded folders, `Extras` show folder,
links and `Other` entries, `File(None)` single-counting, subfolder errors, interrupts, diff ordering, multi-part
grouping including `CD1` subfolders and replacing a gone part, `scan_folder` deletion vs offline vs race, error
propagation, and an end-to-end test with `LocalSource` and `Databases`). No coverage exclusions.
