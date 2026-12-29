# koma-library

What the files of a source are. It holds the file name parser
([design](../../docs/superpowers/specs/2026-12-24-file-name-parser-design.md)), the matcher's scoring
([design](../../docs/superpowers/specs/2026-12-24-match-scoring-design.md)), content fingerprinting, the source
scanner ([design](../../docs/superpowers/specs/2026-12-24-library-scanner-design.md)), the background job runner
([design](../../docs/superpowers/specs/2026-12-24-library-jobs-design.md)), and local folder watching
([design](../../docs/superpowers/specs/2026-12-24-library-watch-and-probe-design.md)). It depends on `koma-core`,
`icu_normalizer`, `icu_properties` (Slint brings both ICU crates into the program anyway), `notify` (`CC0-1.0`,
`xxhash-rust` `BSL-1.0` per [ADR-0064](../../docs/adr/0064-bsl-1-0-for-xxhash-rust.md)), `sha2` and `thiserror`.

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
- `fingerprint::WINDOW` (64 KiB) and `fingerprint::compute(stream, expected_size) -> Result<Option<[u8; 32]>, SourceError>`:
  computes the SHA-256 fingerprint over the first and last 64 KiB (whole file up to 128 KiB, `Ok(None)` for 0-byte
  files or size mismatches, [ADR-0062](../../docs/adr/0062-item-keys-and-file-identity.md)).
- `jobs::{INITIAL_BACKOFF, PROVIDER_BACKOFF, backoff_delay, JobServices, EnrichServices, StepOutcome, RunReport,
  pick_job, run_job, run_next_job, run_ready_jobs, defer_job}`: runs persistent priority jobs for fingerprinting,
  probing, matching and enrichment through `koma_core::JobStore`, `MediaSource`, `MediaProbe`, `TitleSearch`,
  `DetailsSource` and `PictureStore`, retrying transient failures with exponential backoff up to `LONGEST_WAIT`
  (one hour, [ADR-0027](../../docs/adr/0027-data-lifecycle.md)) and waiting at least `PROVIDER_BACKOFF` (five minutes)
  when an enrichment hits a provider outage. Without `EnrichServices` enrichment jobs stay queued and matching reads no
  NFO file.
- With them a match reads the NFO file first: its ids, then its title, then the file name. The enrichment of an item
  ([step 11 design](../../docs/superpowers/specs/2026-12-28-step11-app-integration-design.md), §4.4) takes the NFO
  file and the pictures beside the video, asks the provider for the details of its match, and saves details and pictures
  ([ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md)).
- `local`: which picture a file name is beside a video (poster, backdrop, logo, still and others), moved here from
  `koma-artwork`. Which files a job takes, also NFO files, is decided in the private module `beside`.
- `watch::{DEFAULT_DEBOUNCE, WatchError, WatchAction, WatchBatcher, drain_batch, FolderWatcher}`: watches a local source
  recursively via `notify` 9.0.1, ignores non-write access events, skips ignored/excluded folders, collapses nested
  directories into kept ancestors, escalates lost-event/error signals to `WatchAction::FullRescan`, and maps errors by
  `ErrorKind` without leaking OS paths (ADR-0028).

## Invariants
- `name`, `score` and `title` are pure: no IO, no clock, no logging, so no names reach a log (ADR-0028).
- `scan` reaches files and the database only through `koma_core::{MediaSource, LibraryStore}` (`StoreError`,
  ADR-0019) and emits no logs or paths (ADR-0028). It enqueues `Fingerprint` (skipping 0-byte files) for new,
  stat-changed and returned un-fingerprinted files, `Probe` for new and stat-changed files, and `Match` immediately
  only for 0-byte new films (not extra parts) and episodes; non-empty files enqueue `Match` after fingerprinting so
  watch history on the content key is preserved (ADR-0063).
- `jobs` checks `JobWrite::playing_item` inside the write transaction for `run_fingerprint` and `write_match` (and
  checks `JobStore::playing_item` before running `probe` and `enrich`), pauses
  fingerprinting, probing and enrichment while playback is active, never rekeys or drops the playing item (rolling back
  and deferring if another copy's match would change or remove its key), propagates the show's actual stored TMDB key
  inside the match transaction, preserves `jobs_file_changed` backoff resets on concurrent stat changes, deduplicates
  search candidates by `ItemKey`, and leaves interrupted jobs ready without bumping retry attempts. `defer_job` passes
  `job.attempts` so a reset triggered meanwhile wins.
- An empty root listing on a source with known files, or a failed root listing, is treated as unavailable and writes
  nothing. Links and `Other` entries are never followed and never treated as deleted. Missing files are marked gone
  before returned, changed or new files are saved.
- Enrichment pauses while a video plays. A job writes only while its item has the key and state that it read; an item
  that changed meanwhile keeps its job. Only an answer of the provider gets old (ADR-0071). What the files alone gave
  does not, and such a job stays. A matched title with nothing that must stay gets the provider's details also while its
  drive is away, and loses details of 180 days also offline. A title with nothing saved gets its
  files while the provider is away. Otherwise a source that is away, drive or provider, makes the job wait; a title
  without a match waits for ever. A picture that cannot be had does not hold up the texts: the
  old one stays while the details are under 180 days old, and the job tries again, up to 8 times after an answer of the
  provider. A file that can never be read counts as none.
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
