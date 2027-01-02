# Step 11 design: integration in `koma-app`

> **Note, 2026-12-29:** in [section 4.4](#44-artwork), "without a time limit" and 1 GiB are replaced by
> [ADR-0071](../../adr/0071-details-and-pictures-kept-for-180-days.md): details and pictures of TMDB and Fanart.tv are
> kept for at most 180 days, and the store holds 2 GiB. In [section 6](#6-pull-requests), pull request 5 is split into
> 5a, 5b and 5c ([plan](../plans/2026-12-29-phase1-step11-5-enrichment.md)).

- **Date:** 2026-12-28
- **Status:** Accepted by Claude under the project owner's delegation of 2026-12-28 ("check and merge it yourself"). The decisions in
  [section 9](#9-decisions) are Claude's calls made under it, not the owner's own choices.
- **Related:** [roadmap, phase 1 step 11](../../roadmap.md#phase-1--core-player-and-library-local--smb), [UI spec](../../design/ui-spec.md),
  [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), [ADR-0025](../../adr/0025-video-and-ui-composition.md),
  [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md),
  [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), [plan of the first pull request](../plans/2026-12-28-phase1-step11-1-app-foundation.md)

## 1. Intent and goals
Steps 1 to 10 built tested libraries. Step 11 makes them one program: a person starts Koma, adds a folder, sees their films and shows with artwork, and
plays them with everything the UI spec gives the player in phase 1.

Goals:
1. All screens of phase 1 in `koma-app`: Home, Films and Shows, Files, Library, search, detail pages, the player, settings and the sheets.
2. Local folders as sources, from the first scan to details and artwork, and offline behaviour.
3. Safe start and end: one instance, damaged databases, crash reports, safe mode, orderly shutdown.
4. The exit criterion of step 11 on Linux: the S2 scenario on `koma-ui` and `koma-app` without a missed vsync, and the visual checks.
5. `koma-viewer` is removed when `koma-app` plays video ([ADR-0046](../../adr/0046-development-viewer-crate.md)).

## 2. Non-goals
- **SMB.** Spike S6 has no test shares. It follows later and stays in phase 1.
- **Controls of later roadmap phases.** They are hidden until built (UI spec, [section 1](../../design/ui-spec.md#1-global-structure)).
- **Night mode.** Nothing defines it; it is left out of phase 1.
- **The Windows and macOS exit runs and native code.** They wait for the machines and keep phase 1 open, not step 11.
- **HDR output, picture in picture, file associations** and everything else of [phase 2](../../roadmap.md#phase-2--parity-core) and later.

## 3. Constraints
- The interface's thread never waits and does no IO. Its budget is 2 ms per frame at p99, and the gallery already takes 2.2 to 5.0 ms on the AMD 780M
  ([results](../../testing/performance.md#step-7-the-interfaces-frames-2026-12-23)).
- One `wgpu` device for Slint and the video. No thread but the UI thread submits to its graphics queue
  ([ADR-0025](../../adr/0025-video-and-ui-composition.md)).
- A Slint window has room for one rendering notifier. The first frame (`PageBridge.drawn`), the video and artwork share it.
- 100 % coverage and no missed mutant. Each shard has 900 s ([ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md)); that ADR names no
  number of mutants. To plan with: about 75 in `koma-player`, the cap that [progress](../../progress.md#deferred-findings) records; 20 to 35 in `koma-render` **[Call]**, because Windows shards
  with 21 and 72 mutants there took 760 to 984 s ([progress](../../progress.md#now)); about 300 elsewhere **[Call]**.
- Titles, paths and addresses reach a log only through a redacting type ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)).
- A screen or state that the UI spec does not have goes into the UI spec and the mock-up before it is built.

## 4. Architecture

### 4.1 Where the code goes
| Part | Place | Tested by |
|---|---|---|
| What a screen shows and what a click means (view-models) | `koma-ui`, over types of `koma-core` | unit tests, and the headless Slint backend |
| Services: threads, queues, generations, start-up, shutdown, playback session | `koma-app` | unit tests with fakes and temporary folders |
| Queries, writes, migrations | `koma-db` | as before |
| Enrichment (NFO, provider, artwork) as a job | `koma-library`, through traits of `koma-core` | fakes of the traits |
| Folders of the system, folder picker, second launch | `koma-platform` | pure functions and a fake D-Bus |
| Window and GPU wiring | files of `koma-app` in the coverage exclusions, without decisions | by hand and with `cargo xtask perf` |

**View-models, options considered:**
- **In `koma-ui` (chosen).** The [design doc](2026-12-01-koma-design.md) and [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md) put them there. They sit beside the
  `.slint` files they feed, and a mutant in them rebuilds no FFmpeg code.
- **In `koma-app`.** One crate less to cross, but each mutant would link FFmpeg, libass and SQLite, and the gallery could not use the screens.
- **A new crate.** A clean border, but it would share the generated Slint types with `koma-ui` or copy them. No gain today.

> **Note, 2026-12-30:** view-models go into a new crate after all, `koma-ui-model`
> ([ADR-0075](../../adr/0075-interface-logic-without-slint.md)). They name no Slint type, so nothing is shared or copied, and a mutant in
> them builds in 0.8 s instead of 5.8 s. `koma-ui` keeps the `.slint` files and what connects them to the view-models.

A view-model gets data and gives back an intent. It knows neither a database nor a thread. `koma-app` turns intents into requests to its workers.

> **Note, 2026-12-29:** the picture queue and the texture cache are plain state in `koma-artwork`, not queues of
> `koma-app`, so that their mutants link no FFmpeg; the threads stay in `koma-app`
> ([plan of pull request 6](../plans/2026-12-29-phase1-step11-6-artwork-service.md), D2).

### 4.2 Threads
Standard threads with a name and channels, no Tokio: [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md) has the reasons and the alternatives.

| Thread | Work | How it ends |
|---|---|---|
| main | Slint event loop, video draw, recording of artwork copies | leaves the event loop |
| `koma-store` | what the screens read, and the user's changes, in the order they were made | finishes its queue; not bound by the 500 ms of the others |
| `koma-jobs` | fingerprints, probes, matching, enrichment, one job at a time | `Interrupt`; the job stays queued |
| `koma-scan` | scans of sources, one at a time | `Interrupt`; the next scan starts again |
| `koma-watch-<n>` | one for each local source: waits for changes in its folder | `Interrupt` |
| `koma-art-1`, `koma-art-2` | decode and scale pictures into upload memory **[Call]** | `Interrupt` |
| `koma-online` | requests a person waits for: Fix match, update check | `Interrupt` |
| `koma-open` | prepares the film that is to play, one at a time (since 2027-01-02) | `Interrupt` |
| `koma-media` | media keys, the system's media panel and sleep inhibition (since 2027-01-02) | is told to end, and drops its port, which lets go of sleep and of the media keys |
| `koma-log` | writes the log files | last, when all lines are written |
| `koma-watchdog` | from the first stage of the shutdown on | never disarmed; aborts the process after 3 s |

The threads of `koma-player` and `koma-platform` stay as they are. `koma-store` is one thread so that a screen that reads after a change sees the change.

### 4.3 Data flow
```
click ─► view-model ─► intent ─► koma-app ─► channel or slot ─► worker ─► library
                                                                              │
Slint properties ◄─ view-model ◄─ snapshot ◄─ invoke_from_event_loop ◄────────┘
```
Each page has a generation. Leaving it raises the generation, triggers the `Interrupt` of what runs for it and drops what waits. A worker's results are
merged, and at most one update per view-model waits for the UI thread.

### 4.4 Artwork
Options for the way from a decoded picture to the screen:

| Option | Verdict |
|---|---|
| A. `slint::SharedPixelBuffer` | Slint converts and uploads it on the UI thread, again for each element that shows it ([`koma-ui` README](../../../crates/koma-ui/README.md)) |
| B. `Queue::write_texture` or a submit from a worker | against the queue rule of ADR-0025 |
| **C. A worker fills a mapped staging buffer; the UI thread records the copy into a texture in the rendering notifier (chosen)** | the cost on the UI thread is one copy command per picture; `koma-render` does the same for subtitles and staged video |
| D. A second queue for transfers | `wgpu` offers one queue per device |

At most 8 MiB are copied per frame **[Call]**, to be measured in pull request 6. Until then a card shows its `BlurHash` colour, and the picture fades in. Textures count against the 256 MiB
`TextureBudget` of `koma-artwork`.

> **Note, 2026-12-29:** a frame copies at most 4 MiB and at most 16 pictures, but at least one (D12; 8 MiB and 64 until
> they were [measured](../../testing/performance.md#artwork-service-of-step-11-pull-request-6a-2026-12-29)). `PictureCache`
> replaces `TextureBudget`: it never evicts a picture that a page wants, and refuses a new one when those fill the budget
> (D9). Each picture has its own upload buffer
> ([plan of pull request 6](../plans/2026-12-29-phase1-step11-6-artwork-service.md)).
>
> **Note, 2026-12-31:** in pull request 8, `Card.blurhash` is not decoded or drawn. A card's placeholder is
> `room-from(wash)` (`mix_room_rgb(wash)`, 40 % wash, 60 % house) when it has a wash, else `velvet` (D1 of the
> [plan of pull requests 8a and 8b](../plans/2026-12-31-phase1-step11-8-cards-and-grids.md); UI spec §5).
> A later state may use the BlurHash.

Files: today artwork lives only in the network cache for 7 days. A store in the cache folder keeps the original files by hash without a time limit and
evicts by size, least recently used first (1 GiB **[Call]**). The database holds the hash.

### 4.5 Start
1. Read the command line. `--version`, `--check-runtime` and `--help` answer and end; they touch no folder.
2. Find the folders, install the crash reporter.
3. Take `InstanceLock`. When another Koma runs, hand the file over and end (until pull request 2: only say so).
4. Start the log. Read the session marker: did the last run crash, and how often in a row during its start?
5. Look for a missing `user.db` with backups, then open the databases. A question (restore, start empty, quit) is asked by a function that is passed in, so it is the same code
   with and without a window.
6. Open the window and the GPU device, show the splash. The databases are opened on a worker thread meanwhile. Step 5 therefore runs beside step 6 once the window exists.
   Quitting while a question is open answers it with Quit (section 4.6).
7. After the first frame: mark the session as running, check both database files (`check_files`), start the watchers, scans and jobs.

When not even a software GPU can be opened, the message box of [platforms](../../platforms.md#when-a-requirement-is-not-met) appears.

### 4.6 Shutdown order
The stages are those of [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md): start the 3 s watchdog, refuse commands, interrupt every worker except
`koma-store` and answer an open start-up question with Quit; save the position, wait until `koma-store` has answered that it is saved or could not be saved (a closed channel counts as an answer), and stop the player; join the workers (500 ms, `koma-store` without a limit of its own); clear the Slint images, drop the renderer and wait for the GPU; drop the `Player` and wait for the GPU; close the
databases; drop the window and the device; remove the session marker, end the log, release the lock.

| Where | Stages |
|---|---|
| handler of every way to quit, while the event loop runs; then it ends the loop | 1 to 3 |
| `RenderingTeardown` | 4 |
| after the event loop has returned | 5 to 8, and any stage that has not run |

The workers are interrupted before the wait for `koma-store`, because all threads share the connections of `koma-db` and a scan or job would hold it up. If the databases are not open yet, there is no position to save.

If a worker was not joined, the databases stay open and the lock stays held until the process ends. The watchdog stays armed until then, also while the C exit handlers run, and ends the process with `abort`. ADR-0066 has the reasons.

> **Note, 2026-12-29:** stage 1 stops the artwork service. In stage 3 the start-up worker and the artwork workers share
> the 500 ms, and a late artwork worker does not keep the databases open
> ([ADR-0072](../../adr/0072-a-late-artwork-worker-does-not-keep-the-databases-open.md)). At `RenderingTeardown` the
> service gives up its textures before the wait for the GPU.

> **Note, 2026-12-30:** `koma-store` ends in stage 2: what waits is saved and the thread is joined there, without a
> limit, before the other workers are joined in stage 3
> ([ADR-0074](../../adr/0074-late-watch-threads-do-not-keep-the-databases-open.md)). If it hangs, the watchdog ends the
> process.

The renderer comes before the `Player` because its import cache can hold textures whose images belong to FFmpeg's frame pool. In `koma-viewer` Slint's
`RenderingTeardown` clears the images and the renderer and polls the device until the GPU is idle, the event loop returns, and only then the `Player` goes, followed by a second poll. `koma-app` does the same.

## 5. What the libraries lack
Read in the code on 2026-12-28. Each gap is closed in the pull request that first needs it.

| Crate | Gap | Pull request |
|---|---|---|
| `koma-core` | no `Redacted`; `Card` has no poster, `BlurHash`, wash colour, runtime, rating or genres; `ItemFile` has no `FileId`; `PlayerEvent` tells neither duration nor buffered range | 1, 3, 11 |
| `koma-platform` | no application folders, folder picker, gamepads or second-launch hand-over | 1, 2, 7, 21 |
| `koma-db` | no order by rating or length; no filter by genre, favourite or "other"; no next episode; the title and external ids from a provider cannot be stored (`ItemMetadata` has neither); a match cannot be taken back, split or dismissed; `set_watched` keeps the position | 3, 4, 14 |
| `koma-library` | closed in pull request 5c: the enrichment job, and matching by NFO files | 5 |
| `koma-artwork` | the store is closed (pull request 5a); no upload | 5, 6 |
| `koma-render` | `Output` has no zoom, aspect ratio or vertical shift; no texture copy for artwork | 6, 16 |
| `koma-player` | no thumbnails; the opener and the sidecar search live in `koma-viewer` | 10, 11, 19 |
| `koma-ui` | the shell, but no screen and no view-model | 2, 8 to 20 |
| `koma-app` | everything of ADR-0028, start-up, shutdown, workers | 1, 2, 20 |

> **Note, 2026-12-29:** pull request 6a gives `koma-render` the upload memory of a picture with its texture
> (`StagedPicture`) and adds the picture queue and texture cache to `koma-artwork`. The copies in the rendering notifier
> follow in pull request 6b.
>
> **Note, 2026-12-29:** pull request 6b copies them in the rendering notifier, which closes the gap of step 6.
>
> **Note, 2026-12-31:** pull request 7 (sources, scans and jobs) is split into 7a–7i; 7a–7h are built (`7h-1` #184,
> `7h-2a` #185, `7h-2b` in flight). Local folder picking on Linux uses `org.freedesktop.portal.FileChooser` directly
> over `zbus` (not `rfd`, which remains an option for the future Windows and macOS pickers per D27). `window.rs` now
> wires `koma-store`, `koma-scan`, `koma-watch-<n>`, `koma-jobs`, `Artwork::missing`/`retry`, the 128 MiB `answers`
> cache, the first-start notice, the offline-mode switch, and the Files, Folder, Library and Settings pages through
> `koma-app::actions`.

**Schema.** `schema.rs` says that version 1 may still change because no released Koma opens the files. That ends with pull request 1: a developer's or tester's real `user.db` exists from
then on. Every later change of either file is a new numbered migration with a fixture test ([ADR-0027](../../adr/0027-data-lifecycle.md)) **[Call]**.

## 6. Pull requests
Each has its own plan, written when its turn comes, and its own review. The mutant numbers are upper limits to plan with **[Call]**, not measurements. When
`cargo mutants --list --in-diff` shows more, the pull request is split.

| # | Content | Needs | Mutants at most |
|---|---|---|---|
| 1 | App foundation without a window: `Redacted`, `AppDirs`, command line, log, crash reports, start-up, shutdown. The commit that updates the progress page after step 10 goes with it. | — | 300 |
| 2 | First window: device, splash, one rendering notifier, UI bridges, restore question, second launch raises the window | 1 | 250 |
| 3 | Database reads: the rest of `Card`, orders, filters, next episode, hero and row queries; query times measured again with 10,000 and 50,000 items | 1 | 250 |
| 4 | Database writes: provider titles and ids, credits, watched with position, "Recently added" once per scan batch, taking a match back | 3 | 250 |
| 5 | Enrichment job with NFO and providers; permanent artwork store | 4 | 300 |
| 6 | Artwork service: workers, staging, copies in the notifier (the small part in `koma-render` on its own if it has more than 35 mutants) | 2, 5 | 250 |
| 7 | Sources: folder picker, scans, watchers, Files and Library pages | 2, 4 | 300 |
| 8 | Cards, grids, Films and Shows with sort and filters | 3, 6 | 300 |
| 9 | Early check of the S2 scenario with real cards: `cargo xtask perf` | 8 | 150 |
| 10 | Playback session: opener and sidecars from `koma-viewer`, video in the window, resume position, media keys, sleep; removes `koma-viewer` | 2, 4 | 300 |
| 11 | Player events and controls: duration, buffered range (`koma-player` part at most 75), scrub bar, volume, tracks, keys, pause card | 10 | 300 |
| 12 | Home: hero, rows, "Other" page | 6, 8 | 300 |
| 13 | Detail pages for films and shows, search | 6, 8, 10 | 300 |
| 14 | Titles that need review, Fix match | 4, 13 | 250 |
| 15 | First-start notice, offline mode, the toasts of errors | 5, 7 | 200 |
| 16 | Zoom, aspect ratio and shift in `koma-render` | 10 | 35 |
| 17 | Options sheet, subtitle style and delays | 11, 16 | 250 |
| 18 | Up next, Loop, chapters, playback stats | 11 | 300 |
| 19 | Thumbnails for the scrub preview and chapters | 18 | 200 |
| 20 | Settings, About with notices, diagnostics export, safe mode, update notice | 7, 10 | 300 |
| 21 | Gamepads | 11, 13 | 200 |
| 22 | S2 scenario on both Linux displays, visual checks, fixes; closes step 11 on Linux | all | 150 |

> **Note, 2026-12-29:** pull request 6 is split into 6a (picture sizes, queue, texture cache, upload memory) and 6b (the
> threads, the frame and the wiring in `koma-app`)
> ([plan](../plans/2026-12-29-phase1-step11-6-artwork-service.md), D1).
>
> **Note, 2026-12-29:** 6b is built: the service with its two threads, the copies in the notifier and the wiring. No screen
> asks for a picture yet (pull request 8), and `missing` only logs until pull request 7.
>
> **Note, 2026-12-31:** row 8 is split into 8a and 8b
> ([plan](../plans/2026-12-31-phase1-step11-8-cards-and-grids.md)). 8a puts the states in the UI spec and
> mock-up first, then adds the `koma-ui-model` data types, formatting, strings and `TitlesPage`, the theme
> tokens and icons, the components (`PosterCard`, list row, link button, sort button), `TitlesScreen`,
> `TitlesBridge`, `Screen` and the bind adapters (planned at most 200 mutants). 8b wires it into `koma-app`:
> `raise_enrich`, the folder poster grid, store reads, actions, pictures, jobs and `window.rs` (planned at
> most 150 mutants).
>
> **Note, 2026-12-31:** 8a came to 219 mutants in `cargo mutants --list --in-diff`, accepted over its 200.
>
> **Note, 2027-01-01:** the 300 of row 8 is a limit to plan with for one pull request, not one pot that a check holds:
> only the 900 s of a shard is a gate. 8b is split into 8b-1 (the jobs of visible titles and the poster grid of folder
> pages; split above 90 mutants, or 25 in `koma-ui`) and 8b-2 (the Films and Shows wiring; split above 130, or 110 in
> `koma-app`). Row 8 as a whole may go over 300
> ([plan](../plans/2026-12-31-phase1-step11-8-cards-and-grids.md#split-of-8b)).
>
> **Note, 2027-01-01:** 8a, 8b-1 (#194) and 8b-2 are built; a screen now asks the artwork service for pictures. The
> validation-layer check of V-124 is partial and moves to pull request 9.
>
> **Note, 2027-01-02:** row 9 is built. `cargo xtask perf` measures on Linux; on the Radeon 780M the program misses the
> 2 ms budget (4.69 to 5.89 ms at p99) and is at most 0.32 ms above the gallery in scenes of the same kind, so no fix
> comes before pull request 10. V-124 is closed. The RTX 4060 was not measured
> ([results](../../testing/performance.md#step-11-pull-request-9-frame-times-with-real-cards-2027-01-01)).
>
> **Note, 2027-01-02, later:** the RTX 4060 is measured. Its `tabs` scene is 1.39 ms above the gallery at p99, so rule 3
> of the plan asks for a pull request 9b (profile and fix); 10a is built already
> ([results](../../testing/performance.md#step-11-pull-request-9-the-rtx-4060-2027-01-02)).
>
> **Note, 2027-01-02, after 9b:** the note above is replaced. The two `tabs` scenes did unlike work (8 grid openings in
> the program, 4 in the gallery), and like for like rule 1 holds, so there is no fix for the gap and no new ADR. The
> comparisons of `sort-menu` and `folder-push` have the same weakness. This rests on one machine and 2 clean gallery
> scenes. 9b makes poster cards create progress bulbs only when one is lit; the 2 ms budget stays missed
> ([results](../../testing/performance.md#why-tabs-looked-slower-than-the-gallery-pull-request-9b-2027-01-02)).

Playback (10) comes before Home and the detail pages: it carries the largest risk, gives their buttons something to do, and ends the second program early.
Pull request 9 is early for the same reason: if real cards miss the frame budget, the later screens are built with the fix.

## 7. Risks
| Risk | What we do |
|---|---|
| The UI thread is above 2 ms before real content exists, and S2 missed vsyncs of unknown cause (V-65, V-66) | measure in pull request 9, not at the end; artwork copies have a limit per frame; a new ADR decides if the bar cannot be met |
| The AMD GPU takes up to 7.47 ms for video passes, more than the 6.06 ms of a frame at 165 Hz ([results](../../testing/performance.md)) | video is drawn only when its picture changes; measure with the interface on top in 10 and 22 |
| The slowest grid query takes 29.94 ms at p95 with 50,000 items, before the new columns; its budget is 30 ms | `titles()` stays free of joins for the cards; measure in pull request 3 |
| Exact seeks take more than 500 ms on the AMD GPU | show the keyframe picture first; a known limit of the decoder, not of step 11 |
| Shutdown freezes in a driver or on a dead mount | the watchdog; the user's changes are saved in stage 2, before anything that can hang in a driver (ADR-0066) |
| A debug build of `koma-viewer` aborts at exit on Mesa's CPU driver, because Slint frees the queue with its thread-local data | look at it in pull request 2, which owns the order at the end |
| A hybrid laptop starts on the GPU that does not drive the display | Wayland assigns a `wl_output` only after surface mapping; `VK_LAYER_MESA_device_select` enumerates the compositor's default GPU first, which `koma_render::open_device()` preserves; Settings GPU override (pull request 20) picks a secondary GPU (V-120 closed) |

## 8. Still to verify
- **[Verify]** (V-116) On Linux, `org.freedesktop.portal.FileChooser` opens a folder picker through the desktop portal
  (Windows and macOS remain stubs until `rfd` or native pickers are added, D27); confirm inside Flatpak that the chosen
  document-portal path stays readable after a restart, keeps the same path, and delivers inotify events.
- **[Verify]** (V-117) Flatpak gives the program an `XDG_STATE_HOME` of its own that stays between runs. For pull request 2; without it, logs go to the default folder in the sandbox and may be lost.
- **[Verify]** (V-118) A second launch can raise the window of the first on GNOME Wayland: the activation token of the new process reaches winit. For pull request 2.
- **[Verify]** (V-119) Inside Flatpak the program may own its application ID as a D-Bus name without a further permission. For a machine with `flatpak`.
- V-120 (closed 2026-12-28): Wayland assigns a `wl_output` only after surface mapping, so Koma relies on `VK_LAYER_MESA_device_select` ordering (preserved by `koma_render::open_device()`) and the Settings GPU override in pull request 20.

## 9. Decisions
The owner delegated these to Claude on 2026-12-28 ("check and merge it yourself"). They are **Claude's calls**; the owner can change each of them.

| # | Decision | Why |
|---|---|---|
| 1 | Step 11 starts with local folders. SMB (spike S6) follows later and stays in phase 1. | S6 is blocked without test shares, and nothing in step 11 depends on SMB. |
| 2 | Controls that belong to later roadmap phases are hidden until they are built. | A button that does nothing is worse than none. |
| 3 | The hero shows titles in progress first, then recently added unwatched titles that have a backdrop. | Going on with a film is the most likely wish; without a backdrop the hero is empty. |
| 4 | Continue watching shows the next unwatched episode after a finished one. | A show would otherwise leave the row after each episode. |
| 5 | A new episode moves its show to the front of Recently added, once per scan batch. | New episodes are news; a batch must not reorder the row again and again. |
| 6 | The "Other" tile opens a list page of its own. The UI spec and the mock-up change in the pull request that builds it (12). | The Files page shows folders, not the videos without a title. |
| 7 | A title counts as watched at the end-credits chapter if there is one, else at 90 percent. Marking as watched also sets the position to 0. Marking a show covers its episodes. | An item with a position counts as in progress (`koma-db`), and a show's progress comes from its episodes. |
| 8 | Night mode is left out of phase 1. | Nothing defines what it does. |
| 9 | Step 11 closes on Linux. Phase 1 stays open for the Windows and macOS exit runs. | The machines are not available; the exit criterion itself does not change. |
| 10 | A second launch raises the window and opens its file there. | One instance holds the databases. |
| 11 | Koma renders on the GPU that drives the display; a setting overrides it. | Copies between GPUs gave many more late frames ([progress](../../progress.md#deferred-findings)). |
| 12 | The minimum width stays 960 px. | The layouts are designed for it ([ADR-0020](../../adr/0020-window-chrome-and-resizing.md)). |
| 13 | The wording proposals listed in [progress](../../progress.md#waiting-on-the-owner) are accepted as drawn. | They are in the UI spec and the mock-up, and the screens need an answer now. |
| 14 | New screens go into the UI spec and the mock-up before they are built. | AGENTS.md, section 4. |

Technical calls of this design, also Claude's: view-models in `koma-ui` (since 2026-12-30 in `koma-ui-model`), threads and shutdown order (ADR-0066), artwork option C with its limits, the permanent artwork store, credits in a table of their own instead of
JSON, a fingerprint before the first play so that the position has a key, numbered migrations from pull request 1 on.

**Still only the owner's:** full-screen GPU tests on the desktop, the visual check of 5a and 5c, and the API keys for TMDB and Fanart.tv.
