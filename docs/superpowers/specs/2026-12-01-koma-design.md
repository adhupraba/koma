# Koma — design

- **Status:** Draft for owner approval (revision 2 — review findings applied, see §17)
- **Date:** 2026-12-01
- **Owner requirements:** [docs/requirements/owner-requirements.md](../../requirements/owner-requirements.md) (authoritative for *what*)
- **UI spec:** [docs/design/ui-spec.md](../../design/ui-spec.md) (authoritative for layout, components and motion)
- **Decisions:** [docs/adr/](../../adr/README.md) (all *Proposed* until the owner approves this design)
- **Reviews:** builder check and independent review, 2026-12-01

Legend: **[Owner]** = owner decision. **[Call]** = Claude's call (revisable by the owner). **[Verify]** =
assumption to confirm in a spike or before first use. **[Ext]** = fact from an external source checked on
2026-12-01, to re-verify at implementation time.

---

## 1. Intent

Koma is an open-source (MIT) desktop video player for Windows, macOS and Linux with the look, feel
and feature set of the best premium media players — including features usually sold as paid upgrades —
with its own colour scheme and identity. The look and feel is defined in the [UI spec](../../design/ui-spec.md).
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
    (Wayland and X11, Vulkan).
  - Best effort (built in CI, not tested on hardware): macOS 14–15 (support status **[Verify]**), Windows 10
    22H2 (out of Microsoft support), Windows arm64, Linux arm64.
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
| **A. Slint, Skia renderer drawing into wgpu** | Declarative `.slint`; states, transitions, animations; Skia anti-aliasing and text; imports wgpu textures; wgpu underlays/overlays; headless test backend with mocked time. Unstable wgpu feature flags; 120+ fps unproven. | **Chosen**, gated by spike S2 ([ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md)) |
| B. Fully custom (wgpu + Vello or own renderer + taffy + cosmic-text) | Total control; estimated +6 months; widgets, text input and accessibility built ourselves. | Fallback if S2 fails |
| C. GPUI | Very fast, but its own renderer (not wgpu), API churn, hard video integration. | Rejected |
| D. Iced / egui / Dioxus | Weaker animation story (Iced), immediate-mode look (egui), webview by default (Dioxus). | Rejected |

Facts checked in Slint docs on 2026-12-01 **[Ext]**: latest seen 1.19.1 on docs.rs; Skia renderers that
render into wgpu textures exist behind `unstable-wgpu-29`/`unstable-wgpu-30` features (tilde version pin
recommended); `slint::Image::try_from(wgpu::Texture)` imports external textures;
`Window::set_rendering_notifier` allows wgpu underlays/overlays; a `WGPUConfiguration` type exists for
configuring the wgpu setup (whether it accepts an application-created device with extra extensions is
**[Verify]** in S1/S2); FemtoVG's text/path quality is described as "sometimes sub-optimal", Skia as high
quality with a large footprint; easing includes cubic-bezier, elastic and bounce; states with in/out
transitions; no spring physics and no backdrop-blur primitive were found; the testing backend runs
headless with mocked time (`mock_elapsed_time`) and element queries (`ElementHandle`). License: GPL-3.0
/ Royalty-free 2.0 / commercial; Koma uses **Royalty-free 2.0**, which requires an `AboutSlint` screen
reachable from a top-level menu (or a Slint badge on the download page) and excludes embedded use.

### 4.3 Library database
SQLite via `rusqlite` (bundled; WAL; FTS5 **[Verify]** enabled in the bundled build) — relational queries
for shelves, filters and sorting, plus full-text search. Pure-Rust alternatives (redb + tantivy) would
need our own query layer. **Chosen: SQLite** ([ADR-0006](../../adr/0006-sqlite-library-database.md)).

## 5. Product scope

Screens and behaviours are specified in the [UI spec](../../design/ui-spec.md). The feature list is
benchmarked against leading commercial players (private notes, 2026-12-01) **[Ext]**; each feature is
re-verified before it is built. Phases: [roadmap](../../roadmap.md).

| Area | Features | Phase |
|---|---|---|
| Shell | Sidebar (search, Home, Library, Files, ⋮ menu incl. Settings and About), top bar (back, title, segmented control, toolbar), navigation stack with push/pop motion, window chrome (§10.6), launch splash | 1 |
| Home | Continue watching, Favourites tiles, Recently Added, Genres, Unwatched, other rows; hover play; context menus | 1 |
| Home config | Edit Home Screen (toggle/reorder/add/remove rows) | 2 |
| Library | Films, TV Shows, Other; grid/list; All/Synced; sort/filter; genres; favourites; watch state; "Add to Watching"; Library page (stats, per-source include, Show Library, Scan for Changes, Refresh Metadata) | 1 |
| Library extras | Collections, playlists, rating, shuffle (collections/playlists), share | 2 |
| Parental controls | Rating and folder restrictions with PIN; filter applied to every library query | 3 |
| Detail | Backdrop, clear logo, Play/Resume with progress, five action buttons, meta line, overview with "More", ratings row, season picker, episodes, cast & crew, related row, technical footer, "⋯" menu (Loop, Mark as Watched, Add to Watching, Playlists, Collections, Rate, Edit Metadata, Share, Show in file manager) | 1 (Playlists, Collections, Rate, Share: 2) |
| Trailers | In-app trailer playback (source **[Verify]**) | 3 |
| Fix match | "Search metadata" sheet: language, "use embedded metadata", candidates | 1 |
| Search | Sidebar search, grouped results, Library/Synced | 1 |
| Files | Shares grid, folder browsing (folders + posters), Add Files → Add Share sheet | 1 |
| File shares | Local folder; SMB | 1 |
| | NFS, FTP/FTPS, SFTP **[Call: Koma addition]**, WebDAV, direct URL | 2 |
| Cloud | Google Drive, Dropbox, OneDrive, Box, pCloud, Yandex.Disk | 3 |
| | MEGA; Aliyun Drive, 123 Drive, 115 Drive, Baidu NetDisk, GuangYaPan (API access **[Verify]**) | 4 |
| Media servers | Plex, Emby, Jellyfin: browse, play, two-way watch-state/rating sync (§9.1); UPnP/DLNA browsing | 2 |
| Offline | Downloads ("Synced") of remote items | 3 |
| Player | Close, control bar, scrub with thumbnails, skip, prev/next, volume, gear menu (subtitles, audio, speed, volume boost), settings sheet (zoom, aspect presets, vertical shift, chapters, speed, delay, tracks), HUD (Off/Compact/Full), full screen, Loop, **Up Next** (Koma-original design) | 1 |
| | Picture-in-picture | 2 |
| | Skip intro/credits (IntroDB.app / TheIntroDB.org data **[Verify]**) | 3 |
| Casting | AirPlay and Google Cast sending from desktop (protocol feasibility and terms **[Verify]**) | 4 |
| Video quality | HW decode on all OSes, SDR, HDR10/HLG tone mapping | 1 |
| | Dolby Vision (P5/P8 first, then P7), HDR10+, HDR output, display refresh switching / VRR | 2 |
| | Advanced Upscaling (scaler choice + FSR 1), Ambient Mode | 3 |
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
- Screens without a reference (app Settings pages, "Get More…" subtitle results, list view, Up Next, full
  HUD) are *Koma-original* designs in the same visual language (UI spec).

## 6. Architecture

### 6.1 Crates (Cargo workspace)

```
crates/
  koma-app        bin: composition root (wires adapters), startup, GPU/device setup, single instance
  koma-ui         Slint UI: .slint files, theme tokens, view-models, navigation, focus/input, motion
  koma-core       domain types, commands/events, use-cases, traits ("ports") — no IO
  koma-db         SQLite (rusqlite), migrations, repositories, FTS5 search, settings storage
  koma-library    scanner, change detection, filename parser, matcher, job queue
  koma-metadata   providers: TMDB, Fanart.tv, MDBList, NFO; merge rules
  koma-artwork    fetch, decode, resize buckets, BlurHash, disk + GPU caches, colour extraction
  koma-net        HTTP client, rate limiting, retry/backoff, response cache, User-Agent
  koma-sources    virtual file system + protocol clients; RandomAccess byte streams
  koma-player     playback engine: state machine, clock, demux/decode threads, Playables, frame scheduler
  koma-ffmpeg     the only FFmpeg binding: thin safe wrapper over raw sys bindings (isolates unsafe)
  koma-render     wgpu video pipeline, shaders, HW-frame interop, subtitle compositing, effects
  koma-audio      output, resampling, downmix, volume boost, delay, IEC 61937 passthrough
  koma-subs       subtitle parsers, text renderer, libass bridge, sidecar matching, OpenSubtitles client
  koma-platform   OS integration: keychain, media keys/now playing, sleep inhibit, display modes, reveal
xtask/            dev automation: ci gate, token lint, coverage-exclusion check, docs checks
```
Planned, created only when their phase starts (no speculative crates): `koma-servers` (Plex/Emby/
Jellyfin/UPnP, phase 2), `koma-cast` (phase 4), `koma-sync` (Trakt, later).

Dependency rules:
- `koma-core` defines domain types and traits; it has no IO and depends on no other Koma crate.
- Adapter crates (db, library, metadata, artwork, net, sources, player, subs, audio, render, platform)
  depend on `koma-core` and on lower-level helpers only where stated: `koma-player` → `koma-ffmpeg`,
  `koma-render`, `koma-audio`, `koma-subs`; `koma-metadata`/`koma-artwork`/`koma-subs` → `koma-net`.
  `koma-library` talks to the DB, metadata and sources **through core traits** wired by `koma-app`.
- `koma-ui` depends on `koma-core` and `koma-render` (the video layer it embeds in the Slint scene).
- `koma-app` depends on everything and is the only place concrete adapters are constructed.
- `unsafe`: allowed only in `koma-ffmpeg`, `koma-render` (interop module), `koma-audio` (passthrough module),
  `koma-subs` (libass module), `koma-platform` and `koma-app`'s GPU-setup module if Slint's API requires it.
  Those crates use `#![deny(unsafe_code)]` plus a justified `#[allow(unsafe_code)]` on the specific module;
  every other crate uses `#![forbid(unsafe_code)]`.
- **No speculative layers:** a trait exists only with ≥2 implementations now or planned (a test fake
  needed for unit tests counts).

### 6.2 Runtime and GPU model
- **Tokio** multi-thread runtime for IO (network, DB via `spawn_blocking`, scanning).
- **Playback threads:** demux, video decode, audio decode, and the real-time audio output callback
  (lock-free SPSC ring).
- **UI thread:** the Slint event loop. It owns the window surface and presents frames. It never blocks.
- **One wgpu device shared by Slint and the video pipeline.** `koma-app` creates the wgpu instance,
  adapter and device with the extensions needed for hardware-frame import (Vulkan external memory /
  DMA-BUF, D3D12 shared handles, Metal IOSurface) and hands them to Slint (**[Verify]** S1/S2; if Slint
  cannot accept an external device, use the device Slint creates and request the features through its
  configuration, or fall back per §15).
- **Frame scheduling inside Slint's render callback.** There is no separate presenter thread. During
  playback Koma requests a redraw every vsync; in the rendering notifier's before-rendering phase the
  **frame scheduler** (pure, unit-tested logic in `koma-player`) chooses the decoded frame for the upcoming
  display time from the master clock, and `koma-render` draws it (plus subtitles and effects) as the
  underlay. Slint then draws the UI on top and presents.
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
`home_rows` (Edit Home Screen), `parental_rules`, `settings`, `jobs`, FTS5 index.

## 7. Playback engine

### 7.1 Pipeline
```
Source RandomAccess ─► Demux thread (libavformat via custom AVIOContext)
   ├─► video packet queue (bounded by bytes + duration)
   │      └─► Video decode thread (HW first, SW fallback) ─► GPU frame queue (3–8 frames)
   ├─► audio packet queue ─► Audio decode ─► resample/downmix/boost/delay ─► SPSC ring ─► output callback
   └─► subtitle packet queue ─► Subtitle decode ─► timed cue store
UI thread, every vsync: frame scheduler picks frame by master clock ─► koma-render draws video + subs
   as underlay ─► Slint draws UI ─► present
```
- **State machine:** Idle → Opening → Buffering ⇄ Playing ⇄ Paused → Seeking → Ended | Error. Explicit,
  pure, unit-tested transition function.
- **Clock:** audio clock is master; video follows (drop/repeat); system clock when there is no audio.
- **Seeking:** fast (keyframe) while scrubbing; accurate (decode-and-discard) on release.
- **Display-rate policy** (content fps ≠ refresh): (1) switch the display mode to a matching rate where the
  OS allows (Windows, macOS; Linux best effort); (2) else use variable refresh rate where available;
  (3) else present with an exact, evenly distributed cadence (at 240 Hz, 23.976 fps maps to ~10 refreshes
  per frame). Optional frame blending ("smooth motion") may come later; the GPU frame queue always holds
  ≥ 2 future frames so blending can be added without re-architecture. **[Call]**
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
| Windows | D3D11VA → shared handle → D3D12 texture; or FFmpeg's D3D12 decoder directly (**[Verify]** availability and maturity in the pinned FFmpeg) | D3D12 texture import |
| macOS | VideoToolbox | CVPixelBuffer → IOSurface → Metal texture |
| Linux, AMD/Intel | VA-API | DMA-BUF → Vulkan external-memory import |
| Linux, NVIDIA | NVDEC/CUDA or Vulkan Video **[Verify]** | Vulkan import |

Imports go through `wgpu-hal` raw-texture APIs. Software decoding uploads into pooled textures.
**Highest technical risk → spike S1 first**, on both of the owner's Linux GPUs.

### 7.4 Render pipeline (wgpu shaders)
NV12/P010 (or planar SW) → YUV→RGB (BT.601/709/2020, limited/full) → linearise (BT.1886/sRGB, PQ, HLG) →
**Dolby Vision** reshaping (RPU parsed by the Rust `dolby_vision` crate, MIT — it only parses/writes metadata;
reshaping and tone mapping are Koma shaders) → **HDR10+** dynamic metadata → tone map (BT.2390-style,
dynamic peak from a compute histogram) → gamut map (BT.2020→BT.709) → scale (bilinear / bicubic /
EWA-Lanczos / FSR 1 EASU+RCAS per "Advanced Upscaling") → ambient-mode glow (optional) → dither →
subtitles → underlay output.
- **HDR output** when the display is HDR (Windows scRGB/HDR10, macOS EDR, Wayland colour management):
  the swapchain format is chosen by Slint, and the SDR UI must be composited into the HDR surface at the
  correct reference white. Both are **[Verify]** in S3; fallback: a separate native video surface (Wayland
  subsurface, CAMetalLayer sublayer, DirectComposition visual) under the UI.
- **Frosted glass:** Koma's blur pass works on the video layer, so the player bar, Close pill and HUD get
  real blur over video. Menus and sheets drawn over the UI use an opaque/translucent `material-sheet`
  fallback (Slint has no backdrop blur). S5 validates this.
- **Trademarks:** Dolby Vision, Dolby Atmos, DTS etc. are named factually in UI and HUD; no logos without a
  licence. **[Call]**

### 7.5 Audio — [ADR-0014](../../adr/0014-audio-output-and-passthrough.md)
Decode everything to float PCM via FFmpeg; resample (`rubato`), channel map/downmix, volume boost (+50…
+300% with a limiter), delay; output via `cpal` (WASAPI / CoreAudio / ALSA, PulseAudio, PipeWire).
**Passthrough** (AC-3, E-AC-3, TrueHD/Atmos, DTS, DTS-HD): IEC 61937 packing in Rust (unit-tested against
the spec) + per-OS bitstream output; **experimental** until a tester with a receiver verifies it.

### 7.6 Subtitles — [ADR-0015](../../adr/0015-subtitle-stack.md)
- Parsers (Rust, own): SRT, WebVTT, SSA/ASS, TTML, MicroDVD **[Call]**. Bitmap formats (PGS, VobSub, DVB)
  decoded via FFmpeg into textures.
- Rendering: text via `cosmic-text`/`swash` into a glyph atlas; full ASS fidelity via **libass** (ISC) FFI.
  libass pulls in FriBidi (LGPL-2.1 → dynamic linking), FreeType (choose the FreeType License; credit
  required), HarfBuzz and, on Linux, fontconfig **[Verify]** licences at integration. Embedded MKV font
  attachments are loaded.
- Sidecar matching (patterns seen in the owner's files, see [sample media](../../testing/sample-media.md)):
  `<video>.srt`, `<video>.<lang>.srt`, `Subs/<Language>.<lang>.srt`, `Subs/<Language>.srt`,
  `Subs/Forced.<lang>.srt`, `Subs/SDH.<lang>.HI.srt`, `Subs/<lang>.srt` → language, forced and SDH/HI flags.
- Online: OpenSubtitles REST API (moviehash + title search), two-step download; "Get More…" UI.
- Auto-sync: **not** `alass` (GPL-3.0). Own implementation later or omitted. Manual delay always available.

## 8. Library and metadata

### 8.1 Pipeline
Enumerate source → detect changes (local: `notify`; remote: periodic diff of path/size/mtime) →
**parse filename** → probe (container, streams, duration, HDR/DV, chapters) → **match** → enrich
(metadata, artwork, ratings) → index. Persistent priority job queue: items on screen first; resumable.

### 8.2 Filename parser
Own Rust parser with table-driven tests over realistic names. Patterns to handle (synthetic examples
shaped like the owner's files and the reference): `Movie.Title.2026.1080p.BluRay.x264.AAC5.1-[GROUP].mp4`,
`Another.Title.2026.1080p.WEBRip.x265.10bit.AAC-[GROUP - GROUP2].mp4`,
`Film Title (1981) [REPACK] [1080p] [BluRay] [GROUP]`, `S01E01-Episode Title [1A2B3C4D].mkv`,
`Some Film (1994) [1080p]`, series folders such as `<Series> 1080p Dual Audio BDRip x265-GROUP/<Series> S01 1080p
Dual Audio BDRip 10 bits DD x265-GROUP/S01E01-<Title> [CRC32].mkv` (and `S02E02-<Title>, <Title> 2 [CRC32].mkv`).
Extract title, year, season/episode (SxxEyy, 1x01, absolute), resolution,
source, codec, bit depth, audio, edition, part number, release group, CRC tags; folder names as hints.

### 8.3 Matching
NFO first (if present) → TMDB search with title + year → score → auto-accept above a threshold, otherwise
mark "needs review" (visible in UI) → user override via the "Search metadata" sheet (language selectable,
"use embedded metadata" option). Multiple files of the same title become **versions** of one item.

### 8.4 Artwork
Sources: TMDB posters/backdrops/logos/stills/profiles, Fanart.tv clear logos/clearart, and local files
only with recognised names (`poster.*`, `folder.*`, `fanart.*`, `<video>-poster.*`, …) — **never arbitrary
images**. Pipeline: fetch → decode off-thread → resize to size buckets (shelf, grid, hero, backdrop) →
disk cache → GPU texture LRU with a byte budget → BlurHash placeholder → crossfade. Precomputed blurred
backdrops and dominant colours (sidebar tint, genre washes).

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
    fn len(&self) -> Option<u64>;
}
```
FFmpeg reads through a custom `AVIOContext` over `RandomAccess` with read-ahead, range requests and retry;
FFmpeg never touches the network. Credentials and OAuth tokens live in the OS keychain (`keyring`).
Protocol crate choices (SMB2/3, NFS, FTP, SFTP, WebDAV, cloud REST/OAuth, MEGA) are made when each source
is built and recorded in an ADR; pure-Rust and MIT-compatible preferred. **[Verify]**

### 9.1 Media servers — [ADR-0021](../../adr/0021-media-server-libraries.md)
Plex, Emby and Jellyfin are **library providers**, not file systems: they supply items with their own
metadata, artwork, watch state and playable URLs. Koma imports them as `media_items` with
`origin = server` (no TMDB matching unless the server lacks metadata), plays them through an HTTP
`RandomAccess` (direct play first), and runs a two-way sync job for progress/watched/rating. UPnP/DLNA is
browse-and-play (file-system-like). The core traits and the `origin`/sync columns exist from phase 1 so
phase 2 adds only the `koma-servers` crate.

## 10. UI architecture

### 10.1 Structure
- Slint `.slint` files for components and screens; Rust **view-models** expose plain data to Slint and are
  unit-tested without Slint.
- **Navigation stack** per sidebar section with push/pop motion (§10.4); modal sheets on an overlay layer;
  popup menus.
- **Virtualised** shelves and grids (only visible items + overscan instantiated).
- Video layer: drawn as the Slint render underlay by `koma-render` (§6.2).

### 10.2 Theme store — [ADR-0007](../../adr/0007-centralised-theme-tokens.md)
Single source of truth: Slint globals under `crates/koma-ui/ui/theme/` — `Palette`, `Type`, `Space`, `Size`,
`Radius`, `Elevation`, `Motion`, `Icons`. Components reference tokens only; `cargo xtask lint-tokens` fails on
colour literals, raw lengths (except 0) or raw durations outside `ui/theme/`. Swapping the colour scheme =
editing `palette.slint`. Catalogue and default palette: [theme-tokens.md](../../design/theme-tokens.md);
mockups in `docs/design/mockups/`.

### 10.3 Input and focus — [ADR-0013](../../adr/0013-input-model-and-focus.md)
One **focus engine** in Rust: every interactive component registers a focus node; **spatial navigation**
(arrow keys, D-pad, gamepad via `gilrs`, remotes that emit arrow/media keys) picks the nearest node in the
pressed direction; focus ring = accent outline (as in the reference). Mouse hover, touch and trackpad
gestures map to the same commands. OS media keys/now-playing via `souvlaki` **[Verify]**. Keyboard
shortcuts documented in the UI spec.

### 10.4 Motion — [ADR-0016](../../adr/0016-motion-system.md)
Motion tokens seeded from reference timings ([UI spec §4](../../design/ui-spec.md#4-motion-measured-at-20-fps-sampling--50-ms)):
navigate forward ≈ 200–250 ms ease-out (outgoing page shifts left and dims), artwork settles ≈ 200 ms
later; navigate back uses the same token (only its start was captured); player open ≈ 450 ms; sheets
150–300 ms (Search metadata ≈ 150–200 ms, Edit Home Screen ≈ 300 ms) fade + scale from ~0.9; menus
≈ 100 ms; artwork crossfade ≤ 100 ms. Slint easing (cubic-bezier) implements these; interruptible,
velocity-based motion (fling, drag) is driven from Rust.

### 10.5 Performance budgets
- UI: zero missed vsyncs at each display's native refresh rate in the S2 scenario (§14); 120 fps is the floor
  on high-refresh displays.
- No artwork decode, DB query or network call on the UI thread.
- Playback: zero dropped or repeated frames beyond the cadence the display-rate policy (§7.1) dictates,
  in a 10-minute 4K HEVC 10-bit test on each tier-1 platform.

### 10.6 Window chrome and resizing — [ADR-0020](../../adr/0020-window-chrome-and-resizing.md)
- The UI spec calls for a unified title bar: the sidebar runs to the top of the window. Koma: on macOS a transparent
  title bar with the window buttons over the sidebar; on Windows and Linux a frameless window with
  Koma-drawn caption buttons and drag regions (sidebar top, top bar) — both **[Verify]** with Slint's
  winit backend; fall back to native decorations if a platform cannot support it well.
- Minimum window size 960 x 600 **[Call]**; the sidebar stays 250 pt; grids compute column count from the
  available width with `gap-grid`; shelves scroll horizontally; the detail page reflows the right column
  under the left column below a breakpoint (designed in the UI phase).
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
  outside tests except documented invariants (enforced with clippy lints, see AGENTS.md).
- **Logging:** `tracing`; rotating local log files; no telemetry.
- **Settings:** SQLite `settings` table; typed accessors in `koma-db`.
- **i18n:** Fluent (`.ftl`), English first; all user-visible strings via keys.
- **Accessibility:** Slint accessibility properties on every interactive element (also used by tests).
- **Licence notices:** a generated third-party notices file (e.g. `cargo-about` **[Verify]**) plus the texts
  for C/C++ components (FFmpeg LGPL, dav1d BSD, libass ISC, FriBidi LGPL, FreeType FTL, HarfBuzz, fontconfig,
  SQLite public domain, Skia BSD, Inter OFL, Phosphor MIT) shown in **Settings → About → Licenses**. Every release publishes the exact FFmpeg source and
  configure flags (LGPL compliance).
- **Packaging/updates:** installable builds from CI for all tier-1 OSes from phase 1, unsigned until release
  time but signing-ready (hardened runtime, ad-hoc signing verified in CI, secret-gated signing steps —
  [ADR-0023](../../adr/0023-release-signing-readiness.md), [runbook](../../release/signing.md)); `cargo-packager` (MSI/NSIS, .app/.dmg, AppImage, later .deb), Flatpak
  manifest; self-update via Velopack **[Verify]** in phase 3. Skia is fetched as prebuilt binaries by its
  build script, which breaks offline (Flatpak) builds — vendor or build from source there **[Verify]**.
- **FFmpeg build:** pinned version, LGPL configuration (no `--enable-gpl`, no nonfree), all decoders/
  demuxers/parsers, dav1d, hwaccels; built in CI; dynamically linked.
- **Fonts/icons:** Inter (OFL-1.1) bundled; Phosphor icons (MIT).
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
- UI: view-models unit-tested in Rust; Slint components via the headless testing backend.
- Render: golden-image shader tests on software GPUs (lavapipe/WARP) **[Verify]** in CI.
- Integration tests (real FFmpeg, sample media, GPU) don't count toward unit coverage.
- Local gate before every commit: `cargo xtask ci`, run on whichever OS the work targets — the owner
  switches between Windows 11, Ubuntu and macOS machines for local development and real-hardware tests.
- CI: GitHub-hosted runners (Linux, Windows, macOS) repeat the gates on every push. Hosted runners have no
  usable GPU/HDR/audio hardware, so GPU, HDR and audio checks run locally per the hardware matrix.

## 14. Roadmap and spikes
Phases: [docs/roadmap.md](../../roadmap.md). Spikes live in a git-ignored `spikes/` folder outside the
workspace and the gates ([ADR-0022](../../adr/0022-spikes-outside-the-gated-workspace.md)); their results
become ADRs with measurements.
- **S1** zero-copy HW decode → wgpu: Linux AMD (VA-API, internal panel) and NVIDIA (HDMI), Windows
  (D3D11VA and/or D3D12), macOS (VideoToolbox); shared-device setup with Slint.
- **S2** Slint (Skia on wgpu): scripted 60 s scenario — virtualised 5,000-poster grid, shelf scrolling,
  push/pop and sheet animations — over playing 4K HEVC 10-bit video, at native resolution, on the owner's
  high-refresh displays (internal panel 165 Hz; Odyssey G40B 240 Hz at 1920x1080). **Pass:** zero missed
  vsyncs at the native refresh rate. **Owner decides:** zero missed at 120 Hz but not at native rate.
  **Fail:** misses at 120 Hz. Displays below 120 Hz (the MacBook Air's refresh rate is **[Verify]**) must
  show zero missed vsyncs at their native rate. Plus a side-by-side visual check of text and
  anti-aliasing against the private reference captures.
- **S3** HDR: HDR10 to the Odyssey G40B on Linux and on Windows (connecting it to the Windows PC is
  **[Verify]** with the owner); EDR on the MacBook Air; SDR UI composited at correct reference white;
  swapchain format control under Slint.
- **S4** audio: multichannel PCM on all OSes; IEC 61937 packer spec tests.
- **S5** frosted-glass OSD over video with Slint on top at full frame rate; menu/sheet fallback material.

## 15. Risks
| Risk | Mitigation |
|---|---|
| wgpu external-texture interop / shared device with Slint (S1) | Spike first; fallback: GPU-to-GPU copy (never a CPU round trip) |
| Slint can't hold the S2 bar or lacks needed effects | Custom wgpu UI (§4.2 B) via superseding ADR |
| HDR swapchain/compositing under Slint (S3) | Native video surface under the UI per OS |
| Hybrid GPUs (decode on one GPU, display on another) | GPU-follows-display rule (§6.2); copy fallback |
| Passthrough unverifiable without hardware | Spec tests + "experimental" label + community testers |
| Third-party API terms/quotas change | Provider traits, user-overridable keys, caching |
| Protocol crates immature (SMB/NFS/MEGA/Chinese clouds) | Evaluate per source; ADR; order by maturity |
| Casting (AirPlay/Google Cast) feasibility/terms from desktop | Phase 4; research before committing |
| Skia prebuilt-binary downloads break offline packaging | Vendor/build from source for Flatpak |
| Scope (premium-player parity is years of work) | Phased roadmap; each phase shippable |

## 16. Left to the builder
Exact crate versions; module layout inside each crate; SQL schema details; shader implementation details;
keyboard shortcut map (covering every action, documented); Koma-original designs for uncaptured screens
in the established visual language; protocol crate choices (ADR each); responsive breakpoints.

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

## 18. Resolved owner decisions (2026-12-01)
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
