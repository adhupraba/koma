# Architecture overview

Living summary. Full rationale: [design doc](../superpowers/specs/2026-12-01-koma-design.md) and
[ADRs](../adr/README.md). Update this page whenever crate boundaries or flows change.

## Crate map
```
koma-app (composition root: constructs adapters, opens the shared GPU via koma-render, wires Slint)
  ├─► koma-ui ──► koma-ui-model ──► koma-core
  │              (koma-ui may also use koma-core and koma-render, for the video picture)
  └─► every adapter crate
Adapters ──► koma-core (traits) ; helpers as listed:
  koma-player ──► koma-ffmpeg, koma-render, koma-audio, koma-subs
  koma-ffmpeg ──► koma-core
  koma-metadata, koma-artwork ──► koma-net
  koma-library ──► (DB, metadata, sources only through koma-core traits)
koma-core ──► nothing in Koma (no IO)
```
One exception: every crate, `koma-core` included, has `koma-features` as a **dev-dependency**. It holds no code and only
unifies third-party features between test builds ([ADR-0055](../adr/0055-shared-test-build.md)).

| Crate | Responsibility | unsafe |
|---|---|---|
| koma-app | composition root, startup, shared GPU setup via `koma_render::open_device`, single instance, command line; step 11 foundation, first window, artwork service, `koma-store`, `koma-scan`, `koma-jobs`, `koma-open` (prepares the film that is to play), `koma-media` (media keys and sleep, not started by the app yet), `koma-watch-<n>`, damaged-database repair at next start, `new_source` validation, detached folder picker, pure `actions` coordinator (1 s throttled refresh), wired Files/Folder/Library/Settings screens and Add files/Confirm/Notice sheets, since pull request 8b-2 the Films and Shows screens, the pictures of every page of cards and raising the jobs of the titles on screen, and the 128 MiB `answers` cache ([README](../../crates/koma-app/README.md)) | no ([ADR-0049](../adr/0049-unforgeable-hardware-tokens-in-core.md)) |
| koma-ui | Slint UI: the `.slint` files, theme tokens, motion, in-window overlays and the bridge to `koma-ui-model`; so far the tokens, components (`PosterCard`, `TitleListRow`, `LinkButton`, `SortButton` and the earlier ones), the shell around the screens, the Files, folder, Library, Settings, Films and Shows (`TitlesScreen`/`TitlesBridge`) screens, the Add files, confirm and notice sheets, and a gallery; Films and Shows are wired into `koma-app` since step 11, pull request 8b-2, and the other screens follow ([README](../../crates/koma-ui/README.md)) | no |
| koma-ui-model | the interface's logic without Slint ([ADR-0075](../adr/0075-interface-logic-without-slint.md)): view-models (including the `titles` model `TitlesPage` and its data types), navigation, focus, overlays, input, texts and the shell that joins them ([README](../../crates/koma-ui-model/README.md)) | no |
| koma-core | domain types, commands/events, traits, use-cases (no IO); since step 2: media time, source paths, the Playable and the `RandomAccess` byte stream; since step 5b: zero-operation `hw` seal module ([ADR-0049](../adr/0049-unforgeable-hardware-tokens-in-core.md)); since step 8: item keys and state, sources, probe/search/job traits; since step 11: `Redacted`, personal data as a log may show it, the metadata of items with their credits, and the contracts of details and pictures (`DetailsSource`, `PictureStore`) ([README](../../crates/koma-core/README.md)) | **seal only** (`hw` module: zero unsafe operations, `pub unsafe fn` constructors only) |
| koma-db | SQLite (`library.db`, `user.db`), migrations, backups, integrity check, repositories, FTS, settings; so far (step 8) opening, migrations, backups, the check, the replacement of damaged files, and in `user.db` sources, folders, item state and settings, in `library.db` files, probe results, items, versions, parts and the persistent job queue, and the queries of the screens and search; since step 11: a look at `user.db` before it is opened, version 2 of `library.db` with the playing length of each item, and the reads of the screens and the player (whole cards, orders and filters, the hero, genres, the next episode), version 3 with what a file name says, a provider's ids and the credits, marks by item with undo, and taking a match back, version 4 with what saved details came from and the enrichment jobs, version 5 with `beside_files` and `beside_changed`, step-wise clean-up keeping user history ([ADR-0073](../adr/0073-keep-user-history-until-removed.md)), `retry_source`, `set_playing`, `has_files` and `library_folders` ([README](../../crates/koma-db/README.md)) | no |
| koma-library | scan, change detection, source availability, filename parser, matcher, jobs; so far (step 8) the file name parser, the matcher's scoring, content fingerprinting, the source/folder scanner, the background job runner and local folder watching; since step 11 matching by NFO files and the enrichment job, change tracking for NFO and local artwork files beside videos (`beside_changes`), and the plan of which changes become a scan, the queue of scans and the states of sources ([README](../../crates/koma-library/README.md)) | no |
| koma-metadata | TMDB, Fanart.tv and NFO providers; API-key resolution (ADR-0009); merge and artwork ranking; since step 11 the catalogue that joins them as the `DetailsSource` of `koma-core`; OpenSubtitles/MDBList later ([README](../../crates/koma-metadata/README.md)) | no |
| koma-artwork | bounded decode, crop and scale to the size on the screen (ADR-0026), `BlurHash`, clamped room wash colours, since step 11 the queue of the pictures that pages ask for and the 256 MiB texture cache, the store of fetched and local pictures ([ADR-0071](../adr/0071-details-and-pictures-kept-for-180-days.md), [README](../../crates/koma-artwork/README.md)) | no |
| koma-net | HTTP, TLS (`ureq` with `rustls`/`ring` and OS verifier, [ADR-0065](../adr/0065-ureq-rustls-and-ring-for-koma-net.md)), redirect and scheme policy, rate limits, retries, SHA-256 disk cache, offline mode, redacted logging ([README](../../crates/koma-net/README.md)) | no |
| koma-sources | VFS + protocol clients, RandomAccess; since step 3b: the local file source with safe joining of a `VPath`; since step 6a: `LocalSource::list` lists folders for sidecar discovery; since step 8: `list_with_stat` adds size and modification time for detecting changes; a call hanging inside the OS cannot be interrupted ([README](../../crates/koma-sources/README.md)) | no (a protocol needing FFI requires an ADR) |
| koma-player | engine FSM, clock, threads, Playable/segments, frame scheduler, interrupts; since step 4b: plays files with sound and picture, seeks exactly or while dragging, and goes on without a sound device; since step 6c: sidecar subtitle tracks and BCP 47 language tags in `resolve`, and ASS, text and bitmap subtitles drawn into a canvas that follows the picture (hardware decoding on Windows and macOS follows); since step 11, pull request 10d-2: `VideoView` draws a film's pictures into a texture for a screen ([README](../../crates/koma-player/README.md)) | no |
| koma-ffmpeg | FFmpeg bindings wrapper, decoder surface pools | **yes** |
| koma-render | shared GPU setup (`koma_render::open_device`, used by `koma-viewer` and `koma-app` per [ADR-0049](../adr/0049-unforgeable-hardware-tokens-in-core.md)), wgpu pipeline, shaders, HW interop, the video texture that Slint draws, since step 11 the upload memory of pictures with their textures | **yes** (interop module) |
| koma-audio | output, DSP, passthrough; since step 4a: channel layouts, mixing, resampling, speed at unchanged pitch, limiter, audio clock, sound device on Linux ([README](../../crates/koma-audio/README.md)) | **yes** (passthrough module) |
| koma-subs | subtitle text decoding, SRT/WebVTT/TTML/MicroDVD parsers, sidecar matching and ASS writing (step 6a); libass 0.17.5 bridge behind private FFI owners and one sendable `Session`, bundled static Instrument Sans, `YCbCrMatrix` adjustment and reusable `SubtitleCanvas` (step 6b), bitmap subtitle composition and the header for decoded text (step 6c) ([README](../../crates/koma-subs/README.md)) | **yes** (`ffi` module) |
| koma-platform | OS integrations: credentials, media keys, window chrome, reduced-motion preference (video-layer surfaces if phase 2 adopts them); so far the window button order and reduced motion on Linux, read through the settings portal on a thread of its own, the single-instance lock, media keys, sleep inhibition, file-manager reveal and the folders of the application ([README](../../crates/koma-platform/README.md)) | **yes** (none yet) |
| koma-features | no code: the dev-dependency that gives per-crate test builds the workspace's dependency features ([README](../../crates/koma-features/README.md)) | no |
| xtask | dev automation and gates | no |
Planned: `koma-servers` (phase 2), `koma-cast` (phase 4), `koma-sync` (later).

## FFmpeg build
Koma links its own FFmpeg, not the system's ([ADR-0038](../adr/0038-ffmpeg-build-adds-libswresample.md), which supersedes [ADR-0032](../adr/0032-ffmpeg-build-and-shipping.md)).
`cargo xtask ffmpeg build` builds FFmpeg 9.1 (LGPL only: never `--enable-gpl`, `--enable-version3` or
`--enable-nonfree`), dav1d, the pinned libass 0.17.5 stack (three carried upstream patches; Linux builds only
libass against system fontconfig/FreeType/HarfBuzz/FriBidi, while Windows and macOS build all four as shared
libraries with FriBidi dynamic, [ADR-0052](../adr/0052-subtitles-rendered-through-libass.md)), and zlib on
Windows, from sources pinned by version and SHA-256 in `xtask/ffmpeg.toml` (one prefix, stamp and CI cache). Downloads, sources and build trees live in the git-ignored `.ffmpeg/` folder and the result in
`.ffmpeg/install`, which holds a stamp (the hash of the pin file) that the gates compare. `cargo xtask ffmpeg env`
and `.cargo/config.toml` point cargo at the build through `FFMPEG_DIR`, and `koma-ffmpeg`'s build script puts it before the system's libraries. CI caches `.ffmpeg/install` by operating
system, architecture and pin file hash ([xtask README](../../xtask/README.md)). The `koma-ffmpeg` crate links it;
step 3a checks the run-time versions, and step 3b adds a demuxer that reads only through Koma's `RandomAccess`
(`Demuxer`: what a file holds, packets read into reusable `Packet`s, active streams and keyframe seeking) and decoding.

## Video and UI composition
One layer in phase 1 ([ADR-0025](../adr/0025-video-and-ui-composition.md)): `koma-render` draws video, subtitles
and ambient light into a texture that Slint shows as an `Image`, so the output is SDR (HDR content is tone-mapped)
and glass over video shows the video frame blurred once per video frame (spike S2). HDR output arrives in phase 2 with a surface of Koma's own (two layers
or a Koma-owned swap chain, decided by spike); ADR-0025 lists the rules that keep that change contained.

## Threads
UI (Slint event loop; draws the interface; never blocks) · playback: demux, video decode, audio decode, subtitles (renders ahead of the
pictures) and the audio callback (real-time) · workers of `koma-app`, each a standard thread with a name (database, jobs, scans, folder watching, artwork, online
requests, log), which arrive with phase 1 step 11 ([design](../superpowers/specs/2026-12-28-step11-app-integration-design.md#42-threads)). One thread watches each source, and only the store, scan and job threads hold the databases, so a folder that does not answer keeps nothing open ([ADR-0074](../adr/0074-late-watch-threads-do-not-keep-the-databases-open.md)). There is no async runtime. In
phase 1 the video is drawn on the UI thread, in Slint's before-rendering notifier. Threads, cancellation and shutdown order:
[ADR-0066](../adr/0066-named-threads-instead-of-tokio.md); interruptible reads and panic policy: [ADR-0031](../adr/0031-concurrency-and-lifecycle.md).

## Main flows
- **Play:** UI command → core resolves item → title resolver builds Playable → player opens segments via
  `koma-sources` RandomAccess → FFmpeg demux/decode (HW) → decoded frames (`VideoFrame`, `AudioFrame`; the hardware
  type comes in step 5) in the GPU frame queue → before each UI frame the frame scheduler picks a frame for the predicted display time → `koma-render` imports it (`GpuFrame`,
  [ADR-0005](../adr/0005-zero-copy-hw-decode-into-wgpu.md)) and draws video, subtitles and ambient light into the
  video texture → Slint draws it with the interface and presents.
- **Scan:** source change → parser → probe → matcher (NFO file, TMDB) → enrichment job (details, pictures) → DB → UI snapshot. An offline
  source keeps its items ([ADR-0027](../adr/0027-data-lifecycle.md)).
- **Artwork:** page asks for pictures → `koma-art` threads read the store, decode, scale and fill upload memory → the
  rendering notifier records the copies and submits them → Slint shows the textures. What leaves the 256 MiB cache is
  dropped on those threads once the GPU has finished with it.
- **Media server (phase 2):** server sync job → items with `origin = server` → DB → UI; progress written back.
- **Fix match:** UI sheet → metadata search → user picks → DB update (user state moves to the new stable key) →
  affected views refresh.
- **Shutdown:** refuse commands and interrupt the workers → save the resume position, wait for the answer of the store worker, and stop playback → join the workers → drop the Slint images and the renderer → drop
  the `Player` → close the databases → drop the window and the GPU device → release the single-instance lock; at most 3 s
  ([ADR-0066](../adr/0066-named-threads-instead-of-tokio.md)).
