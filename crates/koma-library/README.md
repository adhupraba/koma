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
  files before writing changes, classifies new video files in batches, tracks NFO and recognised local artwork files
  beside videos in batches of 64 (re-queueing affected items via `beside_changed`), and calls `listed` only when
  complete.
- `scan::scan_folders(folders, media, store, now, interrupt) -> ScanReport`: scans some folders of one source, of which
  none lies in another, without calling `listed`. It reads the files and beside files of the source once, checks the
  source root and the ancestor chain of each folder (forgetting beside files of deleted folders too), and adds the
  reports up; a root that cannot be reached ends it.
- `scan::MOST_FILES` (500,000): the most entries (files and folders of any kind) that one scan remembers. Beyond that
  the report says `too_many`, the scan is incomplete and nothing is marked as gone.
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
- `jobs::fingerprint_now`: gives one file its fingerprint at once, outside the queue, for a video that is about to play.
  It writes nothing while something plays or when the file changed since it was listed; the queued job stays and
  completes itself later. The file and its items can have other ids afterwards, so the caller reads them again.
- With them a match reads the NFO file first: its ids, then its title, then the file name. The enrichment of an item
  ([step 11 design](../../docs/superpowers/specs/2026-12-28-step11-app-integration-design.md), §4.4) takes the NFO
  file and the pictures beside the video, asks the provider for the details of its match, and saves details and pictures
  ([ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md)).
- `provider_pause::{ProviderPause, PROVIDER_PAUSE}`: stands before a `TitleSearch` and a `DetailsSource`. After
  `RateLimited` or `Failed`, or when made closed, it answers `Unavailable` without asking; details without a match or
  with `local_only` still pass. Offline mode, a missing key and an interrupt close nothing. It holds no clock: who uses
  it sees `has_failed` and makes the next ones closed for `PROVIDER_PAUSE`, which is `PROVIDER_BACKOFF`.
- `local`: which picture a file name is beside a video (poster, backdrop, logo, still and others), moved here from
  `koma-artwork`. Which files a job takes, also NFO files, is decided in the private module `beside`, and which
  remembered beside files changed during a scan (and which videos they concern) in the private module `beside_changes`,
  reusing `beside::climb_folder` and the same shared-folder rules.
- `source_states::{SourceStates, Seen, WatchCall, LONGEST_LOOK, LONGEST_LISTING, LONGEST_WATCH, BETWEEN_REPLACEMENTS}`:
  which source can be used. A source is `Checking` until a look at its root has ended, then `Connected`, `Empty` (the root
  is empty and the library knows files of it) or `Away` (it cannot be listed, or a look has been running for 10 s, a
  `WatchCall::List` for 30 s, or a `WatchCall::Watch` for 1 minute). A look that ends says whether the source is `Back`
  (when the last finished look was already `Connected`, a same-device slow look and a changed-device look each return
  `Back` at most once an hour under their own timer) or whether another device lies at its root (`Replaced`, at most
  once an hour). `all(now)` gives a `SourcesNow` in which
  the scanned source is `Stuck` when it is away or one listing has been running for 30 s. The time is passed in.
- `scan_queue::{ScanQueue, ScanTask}`: one waiting request for each source. The whole source takes in folders, and more
  than 16 folders become the whole source. `next(playing, usable)` gives the clean-up first, then what the user asked
  for, then the oldest; a source that cannot be used keeps its request, and while a video plays only what the user asked
  for is given.
- `watch_plan::WatchPlan` collects the changes of one source until they are worth a scan: a folder is due when it was
  quiet for `SETTLE` (10 s), and at the latest `LONGEST_DELAY` (5 minutes) after its first change. A folder inside a
  waiting one joins it, and more than `MOST_FOLDERS` (16) waiting folders become a scan of the whole source. The time is
  passed in.
- `watch::{WatchInbox, FolderWatcher, WatchWork, WatchAction, ListWish, WatchError}`: `FolderWatcher` watches a local
  source recursively via `notify` 9.0.1 and writes into a `WatchInbox`, which holds the plan and one slot for each wish
  (look, listing, left-out folders, stop). One thread waits on it with `wait(until)`. The inbox tells when the root itself
  was moved or deleted (`rewatch`), when the system's watch limit left folders out (`incomplete`), when the watcher
  reports nothing any more (`ended`) and when it reported an error (`error`: events may be lost). Lost events (`Flag::Rescan`) set `rewatch` when the resulting `FullRescan` is
  handed out (at most once per scan, and only for the newest watcher). Errors are mapped by `ErrorKind` without OS paths
  (ADR-0028). **[Verify]** On Windows (NTFS), whether `notify` reports a last-write change on a top-level folder when a
  file inside it changes (turning it into a `FullRescan`; V-128), and whether `notify` reports a renamed watched root
  (V-130).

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
- `watch` keeps no queue of events: whatever `notify` reports goes into the plan, which holds at most 16 folders. No
  lock of the inbox is held while anything else is called, and the waiting thread is woken only for an earlier time than
  it sleeps for. A new watcher drops what the older one had to say about itself. `WatchPlan` compares only excluded
  folder paths of its own source, so favourite toggles and order changes ask for no scan. `Debug` of `WatchAction` and
  `ListWish` leaves folders out.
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

## Facts about `notify` 9.0.1
Read in its source on 2026-12-30, not reproduced.
- Dropping the Linux watcher sends to its own thread and unwraps (`inotify.rs`, lines 1942 to 1946), so it panics when
  that thread is dead. Whoever drops a `FolderWatcher` catches the panic.
- On Windows, a read error that it does not handle is sent to the handler once and then ends the watch (`windows.rs`,
  lines 967 to 972). Its thread and the handler live on, so no `ended` follows, only `error`. An error alone is no
  reason for a new watcher at once, because a folder that cannot be read gives one from every new watcher.
- On Linux, `watch` walks the tree before it is back, and a folder that may not be read is reported to the handler, not
  to the caller; a test checks this. `lost+found` at the root of an ext4 drive is such a folder. `Callback` therefore
  ignores errors until `watch` is back, except the watch limit: the folder is not watched, and nothing says so. On
  Windows a first read that fails is returned by `watch` itself (`windows.rs`, lines 570 to 575).
- Dropping the Linux watcher only tells its thread to end, which then removes the watches one by one (`inotify.rs`, near
  line 568). A new watcher of the same folder adds its own meanwhile, so a source that uses most of
  `max_user_watches` could meet the limit at a renewal and be scanned every hour. **[Verify]** (V-131)

## How to test
`cargo test -p koma-library`. A new kind of name gets a row in `src/name/tests.rs`, with a made-up title. The fuzz
target is `file_name` ([fuzz](../../fuzz/README.md)).
