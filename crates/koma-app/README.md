# koma-app

The Koma application crate: the `koma` program. Since phase 1 step 11, pull requests 1 and 2
([plan 1](../../docs/superpowers/plans/2026-12-28-phase1-step11-1-app-foundation.md),
[plan 2](../../docs/superpowers/plans/2026-12-28-phase1-step11-2-first-window.md)) it opens Koma's first real window
on a shared `wgpu` device between start-up and shutdown: single instance with second-launch hand-over, system folders,
rotating log, crash reports (with caught shutdown panics marked non-fatal), splash screen, desktop settings, async
database opening with the recovery sheet and post-first-frame integrity check, and staged shutdown under a 3 s watchdog
([design](../../docs/superpowers/specs/2026-12-28-step11-app-integration-design.md)).

Since pull request 6b ([plan](../../docs/superpowers/plans/2026-12-29-phase1-step11-6-artwork-service.md)) it has the
artwork service, which loads stored pictures on two threads and hands them to the frame as textures. Since pull request
8b-2 ([plan](../../docs/superpowers/plans/2026-12-31-phase1-step11-8-cards-and-grids.md)) the Films, Shows and folder
pages show them ([below](#pictures-of-the-pages)).

Pull request 7 ([plan](../../docs/superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md)) adds the thread
`koma-store`, which saves what the user changes and reads what the pages show. The program starts it once the databases
are open and ends it at shutdown. After the first frame it starts the thread `koma-scan`, which scans the sources, the
thread `koma-jobs`, which runs background library jobs and cache upkeep, and one thread `koma-watch-<n>` for each source
([below](#scanning-and-watching)). Since 7h (`actions.rs`, `window.rs`), the Files, Folder, Library and Settings pages,
the Add files, Confirm and first-start Notice sheets, since 8b-2 the Films and Shows pages, `Artwork::missing`/`retry`, the 128 MiB `answers` cache, and the
detached Linux folder picker are all wired to these workers. Pull request 7 also repairs damaged databases at the next
start ([below](#damaged-databases)).

It also verifies that its bundled native libraries (`koma-ffmpeg`, `koma-subs`, and `koma-audio`) load at run time
(`--check-runtime`), so that packaging, signing and releases can be built and verified
([plan 1b](../../docs/superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md),
[packaging spec](../../docs/superpowers/specs/2026-12-25-packaging-native-libs-design.md)).

## Command line
`koma [--safe-mode] [--log-level LEVEL] [--] [FILE]`, or `koma --version | --check-runtime | --help`. After `--`
everything is a file name; before it, an address such as `https://…` is refused until phase 2. `--safe-mode` and
`FILE` are read and logged but have no effect yet. Exit codes: 0 on success, 1 when Koma did not start (also when it
already runs) or a check failed, 2 for a command line that cannot be followed.

## App identity
`Cargo.toml` is the one config file for the identity ([ADR-0023](../../docs/adr/0023-release-signing-readiness.md),
[ADR-0034](../../docs/adr/0034-packaging-and-installers.md)): `[package.metadata.packager]` holds the app ID
`io.github.adhupraba.koma`, the product name and the publisher. `cargo-packager` reads it, and the program embeds the
same file at build time. The version is the workspace version. Other formats need copies (`[package.metadata.winresource]`
here, the Flatpak files in `packaging/flatpak/`); `cargo xtask check-identity` keeps them equal.

## Public API
- `main_with(args, manifest, version, out, check_runtime, run) -> ExitCode` — reads the command line; `--version`,
  `--check-runtime` and `--help` answer at once and touch no folder, everything else calls `run`.
- `check_runtime_with(ffmpeg, libass_version, audio_device) -> anyhow::Result<String>` — checks FFmpeg runtime
  major versions, requires a positive libass version integer, and probes the audio device (reporting
  `unavailable (...)` on headless systems without failing the check).
- `identity::parse(manifest, version) -> anyhow::Result<Identity>`, `Identity { app_id, product_name, publisher, version }`.
- `cli::{parse, Action, Launch, UsageError}` — the command line.
- `run::{run, run_headless, finish, Host, SessionContext, Ended}` — folders, crash hook, single-instance lock with
  second-launch hand-over (`Ended::HandedOver` exits 0 silently), log, session marker, session runner, end of the marker (kept on `Ended::Unjoined`), end of log, and
  lock release (kept held on `Ended::Unjoined` per ADR-0066). `SessionContext.pictures` is the store of pictures
  (`artwork` in the cache folder) and `SessionContext.answers` is the 128 MiB provider response cache (`answers`), each
  opened independently and `None` when it cannot be used. The cache folder is made for the user only when it is not there
  yet.
- `artwork::{Artwork, Bin, Loaded, load_picture, warn_first}` — the artwork service. `Artwork::start(load, wake, missing)` starts
  `koma-art-1` and `koma-art-2`. `warn_first(told, step, result)` logs a failure the first time. A page calls `want(page, pictures)` and `picture(id)`; the rendering notifier calls
  `on_phase(phase, upload, retire)`, which is `before_frame` before a frame and `clear` at teardown; `retry(item)` asks
  again after an item was enriched; `bin()` gives a way to drop something on a worker; `stop` and `join_within(limit)`
  end the threads. `load_picture` reads, decodes, scales and stages one picture, and asks for the interrupt before each
  step.
- `actions::{AppState, Action, RefreshGate, REFRESH_INTERVAL, folder_route, parse_folder_route}` — pure UI-thread
  coordinator translating `Shell` events, page intents, `Outbox::take` updates and timers into view-model renders and
  side-effect `Action`s, throttling `library_changed` refreshes to once per second (leading + trailing). For the Films
  and Shows pages it keeps one `TitlesPage` each, asks the store for what the current page is missing, and names the
  pictures a page wants (`Want`), the titles on screen (`RaiseVisible`) and the pages that are gone (`ForgetPictures`);
  `on_titles_visible`, `on_titles_chosen`, `on_titles_open_sort`, `on_folder_titles_visible` and `on_scale_changed`
  answer the window.
- `pictures::Wants` — which pictures each page wants, as the pages ask (`PictureRequest`) and as the artwork service
  asks (`Wanted`, at the scale of the window): `rescale`, `id`, `set` and `arrived`.
- `outbox::{Outbox, Updates, Message, PickedFolder}` — the one way from the worker threads to the interface: the latest
  snapshot of each view (a folder listing of an older visit never replaces a waiting one), the titles to try pictures
  again for, the redacted `PickedFolder` outcome of the folder picker, at most eight toasts (including
  `Message::CannotRefresh` when a refresh is requested offline or without a key, `Message::LibraryNotSaved` after three
  consecutive library write failures on `koma-jobs`, `Message::CannotPickFolder`, and `Message::FolderRefused(Refused)`),
  and one open wake-up until `take`.
- `new_source::{Refused, check_root, default_source_name}` — validates a chosen local folder off the UI thread (UTF-8,
  readable directory, not the filesystem root, not inside or containing another source, allowing the same root to rename
  it), returns the canonical stored path, and derives its default display name.
- `workers::{Workers, Times}` — what the worker threads share, and how often a watch thread looks (30 s), settles
  changed folders (`Times::settle`), and scans (6 h, or 1 h for a source that cannot be watched). `databases_open`
  starts `koma-store`, unless `stop` was called or the thread is there; `koma-store` starts `koma-scan`, `koma-jobs`,
  `koma-open` and the watch threads after `first_frame_drawn`; `open_film(number, target)` and `cancel_open` ask
  `koma-open` for a film; `scan`, `look_again`, `list`, `picture_missing(item)`,
  `visible(items)` (the titles on screen), `refresh_details()` and detached `pick_folder(title, pick)` forward UI requests (after damage, `scan` and
  `refresh_details` send `Message::Damaged`); `set_playing`/`is_playing` pause timed scans and watcher renewals during
  playback; `stop` ends the watch threads, the scans, the jobs and `koma-open`; `finish_store` returns when every waiting change is
  done, and drops them, logging how many, when no thread ever ran. Call it from one thread only. `damaged`, from any
  worker thread, notes a damaged database for the next start and tells the user once; `first_frame_drawn(sound)` calls
  it when the check after the first frame found damage, and lets the threads that read the folders start.
- `threads::ThreadGroup` — starts and joins a group of named worker threads under one shared limit.
- `film::{PlayTarget, OpenedFilm, OpenError, FilmSources}` — what is asked of `koma-open` (a video of the library, or a
  file by its path), what it answers, and the one opener of the player, which reads from the sources of the open film
  only.
- `playback::{Playback, PlaybackAction}` — the session of the film on the screen, a state machine without threads or
  clocks: `play`, `opened` (the answer of `koma-open`), `on_player`, `key`, `toggle`, `wake`, `on_media`, `close`,
  `quit` and `tick` each give what has to be done; `view` is what the player screen draws, `next_wake` when `tick` is
  due, and `set_slide` how long the screen takes to leave.
- `player_events::PlayerEvents` — carries the events of one player to the interface.
- `media_thread::{MediaThread, MediaState, MediaPort}` — the thread `koma-media`, which tells the system what plays
  and keeps the computer awake, through a port that the program gives it.
- `scan_thread::ScanInbox` — the queue and loop (`scan_thread::run`) of `koma-scan`, which scans sources and cleans
  up after removed ones.
- `job_thread::{JobParts, JobInbox}` — what `koma-jobs` works with (`probe`, `http`, `keys`, optional `answers` and
  `pictures` caches, built via `JobParts::new(&online, answers, pictures)`) and the inbox/loop (`job_thread::run`) that
  runs one job per step, gates requests on the notice, key, online switch and picture store, pauses a failing provider
  for five minutes (`ProviderPause`), raises the waiting enrichment jobs of the titles on screen (it queues none; only
  the newest wish waits while it is busy), handles missing pictures and refreshes, and runs monotonic upkeep (after
  5 minutes, then every 24 hours when idle).
- `source_root::{SourceRoot, SourceMaker, LocalRoot, local_roots}` — what the threads do with the folder of a source:
  look, list, watch and scan. A trait, so that the tests can put a folder in memory in its place, which can hang.
- `damage::{is_sound, Marks, Note}` — the two marks in the data folder, and the log of what
  `koma_db::check_files` found.
- `store_thread::{StoreInbox, Change, View}` — what the interface asks of `koma-store`: changes are done in order and
  before any view (`View::TitlesList`, `TitlesGenres` and `TitlesCards` for the Films and Shows pages), of each kind of
  view only the newest waits, and at most 256 changes wait. Films and Shows share the
  slot of each of their three reads (list, genres, cards), so only the current page asks, and again at each visit. A
  change that fails tells
  the user and reads the views again. The thread also wakes at least every 30 s, so that a source that hangs shows. After a step that panicked, or a view
  that could not be read, it reads everything again once it has rested.
- `online::Online` — whether a request may go out: offline until the settings are read and until the first start notice
  is closed. Turning Offline mode on counts at once, before it is saved. `flag()` clones the shared `OfflineFlag` for
  `NetClient`.
- `notifier::{Notifier, RenderPhase, RenderActions}` — single rendering notifier dispatcher shared by first-frame,
  teardown, and future video/artwork hooks.
- `observe::{Observer, TextureChange, PhaseHook, TextureHook, ReadyHook}` — what the `perf` example is told by the window:
  hooks before and after the picture hook, each texture handed to Slint or let go of with its width, and the wired
  window just before the event loop. The program passes none, and then nothing is registered or measured.
- `lifecycle::{no_gpu_message, QuestionBridge, StartupDriver, StartupOutcome, PLATFORMS_DOC_URL, WORKER_JOIN_LIMIT,
  join_workers, end_workers, outcome_of, settle, close_databases, ended_with}` — missing-GPU dialog text, restore-question request/reply bridge, async
  `koma-startup` worker thread with post-first-frame gate and bounded join, the one limit that it and the artwork
  workers share at the end, the order of stages 1 to 3 (`end_workers`), and what becomes of the databases: `outcome_of` turns the opening of them into the outcome
  of the start and starts `koma-store`, `settle` takes them back at the end and says how the run ended, and
  `close_databases` closes them. `ended_with` lets a worker that is left count before an error of the event loop.
- `logfile::LogFiles` — `koma.log` and four older files of 10 MiB (`LOG_FILES`, `LOG_FILE_BYTES`).
- `logging::{LogThread, LogLines, subscriber, subscribe}` — the thread `koma-log`; only Koma's crates are recorded.
- `crash::{install_hook, catch_non_fatal, CrashFolder, report, safe_message, safe_place, safe_backtrace}` — crash
  reports; `catch_non_fatal` marks caught main-thread panics (for example in shutdown stages) as non-fatal errors
  without writing `unseen`.
- `session::{Session, Previous}` — the marker that tells how the last run ended.
- `startup::{open_databases, open_databases_in, DataFolder, Startup, Question, Answer}` — opening the databases, with
  the questions about a lost or damaged `user.db`, and with the check and repair after noted damage.
- `shutdown::{Shutdown, Stage, start_watchdog, SHUTDOWN_LIMIT}` — the stages of the end
  ([ADR-0066](../../docs/adr/0066-named-threads-instead-of-tokio.md)).
- `gpu.rs`, `window.rs`, `main.rs` — logic-free binary wiring (coverage exclusions).

## Artwork service
The UI thread owns `Artwork`. It shares with its two threads a queue of what is wanted
([`koma-artwork`](../koma-artwork/README.md)), and never holds the lock of it while it calls, drops or waits for
anything. A picture that is missing, expired or broken in the store is reported once, for each item that shares it, and
again only after it was loaded: `retry` loads it again and reports nothing new. A load that was interrupted is not finished, so it starts again when
the picture is wanted again. A picture that cannot be uploaded, or has no room beside the wanted ones, is set aside
until some picture leaves the wanted set. The threads drop what the GPU has finished with and what a new list makes
needless, so the UI thread does not. A panic in `wake` or `missing` is caught. A failure to make upload memory or to give
Slint a texture is logged once.

Rules for callers:
- Take a picture out of the models **before** it is no longer wanted: a texture that leaves the cache is freed a frame
  later.
- Send complete lists: `want` replaces what a page asked for, and an empty list takes its pictures back.
- `on_phase` returns the pictures that arrived. `window.rs` lets go of the service and of the wants before it puts
  them into a model.
- `missing` and `wake` only send a message. `missing` must hold no database, or a late worker could not be left behind
  ([ADR-0072](../../docs/adr/0072-a-late-artwork-worker-does-not-keep-the-databases-open.md)).

`cargo run --release -p koma-app --example artwork` times `want` and `before_frame` with a full cache, without a GPU
([performance](../../docs/testing/performance.md#artwork-service-of-step-11-pull-request-6b-2026-12-29)).

## Pictures of the pages
Every render of a page of cards is followed by the pictures its cards near the visible part want, and `window.rs` hands
them to `Wants::set` and `Artwork::want`. A card shows a picture that is ready at once; the others arrive in the
rendering notifier, which asks `Wants::arrived` who wants them and puts them into the models of the same frame.

A page is gone when the shell says `Event::PageGone`, after its last animation; then its models let go of the pictures
before nothing wants them. A page that another of the same kind replaces is no longer wanted at once, as both draw the
same models. In the notifier the window also compares its scale factor: a new one draws every page of cards again and
asks for the pictures at the new size (**[Verify]** V-139).

With Vulkan's validation layer (2027-01-02, `perf --check` below, on a Radeon 780M and on lavapipe) freeing the
pictures of a covered page while the scale changed gave no message about them (V-124). The one message,
`VUID-vkCmdPipelineBarrier-pImageMemoryBarriers-02819` when a menu opens, comes from a barrier of Skia that names host
writes for a source stage without host access; the queue submission covers host writes, so it does no harm (V-140).

## Scanning and watching
`koma-scan` takes one request at a time from a queue with at most one for each source: the clean-up after a removed
source, then what the user asked for, then the oldest. Each request has its own interrupt, which a removal, the end of
the program and damage trigger. While a video plays only what the user asked for runs. A scan of a source that cannot be
used waits until it can, and none is taken while the watch thread of its source takes a turn: a request that waited
runs once the watcher is there, and what a turn asks for is one scan.

`koma-watch-<n>` looks at the root of source `n`, 30 s after the last look ended, and makes a new watcher when the source is back, when another
device lies at the folder or when the folder was replaced; each new watcher is followed by a scan of the whole source.
Every 6 hours it scans and makes a new watcher too, because one can stop without saying so; after an error of the
watcher it does so within an hour. A source that cannot be watched completely is scanned every hour, and the user is
told once. A folder below the root that may not be read is not watched and nothing says so; it does not make the
source scan more often. A source that cannot be reached any more, and a listing that fails, are logged with the number of the source
and the kind of the error. A call that hangs in a dead folder makes the source count as away (10 s for a look, 30 s
for a listing, 60 s for making a watcher); no other source waits for it, and at the end of the program the thread is only
logged.

A listing of a folder, for the folder page, is sent with the number of its visit once it was read. One that fails, hangs
or is wished for a source that is away sends nothing: the page shows "No answer from the disk" by itself after 10 s
without one, and a late listing takes its place. Nothing is sent for a removed source.

## Preparing a film
`koma-open` prepares one film at a time. Only the newest wish waits: a newer one, `cancel_open` and the end of the
program trigger the interrupt of the one before, which then gets no answer. The answer is put into
`Updates::opened` with the number of the wish.

- A video of the library is looked up by the path of its row. A file without a fingerprint gets one first
  (`fingerprint_now`) and is then read again, because a renamed or moved file takes the row it had before; when the
  fingerprint fails, it plays all the same and has no key.
- The item of the row plays when it still holds the file, else the first one that does, in the version that holds the
  file, all its parts. A file that no item shows, as one in a folder that is left out, plays alone.
- A file that Koma was asked to open plays like its row when a source holds it and the library knows it. Else, and
  when the databases cannot be read, its folder is its source (`SourceId(-1)`), and it has no key.
- Subtitle files beside a film of one file are added, from its folder and its `Subs` folder.
- Then the item is noted as playing through `koma-store`, which gives its key, and the saved position is read. When
  that cannot be read, the film has no key, so that no save writes over the position. A wish that ends after the note
  notes that nothing plays again.

## Playback session
`playback::Playback` takes events and gives actions in the order in which they have to be done; nothing in the program
runs it yet. It holds one film at a time, from the wish for it until the screen has slid out.

- `play` shows the player at once, with the file name, and asks `koma-open` for the film. Before that it ends the film
  before: `Stop`, `ForgetFilm`, `CancelOpen` and `Change::Play { item: None }`. `CancelOpen` comes before the change, so
  that the note of an old wish is undone whatever `koma-open` was doing.
- Only the answer to the newest wish counts; any other sends nothing.
- `close`, the end of the film and an error pause, take the wish back and hide the player. `Stop` and `ForgetFilm`
  follow when the screen has slid out. An error also gives the toast `toast-cannot-play`.
- The toast does not say why, so the log does: a `warn` with the kind of the error, which names no file. `Error(Failed)`
  is logged too, also without a film.
- A player answers each `Stop` of a film with `State(Idle)`; until every `Stop` is answered, its reports tell of a film
  before and are ignored. `Error(Failed)` is the exception: the engine may have crashed, and then it answers nothing any
  more, so the player is replaced.
- With a key and a last file, the position is saved every 10 s of film, on close, on error, before another film and at
  `quit`, and never the same one twice. The position that a film starts at counts as saved.
- A film counts as watched from its last chapter named for the credits in the second half, else from nine tenths of its
  length. A save at or after that mark finishes the film instead, once; below it, positions are saved again. A saved
  position at or after the mark starts the film at zero.
- At the end of the data a film is finished only at or after the mark, or without one. Before the mark the data stopped
  early, as in a copy that is not complete: the position is saved as at any stop, so that opening such a copy does not
  wipe what the whole file saved.
- `quit` pauses and saves, sends no `Stop`, and makes every later call give nothing.
- Keys, the button and the media keys steer the film. While it opens only play and pause count. Skips in a run scrub and
  end in one exact seek; what the player reports meanwhile is not taken. A seek of the media keys ends such a run. A
  pause and a seek save.
- A position reported before a seek can be taken after it. So after a seek or scrub, reports of another place are taken
  neither for saving nor by the page until the player reports that place or a state, and four of them at most: a seek
  that is never answered holds saving up for about a second.
- A seek or drag from before the mark to it or past it counts for nothing until the film has played 1 s on: no mark
  and no save, also at a close or at the end of the data, so that an incomplete copy sought past its data marks nothing.
- `PlayerEvents` wakes the interface once until it takes what waits. A new position, picture or subtitle report takes
  the place of the waiting one, unless a state came between; states are never dropped. Each player gets its own, which
  is closed when the player is replaced.
- `PlaybackAction::Media` gives the state for the system whenever it changes: the title, the line below it and the length
  of the open film, whether it plays, where it is and whether the computer has to stay awake, which it does unless the
  viewer paused. Without an open film, also while one opens or slides out, it is the default state.

## Media keys and sleep
`media_thread::MediaThread` owns the port to the system on a thread of its own, because its calls can wait for D-Bus.
Only the newest state waits. Nothing runs it yet; the port to the system comes with pull request 10d.

- The media keys are claimed with the first film, and what plays, whether it does and where are then told as far as they
  changed. After a claim that failed, or a call that did, the next film claims again and is told all three.
- Sleep is prevented or allowed when that changes, and asked for again for another film that plays.
- A system without one of the services is logged at `debug`, any other failure at `warn`, both without a title.
- A panic in a call ends only that state (ADR-0066): it is logged at `error` without a title, and the next film claims
  the media keys again.
- `join_within` ends the thread, which drops the port and so lets go of sleep and of the keys. A service that hangs does
  not hold the end of the program.

## Damaged databases
A damaged file has to be closed everywhere before it is replaced, so nothing is repaired while Koma runs. Damage is
met in five places: the check of both files after the first frame, and any call of `koma-store`, `koma-scan`,
`koma-jobs` or `koma-open` that fails with `Damaged`, whichever file the error names. All of them call
`Workers::damaged`, which writes the file `check-databases` into the data folder and sends one toast. `koma-store`
goes on, and so does `koma-open`, which can still write a fingerprint; no scan or job starts any more in this run.

The next start then reads both files completely before it opens them, in the windowed and the headless run:

| Found | Done |
|---|---|
| a file of a newer Koma | the check leads to nothing: the start goes on as without the mark, and the newer file is refused |
| `user.db` damaged, or a database of something else | the user is asked; nothing is touched before the answer |
| only `library.db` damaged | it is set aside and built again |
| both sound | `library.db` is set aside, once: the file `library-rebuilt` notes it, until a check finds real damage |
| any other error | logged; the start goes on |

Nothing is checked while `user.db` is missing or empty, also when a restored copy waits: `SQLite` deletes the log beside
an empty database that it opens, also when the connection only reads (checked 2026-12-30: without this rule the test loses
the log beside an empty `user.db`), and `koma-db` moves that log away first when it opens the files. The mark goes only
after the databases are open, so quitting at the question, a failed start or a crash asks again. A file that cannot be
set aside, written or removed is logged and does not stop the start.

## Invariants
- Nothing that opens a database runs without a `DataFolder`, which holds the single-instance lock. A second launch
  touches neither the log, the session marker nor the databases.
- Koma starts without a log when the log folder cannot be used.
- A logger never waits for the disk: lines without room are dropped and counted.
- No title, path, address or system error text reaches a log, a crash report or an error message: use
  `koma_core::Redacted` and `io::ErrorKind`. A crash report cuts the panic message at the first quote or path; a panic
  message that puts a name in without quoting it is not covered, so Koma's own panics carry fixed text only.
- A session marker is left behind by a crash, a kill or a worker that is left; every other end removes it, also a start
  that failed, also before there was a window. `run::run` removes it after the session runner has returned, so no early
  return of the runner can forget it.
- The watchdog is never disarmed and ends the process with `abort`.
- Release builds on Windows use the GUI subsystem: no console window opens, so `--version` prints nothing there; the
  packaging check reads the program's version resource instead and checks the exit code of `--check-runtime`.
- `build.rs` sets Linux `DT_RUNPATH` (`$ORIGIN/../lib/koma:$ORIGIN/../lib`) and macOS `LC_RPATH`
  (`@executable_path/../Frameworks`) on the `koma` binary using `cfg` attributes only.
- `user.db` is never set aside or replaced without the user's answer.
- A late artwork worker is logged by name and keeps nothing open: the databases close and the session marker goes
  (ADR-0072). A late `koma-startup` still keeps them (ADR-0066).
- Only the result of the start, `koma-store`, `koma-scan`, `koma-jobs` and `koma-open` hold the databases; a watch
  thread never does. At the end they are taken back from their `Arc`: a clone that is left keeps the databases open, with the
  session marker and the lock
  ([ADR-0074](../../docs/adr/0074-late-watch-threads-do-not-keep-the-databases-open.md)).
- No two locks of the worker threads are held together, the ones of their inboxes included, and none is held over a call
  to the databases, a source or the outbox.
- The end goes in this order: `Workers::stop`, the restore question is answered with quit, `Workers::finish_store`, the
  joins (all in `lifecycle::end_workers`), `settle`. So a start-up that opens the databases late starts nothing, and
  what the user changed is saved.
- A panic of the start-up worker is caught: one while opening ends the splash, and one in the integrity check keeps the
  databases to be closed at the end.
- Koma does not go on without `koma-store`: when the thread cannot be started, the start fails as when the databases
  cannot be opened.
- `main.rs`, `gpu.rs`, `window.rs` and `build.rs` only pass parameters (coverage exclusions); every decision is in the
  library.
- Debug builds on Mesa's CPU driver can abort at exit because `i-slint-core` 1.19.1 holds `Backend` (including its
  cloned `WGPUConfiguration::Manual` device and queue) inside `GLOBAL_CONTEXT` (`thread_local! OnceCell<SlintContext>`)
  with no public teardown API, after debug `wgpu-core` lock-tracking TLS is destroyed. Release builds omit lock tracking
  and exit cleanly. Such an abort writes a crash report.
- `macos/entitlements.plist` is empty: the hardened runtime with no exceptions (ADR-0023).
- `icons/` holds placeholders ([icons/README.md](icons/README.md)).

## How to test
`eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-app`; `cargo test -p koma-app --test library` runs the full
source-to-picture lifecycle with real files, databases, watchers, caches and a fake HTTP provider (skipped under Wine
10.0 in `xtask/src/cross/gaps.rs` due to its subfolder-watching gap); `cargo test -p koma-app --test playback` runs the
session with a real player and no sound device; `cargo test -p koma-app --test titles` runs the
Films page model against the jobs, `koma-store` and the artwork service; `cargo run -p koma-app -- --check-runtime`
checks the loaded FFmpeg, libass and audio backend. To try a run without touching your own data, set `XDG_DATA_HOME`,
`XDG_CACHE_HOME` and `XDG_STATE_HOME` to empty folders (Linux). Packages: `cargo xtask package`.

## Frame measurement
`examples/perf` plays scripted scenes over the program's own window (`window.rs` and `gpu.rs`, with an
[`observe::Observer`](src/observe.rs)) on a made-up library of 5,000 films and 5,000 shows with posters, and writes what
each frame took to a sample file; `cargo xtask perf` runs it three times and judges the samples. By hand, from the root
of the repository: `cargo run --release -p koma-app --example perf -- target/perf/<name>.tsv`. It opens a normal window
and runs for about 70 s: leave the desktop and the pointer alone, and close Koma first, as it takes Koma's activation
name. The library, the logs and the samples stay below `target/perf/`. Presentation times come from Wayland only
(`koma_platform::Presentations`); on X11 the sample holds none. A debug build aborts at exit, after the sample is
written, as Koma's other debug programs on a virtual display do (see [progress](../../docs/progress.md)); use release.

With `KOMA_PERF_FULLSCREEN` set, also through `cargo xtask perf`, the window is full screen on the screen it opens on, in
that screen's mode, and a run that Slint does not report as full screen fails. Slint 1.19.1 reports the request until the
window's next resize or occlusion event, so check the window's size in the table too. Save such a table under a class of
its own (for example `linux-laptop-amd-fullscreen`).

`-- --check target/perf/<name>.log` does not measure. It scrolls a folder page, opens a folder of 4,800 films over it,
changes the window's scale, scrolls until twice the texture cache was shown at the new size, fails unless every texture
of the first size was retired, goes back, sets the first scale again, opens and closes the sort menu, the main menu and
a sheet, and closes the window. Every step and texture change goes to the log. Run it with Vulkan's validation layer:
`VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`, and a file named by `VK_LAYER_SETTINGS_PATH` that sets
`khronos_validation.debug_action = VK_DBG_LAYER_ACTION_LOG_MSG` and a `khronos_validation.log_filename`; read both
logs. `VK_LOADER_DEBUG=layer` shows that the layer was loaded.
