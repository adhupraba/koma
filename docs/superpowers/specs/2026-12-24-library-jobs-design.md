# Library jobs, probing and matching: design

Status: approved for implementation on `feat/library-jobs-db` (part 8-7a) and a follow-up branch (part 8-7b),
2026-12-24. Part of phase 1 step 8. **[Call]** marks a judgement call. Basis:
[ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md),
[ADR-0027](../../adr/0027-data-lifecycle.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md),
[ADR-0031](../../adr/0031-concurrency-and-lifecycle.md),
[ADR-0062](../../adr/0062-item-keys-and-file-identity.md),
[ADR-0063](../../adr/0063-watch-history-follows-the-content.md), the
[library tables](2026-12-24-library-db-tables-design.md), the
[match scoring](2026-12-24-match-scoring-design.md) and the
[scanner](2026-12-24-library-scanner-design.md).

## 1. Scope and split

Step 8-7 completes the background pipeline that turns scanned file rows into fingerprinted, probed and matched
library items. To stay comfortably inside the 400-mutant per-PR budget, it is split into two pull requests:

| PR | Scope |
|---|---|
| **8-7a** | Core types, object-safe traits and fakes (`koma-core`); `library.db` schema v1 probe columns and `jobs` table, database methods and `JobStore`/`JobWrite` implementations (`koma-db`). |
| **8-7b** | SHA-256 fingerprinting (`koma-library`, `sha2`), probe worker, matcher worker, persistent job runner with exponential backoff up to one hour, playback-pause and playing-item guards, and scanner job enqueueing. |

The real `koma-ffmpeg` implementation of `MediaProbe` and folder watching belong to step 8-8; the real online
`TitleSearch` client belongs to step 9 (`koma-metadata`).

## 2. Core vocabulary and object-safe traits (`koma-core`)

Following the pattern established by `LibraryStore` and `LibraryWrite`, the new traits are synchronous,
`Send + Sync`, and object-safe (`&dyn ...`) so callers do not trigger duplicate generic monomorphizations under
`llvm-cov`.

- `ItemKey::tmdb_show_id(&self) -> Option<u64>`: parses the numeric show id out of a `tmdb:show:<id>` key so the
  matcher can construct `ItemKey::episode(show, season, episode)` keys for episodes of a matched show.
- `HdrKind`: `Sdr` (default), `Hdr10`, `Hlg`, `DolbyVision`.
- `ProbeInfo`: `duration: Option<MediaTime>`, `width: Option<u32>`, `height: Option<u32>`,
  `video_codec: Option<String>`, `hdr: HdrKind`, `details_json: Option<String>`. Its `Debug` omits `details_json`,
  which may hold stream or chapter titles (ADR-0028).
- `FileProbe`: `Ok(ProbeInfo)` or `Failed(String)` — what `library.db` stores for a file that has been probed.
- `ProbeError`: `Source(SourceError)` or `Unreadable(String)`.
- `MediaProbe`: `probe(&self, source: &dyn MediaSource, path: &VPath, interrupt: &Interrupt) -> Result<ProbeInfo, ProbeError>`.
- `SearchKind`: `Film` or `Show`.
- `SearchCandidate`: `key: ItemKey`, `title: String`, `original_title: Option<String>`, `year: Option<u16>`,
  `kind: SearchKind`. Its `Debug` prints only `year` and `kind` (ADR-0028).
- `SearchError`: `Unavailable`, `RateLimited`, `Interrupted`, `Failed(String)`.
- `TitleSearch`: `search(&self, title: &str, year: Option<u16>, kind: SearchKind, interrupt: &Interrupt) -> Result<Vec<SearchCandidate>, SearchError>`.
- `JobId(i64)`, `JobKind` (`Fingerprint`, `Probe`, `Match`), `JobTarget` (`Fingerprint(FileId)`, `Probe(FileId)`,
  `Match(ItemId)`), `job_priority::{NORMAL = 0, FINGERPRINT = 10, VISIBLE = 100}`, and `Job { id, target, priority, attempts, not_before }`.
- `MatchState` (`None`, `Review`, `Found`, `Chosen`), `MatchItemKind` (`Film`, `Show`, `Episode { show, season, episode }`, `Other`),
  and `MatchItem { id, kind, title, year, key, state }`. Its `Debug` omits `title` and `key` (ADR-0028).
- `JobStore`: `file`, `file_probe`, `match_item`, `show_episodes_to_match`, `next_job`, `write_jobs`.
- `JobWrite`: `set_fingerprint`, `set_probe`, `set_probe_error`, `set_match`, `needs_review`, `enqueue_job`,
  `complete_job`, `fail_job`.
- Test fakes in `koma-core::fakes` (behind the `fakes` feature): `FakeProbe` and `FakeSearch`, both honouring
  `Interrupt`.

## 3. Database schema and behaviour (`koma-db`)

No released Koma opens `library.db` yet, so version 1 of its schema is extended in place.

### 3.1 Probe columns on `files`

```sql
duration INTEGER CHECK (duration IS NULL OR duration > 0),
width INTEGER CHECK (width IS NULL OR width > 0),
height INTEGER CHECK (height IS NULL OR height > 0),
codec TEXT,
hdr TEXT CHECK (hdr IS NULL OR hdr IN ('sdr', 'hdr10', 'hlg', 'dv')),
probe_json TEXT,
probe_error TEXT,
CHECK (hdr IS NULL OR probe_error IS NULL)
```

A file is unprobed when both `hdr` and `probe_error` are `NULL`, probed successfully when `hdr` is non-`NULL`, and
recorded with a probe failure when `probe_error` is non-`NULL`.

- `set_probe` writes only when `id`, `size`, `modified` match and `gone IS NULL`, returning whether a row changed.
  Non-positive `duration`, `width` or `height` and empty `codec` are stored as `NULL`; `probe_error` is cleared.
- `set_probe_error` applies the same guard, stores `probe_error`, and clears the probe columns to `NULL`.
- `save_file` clears all probe columns together with `hash` when `size` or `modified` changes, keeping them when
  neither changed.
- `move_file` preserves `gone`'s probe columns when `gone` is already probed; otherwise it copies `new`'s probe
  columns and reconciles pending `probe` jobs before deleting `new`: if `new` is already probed, any pending
  `probe` job on `gone` is removed; if both are unprobed and both have pending `probe` jobs, they merge with
  `max(priority)` and `min(attempts)` / `min(not_before)`; if only `new` has one, it moves to `gone`. Moving a
  file onto a different modification time does not wipe backoff on the surviving `probe` job.

### 3.2 Persistent priority job queue (`jobs`)

```sql
CREATE TABLE jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('fingerprint', 'probe', 'match')),
    target INTEGER NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    not_before INTEGER NOT NULL DEFAULT 0,
    UNIQUE (kind, target)
) STRICT;
CREATE INDEX jobs_order ON jobs (priority DESC, id);
```

Three triggers keep the queue clean without cross-table polling:

- `jobs_file_dropped` deletes `fingerprint` and `probe` jobs when their file row is deleted.
- `jobs_item_dropped` deletes `match` jobs when their item row is deleted.
- `jobs_file_changed` resets `attempts = 0` and `not_before = 0` for `fingerprint` and `probe` jobs whenever the
  file's `size` or `modified` changes, so a newly modified file is retried immediately instead of waiting out an
  old backoff.

Operations:

- `enqueue_job(target, priority)` inserts a row with `attempts = 0, not_before = 0`, or on conflict raises
  `priority` to `max(priority, excluded.priority)` without resetting backoff.
- `next_job(now, kinds, skip_item)` returns the first ready job (`not_before <= now`) matching any requested
  kind, skipping a `match` job whose target equals `skip_item` (used to avoid changing the key of a currently
  playing item), ordered by `priority DESC, id`.
- `fail_job(job, not_before)` increments `attempts` and sets `not_before`. Jobs are never dropped (ADR-0027).
- `complete_job(job)` deletes the row.
- `show_episodes_to_match(show)` returns `(ItemId, season, episode)` for episodes of `show` with a known season,
  match state `none` or `review`, and no live non-empty un-fingerprinted file, ordered by `season, episode, id`.
- `JobWrite::item_key(item)` reads an item's stored key inside the transaction (so show-to-episode propagation uses
  the effective key after `set_match` handles `chosen` or remembered choices).
- `JobWrite::enqueue_matches_for_file(path)` enqueues `Match` jobs for unmatched (`none`) items attached to the
  live file at `path` whose content key is ready (films with a key, parent shows in `none`, seasonal episodes in
  `none`), skipping `Other` items and items in `review`, `found` or `chosen`.

## 4. Workers and runner (part 8-7b)

Part 8-7b will build the `koma-library` workers on top of `JobStore`:

- **Fingerprint:** reads the first 64 KiB and last 64 KiB via `MediaSource::open` (whole file if ≤ 128 KiB, skipped
  for 0-byte files per ADR-0062), computes SHA-256, calls `set_fingerprint`, and enqueues `Match` jobs for items
  attached to the file when ready.
- **Probe:** runs `MediaProbe`, saves `set_probe` or `set_probe_error`, and retries transient source errors with
  exponential backoff capped at one hour.
- **Match:** skips `Other` items and currently playing items; queries `TitleSearch`, deduplicates candidates by
  `ItemKey`, passes the full list to `score::decide`, calls `set_match` on accept or `needs_review` on review or
  empty results. For matched shows with a TMDB show id, propagates episode keys to `show_episodes_to_match`.
- **Runner & pause:** stops fingerprinting and probing while playback is active (while allowing matching to skip
  only the playing item), honours `Interrupt`, and never drops failed jobs.
- **Scanner integration:** enqueues `Fingerprint` (for non-empty un-fingerprinted files) and `Probe` jobs when new
  or changed files are saved.

## 5. Privacy and errors

No paths, titles, item keys or `details_json` appear in `Debug` output, logs or error messages (ADR-0028).
Database errors continue to pass through `DbFile::sqlite` and map to `StoreError`.
