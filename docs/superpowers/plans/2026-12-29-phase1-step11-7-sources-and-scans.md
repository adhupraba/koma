# Phase 1 Step 11, Pull Requests 7a to 7i: Sources, Scans, Watchers and the Job Thread, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The user adds a folder. Koma lists it, watches it, takes in its videos, finds their titles and brings details and pictures, and goes on doing so while the program runs. A drive that is away, a provider that is down, a wrong clock or a quit in the middle loses nothing that the user made and leaves nothing stuck. The interface never waits for any of it.

**Architecture:** What has to be decided is plain state in `koma-library`: `WatchPlan` (when changes become a scan), `ScanQueue` (which scan is next) and `SourceStates` (which source can be used). `koma-app` has four kinds of threads around it, `koma-store`, `koma-scan`, `koma-watch-<n>` and `koma-jobs`, all owned by one object, `Workers`. They reach the interface through one `Outbox`. View-models and pages are in `koma-ui` and know neither a thread nor a database.

**Tech Stack:** Rust 1.95 (edition 2024), std threads, `Mutex` and `Condvar`, `notify` 9.0.1, `rusqlite`, `zbus` 5 (present), Slint 1.19.1. No new third-party dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.1, 4.2, 4.5, 4.6 and 6 (row 7); [UI spec](../../design/ui-spec.md) 2.1, 2.3, 2.4, 2.8, 3.1, 3.4 and 3.7; [ADR-0027](../../adr/0027-data-lifecycle.md), ADR-0028, ADR-0029, [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), ADR-0063, [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), ADR-0070, [ADR-0071](../../adr/0071-details-and-pictures-kept-for-180-days.md), and [ADR-0072](../../adr/0072-a-late-artwork-worker-does-not-keep-the-databases-open.md) of 6b.

**Reviewed:** by an independent agent on 2026-12-29; its findings are worked in. Compared with the finished 6b (92e2430) and with 5c while its review was being worked in (46e5103) later that day.

## Pull Requests and Their Order

| Pull request | Content | Tasks | Needs |
|---|---|---|---|
| **7a** | jobs, playing item and clean-up in `koma-db` and `koma-library` | 1 to 4 | 5c |
| **7b** | shared types; watcher, plan, scan queue, states of sources | 5 to 9 | nothing: **starts first, from the end of 6b (#166)**, without 5c |
| **7c** | `koma-app`: outbox, store thread, start and end of the threads, damage | 10 to 13 | 6b, 7a, 7b |
| **7d** | `koma-app`: scan and watch threads | 14 and 15 | 7c |
| **7e** | `koma-app`: job thread, provider pause, upkeep, missing pictures | 16 to 18 | 7d |
| **7f** | `koma-ui`: confirm and notice, Files and folder pages | 19 and 20 | 7b (its types); beside 7c to 7e |
| **7g** | `koma-ui`: Library page, Add files, offline switch | 21 | 7f; beside 7c to 7e |
| **7h** | folder picker, wiring, the whole way, documents | 22 to 25 | 7e, 7g |
| **7i** | new and changed NFO and picture files | 26 and 27 | 7h |

**Two developers at once.** Which files both would touch:

| Beside | Shared files | How |
|---|---|---|
| 7b and 5c | `koma-library/src/lib.rs` and `koma-core/src/lib.rs` (one `mod` line each), `koma-library/README.md`, `Cargo.lock`, `docs/progress.md`, `docs/architecture/overview.md`. 5c changes `jobs.rs`, `name.rs` and `koma-db`; 7b changes `watch.rs` and `scan.rs`. Both change `koma-ffmpeg/examples/scan.rs` and `scan/tests.rs`: 5c adds `enrich: None` to each `JobServices` | whoever merges second repeats the one line; 7b leaves progress and overview to its last commit |
| 7b and 6b | none, 7b starts after it | |
| 7a and 7b | the same as 7b and 5c, and `koma-ffmpeg/examples/scan.rs` (7a removes `RunPolicy`, 7b changes `scan_folder`) | the same; the example is a small conflict |
| 7f or 7g and 7c to 7e | `Cargo.lock` and documents. The types they share (Task 5) are merged before, and a change of them is agreed first | |
| 7f and 7g | `bind.rs`, `strings.rs`, `ui/app.slint`, `ui/strings.slint`, `i18n/en/*.ftl` | one after the other, not at once |
| 7a and 5c, 7c and 6b | `jobs.rs`, `library.rs`; `lifecycle.rs`, `run.rs`, `window.rs` | one after the other, not at once |

## Scope

| In | Left out, and where it goes |
|---|---|
| Adding and removing a folder of this computer; including folders; favourite folders | SMB: later in phase 1. Other sources: phase 2 and later |
| Scans, watchers, checks of a source that is away | The player: pull request 10 sends `Change::Play`, which is built and tested here |
| Job thread with matching and enrichment; pause when a provider is down | A page about titles that need review: pull request 14. Here the Library page shows only their number |
| First start notice, and the one switch it names (Offline mode in Settings) | The rest of offline mode, such as toasts when an action needs the network: pull request 15. The rest of Settings: pull request 20 |
| Files page, folder page, Library page | Posters in the section "Films and shows" of a folder page: pull request 8. Until then rows with title and year |
| "Scan for changes", "Refresh metadata", "Remove source", "Try again" | "Show Library on Home": pull request 12, which builds Home |
| Folder picker on Linux | Windows and macOS: phase 1 cannot close without it (D27) |

## Global Constraints
- `#![forbid(unsafe_code)]` in every new module of a crate that allows it. No `unwrap`, `expect` or `panic!` outside tests. Coverage 100 %.
- The interface thread never holds `Databases`, touches no file of a source, and takes only locks that are held for list work. No callback runs under a lock.
- **No thread is joined while a lock is held that it may want.** Take the handle out, release, then join.
- **Every wait has an end.** A thread that waits for a message also wakes after a fixed time and looks at its state again, so a lost wake-up costs time and not correctness.
- **Every state that can be entered can be left by time or by the next look**, not only by a message. For each such state a test loses the message.
- Whatever grows with files, events or messages has a bound, and a test that passes it.
- Bounds and times are constants, not settings.
- No log line holds a path, a title, the name of a source or an address (ADR-0028). A source is named by its number.
- **Test data must not agree by accident.** Ids are not in the order of names, paths or times. Sources are used as 7, 3, 5. Folders do not come sorted. Two sources hold the same relative paths. The expected order is never the order of insertion.
- **A test ends by itself when the code is broken**: `recv_timeout`, gates made of channels, no join without a limit, no sleep to order threads. Time is a parameter (`Instant` and `SystemTime`) in everything that decides.
- At most 250 mutants per pull request. Count with `cargo mutants --list --in-diff` after **each** task; cut the pull request at the task before it passes 200.
- Mutants in `koma-app` are slow because they link FFmpeg. What needs no thread goes to `koma-library` or `koma-ui-model` ([ADR-0075](../../adr/0075-interface-logic-without-slint.md)).
- Documents say what was measured, on which machine and with which data, and nothing more. New **[Verify]** rows take the next free number of the [register](../../verify-register.md) when they are written (V-127 was the last one seen on 2026-12-29).
- Commits follow `AGENTS.md` section 6.

## Decisions
All are **[Call]**. D1, D20, D26 and D27 were confirmed by the coordinating agent under the owner's delegation.

### The user's data

| # | Decision | Reason |
|---|---|---|
| D1 | **Koma never deletes by itself what the user made**: positions, marks, favourites, choices. The clean-up deletes only rows of `library.db`: files that were missing for 30 days, items without files, files of removed sources. A new ADR replaces the 30 days of ADR-0027 for user state, and the two **[Call]** points of ADR-0063 that softened them. | Only a completely empty root counts as away (`scan.rs:110`). A drive that is mounted **inside** a source leaves an empty subfolder, so its files are "missing" (`scan.rs:474-523`), and `drop_missing` would delete their watch history after 30 days (`koma-db/src/library.rs:962-984`, `user.rs:379-390`). Nobody calls `clean_up` yet; this step would have started the loss. |
| D2 | `old_keys` is no longer shortened. | It has a second use: a file whose content changes to one that the library has known does not take the old state over it (`library.rs:497-503`). Without the row, a kept state would be mixed with a foreign one. |
| D3 | The clean-up works in steps of 200 files, each a transaction of its own, and stops between two steps. | Today it is one transaction with several statements for each file (`library.rs:90-96, 1005-1012`). After removing a large source it would hold the library for long, and a quit would undo it all. A part that is done does no harm: files of removed sources are hidden at once (`queries.rs:44-58`). |

What comes back finds its state, also under another item id. State belongs to the key, and the key follows from the content (`file:…`) or the match (`tmdb:…`). A returning file gets a new row, then its fingerprint, then the choice of the user from `choices` if there is one (`use_choice`), else the search finds the title again. Only until then a matched title looks unwatched.

**A limit:** matching **copies** the state from the content to the match, and "watched" wins over "not watched" (`copy_state`, `user.rs:330-335`). If the user watched a film before it was matched and took the mark away after that, the old mark under the content is still there and comes back when the file returns with a new row, as it does today after `library.db` was rebuilt. Moving the state instead of copying it would lose it when the batch is rolled back. The ADR names this limit, and it goes into the progress file.

**Size, estimated and not measured:** a row of `user_state` has a key of up to about 85 bytes and four small numbers, so about 100 bytes. 50,000 files that were all watched and then lost take about 5 MB, and rows exist only for titles with a position, a mark or a favourite. `old_keys` gets up to two rows of the same size for each file, so about 10 MB for 50,000, in the file that can be rebuilt. No list reads all of them, except that Continue watching steps through the positions that are not zero (`user_state_in_progress`); Task 25 measures it with 50,000 orphans.

### Threads and data

| # | Decision | Reason |
|---|---|---|
| D4 | The interface reaches both databases only through `koma-store`. Its inbox has a list of changes, done in order, and one slot for each kind of read. All waiting changes are done before a read. | Design 4.2: a screen that reads after a change sees the change. A slot cannot pile up. |
| D5 | `koma-store` writes `user.db`. `koma-scan` writes `library.db` for scans, `clean_up` and `retry_source`. `koma-jobs` writes it for jobs, missing pictures and old details. Through batches both also reach `user.db`, where keys change. | One place for each kind of write. `Databases::write` takes the library lock and then the user lock for single changes (`library.rs:70-79`), never the other way round. |
| D6 | `Opened` holds an `Arc<Databases>`. Clones go to the three threads of D5 and to nobody else: no inbox, no `Outbox` and nothing that an artwork or watch thread is given to call holds one. Stage 6 takes it back with `Arc::try_unwrap` and closes it; if that fails, the end counts as `Ended::Unjoined`. | `Databases::close` takes `self` (`databases.rs:180`). A forgotten clone must be a loud error, and a late artwork worker still holds what it calls (ADR-0072). |
| D7 | Watch threads hold no database. A late one is logged and does not keep the databases open. | A call into a dead drive cannot be interrupted (`koma-sources/src/local.rs:167`). ADR-0072 says this only for artwork, so a short ADR extends it. |
| D8 | `koma-startup` starts `koma-store` as soon as the databases are open, and the others after the first frame and `check_files`. After `stop` nothing starts. | Pages need `koma-store` for the first frame with content. |
| D9 | **Damage is repaired at the next start, by one mark.** Whatever finds damage, `check_files` or any read or write, puts an empty file `check-databases` into the data folder, stops scans and jobs, and a toast says so. A start that finds the mark first looks at `user.db` as always, then runs `check_files`, **before** opening. `user.db` damaged: the question of today (restore, start empty, quit). Otherwise `library.db` is set aside and built again; if both files are sound, only once. The mark goes when the databases are open. | `open` reads header, version and `meta` and runs no `quick_check` (`sqlite.rs:62-171`), so deeper damage would come back at every start. The error cannot say which file it is: the reader names every error `Library`, although it reads `user.db` too (`queries.rs:31-32, 352-358`). So the files are asked, not the error. `user.db` is never set aside without the user. |
| D10 | The key of the playing item changes only when nothing plays. `Databases::set_playing` takes the library lock, notes the item and gives its key. `koma-store` calls it. Inside their transaction the jobs look at it and write nothing that would change that key, also not through the match of **another** item. | Today a job gets a copy of the policy at its start (`koma-library/src/jobs.rs:82-105, 334`), and a search can take half a minute. `set_playing` waits at most for one batch and never for a provider, because no job holds the lock during a request. Two unmatched copies of a film are two items: the match of one takes the file of the other along and drops its item (`library.rs:437-481, 856-892`). |
| D11 | One `Outbox` carries everything to the interface: a slot for each kind of data, the items for `Artwork::retry`, at most 8 messages for toasts, one open wake-up. | ADR-0031 allows one pending update per view-model. |

### Watching

| # | Decision | Reason |
|---|---|---|
| D12 | notify's callback writes into a `WatchInbox`, which holds the plan and one slot for each wish of Koma. The watch thread waits on it until the next time something is due. No queue of events, no slices of 25 ms, no `drain_batch`. | `recv_batch` waits only for notify, in slices (`watch.rs:23, 203-245`): a wish of Koma would wait up to 30 s, there would be 2,400 wake-ups a minute, `None` would mean timeout, interrupt and dead watcher at once, and the channel has no bound (`watch.rs:300`). |
| D13 | A folder is scanned when it was quiet for **10 s**, or **5 minutes** after its first change. More than **16** folders become a scan of the whole source. | A long copy would otherwise cause a scan each time, and two shows being copied would change places in Recently added (finding). The number also bounds the memory. |
| D14 | Each watch thread looks at its root every **30 s**: can it be listed, is it empty, and on Unix on which device it lies. Another device makes a new watcher and a full scan, at most once an hour; the old number is kept until then, so the change is made up for. When notify says that the root **itself** was moved or deleted, a new watcher and a full scan come at once, also on the same device. | inotify follows the old folder and not the path ("rewatch required", `notify-9.0.1/src/lib.rs`). A drive mounted over the folder gives no event. If Films is renamed and a new Films is there before the next look, the look sees nothing new, but notify has reported the move (`inotify.rs:747-755, 802-812`). The inode is left out: some FUSE and network file systems may give a new one each time. Whether the device is stable there is **[Verify]**; the hour bounds the damage if it is not. |
| D15 | A watcher is made **before** the first scan of its source. | What is copied in between would be noticed only at the next full scan. |
| D16 | Every source is scanned completely at the start, every **6 hours**, and every **hour** when it cannot be watched completely; then Koma also tries again to watch it. | notify documents that events can be missed, and a mounted network folder tells nothing about changes from other computers. Detecting kinds of file systems would need a list that is never complete. |
| D17 | The states of a source are Checking, Connected, Empty and Away. **Empty**: the root is empty and the library knows files of it. **Away**: the root cannot be listed, or a look has been running for **10 s**. Only a Connected source is scanned or used by jobs. A scan is **Stuck** when its source is Away, or when one listing has been running for **30 s**. | The scanner writes nothing for an empty root with known files (`scan.rs:106-112`); the same rule in one place keeps the state from changing every 30 s. A look that hangs keeps the other threads out of a dead mount. A dead mount **below** a root that answers, or a link to one (`local.rs:190, 255`), hangs only the listing, so that is timed too. |
| D18 | When a source comes back: new watcher, waits of its jobs set to zero (`retry_source`), full scan, wake the job thread. In this order. | A finding: jobs would wait for up to an hour. |

### Scanning

| # | Decision | Reason |
|---|---|---|
| D19 | One scan at a time, one waiting request for each source; "whole source" replaces folders. The clean-up goes first, then the user's wishes, then the oldest. While a video plays no automatic scan **starts**. | Requests cannot pile up, and playback comes first. Removing a source interrupts its scan; the clean-up after it also catches what that scan still wrote. |
| D20 | A source whose files were all deleted by the user looks like an empty mount point and stays Empty until it gets a file or is removed. The words fit both: "Koma finds no files in Films. If it is on a drive, connect the drive and try again. Its titles stay in your library until you remove the source." | Koma cannot tell the two apart. |
| D21 | One scan remembers at most **500,000** entries (files and folders of any kind). Beyond that it is incomplete, and nothing is marked as missing. | The scanner keeps all names in memory without a limit today. |

### Jobs, providers and time

| # | Decision | Reason |
|---|---|---|
| D22 | `search` is `None` while the notice was not closed, offline, without a key, or during a pause. `enrich` is `None` only until the notice was closed. **This changes the note of plan 5**, which wants both always set. | No match can succeed without the provider: even the id in an NFO file counts only after TMDB has answered for it (D14 of plan 5). With `None` a match keeps its row, its attempts and its wait. Enrichment stays on, because it saves local parts and keeps the 180 days. |
| D23 | After `RateLimited` or `Failed` Koma asks the provider nothing for **5 minutes**; then one job tries. During the pause a wrapper answers enrichment with `Unavailable` at once, and an enrichment that waits for the provider waits at least 5 minutes. One that waits only for a picture keeps its plain backoff. | A provider that is down arrives as `Failed`; `Unavailable` means offline or no key and costs nothing (`map_search_error`, `koma-metadata/src/tmdb.rs`). An outage with 10,000 titles does not become 10,000 tries every few seconds. |
| D24 | Upkeep runs on the job thread: five minutes after the start and then every 24 hours by the monotonic clock, `queue_old_details`, the sweep of both caches, then a wish for the clean-up. Each part runs even when another fails. | Merge condition of progress and ADR-0071. Five minutes, because a clock may be set late. |
| D25 | `next_job` also takes a job whose wait ends more than an hour from now. | No job is told to wait longer (`MAX_BACKOFF`, `jobs.rs:24`), so the time was written with a wrong clock and would block for years, enrichment and with it the 180 days of ADR-0071 too. |

Missing pictures are a set in the inbox of the job thread, 8 bytes for each title, and that thread queues them itself: `missing` is called on an artwork thread, without its lock, which must not touch a database; a panic in it is caught there. It names an item once for each picture until that picture was loaded, so one that is gone for good causes no loop. After **every** end of an enrichment the item goes to `Artwork::retry`, because a job can save pictures and still wait for one. A job that panics is deferred by its id. When a write fails, the thread waits 5 s, then twice as long each time up to 5 minutes; the third failure in a row gives one toast per start.

### Notice and picker

| # | Decision | Reason |
|---|---|---|
| D26 | The first start notice and the switch Offline mode come in this step and not in pull request 15. No request goes out before the notice was closed. | The design puts the notice after the pull request that sends the first requests. The notice names the switch, so it has to exist. |
| D27 | On Linux the picker speaks to the portal `org.freedesktop.portal.FileChooser` through the `zbus` that `koma-platform` has, not through `rfd` as the design says. Windows and macOS answer `Unsupported`; there the entry **Folder** is replaced by the sentence "Koma can't add folders on this system yet." `progress.md` and the roadmap record that **phase 1 cannot close without a picker for both**, and that `rfd` is considered first for them. | No new dependency, as for sleep, reveal and media keys. |
| D28 | The chosen folder is stored in its canonical form. Refused with a message: a path that is not Unicode, the root of the file system, a folder inside a source, and a folder that contains one. | `add_source` compares roots as text (`user.rs:31-36`). Two sources with the same files would list each file twice. |

### Files beside a video (7i)

| # | Decision | Reason |
|---|---|---|
| D29 | Changed NFO and picture files are found by comparing name, size and time with a new table `beside_files`, not by comparing times with `items.enriched` as the note of plan 5 proposes. | Since the review of 5c `enriched` is a time only when a provider has answered. And a copied file often keeps its old time, a file from the future would be "newer" for ever, and a removed file has no time. |
| D30 | A file with the name of a video in it concerns that video. `movie.nfo`, `tvshow.nfo`, `poster.*` and the like concern the videos of their folder and of season and part folders in it, and only when the folder is not shared. Whether it is, and which folders are above, is decided by the rule that `beside.rs` has for reading (`folder_is_shared`), not by a second one. | D17 of plan 5 ignores such files in shared folders. Otherwise one `poster.jpg` beside 1,000 films would ask the provider for 1,000 films. |
| D31 | Such a change queues `Enrich`, and for a film or show in the state `none` or `review` also `Match`. The jobs get a **new row** instead of joining an old one. | A running job has perhaps read the old file, and `complete_job` would delete the joined wish. The check of 5c inside the transaction does not help, because a changed file changes neither key nor state. A new id (`AUTOINCREMENT`) survives. |

## What Was Checked
On 2026-12-29 in the code of `main` (3fa02bb, and again e89dabe with 5b), of the branch of 6a, and in the source of notify 9.0.1. Later that day the names below were compared with the code of 6b (92e2430) and of 5c (46e5103 and changes that were not committed yet). Line numbers are those of e89dabe, for `lifecycle.rs` and `window.rs` those of 92e2430. Nothing was built, run or measured for this plan.

| Fact | Source |
|---|---|
| `scan_source` and `scan_folder` read all files of the source first; the interrupt is looked at for each folder and each batch of 64 files | `koma-library/src/scan.rs:23, 95-141, 151-216, 322-330, 622-660` |
| A scan that is interrupted before it begins returns the same report as a source that is away | `scan.rs:102-104` |
| Any change directly in the root becomes a scan of the whole source; the left-out folders are fixed when the watcher is made | `watch.rs:84-92, 123-160, 275-310` |
| notify asks for "moved" and "deleted" of the watched root itself | `notify-9.0.1/src/inotify.rs:1251-1252` |
| A new folder that cannot be watched later sends an error to the callback; at the limit (`MaxFilesWatch`) the rest is skipped | `inotify.rs:956-969, 1304-1306`, `walk.rs:19` |
| Moved or deleted, the watched root gives `Modify(Name(From))` or `Remove(_)` with its own path on Linux; macOS gives "root changed" as a removal | `inotify.rs:747-755, 802-812`, `fsevent.rs:21, 308-327` |
| Saving a match also moves unmatched copies of the files to the matched item, and drops the item they had | `koma-db/src/library.rs:437-481, 856-892` |
| A `library.db` that belongs to another `user.db` is replaced by `open`; a new or restored `user.db` has a new identity | `databases.rs:192-215`, `sqlite.rs:24, 231` |
| `enqueue_job` joins an equal job, keeps the higher priority and leaves its wait | `koma-db/src/jobs.rs:328-334` |
| Positions are saved by key and not by item | `koma-db/src/user.rs:150-166` |
| `source_folders` holds only folders for which something was chosen; removing a source deletes them | `user.rs:67-75` |
| `clean_up` is called by nobody, and neither is `DiskCache::sweep` | search in `crates/` |
| The start-up worker gives `Opened` back only when it is joined | `koma-app/src/lifecycle.rs:127-183` |
| `check_files` runs `quick_check` through connections of its own; its result is only logged | `databases.rs:220-227`, `koma-app/src/window.rs:287-291` |
| That the last run was cut short is only written to the log; no page tells the user, and nobody calls `offer_safe_mode` yet | `koma-app/src/run.rs:135-150`, `session.rs:33` |
| `koma-ui` does not depend on `koma-core` yet; ADR-0019 allows it | `koma-ui/Cargo.toml`, ADR-0019 |

## What Must Be True of 5c and 6b
6b is final and every row about it was checked in its code. **5c is still being changed: check its rows again before Task 1**, by what they must do and not by the name. A difference changes this plan and not the other branch.

| From | Name | Used in |
|---|---|---|
| 5c | `JobKind::Enrich`, `JobTarget::Enrich(ItemId)`, `job_priority::DETAILS` | 1, 16, 26 |
| 5c | `Databases::queue_old_details(&self, now: SystemTime) -> Result<(), DbError>`. It also takes matched and kept titles whose `enriched` is `NULL`, so a lost job comes back within a day | 18 |
| 5c | Before an enrichment saves, completes or defers, it checks inside the transaction that key and state are those it has read (`JobWrite::item_is`, `settle` in `enrich.rs`); otherwise the job stays as the change left it | 1, 2, 18 |
| 5c | `enriched` is a time only when the provider answered (`Saved`), and every change of the key clears it; tries for a picture alone are counted apart from `attempts` (`Job::misses`) | 1, 18, 26 |
| 5c | `JobStore::folder_is_shared(&self, item: ItemId, source: SourceId, folder: Option<&VPath>, by_shows: bool) -> Result<bool, StoreError>`, `None` for the root; `is_season_folder` takes the folder above | 26 |
| 5c | `keep_url` gives the stored picture when the new one cannot be loaded or written; only network errors, 429 and 502 to 504 silence a host | 17 |
| 5c | A folder whose name holds a title **and** a season ("Bloom S01") is the folder of the show (finding 6 of its review, still open at 46e5103) | 26 |
| 5c | `JobServices { source, probe, search, enrich }`, `EnrichServices { details, pictures }`; a missing service leaves its jobs untouched; enrichment waits while something plays. `defer_job` is private to `jobs.rs` | 1, 2, 16, 17 |
| 5c | `StepOutcome::{Completed, Deferred, Interrupted}(JobTarget::Enrich(item))` for every end of an enrichment | 18 |
| 5c | `jobs` keeps `AUTOINCREMENT` (seen in the branch); `complete_job` and `fail_job` go by the id of the row | 1, 26 |
| 5c | the recognised picture names are in `koma-library/src/local.rs`; `is_season_folder`, `is_part_folder` in `name.rs` | 26 |
| 5a, 5b (on main) | `Catalogue`, `TmdbClient`, `FanartClient`, `ApiKeys`, `Pictures`, `STORE_BYTES`, `DiskCache::{open, sweep, clear}`, `OfflineFlag::set_offline` | 17, 18, 23 |
| 6b | `SessionContext::pictures: Option<DiskCache>`, the folder `artwork` with `STORE_BYTES`. `open_pictures(cache)` in `run.rs` makes the cache folder for the user only (`create_private`) and then opens the store, so a second cache in it needs nothing of its own for that | 12, 18, 23 |
| 6b | `Artwork::{start(load, wake, missing) -> io::Result, want(&mut self, page, Vec<Wanted>), retry(&self, ItemId), stop(&self), join_within(&mut self, limit) -> bool}`. `missing: Fn(ItemId)` is called without the lock and a panic in it is caught; until 7h it writes a debug line (`start_pictures` in `window.rs`). `on_phase` and `before_frame` give the ids of the pictures that can be shown from now on; nothing here uses them (pull request 8) | 12, 18, 23 |
| 6b | `lifecycle::join_workers(limit, startup, artwork) -> (bool, Option<StartupOutcome>)`: both share the limit, and the answer of `artwork` is ignored (ADR-0072) | 12 |

## Findings and Notes That Name This Pull Request

| Entry | Where it is covered |
|---|---|
| Merge condition: `queue_old_details` and the sweep of both caches, five minutes after the start, then daily | D24, Task 18 |
| Merge condition of plan 6: `missing` and `retry` | Tasks 18 and 23 |
| Collect changes before a scan | D13, Task 6 |
| Leave jobs alone for a few minutes when the provider is down; always set `search` and `enrich` | D22, D23, Task 17; the second is changed with a reason |
| New and changed NFO and picture files | D29 to D31, Task 26 (7i) |
| A source that comes back resets the wait | D18, Tasks 1, 14 and 15 |
| "Refresh metadata" has to clear the JSON cache | Task 18 |
| Clock far in the past or future | D24, D25. A clock far **ahead** still empties the picture store at the sweep and lets the clean-up drop library rows early. Both come back by themselves, and nothing the user made is lost (D1). Stays a finding |
| One `DiskCache` for each folder, clones for all | Task 18 |
| Writing a picture again fails although an old copy is stored; every status from 500 to 599 silences a host (5c or 7) | done in 5c |
| Listing a folder of 1,000 videos (**not** measured in 5c so far) | Task 16 measures it first if 5c has not; above 100 ms the job thread keeps the last listing for the jobs of one folder (Task 16); otherwise nothing is done |
| V-116, folder picker and Flatpak | D27, Task 22. The part about `rfd` goes to the picker for Windows and macOS, the part about Flatpak stays **[Verify]** |
| Roots in one form; no path that is not Unicode | D28, Task 22 |
| `list_with_stat` can hang on a dead mount | D7, D17, Special Cases |
| `Other` means unavailable and not deleted | unchanged; test in Task 26 |
| `StaleNetworkFileHandle` and `ResourceBusy` | Task 4 maps both to `SourceError::Unavailable` |
| The key of a playing item must not change | D10, Task 2 |
| `prepare_cached` for library writes (licence of `hashlink`) | not done: the last measurement met the scan budget 27 times over ([performance](../../testing/performance.md)). Stays a finding |
| Windows: a drive mounted in a folder is skipped as a link; size and time of hard links can be old | stay findings; no picker exists there yet. New beside them: whether notify reports a renamed root on Windows is **[Verify]** (its source only shows a deleted one) |
| `org.freedesktop.FileManager1` and other rights in Flatpak | present in the manifest. A portal needs no right |

---

# Pull Request 7a: Jobs, Playing Item and Clean-up

### Task 1: Waits, and One Job at a Time (`koma-core`, `koma-db`, `koma-library`)
**Files:** `koma-core/src/jobs.rs`, `koma-db/src/jobs.rs`, `koma-library/src/jobs.rs`, `enrich.rs`, their tests

```rust
// koma-core
/// No job is told to wait longer. A longer time was written with a wrong clock.
pub const LONGEST_WAIT: Duration = Duration::from_hours(1);

// koma-db, impl Databases
/// Makes the jobs of a source ready at once: those of its files, and those of the items and shows that have a file in it.
pub fn retry_source(&self, source: SourceId) -> Result<(), DbError>;

// koma-library
/// How long an enrichment waits at least when the provider gave no answer.
pub const PROVIDER_BACKOFF: Duration = Duration::from_mins(5);
/// The job that is next with these services.
pub fn pick_job(store: &dyn JobStore, services: &JobServices<'_>, now: SystemTime) -> Result<Option<Job>, StoreError>;
pub fn run_job(store: &dyn JobStore, services: &JobServices<'_>, job: Job, now: SystemTime, interrupt: &Interrupt) -> Result<StepOutcome, StoreError>;
/// Puts a job off with its backoff, also one that has panicked.
pub fn defer_job(store: &dyn JobStore, job: Job, now: SystemTime) -> Result<StepOutcome, StoreError>;
```

- [ ] `run_next_job` becomes `pick_job` and `run_job`, and stays as both together for `run_ready_jobs`. The caller knows the job and can defer exactly that one after a panic.
- [ ] `MAX_BACKOFF` becomes `LONGEST_WAIT`. `next_job`: `(not_before <= ?1 OR not_before > ?1 + 3600000)`, with the number from the constant.
- [ ] `retry_source` sets `attempts` and `not_before` to 0 where one of them is not 0, in one `UPDATE`.
- [ ] An enrichment that asked the provider and got no answer waits at least `PROVIDER_BACKOFF`; one that stopped before that because the drive is away, or lacks only a picture, its plain backoff. 5c has one value for "the drive is away" and "the provider is away" (`LookError::Away`) and one place that writes the wait (`settle`): tell the two apart there, and leave its check of key and state as it is.
- [ ] `defer_job` becomes public for the job that panicked. It changes the row only while `attempts` is what the job was picked with: a trigger that has reset the row for a new match in the meantime wins.
- [ ] `retry_source` leaves the count of tries for a picture alone; a drive that is back says nothing about it.
- [ ] **Before starting:** go through the rows of 5c in "What Must Be True", and look for a wait that 5c writes anywhere else.

**Tests:** `a_time_written_by_a_fast_clock_does_not_block` (one hour ahead waits, one millisecond more runs), `retry_source_wakes_every_kind` (four kinds; an episode's show; a source with the same paths stays as it was), `a_deferred_job_is_not_the_next_one`, `defer_takes_the_job_that_ran` (another one with a higher priority was queued meanwhile), `an_outage_waits_five_minutes` (also when the drive is away too), `a_missing_drive_waits_five_seconds`, `a_missing_picture_keeps_its_own_wait`, `a_panic_does_not_undo_the_reset_of_a_new_match`.

**Verify:** `cargo test -p koma-db -p koma-library` · **Commit:** `feat(library): reset waits of a returned source`

### Task 2: The Playing Item (`koma-core`, `koma-db`, `koma-library`)

```rust
// koma-db, impl Databases
/// Notes what plays and gives its key, which stays until this is called again. Waits for a batch that is being written.
pub fn set_playing(&self, item: Option<ItemId>) -> Result<Option<ItemKey>, DbError>;
// JobStore and JobWrite
fn playing_item(&self) -> Option<ItemId>;
```

- [ ] The item is kept in `Databases` beside the library connection and is read and set only with its lock. `RunPolicy` goes: `pick_job` asks the store.
- [ ] Inside the closure of `write_jobs`, before the first write: a fingerprint is not saved while anything plays; a match is not saved for the playing item, and among the episodes of a show the playing one is left out and queued, as today. A job that was held back this way returns `Deferred` and keeps its row, attempts and wait. It cannot spin, because `pick_job` leaves it out while the item plays.
- [ ] At the end of the same closure, in `accept` and in `match_episode`: compare the key of the playing item with the one it had at the beginning. If it is another one, or the item is gone, the closure fails, so the batch is rolled back, and `defer_job` puts the job off with its backoff. Without the backoff `pick_job` would give it again at once, because the job is about another item. What `copy_state` has already written to `user.db` stays and does no harm: doing it again changes nothing (`user.rs:330-335`).
- [ ] If the item is gone, `set_playing` gives `None` and notes it all the same.

**Tests** (the search of the fake waits at a gate): `a_match_that_ends_during_playback_changes_no_key`, `a_show_matched_during_playback_leaves_the_playing_episode`, `a_match_of_another_copy_keeps_the_playing_key` (two unmatched items with the same content; one plays while the match of the other is saved; item and key stay, the job waits, and after playback and the wait both are one film with the position), `a_fingerprint_that_ends_during_playback_is_not_saved`, `after_playback_they_are_done`, `a_job_held_back_is_not_picked_during_playback`, `set_playing_does_not_wait_for_a_search`, `a_position_saved_under_the_given_key_is_found` (match during playback, then stop, then match again).

**Verify:** `cargo test -p koma-db -p koma-library` · **Commit:** `fix(library): keep the key of what plays`

### Task 3: A Clean-up That Deletes No History (`koma-db`)
**Files:** `koma-db/src/library.rs`, `user.rs`, tests; new ADR "Koma keeps what the user did until the user removes it"; `docs/adr/README.md`; links in the heads of ADR-0027 and ADR-0063

```rust
/// Forgets up to 200 files that are missing for more than 30 days or belong to a removed source, and items without files.
/// What the user did with them stays. Tells whether there is more to do.
pub fn clean_up(&self, now: SystemTime) -> Result<bool, DbError>;
```

- [ ] Goes: `UserDb::forget`, the part of `drop_missing` about keys, and `waits_for_fingerprints`. A file that moved and gets its fingerprint only after its old row went is found again by its key (see Decisions). What it loses is the date "added", and it is matched and enriched again.
- [ ] The rule that every source was listed since (`min(started)`) stays.
- [ ] The ADR gives the case of the mounted drive, the estimate of the size, and says that a way to delete history belongs to pull request 20.

**Tests:** `state_outlives_the_file` (position, mark, favourite and choice of a matched film, an unmatched film and an episode), `a_file_that_comes_back_finds_its_state` (after 40 days, new item id, other path, other source; for an unmatched one after its fingerprint, for a matched one after the search, for a chosen one without a search), `a_drive_inside_a_source_loses_nothing`, `a_wrong_clock_loses_nothing`, `old_state_does_not_mix_with_a_file_that_gets_known_content` (after the clean-up; this is D2), `two_hundred_files_a_step` (200 and 201), `a_stop_between_two_steps_is_made_up_for`, `a_removed_source_goes_at_once`. Tests that expect the state to go are changed, each named in the commit.

**Verify:** `cargo test -p koma-db` · **Commit:** `fix(db): keep history of files that went away`

### Task 4: Small Reads and Findings (`koma-db`, `koma-core`)

```rust
/// Whether the library has a file of this source, also a missing one.
pub fn has_files(&self, source: SourceId) -> Result<bool, DbError>;
/// The folders directly below the root of each source that the library knows or for which something was chosen.
pub fn library_folders(&self) -> Result<Vec<SourceFolder>, DbError>;
```

- [ ] `library_folders` joins the first part of the paths in `files` with `source_folders`, so a folder that was left out before its first scan has a row and can be taken in again. One statement on the reader's connection.
- [ ] `StaleNetworkFileHandle` and `ResourceBusy` become `SourceError::Unavailable`.

**Tests:** `has_files_counts_missing_ones`, `a_folder_left_out_before_its_first_scan_is_listed`, `a_folder_without_videos_is_not_listed`, `files_in_the_root_make_no_folder`, `a_stale_handle_is_no_missing_file`.

**Verify:** `cargo test -p koma-db -p koma-core` · **Commit:** `feat(db): list the folders of the library`

- [ ] READMEs, privacy (see Documents), progress. Gate of 7a.

---

# Pull Request 7b: Shared Types, Watching and Planning

### Task 5: The Types Between Threads and Pages (`koma-ui`)
**Files:** new `koma-core/src/source_state.rs`, new `koma-ui/src/data.rs`; `koma-ui/Cargo.toml` (`koma-core`), both `lib.rs`

```rust
// koma-core, because koma-library needs them too
pub enum SourceState { Checking, Connected, Empty, Away }
/// Stuck: the source that is scanned is Away, or one listing takes longer than 30 s. The scan thread may hang, and all
/// other scans wait.
pub enum ScanNow { No, Runs, Stuck }
pub struct SourceNow { pub id: SourceId, pub state: SourceState, pub scan: ScanNow, pub hourly: bool }
/// All sources at one moment. The one with the higher revision is newer.
pub struct SourcesNow { pub revision: u64, pub sources: Vec<SourceNow> }

// koma-ui
pub enum SourceKind { Local }
pub struct SourceTile { pub id: SourceId, pub kind: SourceKind, pub name: String, pub items: u32 }
pub struct FilesData { pub visit: u64, pub sources: Vec<SourceTile>, pub favourites: Vec<VPath> }
/// What the library knows of a folder. The folder on the disk comes on its own.
pub struct FolderData { pub visit: u64, pub titles: Vec<TitleRow>, pub videos: Vec<VideoRow> }
pub struct TitleRow { pub item: ItemId, pub title: String, pub year: Option<u16> }
pub struct VideoRow { pub path: VPath, pub item: ItemId }
pub struct FolderListing { pub visit: u64, pub folders: Vec<VPath> }
pub struct LibraryData { pub visit: u64, pub films: u32, pub episodes: u32, pub others: u32, pub review: u32, pub updated: Option<SystemTime>, pub sources: Vec<SourceTile>, pub folders: Vec<SourceFolder> }
pub struct SettingsData { pub offline: bool, pub notice_seen: bool }
pub struct ScanSummary { pub source: SourceId, pub available: bool, pub added: usize, pub returned: usize, pub missing: usize, pub complete: bool }
```

- [x] `Debug` by hand where a name, title or path is inside (ADR-0028).

**Tests:** `debug_output_holds_no_names`. · **Commit:** `feat(ui): add the types of the files pages`

### Task 6: Watching (`koma-library`)
**Files:** `koma-library/src/watch.rs`, new `koma-library/src/watch_plan.rs`

```rust
pub const SETTLE: Duration = Duration::from_secs(10);
pub const LONGEST_DELAY: Duration = Duration::from_mins(5);
pub const MOST_FOLDERS: usize = 16;

/// Collects the changes of one source until they are worth a scan (D13). Replaces WatchBatcher.
pub struct WatchPlan { /* source, root, left-out folders, waiting folders or the whole source, each with first and last change */ }
impl WatchPlan {
    pub fn new(source: SourceId, root: PathBuf, left_out: Vec<SourceFolder>) -> WatchPlan;
    pub fn push_event(&mut self, event: &Event, now: Instant);
    pub fn push_all(&mut self, now: Instant);
    pub fn take_due(&mut self, now: Instant) -> Option<WatchAction>;
    pub fn next_due(&self) -> Option<Instant>;
}

/// What the watch thread has to do now. Several can be set at once.
#[derive(Default)]
/// rewatch: the root itself was moved or deleted, so the watcher follows the wrong folder.
pub struct WatchWork { pub stop: bool, pub look: bool, pub rewatch: bool, pub list: Option<ListWish>, pub scan: Option<WatchAction>, pub incomplete: bool, pub ended: bool }
pub struct ListWish { pub visit: u64, pub folder: Option<VPath> }

/// Where notify and Koma leave their messages for one watch thread (D12).
pub struct WatchInbox { /* Mutex<plan and slots>, Condvar */ }
impl WatchInbox {
    pub fn look_now(&self);
    pub fn list(&self, wish: ListWish);
    pub fn set_left_out(&self, folders: Vec<SourceFolder>);
    pub fn stop(&self);
    /// Waits until there is work or until this time.
    pub fn wait(&self, until: Instant) -> WatchWork;
}
impl FolderWatcher {
    pub fn new(root: PathBuf, inbox: &Arc<WatchInbox>) -> Result<FolderWatcher, WatchError>;
}
```

- [x] `DEFAULT_DEBOUNCE`, `drain_batch`, `recv_batch` and the channel go. The rules of `WatchBatcher` for paths stay with their tests.
- [x] The callback takes the lock for one event, calls no other code under it, and wakes the thread only when `next_due` gets earlier than the thread waits for. A long copy so causes one wake-up per due time and not one per event.
- [x] A folder inside another waiting one joins it with the earliest first and the latest last change. The 17th folder turns all into the whole source.
- [x] An event with the path of the root itself sets `look` and the whole source; `rewatch` too, but only for `Remove(_)` and `Modify(Name(_))`, and not from an **older** watcher. Any other event on the root, such as new rights, needs no new watcher. `MaxFilesWatch` sets `incomplete`; any other error means the whole source.
- [x] `ended` is set when the callback is dropped, which also happens when notify's thread panics. The callback knows the number of its watcher, and the end of an **older** one is ignored.
- [x] Changed left-out folders ask for the whole source.

**Tests:** `a_folder_is_due_when_quiet` (one millisecond before and at the time), `a_long_copy_is_scanned_every_five_minutes`, `a_quiet_folder_does_not_wait_for_a_busy_one`, `a_folder_joins_its_parent` (both orders), `a_sibling_with_a_longer_name_does_not_join` (`Show` and `Show 2`), `many_folders_become_one_scan` (16 and 17), `a_hundred_thousand_events_keep_sixteen_folders`, `a_wish_is_answered_during_a_quiet_wait` (wait until in one hour; a listing, a look and a stop each arrive at once), `a_newer_wish_replaces_the_older`, `events_of_one_folder_wake_once`, `a_dead_watcher_is_told_from_silence`, `the_end_of_an_old_watcher_is_ignored`, `the_limit_is_reported_and_changes_go_on`, `an_event_on_the_root_asks_for_a_look`, `only_a_moved_or_deleted_root_asks_for_a_new_watcher` (also a file moved directly below the root, and an old watcher). One test with real folders: copy, rename, delete.

**Verify:** `cargo test -p koma-library` · **Commit:** `feat(library): collect changes before a scan`

### Task 7: Several Folders in One Scan (`koma-library`)
**Files:** `koma-library/src/scan.rs`, `crates/koma-ffmpeg/examples/scan.rs`

- [x] `scan_folder` becomes `scan_folders(folders: &[VPath], ...)` and reads the files of the source once. The folders do not lie in each other (Task 6), so one listing changes nothing the next one needs. Reports are added up.
- [x] `MOST_FILES` (500,000, D21): the walk stops, `complete` is false, new `too_many` is true.

**Tests:** `two_folders_read_the_files_once` (the fake counts), `one_missing_folder_does_not_stop_the_other`, `parts_of_a_film_in_two_folders_stay_two_films` (as today), `too_many_files_mark_nothing_as_gone` (the limit is a parameter of a private function).

**Commit:** `feat(library): scan several folders at once`

### Task 8: Which Scan Is Next (`koma-library`)
**Files:** new `koma-library/src/scan_queue.rs`

```rust
pub enum ScanTask {
    CleanUp,
    /// back: the source was away, so the waits of its jobs are reset first (D18).
    Scan { source: SourceId, action: WatchAction, by_user: bool, back: bool },
}
impl ScanQueue {
    pub fn ask(&mut self, source: SourceId, action: WatchAction, by_user: bool);
    pub fn ask_back(&mut self, source: SourceId);
    pub fn ask_clean_up(&mut self);
    pub fn forget(&mut self, source: SourceId);
    /// A source that is not usable keeps its entry. While a video plays only what the user asked for is given.
    pub fn next(&mut self, playing: bool, usable: impl Fn(SourceId) -> bool) -> Option<ScanTask>;
}
```

- [x] Joining keeps the place in the order, and the marks `by_user` and `back` when either has them.

**Tests:** `the_clean_up_goes_first`, `then_the_user_then_the_oldest` (sources 7, 3, 5 asked in this order), `a_whole_source_replaces_folders` (both ways), `a_source_that_is_away_waits_and_blocks_nobody`, `playback_holds_back_automatic_scans`, `a_wish_during_playback_makes_the_waiting_scan_the_users`, `a_removed_source_is_forgotten`.

**Commit:** `feat(library): queue scans by source`

### Task 9: Which Source Can Be Used (`koma-sources`, `koma-library`)
**Files:** `koma-sources/src/local.rs`, new `koma-library/src/source_states.rs`

```rust
// koma-sources
pub struct RootLook { pub empty: bool, /* only on Unix */ pub device: Option<u64> }
impl LocalSource {
    /// Looks at the root: whether it can be listed, and its first entry only.
    pub fn look_at_root(&self) -> Result<RootLook, SourceError>;
}
// koma-library
pub enum Seen { AsBefore, Back, /* another device; at most once an hour */ Replaced }
impl SourceStates {
    pub fn set_sources(&mut self, sources: &[SourceId]);
    pub fn look_begins(&mut self, source: SourceId, now: Instant);
    pub fn look_ended(&mut self, source: SourceId, look: Option<RootLook>, now: Instant) -> Seen;
    pub fn set_has_files(&mut self, source: SourceId, has_files: bool);
    /// It cannot be watched completely and is scanned every hour.
    pub fn set_hourly(&mut self, source: SourceId, hourly: bool);
    /// The source that is scanned now.
    pub fn set_scanning(&mut self, source: Option<SourceId>);
    /// The scan begins or ends to list one folder. `set_scanning` ends it too.
    pub fn listing_begins(&mut self, now: Instant);
    pub fn listing_ended(&mut self);
    pub fn state(&self, source: SourceId, now: Instant) -> SourceState;
    /// For the interface. Each call gives a higher revision.
    pub fn all(&mut self, now: Instant) -> SourcesNow;
}
```

- [x] The rules of D17. `device` needs only `std::os::unix::fs::MetadataExt`.
- [x] `WatchCall::{List, Watch}`, `LONGEST_WATCH` (1 minute), `call_begins` and `call_ended` time watch-thread calls outside a look, so a hanging call marks the source `Away`.
- [x] The device number is taken over only by a look that says `Back` or `Replaced`, which is when the scan is asked for. A look within the hour says `AsBefore` and keeps the old number. When the last finished look was already `Connected`, a same-device slow look and a changed-device look each return `Back` at most once an hour under their own timer.
- [x] A look that ends for a removed source is ignored.

**Tests:** `an_empty_root_with_known_files_is_empty`, `an_empty_new_folder_is_connected`, `a_look_that_hangs_makes_it_away` (after 10 s, without any message; it comes back when the look ends), `a_scan_of_a_source_that_hangs_is_stuck`, `a_listing_that_hangs_is_stuck_although_the_root_answers` (one millisecond before 30 s and at 30 s; many short listings that take longer together are not; it runs again when the listing ends), `each_snapshot_has_a_higher_revision`, `another_device_is_replaced`, `a_device_that_changes_each_time_counts_once_an_hour`, `a_change_of_device_within_the_hour_is_made_up_for` (the look after the hour says `Replaced`), `the_first_look_counts_as_back`, `a_late_look_of_a_removed_source_is_ignored`; in `koma-sources` `a_root_that_is_a_file_is_an_error`, `a_look_reads_no_whole_folder` (a private part takes the iterator).

**Commit:** `feat(library): track which sources are there`

- [ ] READMEs, progress. Gate of 7b.

---

# Pull Request 7c: Store Thread, Start and End

## The Threads

| Thread | Owner, start | Messages in | Messages out | Bounds | End |
|---|---|---|---|---|---|
| `koma-startup` (exists) | `StartupDriver` | answer to a question; first frame drawn | databases to `Workers`; result of `check_files` | one run | stage 1 cancels its waits; stage 3, shares 500 ms |
| `koma-store` | `Workers`, when the databases are open | list of changes; one slot for each view | views, states and messages to the `Outbox`; new sources to `Workers` | one change for each action of the user; 4 slots | stage 2: does what is in the list, reads no view, ends. No limit of its own; the watchdog ends the process after 3 s |
| `koma-scan` (7d) | `Workers`, after `check_files` | `ScanQueue` | "wake" to jobs; states, "library changed", results to the `Outbox` | one entry for each source | stage 1 triggers its `Interrupt`; stage 3, shares 500 ms |
| `koma-watch-<n>` (7d; n is the id) | `Workers`, one for each source of this computer | `WatchInbox`: events, look, list, left-out folders, stop | `SourceStates`, `ScanQueue`; states and a listing to the `Outbox` | 16 folders, one slot for each wish | stage 1; stage 3 with what is left of the 500 ms; a late one is only logged |
| `koma-jobs` (7e) | `Workers`, after `check_files` | set of missing items; "refresh"; "wake" | items to retry and "library changed" to the `Outbox`; clean-up to `koma-scan` | set as large as the library at most | like `koma-scan` |
| notify's own thread | `FolderWatcher` | the system | `WatchInbox` | | with the watcher |
| `koma-folder-picker` (7h) | `Workers`, one at a time | none | chosen folder to the `Outbox` | one | not joined: it holds nothing and waits for the user |
| `koma-art-1/2`, `koma-log`, `koma-watchdog` | as in 6b and before | | | | |

**Who waits for whom.** No inbox lock is held while a database or a source is used. `Databases` has its own order (library, then user). `koma-store` may wait for a batch of 64 files when it calls `set_playing`; its reads use the reader's connection and do not wait.

**Shutdown.** Stage 1: `Artwork::stop`, `Workers::stop` (flag "stopping", interrupts, wake all), then the question of the start is cancelled. Stage 2: `koma-store` finishes. Stage 3: start-up worker, scan and jobs within 500 ms; then artwork and watch threads with the rest, only logged. Stage 6: `Arc::try_unwrap` and `close`.

### Task 10: One Way to the Interface (`koma-app`)
**Files:** new `crates/koma-app/src/outbox.rs`

```rust
#[derive(Default)]
pub struct Updates {
    pub sources: Option<SourcesNow>,
    pub files: Option<FilesData>,
    pub folder: Option<FolderData>,
    pub listing: Option<FolderListing>,
    pub library: Option<LibraryData>,
    pub settings: Option<SettingsData>,
    pub library_changed: bool,
    pub retry: BTreeSet<ItemId>,
    pub messages: Vec<Message>,
}
impl Outbox {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Outbox;
    pub fn put(&self, change: impl FnOnce(&mut Updates));
    /// The only way for the states of the sources. Drops a revision that is older than the last one, also when that was
    /// taken already, and wakes nobody when the states are equal.
    pub fn put_sources(&self, sources: SourcesNow);
    /// Takes everything and closes the wake-up.
    pub fn take(&self) -> Updates;
}
/// What becomes a toast. The interface makes the text.
pub enum Message { ScanDone(ScanSummary), SourceAdded(String), SourceRemoved(String), Refreshing(u32), CannotSave, Damaged, NotWatched(SourceId) }
```

- [x] `wake` is called without the lock and only when none is open. The interface calls `take` also when a page opens.
- [x] At most 8 messages; the same kind for the same source replaces the older one, then the oldest goes.

**Tests:** `many_updates_wake_once`, `an_update_during_take_wakes_again`, `the_latest_of_a_kind_wins`, `an_older_snapshot_never_replaces_a_newer_one` (the newer one still waits, and was taken already), `equal_states_wake_nobody`, `both_halves_of_a_folder_arrive` (both orders, one `take` and two), `nine_messages_keep_the_last_eight`.

**Commit:** `feat(app): collect updates for the interface`

### Task 11: `koma-store` (`koma-app`)
**Files:** new `crates/koma-app/src/store_thread.rs`

```rust
pub enum Change {
    AddSource { name: String, root: String },
    RemoveSource(SourceId),
    IncludeFolder { folder: VPath, included: bool },
    FavouriteFolder { folder: VPath, favourite: bool },
    NoticeSeen,
    OfflineMode(bool),
    /// Starts or ends playback; the key goes to the caller (pull request 10).
    Play { item: Option<ItemId>, answer: Sender<Option<ItemKey>> },
}
pub enum View { Files, Folder { source: SourceId, folder: Option<VPath> }, Library, Settings }
impl StoreInbox {
    pub fn change(&self, change: Change);
    /// The view that is on the screen, with the number of the visit. A newer one of the same kind replaces it.
    pub fn show(&self, view: View, visit: u64);
}
```

- [x] The loop: all changes in order, then the oldest view, then give `SourceStates::all` to `Outbox::put_sources`, which compares it with the last one of **any** thread. Wait at most 30 s. So a look that hangs is shown at most 40 s after it began without anyone telling it.
- [x] Each step runs in `catch_non_fatal`. A change that fails sends `CannotSave` and reads the view again, so that a switch goes back to what is stored.
- [x] After `OfflineMode`, whether saved or not, `Online` gets what is **stored** (Task 17), but only when no newer `OfflineMode` waits in the list. The look at the list and `Online::stored` happen under the lock of the inbox. The interface puts "on" into the list first and calls `go_offline` after that, so no order of the two threads puts Koma online between them. Then the switch, the file and the requests agree, and if saving "on" fails, the toast and the switch say that Koma is still online. After `NoticeSeen` it is told that the notice was closed, also when that was not saved.
- [x] At the start it reads the settings, the sources, their left-out folders and `has_files` (all but the last from `user.db`, the last on the reader's connection).
- [x] After a change of sources or folders it reads them again and gives them to `Workers::set_sources`; if that read fails, again at the next wake-up. A new source is scanned as a wish of the user (7d).
- [x] `View::Folder` sends `FolderData` from the library and leaves a `ListWish` in the inbox of the watch thread, which sends `FolderListing`. `koma-store` never lists a folder itself, because that can hang.

**Tests:** `a_read_after_a_change_sees_it`, `changes_keep_their_order`, `a_slot_holds_the_last_wish`, `every_change_is_done_before_the_end` (stop with five waiting), `a_failed_change_says_so_and_shows_the_old_state`, `a_failed_offline_switch_leaves_everything_as_stored`, `off_and_on_again_never_goes_online` (saving "off" waits at a gate until "on" is in the list; `may_ask` is false at each step), `a_panic_does_not_end_the_thread`, `a_source_that_hangs_is_shown_without_a_message`, `a_folder_of_a_hanging_drive_does_not_block_the_next_change`.

**Commit:** `feat(app): read and save on koma-store`

### Task 12: `Workers` and the End (`koma-app`)
**Files:** new `crates/koma-app/src/workers.rs`; `startup.rs`, `lifecycle.rs`, `run.rs`, `window.rs`; new ADR "Late watch threads do not keep the databases open"

```rust
pub struct WatchedSource { pub source: Source, pub folders: Vec<SourceFolder>, pub has_files: bool }
impl Workers {
    pub fn new(outbox: Arc<Outbox>, sources: SourceMaker, times: Times) -> Workers;
    /// For koma-startup. Does nothing after stop.
    pub fn starter(&self) -> Starter;
    pub fn store(&self) -> &StoreInbox;
    pub fn scan(&self, source: Option<SourceId>);
    pub fn look_again(&self, source: SourceId);
    pub fn set_sources(&self, sources: Vec<WatchedSource>);
    pub fn stop(&self);
    pub fn finish_store(&self);
    /// Whether every thread that can write has ended. Late watch threads are logged by number.
    pub fn join_within(&self, limit: Duration) -> bool;
}
impl Starter {
    pub fn databases_open(&self, databases: &Arc<Databases>);
    pub fn first_frame_drawn(&self, sound: bool);
}
```

- [x] `Opened::databases` becomes `Arc<Databases>`. Taking it back and closing it is a function in `lifecycle.rs`, so that `window.rs` stays without decisions.
- [x] One lock holds the handles and the flag "stopping". `finish_store` and `join_within` (7d) take the handles **out**, release the lock and join then. `set_sources` after `stop` returns at once and starts nothing.
- [ ] `join_workers` of 6b gets one more closure, for `Workers::join_within`. It runs after the start-up worker and before artwork with what is left of the limit, and its `false` makes the first value of the result `false`. The log line in `finish_shutdown` then no longer names only the start-up worker.
- [ ] `Times` holds the long times (10 s, 5 min, 30 s, 6 h) with `Default`; only tests pass others.
- [x] Call `SourceStates::set_has_files` before the first look for each source, so an empty mount point does not count as `Connected` until the next look.

**Tests:** `nothing_starts_after_stop` (stop at each step of the start), `stop_with_a_waiting_add_source_ends` (the store is held at a gate, a source is waiting, `stop` and `finish_store` are called, the gate opens: the source is saved, no thread is started, all within the limit), `a_writer_that_hangs_keeps_the_databases`, `a_watch_thread_that_hangs_does_not`, `a_late_artwork_worker_holds_no_databases` (it hangs with `missing` and `wake` in its hands; `Arc::try_unwrap` works), `a_forgotten_clone_is_unjoined`, `the_threads_have_their_names`.

**Note (7c, as built):** no `Starter`, `SourceMaker`, `Times`, `scan`, `look_again` or `join_within`, because nothing would use them yet. They, the two open boxes above and the tests `a_writer_that_hangs_keeps_the_databases` and `a_watch_thread_that_hangs_does_not` come with 7d.

**Commit:** `feat(app): own and end the workers`

### Task 13: Repair at the Next Start (`koma-app`)
**Files:** `startup.rs`, new `crates/koma-app/src/damage.rs`

```rust
/// Notes in the data folder that the databases have to be checked before they are opened again.
pub fn mark_damaged(folder: &Path) -> io::Result<()>;
// Startup knows whether the mark is there, and whether a sound library was already rebuilt once.
Step::Check            // after Look, when the mark is there and user.db is neither missing nor empty
Step::SetLibraryAside
Event::Checked { library: Result<(), DbError>, user: Result<(), DbError> }
Event::LibrarySetAside(Result<(), DbError>)
```

- [x] `Look` stays the first step, because the question needs the number of backups.
- [x] A missing or empty `user.db`, also when a restored copy waits to take its place, is **not** checked: `open` first saves a log that lies beside such a file (`keep_stray_log`, `databases.rs:353-369`), and nobody has verified that a connection that only reads leaves that log alone. The start goes on as without the mark. Nothing is missed, because `open` begins a new library for a new or restored `user.db` (`databases.rs:192-215`).
- [x] `Checked`: is `user.db` damaged, ask as today, with "restore" when there are backups; the library then needs no step of its own, for the same reason. Is only `library.db` damaged, set it aside. Every other error of the check is logged and the start goes on as without the mark.
- [x] Both sound: something was not readable all the same, so `library.db` is set aside **once**, and an empty file `library-rebuilt` notes that. When both are sound again at a later start with the mark, nothing is set aside: that is logged, and the toast of `Damaged` in each session tells the user. `library-rebuilt` goes when a check finds real damage.
- [x] The mark is removed after `Databases::open` has worked, not before, so quitting at the question or a crash asks again.
- [x] `Workers::damaged()`, also called when `check_files` after the first frame finds damage (`sound` is false): the first call writes the mark, stops scans and jobs (7d, 7e) and sends `Damaged`; later calls do nothing. `koma-store` goes on. If the mark cannot be written, that is logged; the next damage or check writes it.

**Tests:** `deep_damage_is_repaired_at_the_next_start` (a page in the middle of each file is overwritten; `open` alone does not see it, which the test shows first), `a_damaged_user_file_is_asked_about_first` (the library is not set aside before the answer), `the_question_after_a_check_offers_the_backups`, `a_log_beside_a_blank_user_file_is_kept_with_the_mark` (missing and empty; the log is found under the damaged name, byte for byte), `a_sound_library_is_rebuilt_only_once` (the damage is reported in three sessions), `damage_in_user_data_is_never_set_aside_unasked` (byte for byte), `an_error_named_library_from_the_reader_is_checked` (`user.db` is damaged, the read names `Library`), `quitting_at_the_question_asks_again`, `the_mark_goes_after_a_good_start`, `damage_is_told_once`.

**Commit:** `fix(app): repair damaged databases at the start`

- [ ] Documents and gate of 7c. Until 7h nothing calls `AddSource`, so a build has these threads and no source.

---

# Pull Request 7d: Scanning and Watching

### Task 14: `koma-scan` (`koma-app`)
**Files:** new `crates/koma-app/src/scan_thread.rs`

**From 7c:** a new source is not scanned yet: after `set_sources`, `koma-store` has to call `workers.scan(Some(id))`. `Workers::damaged` notes and tells damage; `koma-scan` and `koma-jobs` look at that before each request and give it their `Interrupt`.

- [ ] Take the next `ScanTask` with what plays and which sources are Connected; read the left-out folders fresh from the database; run `scan_source` or `scan_folders` with a **new** `Interrupt` for each request. `stop` and the removal of the source trigger it.
- [ ] `now` is read at the start of each request, so shows that were copied one after the other keep their order in Recently added.
- [ ] Before and after a scan: `set_scanning` and the states to the `Outbox`.
- [ ] The scan gets its `MediaSource` in a small wrapper that calls `listing_begins` and `listing_ended` around `list_with_stat`. No lock is held during the listing.
- [ ] Look at the `Interrupt` **before** the report: a scan that is stopped before it begins looks like a source that is away, and must neither change a state nor be told to the user.
- [ ] Afterwards `set_has_files` from `Databases::has_files`; wake the job thread when something was added, changed or returned; `library_changed`; for **every** wish of the user that ends, also with an error, `ScanDone`. `available: false` is told with the words for the state of the source (Away or Empty) and never as "nothing new".
- [ ] A request with `back` calls `retry_source` first. A scan that is incomplete through folder errors, or ended with an error or a panic, runs again at the time of D16 and not at once.
- [ ] `CleanUp` calls `clean_up` until it says that nothing is left, and looks at "stopping" between two steps. What is left is done at the next upkeep.
- [ ] `Damaged` goes to `Workers::damaged()`.
- [ ] A scan that hangs in a dead mount cannot be stopped. As soon as the look of that source hangs too, or the listing takes 30 s (D17), its scan is `Stuck`. This thread cannot say so itself, so it is `koma-store` that notices and sends it (Task 11), and the page ends the spinner (Task 21). Scans of **other** sources wait until the system gives the call back. This limit is in the special cases and in the progress file.

**Tests:** `a_scan_wakes_the_jobs`, `a_stopped_scan_does_not_make_a_source_away`, `removing_a_source_ends_its_scan_and_cleans_up_after_it` (files of the other source with the same paths stay), `a_clean_up_stops_between_two_steps`, `stop_ends_a_scan_between_batches`, `a_scan_that_was_stopped_runs_at_the_next_start`, `an_empty_mount_point_is_not_nothing_new`, `a_scan_that_hangs_ends_the_spinner` (the listing waits at a gate, no message comes, the look hangs for 10 s), `a_scan_that_hangs_below_a_good_root_ends_the_spinner` (every look answers, the listing of one folder waits at a gate for 30 s), `a_folder_renamed_during_the_scan_keeps_its_state`, `a_folder_removed_during_the_scan_marks_nothing_else`, `a_source_that_is_back_resets_its_jobs_first`.

**Note (7d, as built):** `a_scan_wakes_the_jobs` moved to Task 16, because the job thread comes there. The clean-up is one step of 200 files for each round of the thread, not a loop.

**Commit:** `feat(app): scan sources on koma-scan`

### Task 15: `koma-watch-<n>` (`koma-app`)
**Files:** new `crates/koma-app/src/watch_thread.rs`

**From 7c:** the inboxes exist: `Workers` makes and stops one `WatchInbox` for each source and hands it left-out folders and wishes for listings. This task adds the threads that wait on them.

- [ ] The loop, with the function that makes a watcher passed in: `look_begins`, look, `look_ended`, states to the `Outbox` when they changed. `Back`, `Replaced` or `rewatch`: drop the old watcher, make a new one, then `ask_back` (D15, D18). Then `WatchInbox::wait` until the earliest of: something due, the next look, the next full scan.
- [ ] Remember whether a watcher currently exists: if making one fails with `PathNotFound` and the next look succeeds, make one then. Bracket `FolderWatcher::new` (`WatchCall::Watch`) and `ListWish` (`WatchCall::List`) with `SourceStates::call_begins` / `call_ended`.
- [ ] A listing goes to the `Outbox` with the number of its visit. While it hangs, the page shows what the library knows.
- [ ] `incomplete`, `ended` and a watcher that cannot be made: `set_hourly`, a scan every hour with a new try, `NotWatched` once for each source and start. `PathNotFound` is Away and not this case.
- [ ] `Workers::set_sources` compares by id: a new source gets a thread, a removed one gets `stop` and its handle is kept for the end, one that stays gets the new left-out folders.

**Tests** (looks, watchers and time are given by the test): `the_watcher_exists_before_the_first_scan`, `a_change_between_scan_and_watch_is_not_lost`, `a_drive_that_comes_back_is_scanned_once`, `a_drive_mounted_over_the_folder_is_noticed`, `a_new_folder_with_the_old_name_is_watched` (renamed and made again between two looks, the same device number; a later change in the new folder is seen, one in the old folder is not), `the_limit_leads_to_hourly_scans`, `a_dead_watcher_is_replaced`, `a_listing_comes_during_a_quiet_wait`, `the_interface_hears_that_a_source_went_away`, `a_hanging_look_blocks_no_other_source`, `a_removed_source_stops_its_thread`, `a_lost_change_is_found_after_six_hours`, `a_quiet_minute_has_few_wake_ups` (at most 5). One test with real folders and notify on each system.

**Note (7d, as built):** the commit is `feat(app): watch sources and list folders`. The folders below a folder that the library knows (`Databases::subfolders`, `FolderData::folders`) came with this task. A watcher that could not be made is tried again after the next look, not after any turn. A source that is scanned every hour and comes back to a folder that cannot be found is scanned at once. Every scan by time (D16) makes a new watcher, and an error of a running watcher brings the next one forward to at most an hour. `koma-scan` takes nothing of a source while its watch thread takes a turn, so a request that waits runs once the watcher is there.

**Commit:** `feat(app): watch the folders of each source`

- [ ] Documents and gate of 7d.

---

# Pull Request 7e: The Job Thread

Built as two pull requests. **7e-1** has what the thread needs from the libraries: `next_job` along `jobs_order`,
`Databases::queue_all_details() -> Result<usize, DbError>` and `From<DbError> for StoreError`; `DiskCache::sweep(now,
interrupt)` and the look at offline mode before each try; `koma_library::provider_pause`, which has no clock. **7e-2**
is `koma-app` alone and follows 7d. Where the text below places `ProviderPause` in `online.rs` or gives it a "closed
until", the thread keeps that time instead.

### Task 16: The Loop (`koma-app`)
**Files:** new `crates/koma-app/src/job_thread.rs`

```rust
/// What the job thread owns. Clients borrow from it on the thread's own stack.
pub struct JobParts { pub probe: Box<dyn MediaProbe + Send>, pub http: NetClient, pub keys: ApiKeys, pub answers: Option<DiskCache>, pub pictures: Option<DiskCache> }
impl JobInbox {
    pub fn missing(&self, item: ItemId);
    pub fn refresh_details(&self);
    pub fn wake(&self);
}
```

- [ ] One step: end if stopping; queue the missing items with `VISIBLE`; do upkeep if it is due; make `JobServices` by D22; `pick_job`; `run_job` in `catch_non_fatal`; act on the outcome; tell how long to wait. After `Completed` and `Deferred` go on at once, after `Idle` wait at most 30 s.
- [ ] Listing a folder of 1,000 videos through `koma-sources`: measure it first when [performance](../../testing/performance.md) has no number from 5c. Above 100 ms, keep the last listing for the next jobs of the same folder; otherwise do nothing.
- [ ] "Wake" is a flag under the lock and is read before waiting.
- [ ] The lookup of a source gives `None` unless it is Connected. Its jobs wait with their backoff, and D18 resets it.
- [ ] A panic: `defer_job` with that job. Errors of the store as written under D25; `Damaged` goes to `Workers::damaged()`.
- [ ] `library_changed` after each completed job; how often a view is read again is decided in Task 23.

**From 7d:** add the wake of the job thread beside `library_changed` in `scan_thread.rs`, with the test `a_scan_wakes_the_jobs`. Removal of a source asks for a clean-up (`ScanInbox::ask_clean_up`); upkeep is a second caller.

**Tests:** `a_wake_between_idle_and_the_wait_is_not_lost`, `a_lost_wake_costs_thirty_seconds`, `a_job_that_panics_is_deferred_and_the_next_runs` (a scan queues one with a higher priority during the panic), `a_full_disk_slows_down_and_tells_once`, `a_success_resets_the_wait`, `jobs_of_a_drive_that_is_away_do_not_hold_up_others`, `stop_during_a_job_leaves_it_ready`.

**Commit:** `feat(app): run jobs on koma-jobs`

### Task 17: When the Provider May Be Asked (`koma-app`)
**Files:** `crates/koma-app/src/online.rs`

**From 7c:** `online.rs` exists with `go_offline`, `stored`, `notice_closed`, `notice_seen` and `may_ask`; this task extends it.

```rust
pub const PROVIDER_PAUSE: Duration = Duration::from_mins(5);
/// Whether requests may go out. Offline until the settings were read, and until the notice was closed.
pub struct Online { /* OfflineFlag, notice seen, has a key */ }
impl Online {
    /// Works at once, before it is saved.
    pub fn go_offline(&self);
    /// What is stored. Also after a change that could not be saved.
    pub fn stored(&self, offline: bool);
    pub fn notice_closed(&self);
    pub fn may_ask(&self) -> bool;
}
/// Passes on to the provider and closes for PROVIDER_PAUSE when it is down.
pub struct ProviderPause<'a> { /* &dyn TitleSearch, &dyn DetailsSource, closed until */ }
```

- [ ] The `OfflineFlag` of the program starts as **on**. A read of the settings that fails leaves it on.
- [ ] `ProviderPause` implements `TitleSearch` and `DetailsSource`. Closed: `hint` and `details` with an id answer `Unavailable`; `details` with `local_only` or without an id passes through. `Unavailable` and `Interrupted` do not close it.
- [ ] One title whose answer can never be read also closes it, at most 5 minutes in each hour. Accepted and written down.
- [ ] The notice was closed but could not be saved: requests go out until the end of this run, and the notice comes again at the next start.

**Tests:** `nothing_is_asked_before_the_notice` (waiting jobs of all kinds; the fake client counts none), `closing_the_notice_starts_the_matches`, `offline_mode_works_before_it_is_saved`, `a_switch_that_was_not_saved_goes_back_in_both_places`, `unreadable_settings_stay_offline`, `a_failure_leaves_the_other_matches_untouched`, `one_job_tries_after_the_pause`, `an_answer_opens_it`, `offline_and_no_key_cause_no_pause`, `local_details_are_saved_during_the_pause`.

**Commit:** `feat(app): pause when the provider is down`

### Task 18: Upkeep, Missing Pictures, Refresh (`koma-app`, `koma-db`)

```rust
/// Queues the details of every matched and kept title without a wait and tells how many.
pub fn queue_all_details(&self) -> Result<usize, DbError>;
```

- [ ] Upkeep of D24. `NotFound` of a cache folder is no failure. A part that fails is logged and tried again a day later. While a video plays it waits.
- [ ] Missing pictures and `retry` as written under D25.
- [ ] "Refresh metadata": clear the cache of answers, then `queue_all_details`. `queue_all_details` sets the wait, `attempts` and the count of tries for a picture to 0 and leaves `enriched` alone, so what is there stays until the provider has answered. It runs between two jobs, so it cannot join one that is running. Offline it does nothing and says so.

**Tests:** `upkeep_comes_after_five_minutes_and_a_day` (one second before and at the time), `a_clock_that_jumps_does_not_move_upkeep`, `one_failed_sweep_does_not_stop_the_other_parts`, `upkeep_comes_during_endless_work`, `upkeep_waits_for_playback`, `a_missing_picture_is_fetched_first` (100 jobs are waiting), `an_item_reported_during_its_job_is_queued_after_it`, `every_end_of_an_enrichment_is_told`, `a_refresh_asks_the_provider_again`, `a_refresh_offline_changes_nothing`.

**Commit:** `feat(app): keep caches and pictures in order`

- [ ] Merge 7e only with Tasks 17 and 18: they are the conditions for the job thread. Until 7h connects the notice, nobody can close it, so 7e sends no request.
- [ ] By hand, break each once and see a test fail: the flag "wake", the start value of `OfflineFlag`, the order "clear, then queue", the look at the playing item inside the transaction, the watcher before the scan, taking the handles out before joining.

---

# Pull Request 7f: Notice, Files and Folder Pages (`koma-ui`)

Each text that differs from the UI spec, and each state it lacks, goes into the [UI spec](../../design/ui-spec.md) and the mock-up **first**, in the same pull request (`AGENTS.md` section 4). The texts below are **[Call]**. Strings go through Fluent. Sheets follow `restore.rs` and `show_restore`.

### Task 19: Confirm and Notice
**Files:** new `crates/koma-ui-model/src/confirm.rs`, `notice.rs`, sheets in `koma-ui`'s `ui/`, `.ftl` files

- [x] `ConfirmPrompt { title, consequence, action, kind }` with `ConfirmKind::{RemoveSource(SourceId), RefreshDetails}`. Closing in any way is Cancel. The answer carries the kind that was **shown**.
- [x] Remove: "Its films and shows leave your library. The files on the drive are not touched, and Koma remembers what you watched. Its favourite folders and your choice of folders are forgotten." The last sentence, because `remove_source` deletes them (`user.rs:67`).
- [x] The notice with the text of UI spec 3.7. **OK**, Esc, the scrim and **Open Settings** all give `NoticeClosed`; the last then opens Settings. It is shown when it was not seen and no other sheet is open, else after that sheet.

**Tests:** `every_way_to_close_the_notice_counts_as_seen`, `the_notice_waits_for_the_recovery_sheet`, `a_seen_notice_is_not_shown`, `escape_cancels_a_removal`, `the_answer_belongs_to_the_prompt_shown`, focus order and labels with the headless backend.

**Commit:** `feat(ui): add confirm and first start sheets`

### Task 20: Files and Folder Pages
**Files:** new `crates/koma-ui-model/src/files.rs`; in `koma-ui`, `ui/pages/files.slint`, `ui/pages/folder.slint`, tile and breadcrumb in `ui/components/`

```rust
pub enum FilesIntent { AddFiles, OpenSource(SourceId), OpenFolder(VPath), Favourite(VPath, bool), TryAgain(SourceId), RemoveSource(SourceId) }
```

- [x] The folder page joins `FolderData` and `FolderListing` of **its** visit in the view-model, whichever comes first. Without a listing the folders are those of the known files.
- [x] `SourceNow` is kept apart from the tiles, so a new state changes the status line and moves nothing. Status line: "118 items", "Scanning…", "Not connected", "No files found" (Empty), and "Looking…" before the first answer. New in the UI spec: Scanning, Looking, No files found, and on the folder page "Koma checks this folder every hour." and the words of D20.
- [x] "Try again" asks for a look; when the state is the same after 3 s, the toast "Travel drive is still not connected" comes.
- [x] Data of an old visit is dropped. A newer list keeps the focus on the same entry, else on its neighbour. Lists are virtualised (ADR-0060).

**From 7d:** a listing that fails, that hangs, or that is wished for a source that is Away sends nothing. The page shows "No answer from the disk" by itself after 10 s without a listing, and a listing that comes later takes its place. A wish that a newer one replaced before it was taken is never listed; one that was being read still arrives, with its old visit. So a page whose source can be used again has to ask again. **The UI spec changes.**

**Tests:** `either_half_can_come_first`, `a_half_of_an_old_visit_is_dropped`, `a_page_without_a_listing_shows_the_library`, `a_state_alone_changes_the_tile`, `focus_stays_on_the_entry_when_one_before_it_goes`, `focus_goes_to_the_neighbour`, `a_source_not_looked_at_is_not_called_away`, `an_empty_source_has_its_own_words`, `a_folder_with_ten_thousand_videos_makes_few_rows`, `names_that_look_like_markup_are_shown_as_they_are`.

**Commit:** `feat(ui): add the files and folder pages`

- [ ] The gallery shows each page and sheet in each state with made-up names. Documents and gate of 7f.

---

# Pull Request 7g: Library, Add Files, Offline Mode (`koma-ui`)

### Task 21: Three Pages
**Files:** new `crates/koma-ui-model/src/library.rs`, `add_files.rs`, `settings.rs`; their pages in `koma-ui`

- [ ] Library page as in UI spec 2.4 without "Show Library on Home". Its folder rows come from `LibraryData::folders` (Task 4). The row "4 titles need review" is plain text until pull request 14.
- [ ] "Scan for changes" shows the bulb spinner while a scan `Runs`, or while a Connected source that the user asked for has not had its `ScanDone`; the view-model remembers those. It never shows while a scan is `Stuck`, because the others wait behind it. Sources that are Away or Empty do not hold it; when no source is Connected, the toast says at once that none is. The toast: "Scan finished: 3 new files, 1 missing", "Scan finished: nothing new", or "Travel drive does not answer". The mock-up counts films; a scan knows only files. **The UI spec changes.**
- [ ] Add files: the sheet of UI spec 3.1 with the one group "On this computer" and the entry **Folder**. After the picker: name (from the folder, can be changed), the path, **Cancel** and **Add**. Toast "Films added. Looking for videos." instead of a number that nobody knows yet. **The UI spec changes.** Where no picker exists, the sentence of D27 stands in place of the entry; the pages ask once at the start whether there is one.
- [ ] Settings: the section Metadata with the one row **Offline mode**.

A `ScanDone` for a source that is no longer in the list is dropped: a removal can cross the end of its scan.

**From 7d:** at most 8 messages wait, so with more sources "scan all" can lose a `ScanDone`: end a spinner by `SourceNow.scan`. `complete: false` is "could not read everything", not "nothing new". `available: false` can come while the state still says Connected; the words are then "cannot be read right now".
**Tests:** `the_spinner_ends_when_the_last_scan_ends` (three sources, one is away), `the_spinner_ends_when_a_scan_is_stuck` (others wait behind it; also when the user asks only after that), `a_scan_with_an_error_ends_the_spinner`, `the_spinner_ends_when_the_source_is_removed`, `a_scan_of_a_missing_drive_is_not_nothing_new`, `a_left_out_folder_without_files_can_be_taken_in`, `a_failed_switch_goes_back`, `an_empty_name_is_not_accepted`, `without_a_picker_the_sheet_says_so`, `the_review_row_is_gone_at_zero`.

**Commit:** `feat(ui): add library page and add files sheet`

- [ ] Documents and gate of 7g.

---

# Pull Request 7h: Picker, Wiring and the Whole Way

### Task 22: Choosing a Folder (`koma-platform`, `koma-app`)
**Files:** new `crates/koma-platform/src/pick_folder.rs`, `pick_folder/{linux,windows,macos,tests}.rs`; new `crates/koma-app/src/new_source.rs`

```rust
// koma-platform
pub enum PickError { Unsupported, Unavailable }
pub const CAN_PICK_FOLDERS: bool = cfg!(target_os = "linux");
/// Shows the system's folder dialog and waits for the user. None: cancelled. Not on the interface thread.
pub fn pick_folder(title: &str) -> Result<Option<PathBuf>, PickError>;
// koma-app
pub enum Refused { NotUnicode, WholeSystem, InsideSource(SourceId), ContainsSource(SourceId), NotReadable }
/// The stored form of the root, or why it cannot be a source.
pub fn check_root(chosen: &Path, sources: &[Source]) -> Result<String, Refused>;
```

- [x] `FileChooser.OpenFile` with `directory` true. Subscribe to the signal `Response` of the request **before** the call, and accept the handle the call returns if it differs. The call has a limit of 5 s, the user has none. A second click while the dialog is open does nothing.
- [x] `check_root` runs on the picker's thread and compares canonical paths by their parts, so `/data/Films 2` is not inside `/data/Films`. The same root as a source is allowed and renames it. `Message` gets the refusals.
- [ ] **[Verify]** (V-116 with a new text): inside Flatpak the folder arrives as a path of the document portal, stays readable after a restart, keeps the same path, and whether inotify works there. Without events D16 scans every hour or every 6 hours.

**Tests** with a fake portal as for sleep: `a_chosen_folder_is_returned`, `a_cancelled_dialog_is_no_error`, `an_answer_before_the_reply_is_not_lost`, `no_portal_is_unavailable`, `an_address_that_is_no_file_is_refused`, `a_path_with_escapes_is_read`; `a_sibling_with_a_longer_name_is_allowed`, `a_folder_inside_or_around_a_source_is_refused` (through a link too), `a_path_that_is_not_unicode_is_refused`, `the_whole_system_is_refused`.

**Commit:** `feat(platform): choose a folder through the portal`

### Task 23: Wiring (`koma-app`)
**Files:** new `crates/koma-app/src/actions.rs`; `run.rs`, `window.rs`, `main.rs`, the exclusions list

**From 7c:** `koma-store` reads no view again after a change that worked, so the interface calls `show` after `change`. `change(OfflineMode(true))` goes offline by itself: the interface makes no `go_offline` call.

- [x] `window.rs` connects intents to `Workers` and `Outbox::take` to the bridge. Which intent does what is a function in `actions.rs` with tests, and so is the rule that `library_changed` reads a view again at most once a second, the last change always included.
- [x] `missing` in `start_pictures` calls `JobInbox::missing`, which puts the item into the set and wakes the thread; so the `Workers` are made before the artwork service. `Updates::retry` goes to `Artwork::retry` from the event loop and never from the hook of the renderer, which has the service borrowed.
- [x] **From 7d:** `Workers::scan` and `Workers::look_again` wait for "Scan for changes" and "Try again".
- [x] The cache of answers is opened in `run.rs` after `create_private`, beside `artwork`, with a limit of 128 MiB **[Call]** (an answer counts for 24 hours, so a small one only asks again), and goes into `SessionContext`. It needs no rights of its own. A cache that cannot be opened is logged; Koma starts without it.

**From 7e:** `missing` and the refresh reach the job thread through `Workers::picture_missing` and
`Workers::refresh_details`; the refresh answers with a message of its own when offline (`CannotRefresh`), and a disk
that cannot be written with `LibraryNotSaved`. The number of a refresh counts films, shows and episodes, so its text
must not say "films". It also counts titles whose files are missing or left out, so it can be larger than what the
library shows. (`NetClient` now stops promptly when its `Interrupt` is triggered while a call runs.)

What `koma-ui` of pull request 7f asks of this wiring:
- Connect the confirm sheet, the notice and `FilesBridge`, and call `Notice::look` each turn.
- Give a new folder page the last `FilesData` and the last states before its first `show_folder`, else its title is empty and the note of a drive that is away has no name. Call `show_folder` as soon as the page is open, then after every answer and state.
- Call `FolderPage::due` at `next_wake` for each open folder page, also a covered one, and show the page again.
- `FolderPage::visit` is for when the user opens the page or comes back to it. A change of the library asks again with the **same** number, else "Looking…" may never end.
- When a source that was away or empty can be used again, ask for the listing again: the first request went to a drive that was not there.
- When a source is removed, leave its folder pages and show "Removed <name>" (UI spec 2.3), else they say "Looking…" and then "No answer from the disk".
- "Open Settings" closes the notice. That no request goes out before the user reaches the Offline switch holds only while there is no source at the first start; check it here.

**Commit:** `feat(app): connect files, scans and jobs`

### Task 24: The Whole Way (`koma-app`)
**Files:** new `crates/koma-app/tests/library.rs`

- [x] Real files, databases, watcher and threads, the fake provider of `koma-net`, short `Times`. Two folders with equal relative paths. Order: nothing is asked before the notice; add both; wait for titles and pictures; mark a film as watched; copy a season in; rename a folder; take one root away and bring it back; empty a folder inside a source, clean up 40 days later, bring it back: the film is still watched; the provider fails and returns; a picture is deleted from the store and comes back; quit during a scan; open again: nothing is lost and no job is stuck.
- [x] Each wait has a limit and checks a condition.

**From 7d:** `Times` holds the 30 s, 6 h and 1 h of a watch thread. The 10 s and 5 min of `watch_plan.rs` are constants; if this test cannot wait 10 s, `WatchPlan` has to change.

**From 7e:** a refresh also lifts the provider pause, which the test of the failing provider can use instead of
waiting five minutes.

**Commit:** `test(app): take a folder to pictures and back`

### Task 25: Measurements, Documents and Gate
**From 7e:** measure how long `set_playing` waits for the lock of `library.db` while the clean-up of a removed source,
50,000 matches of episodes and a scan write (500 calls 20 ms apart, five runs; limits **[Call]**: p99 100 ms, longest
250 ms). `next_job` steps over every job that is held back or waits, and with many held back and few ready it is slower than
before pull request 7e-1: 9 ms with 100,000 matches held back and one enrichment ready, from 0.02 ms
([results](../../testing/performance.md#the-next-job-of-step-11-pull-request-7e-1-2026-12-30)). To look at: an index that
starts with `kind`, `(kind, priority DESC, id)`, with the next version of the schema, and one search for each kind that
is asked for. A read that hangs in a dead mount holds up all jobs, not only those of its source.

- [x] Measurements below; by hand on the Linux machine in a normal window: add a folder, pull out a USB drive during a scan and put it back, close Koma during a scan, end it with `SIGTERM` during a scan and start again, start without a network. No fullscreen and no change of display mode. (Automated release benchmarks + isolated offline-start and `SIGTERM`-during-scan recovery completed 2026-12-31; physical USB pull-out and interactive portal click listed under "Waiting on the owner" in `docs/progress.md`.)
- [x] Documents below. Remove the closed findings from the progress file.

---

# Pull Request 7i: Files Beside a Video

### Task 26: New and Changed NFO and Picture Files (`koma-core`, `koma-db`, `koma-library`)
**Files:** `koma-core/src/library.rs`, `koma-db/src/schema.rs` (version 5), `library.rs`, `koma-library/src/scan.rs`, new `koma-library/src/beside_changes.rs`

```rust
pub struct BesideFile { pub path: VPath, pub stat: FileStat }
// LibraryStore
fn beside_files(&self, source: SourceId) -> Result<Vec<BesideFile>, StoreError>;
// LibraryWrite
fn save_beside(&self, file: &BesideFile) -> Result<(), StoreError>;
fn forget_beside(&self, path: &VPath) -> Result<(), StoreError>;
/// Queues the details of the items of these files anew, and the match of a film or show that has none (D31).
fn beside_changed(&self, files: &[FileId]) -> Result<(), StoreError>;
```

```sql
CREATE TABLE beside_files (
    source INTEGER NOT NULL, path TEXT NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL,
    PRIMARY KEY (source, path)
) STRICT, WITHOUT ROWID;
```

- [x] First look at how 5c decides which folder belongs to a show and when it is shared (`beside.rs`, `folder_is_shared` with its fourth argument `by_shows`, and `is_season_folder` with the folder above), and use the same functions here.
- [x] The walk keeps entries of the kind `File` that end in `.nfo` or have a recognised picture name. They count against `MOST_FILES`.
- [x] `beside_changes.rs` is a pure function from the known files, the found files, the listed folders and the videos to "save", "forget" and "videos concerned" (D30). A file is forgotten only when its folder **was listed** without it, or is gone by the rule that the scanner has for videos.
- [x] Batches of 64 after the videos were written; the rows and `beside_changed` for their videos are in **one** transaction. What an interrupt leaves out, the next scan finds.
- [x] `beside_changed` deletes and inserts the row in `jobs`, with the old priority if it was higher. `Match` only for `none` and `review`, and only when no file of the item waits for its fingerprint.
- [x] `clean_up` drops the rows of removed sources, in its steps.
- [x] The first scan with version 5 finds every such file new and queues its items once. If a version of Koma has been released by then, the first scan only saves the rows.

**Tests:** `an_nfo_with_the_name_of_a_video_queues_only_that` (three films in one folder, the file belongs to the one in the middle), `a_poster_in_a_shared_folder_queues_nothing`, `tvshow_nfo_queues_the_show_and_its_episodes` (also in a folder "Bloom S01"), `an_old_file_copied_in_is_noticed`, `a_file_from_the_future_is_noticed_once`, `a_removed_poster_is_noticed`, `an_unreadable_folder_forgets_nothing` (also a dead link, kind `Other`), `a_title_in_review_is_matched_again`, `no_match_before_the_fingerprint`, `a_change_during_the_job_is_not_lost` (the job is taken, the change comes, the job is completed: one job is left), `an_interrupt_between_batches_is_made_up_for`, `a_scan_of_one_folder_forgets_only_there`, `version_4_becomes_5` (with a fixture).

**Commits:** `feat(db): remember files beside videos`, `feat(library): notice new nfo and picture files`

### Task 27: Documents and Gate of 7i
- [x] The scan example again, before and after; tables of `library.db`; the finding D26 of plan 5 goes from the progress file.

## Behaviour in Special Cases

| Case | What happens |
|---|---|
| Source is away | Tile "Not connected". Its titles stay. No scan and no job touches it. A look every 30 s |
| Source comes back | At most 30 s later, or at once with "Try again": new watcher, waits reset, full scan, jobs |
| Empty mount point, or the user emptied the folder | "No files found" (D20); the scanner writes nothing |
| **Drive mounted inside a source is missing** | Its titles leave the screens at the next scan. After 30 days their rows go, but not what the user did (D1). When the drive is back, a scan at the latest after 6 hours brings the files; they are matched again and show their history |
| Folder removed or renamed during a scan | Files are missing only if a folder above them was listed without them, else the scan is incomplete. Renamed files are the same rows again after their fingerprints |
| Very many changes at once | Never more than 16 folders and one waiting request for each source, then one full scan |
| Watch limit, or a folder without events | Hourly scan, one toast for each source and start, sentence on the folder page. "Scan for changes" works |
| Network folder mounted by the system | Watched, but changes from other computers appear only at the start, every 6 hours, or by hand |
| **A scan hangs in a dead mount** | The spinner ends after at most about 70 s: 30 s until the next look, 10 s of D17, 30 s until `koma-store` sends the states. Then the source counts as away. If only a folder **below** the root hangs, the source stays connected, and the spinner ends after at most about 60 s: 30 s of the listing and 30 s of `koma-store`. **Scans of other sources wait** until the system gives the call back or Koma is started again; jobs of other sources go on |
| Scan during playback | A running one goes on to its end; automatic ones wait; those the user asks for run. The key of what plays stays (D10) |
| A wish to scan a source that is away | It waits until the source can be used, and is then answered |
| A scan after damage was found | None starts in this session; a wish of the user is answered with the message about the damage |
| A listing of a folder fails or hangs | Nothing is sent; the folder page keeps what the library knows. A listing that takes 30 s makes the source count as away |
| Quit during a scan, clean-up or job | The batch that is being written is finished or rolled back. The rest is done at the next start |
| Logout or `SIGTERM` during a scan (Koma handles no signals) | The process ends at once. The batch that is being written is rolled back, and the next start scans every source again, so nothing is lost but a change that still waits for `koma-store`. The user sees nothing of it: that the last run was cut short is only in the log. Not solved here, see the note for pull request 10 |
| A call into a dead drive hangs at the end | Watch thread: logged, normal end. Scan or job thread: databases stay open, the watchdog ends the process after 3 s. Nothing saved is lost, but the next start takes the last session for a crash |
| Clock wrong | Scans use it for "added". No history is lost (D1), no job blocks (D25), pauses and upkeep use the monotonic clock. A clock far ahead empties the picture store and may drop missing library rows early; both come back |
| No API key, or offline mode | Fingerprints, probes, local details and pictures work. Matches wait untouched and start when that changes |
| Notice not closed | Nothing goes out; fingerprints and probes run |
| Provider down | One try every 5 minutes; other jobs go on (D23) |
| A database is damaged | Scans and jobs stop, one toast, repair at the next start (D9). `open` replaces a `library.db` it cannot read at once, as today |
| Disk full | Nothing half saved; slower tries; one toast |

## Performance
Budgets are **[Call]** until Task 25 has measured them; then the numbers with machine, date and data go into [performance](../../testing/performance.md). A budget that is missed becomes a finding with its number, not a new budget.

| What | Budget | How it is measured |
|---|---|---|
| A message from the interface thread (`change`, `show`, `scan`, `take`) | 0.1 ms p99 | example without a GPU, while a scan of 50,000 files writes, jobs run and 1,000 updates a second arrive |
| Scan of an unchanged source, 10,000 videos in 2,000 folders | 1 s warm; noted with a dropped file cache | extended scan example; names not sorted, one folder with 3,000 files |
| Scan of 16 folders while the library has 50,000 files | 200 ms | the same example |
| Scan and probe | 20 files/s (present budget) | the present example, before and after 7i |
| Making a watcher over 2,000 folders, and over 20,000 | 500 ms for 2,000; the other noted | example with real folders on a local SSD, warm and with a dropped cache |
| 100,000 events in one go | at most 16 folders kept; time of the callback noted | test, and an example |
| Views Files, folder and Library with 50,000 items while a batch is written | 50 ms p95 | example with a writer that never rests |
| **Clean-up**: one step of 200 files; a removed source with 10,000 and with 50,000 files | 100 ms p99 for a step; the whole noted | example with matched films, episodes and copies, and a second source that shares half of the contents |
| Continue watching with 50,000 kept positions without a title | no slower than its present budget | the present example of the reads |
| `retry_source`, `queue_all_details`, `beside_changed` with 50,000 items | 200 ms each | example |
| Upkeep with a store of 30,000 pictures | noted, no budget | example |
| Stage 3 during a scan, a clean-up and a running request | 500 ms in 50 tries each, at other moments | example on a local disk. It says nothing about dead mounts |
| Idle, two sources, nothing changes | no write; at most 5 wake-ups a minute for each thread | counted in a test with given time |

## Documents to Update
- Two ADRs: Task 3 (history is kept; replaces the 30 days of ADR-0027 for user state and two points of ADR-0063) and Task 12 (late watch threads; extends ADR-0072). Their rows in the [ADR index](../../adr/README.md) and links in the heads of the ADRs they change.
- [Privacy](../../privacy.md): in 7a "Koma keeps what you watched and marked, also for files and sources that are gone, until you remove it. Until Koma has a command for that, deleting its data folder removes it." In 7h the sentence "The app itself does not fetch, store or sweep any of this yet" goes.
- The table designs of `user.db` and `library.db` and ADR-0062 name the 30 days: a dated note in the designs; ADR-0062 only gets a link.
- [Step 11 design](../specs/2026-12-28-step11-app-integration-design.md): dated notes for the nine pull requests, the portal instead of `rfd`, the notice and the switch, the threads as in the table above.
- [UI spec](../../design/ui-spec.md) and mock-up: the states and texts of Tasks 19 to 21, the toasts, the Add files sheet with one entry, rows instead of posters until pull request 8.
- [Roadmap](../../roadmap.md) and progress: **phase 1 cannot close without a folder picker on Windows and macOS (`rfd` first)**; a hanging scan holds up other sources; a clock far ahead.
- [Third-party services](../../integrations/third-party-services.md): when requests go out, the pause, offline mode.
- [Register](../../verify-register.md): V-116 with its new text; new rows: whether notify reports a renamed root on Windows; the device number stays the same on FUSE, the document portal and network mounts (D14); inotify in Flatpak's document portal.
- READMEs of all crates touched, architecture overview, glossary ("source", "away"), progress with the notes below.

## Mutant Estimate
Counted by hand from the signatures and steps above, not with cargo-mutants. The last hand counts were low by up to 2.5 times, so the upper end is 2.5 times the count.

| Pull request | Parts | Count | Up to |
|---|---|---|---|
| **7a** | waits and jobs 23, playing item 16, clean-up 8, reads and findings 11 | **58** | 145 |
| **7b** | types 2, watching 34, folders 6, queue 20, states 22 | **84** | 210 |
| **7c** | outbox 13, store 24, workers 16, damage 17 | **70** | 175 |
| **7d** | scan 24, watch 20 | **44** | 110 |
| **7e** | loop 22, online 19, upkeep 20 | **61** | 153 |
| **7f** | sheets 15, files and folder 33 | **48** | 120 |
| **7g** | library, add files, settings | **36** | 90 |
| **7h** | picker 27, wiring and actions 23 | **50** | 125 |
| **7i** | files beside | **42** | 105 |
| **All** | | **493** | 1,233 |

If the count after a task passes 200, the pull request ends there; only 7b is near it, and it can be cut before Task 8. If the first counts show that the estimates are right, 7d and 7e, or 7f and 7g, go together: fewer runs of the macOS shards. `koma-app` holds about 210 of the 493, each linking FFmpeg.

## Risks

| Risk | Answer |
|---|---|
| A thread is started and nobody joins it, or a join waits for a lock | Task 12, with a stop at each step and with a waiting source |
| The job thread hangs in a dead drive between two looks | D17 bounds it to 10 s after the look hangs. A read that already runs stays a risk until reads get a limit of their own; the watchdog bounds the end of the program |
| `library.db` is set aside although it is sound (D9, both files sound) | happens once and costs a scan and requests, no user data. If the error comes back, scans and jobs stop in each session and the user is told; the cause is then not the file |
| Titles that come back after 30 days are matched again and can go to review | their state waits under the old key and shows when the match is the same |
| 10 s and 5 minutes feel slow after copying one film | the numbers are in one place; judge by hand in Task 25 |
| Files copied for longer than 5 minutes are read while they grow | a fingerprint is saved only for the size and time it was made of; the next scan does it again |
| Nine pull requests in a row block pull request 8 | 7b starts at once, 7f and 7g run beside 7c to 7e; pull request 8 needs only 6b and 7c |

## Questions for the Owner
None blocks the work. The choice made meanwhile is in brackets.

1. **Watch history without an end.** Koma never deletes positions, marks and choices by itself, also for files that are gone for years. Approved until now were 30 days for missing files. Is that right, and should Settings get a command to delete the history? [Keep everything; the command is noted for pull request 20.]
2. **Windows and macOS have no folder picker after this step.** Phase 1 cannot close without it. May `rfd` come in for those two when they can be tested? [Linux first; `rfd` is looked at first for the others.]

## Notes for Later Pull Requests

| For | Note |
|---|---|
| 8 | The section "Films and shows" of a folder page gets posters instead of rows; `FolderData::titles` has the ids. Ask for pictures only through `Artwork::want`, and put the ids that `on_phase` returns into the models. |
| 8, 12, 13 | Raise what is on the screen to `VISIBLE` through the inbox of the job thread, not from `koma-store`: a job that is running would swallow it (D31). |
| 10 | Send `Change::Play` before anything is saved, save positions with the key it answers, and send it with `None` after the last position was saved. The start of the picture does not have to wait for the answer. Saving the position belongs into the list of changes, before stage 2 ends. |
| 10 | `SIGTERM`, also at logout on Linux, has to run the shutdown sequence from here on, because it now loses the position since the last save. It must be done before pull request 20 offers safe mode, or that takes a logout for a crash. |
| 12 | "Show Library on Home". Kept state of titles that are gone must not appear in Continue watching. |
| 14 | `set_match` and `keep_name` are changes of `koma-store`, may wait for a batch, and are refused by nothing: the user may change the match of what plays or of a copy of it, and then `Play` has to be sent again for the new key. The review row becomes a button. |
| 15 | The switch and `Online` exist. Left are the toasts when an action needs the network, and the sentence that after 180 days offline only local details are left. |
| 20 | A command that deletes the watch history (question 1). "Clear cache" goes through the job thread, which owns both caches. The 6 hours of D16 are a constant until the setting for the schedule comes. |
| SMB | A look at the root needs its own way, there is no watcher, and the hourly scan of D16 applies. `SourceMaker` is the place where a kind of source is chosen. |
| Phase 1 | Folder picker for Windows and macOS (D27). |
