# koma-library

What the files of a source are. It holds the file name parser
([design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md)), the matcher's scoring
([design](../../docs/superpowers/specs/2026-12-24-match-scoring-design.md)), and the source scanner
([design](../../docs/superpowers/specs/2026-12-24-library-scanner-design.md)). It depends on `koma-core`,
`icu_normalizer` and `icu_properties` (Slint brings both ICU crates into the program anyway).

## Public API
- `name::parse(path) -> ParsedName` reads a file's path, relative to its source, with `/` between folders and with the
  extension: title, year, `Episodes` (season, first, last), episode title, part, whether it is a bonus file, checksum and
  `Tags` (resolution, `Source`, `VideoCodec`, bit depth, `AudioCodec`, `Edition`, release group).
- `name::MAX_NAME_BYTES`: 1,024, the most that is read of one file or folder name
  ([ADR-0026](../../docs/adr/0026-security-model.md)).
- `score::decide(name, candidates) -> Decision` says which search result (`Candidate`: title, original title, year, `Kind`)
  is the film or show of a `ParsedName`, or that it needs review. The caller leaves out bonus files
  (`extra`), gives each film or show once and gives all results, not a cut-off list. Only equal titles are accepted.
- `score::score(name, candidate)`: how well one result fits, from 0 to 100.
- `scan::is_video_file(name)` and `scan::is_ignored_folder(name)`: whether a file or folder name is accepted by the scanner.
- `scan::scan_source(source_id, media, store, now, interrupt) -> ScanReport`: walks a source iteratively, marks missing
  files before writing changes, classifies new video files in batches, and calls `listed` only when complete.
- `scan::scan_folder(folder, media, store, now, interrupt) -> ScanReport`: scans one folder without calling `listed`,
  checking the source root and ancestor chain when the folder reports `NotFound`.

## Invariants
- `name`, `score` and `title` are pure: no IO, no clock, no logging, so no names reach a log (ADR-0028).
- `scan` reaches files and the database only through `koma_core::{MediaSource, LibraryStore}` (`StoreError`,
  ADR-0019) and emits no logs or paths (ADR-0028).
- An empty root listing on a source with known files, or a failed root listing, is treated as unavailable and writes
  nothing. Links and `Other` entries are never followed and never treated as deleted. Missing files are marked gone
  before returned, changed or new files are saved.
- Never panics. `title` is empty only when the path names nothing.
- The file's own name wins over its folders, except for a short form of a film or episode that its folder names in full;
  a bonus file takes nothing from them.
- The tags are what the name claims. Probing the file gives the real values.

- The points, the threshold and the lead of the scoring are constants at the top of `src/score.rs`, not tuned on real
  answers yet (step 9). They are whole numbers, so every system decides the same.
- `title::plain` (private) is the plain title of [ADR-0062](../../docs/adr/0062-item-keys-and-file-identity.md). The rules
  that only help comparing, such as `&` for "and", stay in `score`.

What names it does not understand is listed in
[section 4 of the design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md#4-known-limits).

## How to test
`cargo test -p koma-library`. A new kind of name gets a row in `src/name/tests.rs`, with a made-up title. The fuzz
target is `file_name` ([fuzz](../../fuzz/README.md)).
