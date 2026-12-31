# Koma — design

- **Status:** Approved by the owner 2026-12-03 (revision 3 — second review round applied 2026-12-01, see §17; owner decisions in §18, smaller open questions in §19)
- **Date:** 2026-12-01
- **Owner requirements:** [docs/requirements/owner-requirements.md](../../requirements/owner-requirements.md) (authoritative for *what*)
- **Design source:** [docs/design/](../../design/README.md): the [UI spec](../../design/ui-spec.md) (authoritative for layout, components and motion), theme tokens and the interactive mock-up of the Marquee design ([ADR-0024](../../adr/0024-marquee-visual-design.md), locked by the owner 2026-12-01)
- **Decisions:** [docs/adr/](../../adr/README.md) (all Accepted since the owner approved this design on 2026-12-03, except the spike-gated ADR-0005; ADR-0003, ADR-0025 phase 1, ADR-0033 and ADR-0034 were accepted on 2026-12-06)
- **Reviews:** builder check and independent review, 2026-12-01; enterprise documentation review and Slint 1.19.1 capability review, 2026-12-01

Legend: **[Owner]** = owner decision. **[Call]** = Claude's call (revisable by the owner). **[Verify]** =
assumption to confirm in a spike or before first use. **[Ext]** = fact from an external source checked on
2026-12-01, to re-verify at implementation time.

---

## 1. Intent

Koma is an open-source (MIT) desktop video player for Windows, macOS and Linux with the look, feel
and feature set of the best premium media players — including features usually sold as paid upgrades —
with its own colour scheme and identity. The look and feel is Koma's Marquee design, defined in the [UI spec](../../design/ui-spec.md)
and shown in the [interactive mock-up](../../design/mockup/README.md).
It should become the default choice for people who want a free, high-quality, beautiful player for
their own media. **[Owner]**

What makes it special: playback quality (hardware decode, HDR, Dolby Vision, every codec), an
artwork-rich library that organises itself, and a fluid, animated UI at high refresh rates.

## 2. Goals, non-goals, anti-goals

### Goals
1. Layout, components, interactions and motion as specified in the UI spec, on desktop (desktop layout only). **[Owner]**
2. Every codec/container FFmpeg can decode; hardware decode on every platform; HDR10, HDR10+, HLG and
   Dolby Vision handled correctly (tone-mapped to SDR, or passed to HDR displays). **[Owner: all codecs]**
3. Library management: automatic scan, filename parsing, matching, metadata, artwork, ratings,
   collections, genres, watch state, "Fix match". **[Owner]**
4. Subtitles: embedded, sidecar and online (OpenSubtitles). **[Owner]**
5. **The full premium feature set** (§5): file shares, cloud services, media servers (Plex, Emby,
   Jellyfin), UPnP/DLNA, offline downloads, casting, trailers, parental controls, intro/credit skipping,
   and the rest. **[Owner: all features, including paid ones]**
6. All input methods from day one: mouse, keyboard, gamepad, remote (as keyboard/media keys), touch and
   trackpad gestures, OS media keys / now-playing. **[Owner]**
7. UI at the display's native refresh rate with zero missed frames in the S2 benchmark scenario; on
   high-refresh displays never below 120 fps. **[Owner: "preferably 120+ fps"]** (criteria in §14)
8. Centralised theme store; colour scheme swappable by editing one file. **[Owner]**
9. 100% functional unit coverage of testable code from the first commit. **[Owner]**
10. A knowledge base good enough that a new agent needs no full-codebase read. **[Owner]**

### Non-goals (now)
- DVD support (dropped). **[Owner]**
- Blu-ray folder/ISO playback (later; architecture must not block it — §7.2). **[Owner]**
- TV-mode / 10-foot layout (later, if needed). **[Owner]**
- Trakt (later). **[Owner]**
- Cross-device sync. **[Call]**
- Disc menus; encrypted discs (CSS/AACS/BD+). **[Call]**
- Mobile platforms, web.
- A plugin or scripting API: Slint's Royalty-free licence forbids distributing an app that exposes Slint's APIs
  ([ADR-0010](../../adr/0010-licensing-policy.md)). **[Call]**

### Anti-goals (failure even if it "works")
- Janky UI: missed frames while scrolling or animating; stutter or judder during playback.
- Wrong colours: HDR shown washed out, wrong YUV matrix/range, banding from missing dithering.
- A library that guesses wrong silently (no confidence threshold, no easy "Fix match").
- Junk artwork: release-group promo images or random JPGs used as posters.
- Hard-coded colours, sizes or durations scattered through UI code.
- Tests that execute code without asserting behaviour ("coverage theatre").
- GPL/AGPL code linked into the binary (breaks MIT distribution).
- Naming or reusing other products' names, logos, icons or assets; committing reference captures, personal
  paths or personal media names.
- Over-engineering: abstraction layers with a single implementation and no planned second one.

## 3. Constraints

- **Language:** Rust-first. All Koma code is Rust. FFI only where no production-quality Rust equivalent
  exists, behind a Rust API, with `unsafe` confined to dedicated crates/modules. **[Owner]**
- **FFI performance:** zero-copy GPU path for decoded video; no per-frame heap allocation in hot paths;
  FFI calls at packet/frame granularity only. **[Owner: absolute best performance]**
- **License:** project MIT; dependencies must be MIT-compatible (policy in ADR-0010). **[Owner: MIT]**
- **Platforms [Call]:**
  - Tier 1 (tested on owner hardware): **Windows 11 x86_64**, **macOS on Apple Silicon at the version the
    owner's MacBook Air M5 runs** (a 2026 model ships with macOS 26 or later **[Verify]**), **Linux x86_64**
    (Wayland and X11, Vulkan). Minimum OS versions, GPU APIs and what happens below them:
    [platforms](../../platforms.md).
  - Best effort (not tested on hardware): macOS 14–15 (support status **[Verify]**; release builds only,
    pull-request CI macOS is off), Windows 10 22H2 (out of Microsoft support; not CI-built), Windows arm64,
    Linux arm64. Since 2026-12-31, Windows arm64 and Linux arm64 are tested and packaged in CI on every pull
    request and release, without mutation testing and without hardware tests
    ([ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md)).
  - Not targeted: Intel Macs; macOS ≤ 13.
- **Process:** trunk-based on `main`; every commit production-ready. **[Owner]**
- **Validation hardware:** [owner requirements §8](../../requirements/owner-requirements.md#8-owners-test-hardware). No AV
  receiver, so audio passthrough cannot be verified end-to-end. **[Owner]**

## 4. Approaches considered

### 4.1 Playback engine
| Option | Trade-off | Verdict |
|---|---|---|
| **A. Own Rust engine; FFmpeg (libavformat/libavcodec) for demux/decode only** | Full control of clock, frame pacing, rendering (zero-copy into the UI's wgpu device), HDR/DV pipeline in our shaders. Most work. | **Chosen** ([ADR-0004](../../adr/0004-own-playback-engine-on-ffmpeg.md)) |
| B. libmpv (render API) | Best-in-class playback immediately, but C-heavy; its render API is OpenGL-centric (awkward with Slint's wgpu renderer); less control of UI integration. | Rejected |
| C. GStreamer | Rich, but heavier runtime, LGPL plugin zoo, harder codec parity with FFmpeg, more packaging pain on Windows/macOS. | Rejected |
| D. Pure-Rust decoders | No production pure-Rust decoders exist for H.264/HEVC/VC-1/MPEG-2/AC-3/E-AC-3/DTS/TrueHD; fails "all codecs". | Rejected |

### 4.2 UI framework
| Option | Trade-off | Verdict |
|---|---|---|
| **A. Slint, Skia renderer drawing into wgpu** | Declarative `.slint`; states, transitions, animations; Skia anti-aliasing and text; imports RGBA8 wgpu textures; transparent windows; headless test backend with mocked time. Unstable feature flags; 8-bit surface (HDR output needs a surface of Koma's own, phase 2, [ADR-0025](../../adr/0025-video-and-ui-composition.md)); 120+ fps unproven. | **Chosen** (owner confirmed 2026-12-01), accepted after spike S2 on 2026-12-06 although its gate was not met; the zero-miss bar moves to `koma-ui` ([ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md)) |
| B. Fully custom (wgpu + Vello or own renderer + taffy + cosmic-text) | Total control; estimated +6 months; widgets, text input and accessibility built ourselves. | If `koma-ui` misses the zero-miss bar, a new ADR chooses between a measured bar, another renderer or toolkit, and this option |
| C. GPUI | Very fast, but its own renderer (not wgpu), API churn, hard video integration. | Rejected |
| D. Iced / egui / Dioxus | Weaker animation story (Iced), immediate-mode look (egui), webview by default (Dioxus). | Rejected |

Facts checked on 2026-12-01 against the published Slint 1.19.1 crate sources **[Ext]** (details and source
references in [ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md) and the [Slint mapping](../../design/slint-mapping.md)):
Skia renderers that render into wgpu exist behind `unstable-wgpu-29`/`unstable-wgpu-30` (tilde pin recommended);
`WGPUConfiguration::Manual` accepts an application-created instance, adapter, device and queue;
`slint::Image::try_from(wgpu::Texture)` imports `Rgba8Unorm`/`Rgba8UnormSrgb` textures only; the rendering notifier
gets the device and queue but no frame texture, so video cannot be drawn as an underlay beneath Skia; the window
surface is 8-bit (`Rgba8Unorm`/`Bgra8Unorm`) with `AutoVsync`, and transparent windows are supported; easing
includes the named curves, `cubic-bezier`, `elastic`, `bounce` and `spring(bounce)`; `Flickable` has built-in fling;
`backdrop-blur` exists and is implemented by the Skia and FemtoVG renderers (not the software renderer);
`ListView` virtualises vertical lists only; the OS reduced-motion preference is read on Windows only and then turns
every animation off; `@tr` uses gettext or bundled `.po` files; FemtoVG's text/path quality is described as
"sometimes sub-optimal", Skia as high quality with a large footprint; the testing backend runs headless with
mocked time (`mock_elapsed_time`) and element queries (`ElementHandle`). Licence expression:
`GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`; Koma uses **Royalty-free 2.0**,
which requires an `AboutSlint` screen reachable from a top-level menu (or a Slint badge on the download page),
excludes embedded use and forbids exposing Slint's APIs ([ADR-0010](../../adr/0010-licensing-policy.md); official
binaries keep these terms, owner decision 2026-12-03, §18).

### 4.3 Library database
SQLite via `rusqlite` (bundled; WAL; FTS5, which the bundled build enables) — relational queries
for shelves, filters and sorting, plus full-text search. Two files, migrations, backups and recovery:
[ADR-0027](../../adr/0027-data-lifecycle.md). Pure-Rust alternatives (redb + tantivy) would
need our own query layer. **Chosen: SQLite** ([ADR-0006](../../adr/0006-sqlite-library-database.md)).

## 5. Product scope

Screens and behaviours are specified in the [UI spec](../../design/ui-spec.md). The feature list is
benchmarked against leading commercial players (private notes, 2026-12-01) **[Ext]**; each feature is
re-verified before it is built. Phases: [roadmap](../../roadmap.md).

| Area | Features | Phase |
|---|---|---|
| Shell | Top bar with tabs (Home, Films, Shows, Files), back, Search and ⋯ menu (Settings, Manage library, Edit Home, Add files, shortcuts, About), a navigation stack per tab with push/pop motion, window chrome (§10.6), launch splash | 1 |
| Home | Rotating featured hero with description, Continue watching, Favourites tiles, Recently Added, Genres, Unwatched, other rows; hover play; context menus; page colour from artwork | 1 |
| Home config | Edit Home Screen (toggle/reorder/add/remove rows) | 2 |
| Library | Films, TV Shows, Other; grid/list; All/Synced; sort/filter; genres; favourites; watch state; Library page (stats, titles that need review, per-source include, Show Library, Scan for Changes, Refresh Metadata) | 1 |
| Library extras | Collections, playlists, rating, shuffle (collections/playlists), share | 2 |
| Parental controls | Rating and folder restrictions with PIN; filter applied to every library query | 3 |
| Detail | One-sheet: poster, backdrop, title, tagline, spec row, ratings row, overview with "More", Play/Resume, Trailer, action buttons, billing block, season picker, episodes, cast & crew, related row, technical footer, "⋯" menu (Loop, Mark as Watched, Playlists, Collections, Rate, Edit Metadata, Share, Show in file manager) | 1 (Playlists, Collections, Rate, Share: 2) |
| Trailers | In-app trailer playback (source **[Verify]**) | 3 |
| Fix match | "Search metadata" sheet: language, "use embedded metadata", candidates | 1 |
| Search | Search page (top bar or `/`), live grouped results, recent searches, Library/Synced | 1 |
| Files | Shares grid, folder browsing (folders + posters), Add Files → Add Share sheet | 1 |
| File shares | Local folder; SMB | 1 |
| | NFS, FTP/FTPS, SFTP **[Call: Koma addition]**, WebDAV, direct URL | 2 |
| Cloud | Google Drive, Dropbox, OneDrive, Box, pCloud, Yandex.Disk | 3 |
| | MEGA; Aliyun Drive, 123 Drive, 115 Drive, Baidu NetDisk, GuangYaPan (API access **[Verify]**) | 4 |
| Media servers | Plex, Emby, Jellyfin: browse, play, two-way watch-state/rating sync (§9.1); UPnP/DLNA browsing | 2 |
| Offline | Downloads ("Synced") of remote items | 3 |
| Player | Close, control bar, scrub with thumbnails, skip, prev/next, volume, gear menu (subtitles, audio, speed, volume boost), settings sheet (zoom, aspect presets, vertical shift, chapters, speed, delay, tracks), HUD (Off/Compact/Full), chapters panel, pause card, full screen, Loop, **Up Next** | 1 |
| | Picture-in-picture | 2 |
| | Skip intro/credits (IntroDB.app / TheIntroDB.org data **[Verify]**) | 3 |
| Casting | AirPlay and Google Cast sending from desktop (protocol feasibility and terms **[Verify]**) | 4 |
| Video quality | HW decode on all OSes, SDR, HDR10/HLG tone mapping | 1 |
| | Dolby Vision (P5/P8 first, then P7), HDR10+, HDR output, display refresh switching / VRR | 2 |
| | Advanced Upscaling (scaler choice + FSR 1), Ambient Mode beyond the player's ambient light (phase 1 step 5c) | 3 |
| | AI Upscaling (CNN compute shader; MIT-licensed model chosen later) | 4 |
| Audio | All codecs decoded to PCM, multichannel output, downmix, volume boost, delay | 1 |
| | Passthrough (experimental) | 3 |
| Subtitles | Embedded text/bitmap, sidecar files, ASS styling, style settings, delay | 1 |
| | OpenSubtitles search/download ("Get More…") | 2 |
| Metadata | TMDB (movies, TV, people, images, logos), Fanart.tv logos/clearart, NFO | 1 |
| | MDBList ratings (IMDb, RT critics/audience, Metacritic, …) | 2 |
| Input | Mouse, keyboard (full navigation + shortcuts), gamepad, remote/media keys, touch/trackpad gestures, OS now-playing | 1 |
| Platform | Media keys/now playing, sleep inhibit, file manager reveal, single instance | 1 |
| | File associations | 2 |
| Settings | App settings (playback defaults, subtitle style, languages, library/metadata, keys, About incl. TMDB attribution, AboutSlint, third-party licences) | 1 |
| Later | Blu-ray, Trakt, TV-mode layout, cross-device sync | — |

Notes:
- Sources: local folder, SMB, FTP, NFS, WebDAV, Google Drive, Dropbox, OneDrive, Box, pCloud,
  Yandex.Disk, MEGA, Direct URL and Downloads, plus media servers, UPnP/DLNA, the five cloud services in
  phase 4, and SFTP.
- **Accepted difference:** out of the box Koma shows only the TMDB rating; IMDb/Rotten Tomatoes/
  Metacritic appear once the user connects a free MDBList account (no official free API exists for them).
- Every screen, including the app Settings pages, "Get More…" subtitle results, list view, Up Next and the
  stats HUD, is designed in the Marquee UI spec and mock-up.

## 6. Architecture

### 6.1 Crates (Cargo workspace)

```
crates/
  koma-app        bin: composition root (wires adapters), startup, GPU/device setup, single instance
  koma-ui         Slint UI: .slint files, theme tokens, motion, the bridge to koma-ui-model
  koma-ui-model   interface logic without Slint: view-models, navigation, focus/input, texts (ADR-0075)
  koma-core       domain types, commands/events, use-cases, traits ("ports") — no IO
  koma-db         SQLite (rusqlite), migrations, repositories, FTS5 search, settings storage
  koma-library    scanner, change detection, filename parser, matcher, job queue
  koma-metadata   providers: TMDB, Fanart.tv, MDBList, NFO; merge rules; OpenSubtitles search and download
  koma-artwork    fetch, decode, resize buckets, BlurHash, disk + GPU caches, colour extraction
  koma-net        HTTP client, rate limiting, retry/backoff, response cache, User-Agent
  koma-sources    virtual file system + protocol clients; RandomAccess byte streams
  koma-player     playback engine: state machine, clock, demux/decode threads, Playables, frame scheduler
  koma-ffmpeg     the only FFmpeg binding: thin safe wrapper over raw sys bindings (isolates unsafe)
  koma-render     wgpu video pipeline, shaders, HW-frame interop, subtitles, ambient light
  koma-audio      output, resampling, downmix, volume boost, delay, IEC 61937 passthrough
  koma-subs       subtitle parsers, text renderer, libass bridge, sidecar matching
  koma-platform   OS integration: credentials, media keys/now playing, sleep inhibit, display modes, reveal,
                  window chrome, video-layer surfaces, reduced-motion preference (native per-OS modules)
xtask/            dev automation: ci gate, token lint, coverage-exclusion check, docs checks
```
Planned, created only when their phase starts (no speculative crates): `koma-servers` (Plex/Emby/
Jellyfin/UPnP, phase 2), `koma-cast` (phase 4), `koma-sync` (Trakt, later).

Dependency rules:
- `koma-core` defines domain types and traits; it has no IO and depends on no other Koma crate.
- Adapter crates (db, library, metadata, artwork, net, sources, player, subs, audio, render, platform)
  depend on `koma-core` and on lower-level helpers only where stated: `koma-player` → `koma-ffmpeg`,
  `koma-render`, `koma-audio`, `koma-subs`; `koma-metadata`/`koma-artwork` → `koma-net`. `koma-subs` stays off the
  network so the playback path does not link the HTTP stack.
  `koma-library` talks to the DB, metadata and sources **through core traits** wired by `koma-app`.
- `koma-ui-model` depends on `koma-core` only, and has no Slint and no IO. `koma-ui` depends on `koma-ui-model` and may use
  `koma-core` and `koma-render` (the video picture as a Slint image).
- `koma-app` depends on everything and is the only place concrete adapters are constructed.
- `unsafe`: allowed only in `koma-ffmpeg`, `koma-render` (interop module), `koma-audio` (passthrough module),
  `koma-subs` (libass module), `koma-platform` and `koma-app`'s GPU-setup module if Slint's API requires it.
  Those crates use `#![deny(unsafe_code)]` plus a justified `#[allow(unsafe_code)]` on the specific module;
  every other crate uses `#![forbid(unsafe_code)]`.
- **No speculative layers:** a trait exists only with ≥2 implementations now or planned (a test fake
  needed for unit tests counts).

### 6.2 Runtime and GPU model
- **Worker threads** of `koma-app`, standard threads with a name, for IO (network, database, scanning, artwork); no async runtime
  ([ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), 2026-12-28; before that, Tokio was planned).
- **Playback threads:** demux, video decode, audio decode, and the real-time audio output callback
  (lock-free SPSC ring).
- **UI thread:** the Slint event loop. It draws the interface and never blocks.
- **One layer in phase 1** ([ADR-0025](../../adr/0025-video-and-ui-composition.md), owner decisions 2026-12-01
  and 2026-12-03): `koma-render` draws video, subtitles and ambient light into an RGBA8 texture that Slint draws as
  an `Image`, so the output is SDR (HDR content is tone-mapped) and glass over the video uses real blur. HDR output
  needs a surface of Koma's own (two layers, or a Koma-owned swap chain with Slint rendered off-screen) and is
  decided by spike in phase 2; ADR-0025's rules keep that change inside `koma-render`, `koma-platform` and
  `koma-app`.
- **One wgpu device shared by Slint and the video pipeline.** `koma-app` creates the wgpu instance, adapter and
  device with the extensions needed for hardware-frame import (Vulkan external memory / DMA-BUF, D3D12 shared
  handles, Metal IOSurface) and hands them to Slint with `WGPUConfiguration::Manual`; whether Skia works on such a
  device is checked in S1.
- **Frame scheduling.** The **frame scheduler** (pure, unit-tested logic in `koma-player`) picks the decoded
  frame for the predicted display time of the next frame from the master clock; that time comes from presentation
  feedback, not from Slint's render callback. In phase 1 the scheduler is called from Slint's before-rendering
  notifier on the UI thread and every video frame repaints the UI, so the UI-thread budget (§10.5) also protects
  playback.
- **GPU selection (hybrid laptops):** render and decode on the GPU that drives the display showing the
  window; when the window moves to a display driven by another GPU, rebuild decode/render on that GPU
  (brief pause) — a cross-GPU copy is only a fallback. The owner's laptop: internal panel on the AMD
  iGPU, HDMI (Odyssey G40B) on the NVIDIA RTX 4060 (verified from sysfs on 2026-12-01).
- **Flow:** UI → `Command` → core use-case → adapters → `Event`/snapshot → view-model → Slint properties.

### 6.3 Data model (outline; exact schema in migrations + [architecture docs](../../architecture/overview.md))
`sources`, `files` (source, path, size, mtime, content hash prefix, probe JSON), `media_items` (movie | show |
season | episode | other; `origin` = scanned file or media server), `versions` (item ↔ file; multiple versions
per item), `external_ids` (tmdb, imdb, tvdb, server ids), `people`, `credits`, `genres`, `artwork` (kind, url,
cache path, blurhash, dominant colours), `ratings` (source, value, updated_at), `collections`, `playlists`,
`user_state` (progress, watched, favourite, watching list, rating, sync bookkeeping for server items),
`home_rows` (Edit Home Screen), `parental_rules`, `settings`, `jobs`, FTS5 index. They are split into a rebuildable
`library.db` and an irreplaceable `user.db`; user state is keyed by a stable item key so rescans, moves and Fix match
keep it ([ADR-0027](../../adr/0027-data-lifecycle.md)).

### 6.4 Concurrency, lifecycle and frame hand-off
Summary of [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), of [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md), which replaces its
Tokio runtime and its shutdown order, and of the hand-off contract in
[ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md):
- **Workers ↔ Slint:** results reach the UI through `slint::invoke_from_event_loop`, coalesced to at most one pending
  update per view-model; UI callbacks only send messages. Workers decode artwork into upload memory and the UI thread records the copy into a
  texture ([step 11 design](2026-12-28-step11-app-integration-design.md#44-artwork)); `Image` is not `Send`.
- **Cancellation:** view-scoped jobs carry a generation number and are aborted when the view goes; stale results
  are dropped. Scans stop at item boundaries and resume from the job queue.
- **Blocking reads:** `RandomAccess::read_at` returns within a bounded time or when its stream's interrupt flag is
  set; FFmpeg's `AVIOInterruptCB` reads the same flag, so stop and seek stay responsive on stalled sources.
- **Resume position:** saved every 10 s while playing and on pause, seek, stop, end and quit.
- **Shutdown:** refuse commands and interrupt the workers → save resume position, wait for the answer, and stop playback → join the workers → drop Slint images and renderer → drop the
  `Player` → close the databases → drop the window and the device → release the single-instance lock → exit (hard limit 3 s).
- **Panics:** release builds unwind; worker panics become errors; UI-thread panics write a crash report
  ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)); every `extern "C"` callback catches panics and
  returns an error code (an unwind out of `extern "C"` aborts since Rust 1.81).
- **Frame hand-off:** `koma-ffmpeg` owns decoder surfaces and hands `koma-player` a decoded frame (`VideoFrame` and `AudioFrame` for software
  decoding, [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md); the hardware type is named in step 5) that returns its
  surface to the pool on drop; `koma-render` defines `GpuFrame`, a plain descriptor (platform handle, format, size,
  colour metadata) without FFmpeg types, and imports each pooled surface once; `koma-player` keeps a frame alive
  until the GPU work that samples it has completed. Cross-API synchronisation per OS is fixed in S1.

## 7. Playback engine

### 7.1 Pipeline
```
Source RandomAccess ─► Demux thread (libavformat via custom AVIOContext)
   ├─► video packet queue (bounded by bytes + duration)
   │      └─► Video decode thread (HW first, SW fallback) ─► GPU frame queue (3–8 frames)
   ├─► audio packet queue ─► Audio decode ─► downmix/resample/speed ─► SPSC ring ─► output callback (volume/boost/limiter, ADR-0040)
   └─► subtitle packet queue ─► Subtitle decode ─► timed cue store
UI thread, before each frame while playing: frame scheduler picks frame by master clock
   ─► koma-render draws video + subs + ambient light into the video texture
   ─► Slint draws the interface with the video as an Image ─► present
(phase 2 HDR output: video drawn and presented on a surface of Koma's own, ADR-0025)
```
- **State machine:** Idle → Opening → Buffering ⇄ Playing ⇄ Paused → Seeking → Ended | Error. Explicit,
  pure, unit-tested transition function.
- **Clock:** audio clock is master; video follows (drop/repeat); system clock when there is no audio.
- **Seeking:** fast (keyframe) while scrubbing; accurate (decode-and-discard) on release.
- **Display-rate policy** (content fps ≠ refresh): (1) switch the display mode to a matching rate where the
  OS allows (Windows, macOS; Linux best effort); (2) else use variable refresh rate where available;
  (3) else present with an exact, evenly distributed cadence (at 240 Hz, 23.976 fps maps to ~10 refreshes
  per frame). The GPU frame queue holds ≥ 2 future frames to absorb decode jitter. **[Call]**
- **Frame pools:** hardware decoder pools are sized for the GPU queue depth plus decoder references
  (FFmpeg `extra_hw_frames` or equivalent).
- **Trickplay thumbnails:** generated in the background from keyframes at low resolution, cached as sprite
  sheets; used by the scrub preview.

### 7.2 Segment model (keeps Blu-ray frictionless) — [ADR-0012](../../adr/0012-segment-based-playable-model.md)
The engine never plays "a file"; it plays a **Playable** = ordered **segments** (byte source + in/out time
range) + **chapters** + track map. Day one: single files and stacked multi-part files (`CD1`/`CD2`,
`part1`/`part2`). Blu-ray later = a new **title resolver** (BDMV playlist/clip parsing, UDF reader for ISO,
main-title heuristics robust to decoy playlists) that outputs a Playable. No engine change.

### 7.3 Hardware decode and zero copy — [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md)
| OS | Decode | Into wgpu |
|---|---|---|
| Windows | D3D11VA → shared handle → D3D12 texture; or FFmpeg's D3D12VA decoder directly (in FFmpeg since 7.0; maturity compared in S1) | D3D12 texture import |
| macOS | VideoToolbox | CVPixelBuffer → IOSurface → Metal texture |
| Linux, AMD/Intel | VA-API | DMA-BUF → Vulkan external-memory import |
| Linux, NVIDIA | Vulkan Video (S1, 2026-12-06) | Vulkan import |

Imports go through `wgpu-hal` raw-texture APIs. Software decoding uploads into pooled textures.
**Highest technical risk → spike S1 first**, on both of the owner's Linux GPUs.

### 7.4 Render pipeline (wgpu shaders)
NV12/P010 (or planar SW) → YUV→RGB (BT.601/709/2020, limited/full) → linearise (BT.1886/sRGB, PQ, HLG) →
**Dolby Vision** reshaping (RPU parsed by the Rust `dolby_vision` crate, MIT — it only parses/writes metadata;
reshaping and tone mapping are Koma shaders) → **HDR10+** dynamic metadata → tone map (BT.2390-style,
dynamic peak from a compute histogram) → gamut map (BT.2020→BT.709) → scale (bilinear / bicubic /
EWA-Lanczos / FSR 1 EASU+RCAS per "Advanced Upscaling") → ambient-light glow (optional) → subtitles (in linear
light, at an explicit SDR white) → **output pass** (encode for the target with dither: 8-bit sRGB in phase 1; PQ,
scRGB or extended range in phase 2); the 48 × 24 frame copy for ambient light is produced here. Intermediate
textures are linear `Rgba16Float` ([ADR-0025](../../adr/0025-video-and-ui-composition.md) rules).
- **HDR output (phase 2)** when the display is HDR (Windows scRGB/HDR10, macOS EDR, Wayland colour
  management): the output pass targets the HDR encoding on a surface of Koma's own, and the SDR interface sits at
  the display's SDR reference white ([ADR-0025](../../adr/0025-video-and-ui-composition.md); composition by spike
  S7 or S8, picture correctness in S3).
  Slint itself cannot present HDR (8-bit surface, RGBA8 texture import).
- **Glass:** Slint's `backdrop-blur` over the interface; over playing video, the video frame blurred once per video
  frame (S2 showed live blur there costs too many frames; ADR-0025). Glass over HDR video is decided with the phase-2 composition.
- **Trademarks:** Dolby Vision, Dolby Atmos, DTS etc. are named factually in UI and HUD; no logos without a
  licence. **[Call]**

### 7.5 Audio — [ADR-0014](../../adr/0014-audio-output-and-passthrough.md)
Decode everything to float PCM via FFmpeg; resample (`rubato`), channel map/downmix, volume boost (+50…
+300% with a limiter), delay; output via `cpal`: WASAPI, CoreAudio, and on Linux its PulseAudio host (also served by
PipeWire desktops) with a fixed buffer, falling back to its ALSA host (spike S4,
[ADR-0037](../../adr/0037-linux-audio-output-and-iec61937-packer.md)).
**Passthrough** (AC-3, E-AC-3, TrueHD/Atmos, DTS, DTS-HD): IEC 61937 packing in Rust (unit-tested against
the public part of the spec, codec mappings compared with FFmpeg's `spdif` muxer, ADR-0037) + per-OS bitstream output; **experimental** until a tester with a receiver verifies it.

### 7.6 Subtitles — [ADR-0015](../../adr/0015-subtitle-stack.md)
- Parsers: SRT, WebVTT, TTML and MicroDVD in Koma's Rust parsers; SSA/ASS by libass (decoded to UTF-8 first);
  embedded text through FFmpeg's subtitle decoders into ASS events **[Call]**. Bitmap formats (PGS, VobSub, DVB)
  decoded via FFmpeg into textures.
- Rendering: every text subtitle through **libass** (ISC) FFI
  ([ADR-0052](../../adr/0052-subtitles-rendered-through-libass.md)); no `cosmic-text`/`swash` renderer and no
  renderer trait. The default face is static Instrument Sans Medium with its italic, bold and bold-italic static
  instances, with per-glyph system fallback through the OS font provider (fontconfig on Linux, DirectWrite on
  Windows, Core Text on macOS). Linux uses the system fontconfig, FreeType, HarfBuzz and FriBidi and builds only
  libass; Windows and macOS bundle the stack as shared libraries, with FriBidi dynamic. Embedded MKV font
  attachments are loaded. Player subtitles are composited by `koma-render` into the video picture; the Settings
  preview draws the chosen style with Slint `Text` and an outside stroke.
  libass pulls in FriBidi (LGPL-2.1 → dynamic linking), FreeType (choose the FreeType License; credit
  required), HarfBuzz and, on Linux, fontconfig (licences verified 2026-12-20 from the pinned tarballs;
  see [THIRD_PARTY_NOTICES](../../../THIRD_PARTY_NOTICES.md), V-29 closed).
- Sidecar matching (patterns seen in the owner's files, see [sample media](../../testing/sample-media.md)):
  `<video>.srt`, `<video>.<lang>.srt`, `Subs/<Language>.<lang>.srt`, `Subs/<Language>.srt`,
  `Subs/Forced.<lang>.srt`, `Subs/SDH.<lang>.HI.srt`, `Subs/<lang>.srt` → language, forced and SDH/HI flags.
- Online: OpenSubtitles REST API (moviehash + title search), two-step download; "Get More…" UI. The client lives
  in `koma-metadata`.
- Auto-sync: **not** `alass` (GPL-3.0). Own implementation later or omitted. Manual delay always available.

## 8. Library and metadata

### 8.1 Pipeline
Enumerate source → detect changes (local: `notify`; remote: periodic diff of path/size/mtime) →
**parse filename** → probe (container, streams, duration, HDR/DV, chapters) → **match** → enrich
(metadata, artwork, ratings) → index. Persistent priority job queue: items on screen first; resumable.
- **Unavailable is not deleted:** each source has an availability state; items of an offline source stay in the
  library, marked unavailable, and an item is removed only after a successful listing shows its file is gone.
- **Offline work:** jobs that fail for lack of network or source are retried with backoff, never dropped.
- **Offline mode:** a setting stops all requests to third-party services; own sources keep working
  ([ADR-0029](../../adr/0029-network-tls-and-credentials.md), [privacy](../../privacy.md)). Details:
  [ADR-0027](../../adr/0027-data-lifecycle.md).

### 8.2 Filename parser
Own Rust parser with table-driven tests over realistic names. Patterns to handle (synthetic examples
shaped like the owner's files and the reference): `Movie.Title.2026.1080p.BluRay.x264.AAC5.1-[GROUP].mp4`,
`Another.Title.2026.1080p.WEBRip.x265.10bit.AAC-[GROUP - GROUP2].mp4`,
`Film Title (1981) [REPACK] [1080p] [BluRay] [GROUP]`, `S01E01-Episode Title [1A2B3C4D].mkv`,
`Some Film (1994) [1080p]`, series folders such as `<Series> 1080p Dual Audio BDRip x265-GROUP/<Series> S01 1080p
Dual Audio BDRip 10 bits DD x265-GROUP/S01E01-<Title> [CRC32].mkv` (and `S02E02-<Title>, <Title> 2 [CRC32].mkv`).
Extract title, year, season/episode (SxxEyy, 1x01, absolute), resolution,
source, codec, bit depth, audio, edition, part number, release group, CRC tags; folder names as hints.

A file with a clear title in its name appears in Films or Shows at once, with that title and a placeholder poster; details and
artwork follow when it is found online. Only files without a clear title go to Other videos. **[Owner]** (2026-12-24)

### 8.3 Matching
NFO first (if present) → TMDB search with title + year → score → auto-accept above a threshold, otherwise
mark "needs review" → user override via the "Search metadata" sheet (language selectable,
"use embedded metadata" option). Multiple files of the same title become **versions** of one item.
Koma does not guess: a title that needs review keeps the name from its file, and the Library page says how many there are and
opens the list ([UI spec §2.4](../../design/ui-spec.md#24-library-from---manage-library-or-the-library-tile)). **[Owner]** (2026-12-24)

### 8.4 Artwork
Sources: TMDB posters/backdrops/logos/stills/profiles, Fanart.tv clear logos/clearart, and local files
only with recognised names (`poster.*`, `folder.*`, `fanart.*`, `<video>-poster.*`, …) — **never arbitrary
images**. Pipeline: fetch → decode off-thread (with the size limits of [ADR-0026](../../adr/0026-security-model.md)) →
resize to the physical display size of each use (shelf, grid, hero, backdrop) for the current scale factor, since
Skia draws without mipmaps → disk cache → GPU texture LRU with a byte budget ([performance budgets](../../testing/performance.md))
→ BlurHash placeholder → crossfade. Precomputed blurred
backdrops and dominant colours (page colour from artwork, genre washes).

### 8.5 Ratings
TMDB rating always (with a TMDB key). IMDb, Rotten Tomatoes (critics + audience), Metacritic etc. via
**MDBList** with the user's own key, by TMDB/IMDb id; shown only when available (accepted difference, §5).

## 9. Sources
```rust
/// Directory listing and opening; async because protocols are async.
#[async_trait::async_trait]
pub trait MediaSource: Send + Sync {
    async fn list(&self, dir: &VPath) -> Result<Vec<Entry>, SourceError>;
    async fn open(&self, file: &VPath) -> Result<Box<dyn RandomAccess>, SourceError>;
}

/// Seekable bytes for the demux thread. Blocking by design: FFmpeg's AVIOContext read/seek callbacks
/// are synchronous. Network implementations serve reads from a read-ahead buffer filled by async tasks.
pub trait RandomAccess: Send {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError>;
    fn size(&self) -> Option<u64>; // `len` in the first draft; renamed for Clippy (koma-core spec, 2026-12-07)
}
```
FFmpeg reads through a custom `AVIOContext` over `RandomAccess` with read-ahead, range requests and retry;
FFmpeg never touches the network. `read_at` returns within a bounded time or when interrupted
([ADR-0031](../../adr/0031-concurrency-and-lifecycle.md)). Credentials and OAuth tokens live in the OS credential
store; TLS, self-signed certificates and plaintext protocols follow [ADR-0029](../../adr/0029-network-tls-and-credentials.md).
Protocol crate choices (SMB2/3, NFS, FTP, SFTP, WebDAV, cloud REST/OAuth, MEGA) are made when each source
is built and recorded in an ADR; pure-Rust and MIT-compatible preferred. **[Verify]**

### 9.1 Media servers — [ADR-0021](../../adr/0021-media-server-libraries.md)
Plex, Emby and Jellyfin are **library providers**, not file systems: they supply items with their own
metadata, artwork, watch state and playable URLs. Koma imports them as `media_items` with
`origin = server` (no TMDB matching unless the server lacks metadata), plays them through an HTTP
`RandomAccess` (direct play first), and runs a two-way sync job for progress/watched/rating. UPnP/DLNA is
browse-and-play (file-system-like). Phase 2 adds the `koma-servers` crate, its traits and a migration for the
`origin`/sync columns ([ADR-0027](../../adr/0027-data-lifecycle.md)); nothing is built for servers in phase 1.

## 10. UI architecture

### 10.1 Structure
- Slint `.slint` files for components and screens; Rust **view-models** expose plain data to Slint and are
  unit-tested without Slint.
- **Navigation stack** per tab with push/pop motion (§10.4), driven by a Rust page-stack model that removes a
  popped page only after its exit animation. Modal sheets, menus, tooltips and toasts are Koma-drawn in-window
  overlays (not Slint `PopupWindow`, `ContextMenuArea` or `Tooltip`, which cannot animate out or look as
  specified; [Slint mapping](../../design/slint-mapping.md)).
- **Virtualised** shelves and grids (only visible items + overscan instantiated): shelves and
  grids are windowed by hand, because `ListView` virtualises vertical lists only and scrolls by itself
  ([ADR-0060](../../adr/0060-grids-create-their-own-cells.md)).
- `.slint` files hold no decision logic beyond binding view-model properties (it cannot be coverage-measured).
- Video: drawn by `koma-render` into a texture that Slint shows as an `Image` (§6.2).

### 10.2 Theme store — [ADR-0007](../../adr/0007-centralised-theme-tokens.md)
Single source of truth: Slint globals under `crates/koma-ui/ui/theme/` — `Palette`, `Type`, `Space`, `Size`,
`Radius`, `Elevation`, `Motion`, `Icons`. Components reference tokens only; `cargo xtask lint-tokens` fails on
colour literals, raw lengths (except 0) or raw durations outside `ui/theme/`. Swapping the colour scheme =
editing `palette.slint`. Catalogue and default palette: [theme-tokens.md](../../design/theme-tokens.md);
interactive mock-up in [`docs/design/mockup/`](../../design/mockup/README.md).

### 10.3 Input and focus — [ADR-0013](../../adr/0013-input-model-and-focus.md)
One **focus engine** in Rust: every interactive component registers a focus node; **spatial navigation**
(arrow keys, D-pad, gamepad via `gilrs`, remotes that emit arrow/media keys) picks the nearest node in the
pressed direction; focus ring = 2 px brass outline. Slint cannot enumerate focusable items, so components
register id and rectangle with the engine; inside virtualised lists navigation works on model indices. Mouse hover, touch and trackpad
gestures map to the same commands. OS media keys/now-playing via `souvlaki` **[Verify]**. Keyboard
shortcuts documented in the UI spec.

### 10.4 Motion — [ADR-0016](../../adr/0016-motion-system.md)
Motion tokens are set by the Marquee design ([theme tokens §8](../../design/theme-tokens.md#8-motion)): push/pop
240 ms `ease-out-quart` (outgoing page moves left and dims), tab crossfade 240 ms, sheets 260 ms fade + scale
from 0.92, menus 100 ms, artwork crossfade 100 ms, player open 450 ms, player controls 300 ms, featured-hero
crossfade 700 ms, page colour 900 ms. They started from timings measured in a private reference recording.
Slint's named easing curves implement these (`spring()` exists too); scrolling and fling use `Flickable`'s
built-in behaviour. **Reduced motion** (OS or Settings) turns every animation off, as Slint does on Windows;
Koma reads the preference itself on macOS and Linux and zeroes the `Motion` tokens **[Call]**.

### 10.5 Performance budgets
Full table and measurement protocol: [performance budgets](../../testing/performance.md).
- UI: zero missed vsyncs at each display's native refresh rate in the S2 scenario (§14); 120 fps is the floor
  on high-refresh displays; UI-thread work per frame within the budget table.
- No artwork decode, DB query or network call on the UI thread; no redraws while idle.
- Playback: zero dropped or repeated frames beyond the cadence the display-rate policy (§7.1) dictates,
  in a 10-minute 4K HEVC 10-bit test on each tier-1 platform. In phase 1 every video frame is a UI frame, so UI-thread
  work counts against this budget too.
- Start-up, time to first frame, seek, library queries, memory and VRAM have **[Call]** budgets in the table.

### 10.6 Window chrome and resizing — [ADR-0020](../../adr/0020-window-chrome-and-resizing.md)
- The UI spec calls for a unified title bar: the top bar (mark, tabs, tools) floats over the page and is the
  title bar. Koma: on macOS a transparent title bar with the system buttons at the left of the top bar; on
  Windows and Linux a frameless window with Koma-drawn caption buttons at the right and the top bar as the drag
  region. Slint and winit cover the frameless window and dragging; Windows 11 snap layouts, macOS button
  positioning and the Linux button order need a small native module in `koma-platform`; fall back to native
  decorations if a platform cannot support it well.
- Minimum window size 960 x 600 **[Call]**; grids compute column count from the available width; rows scroll
  horizontally; the hero title scales with the window; the detail page uses a smaller poster and title below
  1240 px.
- Full screen (player and app), remembered window size/position per display.

## 11. Third-party services and keys — [ADR-0009](../../adr/0009-api-keys.md)
Details: [docs/integrations/third-party-services.md](../../integrations/third-party-services.md). TMDB (project
key; approved logo less prominent than Koma's mark; "This product uses the TMDB API but is not endorsed or
certified by TMDB" in About; commercial use would need a TMDB agreement), Fanart.tv (project key + optional
personal key), OpenSubtitles (project API key + descriptive User-Agent; optional user login raises quota),
MDBList (user's own account via OAuth PKCE, or their API key), TVDB (optional, later), Trakt (later). Keys are injected at build time from CI
secrets (never committed); dev builds read a git-ignored `.env`; every key is overridable in Settings.
Project accounts for these services are registered by the owner when the integration is built (§18).

## 12. Cross-cutting
- **Errors:** `thiserror` enums per crate; `anyhow` only in `koma-app`/`xtask`; no `unwrap`/`expect`/`panic!`
  outside tests except documented invariants (enforced with clippy lints, see AGENTS.md). How errors reach the
  user: [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md).
- **Logging and diagnostics:** `tracing`; rotating local log files with personal data and secrets redacted at
  the source; crash reports, a diagnostics bundle and safe mode; no telemetry ([ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)).
- **Security:** threat model, input limits, fuzzing, patch deadline for bundled C libraries and disclosure
  ([ADR-0026](../../adr/0026-security-model.md), [SECURITY.md](../../../SECURITY.md)).
- **Network and credentials:** TLS with the OS verifier, per-source pinning of self-signed certificates, OS
  credential store with a session-only fallback, offline mode ([ADR-0029](../../adr/0029-network-tls-and-credentials.md)).
- **Privacy:** what leaves the device and how to stop it: [privacy statement](../../privacy.md).
- **Data:** `library.db` and `user.db`, forward-only migrations with a backup, integrity check, recovery and
  export ([ADR-0027](../../adr/0027-data-lifecycle.md)). Settings live in `user.db` with typed accessors in `koma-db`.
- **Paths, caches and command line** **[Call]**: data, cache and log folders follow each OS's conventions under
  the app ID; the artwork and trickplay disk caches have size caps with least-recently-used eviction and a "Clear
  cache" action; command line: `koma [FILE|URL]`, `--safe-mode`, `--log-level <level>`.
- **i18n:** Fluent (`.ftl`), English first; strings reach Slint from Rust; font fallback for scripts the bundled
  fonts do not cover ([i18n](../../i18n.md)).
- **Accessibility:** target WCAG 2.2 AA where applicable, full keyboard use, screen-reader checks per release
  ([accessibility](../../accessibility.md)).
- **Licence notices:** a generated third-party notices file (e.g. `cargo-about` **[Verify]**) plus the texts
  for C/C++ components (FFmpeg LGPL, dav1d BSD, libass ISC, FriBidi LGPL, FreeType FTL, HarfBuzz, fontconfig,
  SQLite public domain, Skia BSD, Big Shoulders Display and Instrument Sans OFL, Phosphor MIT) shown in **Settings → About → Licenses**. Every release publishes the exact FFmpeg source and
  configure flags (LGPL compliance).
- **Packaging/updates:** installable builds from CI for all tier-1 OSes from phase 1, unsigned until release
  time but signing-ready (hardened runtime, ad-hoc signing verified in CI, secret-gated signing steps —
  [ADR-0023](../../adr/0023-release-signing-readiness.md), [runbook](../../release/signing.md)); `cargo-packager` (NSIS installer, .app/.dmg, AppImage and `.deb`, per [ADR-0034](../../adr/0034-packaging-and-installers.md)) for Linux and Windows x86_64 and arm64 and on macOS (release builds only; pull-request CI macOS is off), Flatpak
  manifest (Linux x86_64 only; Linux arm64 uses `.deb` and AppImage, per [ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md)). From phase 1 "Check for updates" shows a notice when GitHub Releases has a newer version
  ([ADR-0026](../../adr/0026-security-model.md)); self-update via Velopack **[Verify]** in phase 3. Skia is fetched
  as prebuilt binaries by its build script; release builds pin them and offline (Flatpak) builds vendor or build
  from source **[Verify]**.
- **Supply chain and releases:** pinned toolchain, `deny.toml` policy, scheduled advisory checks, Dependabot,
  SHA-pinned actions, SBOM, checksums, attestations, SemVer and changelog ([ADR-0030](../../adr/0030-supply-chain-and-release-engineering.md)).
- **FFmpeg build:** pinned version (≥ 7.0), LGPL configuration (no `--enable-gpl`, no nonfree), all decoders,
  demuxers and parsers, dav1d, hwaccels; network, protocols, encoders, muxers, devices and filters disabled;
  built in CI; dynamically linked ([ADR-0032](../../adr/0032-ffmpeg-build-and-shipping.md)).
- **Fonts/icons:** Big Shoulders Display and Instrument Sans (OFL-1.1) bundled; Phosphor icons (MIT) ([ADR-0017](../../adr/0017-fonts-and-icons.md)).
- **App identity:** app ID `io.github.adhupraba.koma` (Flatpak ID, macOS bundle ID, Windows AppUserModelID,
  keychain service, data folders), fixed now and kept even if the repository later moves to an organisation
  ([ADR-0023](../../adr/0023-release-signing-readiness.md)). Repository: `github.com/adhupraba/koma` (public,
  owner's personal account; organisation later if needed).

## 13. Quality and testing — [ADR-0008](../../adr/0008-testing-and-coverage.md)
Full strategy: [docs/testing/strategy.md](../../testing/strategy.md).
- Test-first for every behaviour; tests named after behaviours.
- Gate 1: `cargo llvm-cov` — 100% line and region coverage of testable code.
- Gate 2: `cargo mutants` — no missed mutants in changed code (proves *functional* coverage).
- Untestable code lives only in thin adapter files with no decisions, each listed in
  [coverage-exclusions.md](../../testing/coverage-exclusions.md); generated code (Slint build output, bindgen
  bindings) is excluded by path; `xtask` checks list ≡ exclusion regex.
- UI: view-models unit-tested in Rust; Slint components via the headless testing backend; `.slint` files hold no
  decision logic.
- Coverage is enforced per OS for the code compiled on that OS; exclusions are per file.
- Render: shader tests on software GPUs (lavapipe, WARP) and the Metal adapter of the macOS runner, compared with an `f64` reference ([ADR-0045](../../adr/0045-gpu-code-tested-against-a-reference.md)).
- Integration tests (real FFmpeg, sample media) don't count toward unit coverage (GPU tests do, ADR-0045); nor do the scheduled
  fuzz targets for every parser of untrusted input ([ADR-0026](../../adr/0026-security-model.md)).
- Local gate before every commit: `cargo xtask ci`, run on whichever OS the work targets — the owner
  switches between Windows 11, Ubuntu and macOS machines for local development and real-hardware tests.
- CI: the original model (owner decision 2026-12-03) used GitHub-hosted runners (Linux, Windows, macOS) to run the
  gates on every pull request and every push to `main`; pipeline, schedules and release jobs in
  [ADR-0030](../../adr/0030-supply-chain-and-release-engineering.md). Hosted runners have no usable GPU/HDR/audio
  hardware, so GPU, HDR and audio checks run locally per the hardware matrix. Changes reach `main` only through
  short-lived pull requests with the gates required (originally on all three OSes;
  [ADR-0011](../../adr/0011-trunk-based-development.md)). **Current state
  (2026-12-31):** macOS is off in pull-request CI since 2026-12-23 (owner request; release builds still run on
  macOS). Linux and Windows x86_64 and arm64 gate and package jobs exist ([ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md)):
  the committed `.github/rulesets/main-protection.json` and the live `main protection` ruleset (id 28830149,
  updated 2026-12-31) list the same 11 checks (four gate, two mutants on x86_64 only, four package, `flatpak`;
  [docs/progress.md](../../progress.md)).

## 14. Roadmap and spikes
Phases: [docs/roadmap.md](../../roadmap.md). Spikes live in a git-ignored `spikes/` folder outside the
workspace and the gates ([ADR-0022](../../adr/0022-spikes-outside-the-gated-workspace.md)); their results
become ADRs with measurements. Questions and pass criteria in full: [roadmap](../../roadmap.md#phase-0--spikes).
- **S1** zero-copy HW decode → wgpu: Linux AMD (VA-API, internal panel) and NVIDIA (HDMI), Windows
  (D3D11VA and/or D3D12VA), macOS (VideoToolbox); shared-device setup with Slint (`WGPUConfiguration::Manual`);
  the frame hand-off contract and cross-API synchronisation ([ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md)).
- **S2** Slint (Skia on wgpu): scripted 60 s scenario — virtualised 5,000-poster grid, shelf scrolling (mouse,
  Shift+wheel, trackpads), push/pop of a freshly built page, tab crossfade, menu and sheet overlays — over playing
  4K HEVC 10-bit video, with the single-layer composition, at native resolution, on the owner's
  high-refresh displays (internal panel 165 Hz; Odyssey G40B 240 Hz at 1920x1080). **Pass:** zero missed
  vsyncs at the native refresh rate. **Owner decides:** zero missed at 120 Hz but not at native rate.
  **Fail:** misses at 120 Hz. Displays below 120 Hz (the MacBook Air's refresh rate is **[Verify]**) must
  show zero missed vsyncs at their native rate. Also measured: GPU cost of real backdrop blur per element,
  frame-interval histograms per OS, UI-thread time per frame, a screen reader running, window resize during
  playback on the hybrid laptop, reduced motion, cursor hiding, and a window-chrome check (snap layouts, macOS
  button position, GNOME Wayland look, Linux button order). Plus a side-by-side visual check of text and
  anti-aliasing against the design mock-up stills and the private reference captures.
- **S3** (phase 2) HDR output correctness on the composition chosen by S7 or S8: HDR10 to the Odyssey G40B on
  Linux and on Windows (connecting it to the Windows PC is **[Verify]** with the owner); EDR on the MacBook Air;
  PQ/HLG signalling and metadata; SDR UI at the OS's reference white. Tone mapping to SDR is phase 1 work, checked
  by GPU reference tests (ADR-0045) and on the owner's displays.
- **S4** audio: multichannel PCM on all OSes; IEC 61937 packer spec tests (Linux part run 2026-12-06 to 2026-12-07,
  results in [ADR-0037](../../adr/0037-linux-audio-output-and-iec61937-packer.md#spike-results)).
- **S5** frosted glass over video: superseded by S2 (real blur cost, also over playing video).
- **S6** SMB client: throughput, seek latency, reconnect, SMB3 signing and encryption against Windows and Samba
  servers, before phase 1 step 10.
- **S7** (phase 2 candidate) HDR video layer under a transparent Slint layer, with fake glass, on each OS (Linux
  part run 2026-12-01 to 2026-12-02 in SDR and HDR mode; results in [ADR-0025](../../adr/0025-video-and-ui-composition.md)).
- **S8** (phase 2 candidate) one HDR swap chain owned by Koma, with Slint's interface rendered off-screen and
  composited into it ([ADR-0025](../../adr/0025-video-and-ui-composition.md)).

## 15. Risks
| Risk | Mitigation |
|---|---|
| wgpu external-texture interop / shared device with Slint (S1) | Spike first; fallback: GPU-to-GPU copy (never a CPU round trip) |
| Slint (`koma-ui`) can't hold the zero-miss bar or lacks needed effects | A new ADR chooses: a measured bar, another renderer or toolkit, or the custom wgpu UI (§4.2 B) ([ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md#decision)) |
| One layer in phase 1: video cadence depends on the UI thread (every video frame repaints the UI) | UI-thread budget enforced by the performance gate; nothing blocks the UI thread; the step 11 rerun of the S2 scenario on `koma-ui` measures it with video playing |
| HDR output (phase 2) needs a new composition (S7 or S8) | ADR-0025's rules keep the change inside `koma-render`, `koma-platform` and `koma-app` |
| Real backdrop-blur cost at high refresh (S2) | Lower blur radius, or opaque `glass-strong` |
| Hybrid GPUs (decode on one GPU, display on another) | GPU-follows-display rule (§6.2); copy fallback |
| Passthrough unverifiable without hardware | Spec tests + "experimental" label + community testers |
| Third-party API terms/quotas change | Provider traits, user-overridable keys, caching |
| Protocol crates immature (SMB/NFS/MEGA/Chinese clouds) | SMB: spike S6 before phase 1 step 10; others evaluated per source; ADR; order by maturity |
| Vulnerabilities in bundled C/C++ libraries | Minimal FFmpeg build, input limits, fuzzing, 14-day patch deadline ([ADR-0026](../../adr/0026-security-model.md)) |
| Casting (AirPlay/Google Cast) feasibility/terms from desktop | Phase 4; research before committing |
| Skia prebuilt-binary downloads break offline packaging | Vendor/build from source for Flatpak |
| Scope (premium-player parity is years of work) | Phased roadmap; each phase shippable |

## 16. Left to the builder
Exact crate versions; module layout inside each crate; SQL schema details; shader implementation details;
keyboard shortcut map (covering every action, documented); designs for any new screen, added to the UI spec
and mock-up first; protocol crate choices (ADR each); responsive breakpoints.

## 17. Corrections and review log
- `alass-core` (suggested early in the conversation) is **GPL-3.0** → removed.
- Earlier summaries to the owner said Edit Home Screen has a "Reset to Default" button and that a "Top
  Rated" row exists; both are **unconfirmed** at the analysed resolution.
- Motion numbers told to the owner were rounded: artwork crossfade "≈ 120 ms" → measured ≤ 100 ms; "back
  slightly faster" → unmeasured (only the start was captured); sheets "≈ 300 ms" → 150–300 ms measured
  range. Opening "Add Share" was listed among animated dialogs but was not observed in the recording.
- The reference window (1470 x 956 pt) is the MacBook Air 13-inch default scaled resolution, not 15-inch.
- The Odyssey G40B's native mode is 1920x1080 (EDID timings at 60/120/239.76 Hz); "3840x2160@240" was a
  scaled logical mode reported by XWayland.
- The owner was told "all 12 source types"; the scope now covers those 12, Direct URL, Downloads, media
  servers, UPnP/DLNA, five further cloud services and SFTP.
- Crate list vs. the first proposal: `koma-sync` is deferred (Trakt later; no speculative crates);
  `koma-ffmpeg` was added to isolate FFmpeg `unsafe`.
- Review fixes (round 1): real media file names removed from docs; runtime model aligned with Slint owning
  the surface; S2 criteria; licensing policy (Slint licence exception, libass dependencies, notices);
  platform tiers; window chrome; spikes; media servers; ADR statuses set to Proposed.
- Verification fixes (round 2): S2 pass/fail bands; macOS tier tied to the owner's MacBook; Rate moved to
  phase 2 and now-playing pinned to phase 1; series folder shape added to sample media and parser cases;
  full licence-notice list; Cargo `exclude = ["spikes"]`; library-specific values in the UI spec and mockups
  replaced with placeholders/synthetic values.
- Round 3 (owner feedback): public docs no longer name other commercial products or contain local paths
  (moved to git-ignored `docs/private/`); reference analysis replaced by the Koma [UI spec](../../design/ui-spec.md);
  development on all three OSes locally with GitHub-hosted CI; MDBList facts verified from its OpenAPI spec;
  commit-message rules added to AGENTS.md.

- Round 4 (owner, 2026-12-01): the owner locked the **Marquee** visual design ([ADR-0024](../../adr/0024-marquee-visual-design.md)).
  The UI spec and theme tokens were rewritten for it, the interactive mock-up became the visual reference, the
  sidebar became top-bar tabs, fonts changed from Inter to Big Shoulders Display and Instrument Sans, and the
  explorations and earlier mock-ups were removed. Slint 1.19.1 turned out to have `backdrop-blur` (described then as Skia-only; corrected in round 5).

- Round 5 (2026-12-01): an enterprise documentation review and a Slint 1.19.1 capability review. The owner kept
  Rust and Slint and chose two layers for HDR video with fake glass over video
  ([ADR-0025](../../adr/0025-video-and-ui-composition.md)). Corrected: Slint cannot draw an underlay on wgpu or
  present HDR (8-bit surface, RGBA8-only texture import); `spring()` easing and built-in fling exist; backdrop
  blur is not Skia-only; reduced motion is read on Windows only and turns every animation off (Koma follows that,
  **[Call]**); menus, sheets, tooltips and toasts become Koma-drawn overlays; library grids are a `ListView` of rows;
  window chrome needs native code in `koma-platform`. Closed: FTS5 in the bundled SQLite, FFmpeg D3D12VA (since
  7.0), Slint accepting an external wgpu device, variable-font weights. Added ADR-0025 to ADR-0032 (composition,
  security, data lifecycle, diagnostics, network and credentials, supply chain and releases, concurrency, FFmpeg
  build), §6.4, governance files, platform, performance, accessibility, i18n and privacy documents, the
  [Verify register](../../verify-register.md), and spikes S6 and S7; S5 folded into S2 and S7. The OpenSubtitles
  client moved to `koma-metadata`; server columns now arrive by migration in phase 2.

- Round 6 (2026-12-02 to 2026-12-03): spike S7's Linux part ran with the monitor in SDR and in HDR mode (results
  in [ADR-0025](../../adr/0025-video-and-ui-composition.md)). The owner deferred HDR output to phase 2: phase 1
  draws the video inside the Slint scene (SDR output, real blur over video); two layers (S7) or a Koma-owned swap
  chain (new spike S8) are chosen in phase 2, followed by S3.

## 18. Resolved owner decisions
1. **Hosting:** the owner's personal GitHub account for now; an organisation later when needed. App ID fixed
   regardless (§12).
2. **Commit identity:** the owner's git identity (name and e-mail) stays in commit metadata; e-mail addresses
   are never written in commit messages.
3. **Signing:** Apple and Windows signing happen at release time with minimal friction (ADR-0023).
4. **API keys (confirmed by the owner):** hybrid model (ADR-0009) — project keys in release
   builds for TMDB, Fanart.tv and OpenSubtitles; users connect their own MDBList account; users may override
   every key.
5. **Release-time owner tasks (not blocking):** register the TMDB, Fanart.tv, OpenSubtitles and MDBList
   developer accounts when those integrations are built; enrol for signing before the first public release.
6. **Framework and HDR (second session, 2026-12-01):** keep Rust and Slint; HDR video through two layers (Koma's
   video layer under a transparent Slint window); fake glass over video
   ([ADR-0025](../../adr/0025-video-and-ui-composition.md), spike S7). Replaced for phase 1 by decision 7.
7. **HDR output deferred (2026-12-03):** phase 1 ships the single-layer composition (SDR output, HDR content
   tone-mapped, real blur over video); HDR output and its composition are decided by spike (S7 or S8) in phase 2,
   then S3. Glass over video may then differ between SDR and HDR; revisited in phase 2
   ([ADR-0025](../../adr/0025-video-and-ui-composition.md)).
8. **Design approved (2026-12-03):** this document (revision 3) and ADRs 0001–0032 are approved; the spike-gated
   ADR-0003, ADR-0005 and ADR-0025 are accepted when spikes S1 and S2 pass.
9. **Merge model (2026-12-03):** short-lived pull requests with `cargo xtask ci` required on Linux, Windows and macOS,
   two rulesets on `main` and CODEOWNERS review for sensitive paths (disabled since 2026-12-06, ADR-0036); still trunk-based
   ([ADR-0011](../../adr/0011-trunk-based-development.md)). *Historical owner decision; current state (2026-12-31):*
   macOS is off in pull-request CI since 2026-12-23 and arm64 Linux/Windows gates and packages were added on
   2026-12-31; the committed and live rulesets (updated 2026-12-31, id 28830149) list the same 11 checks
   ([ADR-0077](../../adr/0077-linux-and-windows-arm64-support.md), [docs/progress.md](../../progress.md)).
10. **Slint licence (2026-12-03):** official binaries keep Slint's Royalty-free 2.0 terms; Koma is described as
    open-source (MIT) code with the binary terms stated ([ADR-0010](../../adr/0010-licensing-policy.md#binaries-under-slints-royalty-free-licence)).
11. **Start of implementation (2026-12-03):** spikes S2 and S1 first, on Linux, as one throwaway program; phase 1 step 1
    (workspace, gates, CI) is built alongside while the Windows and macOS parts of the spikes wait for the owner's
    machines ([roadmap](../../roadmap.md)).
12. **Owner decisions of 2026-12-06:** The owner time-boxed the S2 fixes and directed that
    development start afterwards; the owner delegated the open decisions to Claude: the S2 outcome (ADR-0003, and ADR-0025 for
    phase 1), ADR-0033, plan 1b and ADR-0034, the withdrawn 120 Hz run, the glass-over-video check, the Windows signing
    provider and the app icon. This replaces decision 8 for
    ADR-0003 and ADR-0025: they are accepted although spike S2's gate was not met on Linux, with the zero-miss bar
    moved to a phase 1 exit criterion ([ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md#decision)). ADR-0005 still
    waits for spike S1.
13. **Spikes deferred (2026-12-09):** with no access to the Windows PC or the MacBook Air for now, the owner deferred
    the Windows and macOS parts of spikes S1 and S4 and directed that development continue; phase 1 goes on from step 3
    on Linux ([roadmap](../../roadmap.md#phase-0--spikes)).
14. **Library and focus answers (2026-12-24):** → on the last item of a row and ← on the first stop there ([UI spec §6](../../design/ui-spec.md#6-input)); a film or show with a clear file name appears in Films or Shows at once, only unclear names go
    to Other videos (§8.2); when Koma is not sure it does not guess and lists the titles that need review (§8.3); "Add to Watching"
    is dropped; at the first start one short notice says that titles are looked up online, names the services and shows how to turn
    them off (built in phase 1 step 9, [UI spec §3](../../design/ui-spec.md#3-sheets)); the scanner may be tried on the owner's own
    folder, read-only, and no file name from it enters the repository. [ADR-0062](../../adr/0062-item-keys-and-file-identity.md) is accepted.
    How the review list, the notice and the offline-mode switch look is Claude's **[Call]**, listed for the owner in [progress](../../progress.md#waiting-on-the-owner).

## 19. Pending owner decisions
Raised 2026-12-01; each is written as a proposal with a recommendation and changes nothing until the owner decides.
None is needed before phase 1 step 9. The notice about online metadata was settled on 2026-12-24 (§18). On 2026-12-28 the owner delegated the open questions of step 11 to Claude, who
keeps 960 px and accepts the offline-mode proposal as drawn ([step 11 design §9](2026-12-28-step11-app-integration-design.md#9-decisions)). The owner can still decide otherwise.
1. Whether to lower the 960 px minimum window width for Windows 11 snap zones
   ([ADR-0020](../../adr/0020-window-chrome-and-resizing.md); recommended: keep 960 px, the layouts are designed for it).
2. Design additions for the offline-mode setting and "Export diagnostics…" (UI spec and mock-up first). The notice needed the offline-mode
   switch, so both show Claude's proposal for it **[Call]**. "Export diagnostics…" is not drawn yet; it comes with the pull request that builds it.
