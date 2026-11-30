# Architecture overview

Living summary. Full rationale: [design doc](../superpowers/specs/2026-12-01-koma-design.md) and
[ADRs](../adr/README.md). Update this page whenever crate boundaries or flows change.

## Crate map
```
koma-app (composition root: constructs adapters, creates the wgpu device, wires Slint)
  ├─► koma-ui ──► koma-core, koma-render (video layer)
  └─► every adapter crate
Adapters ──► koma-core (traits) ; helpers as listed:
  koma-player ──► koma-ffmpeg, koma-render, koma-audio, koma-subs
  koma-metadata, koma-artwork, koma-subs ──► koma-net
  koma-library ──► (DB, metadata, sources only through koma-core traits)
koma-core ──► nothing in Koma (no IO)
```
| Crate | Responsibility | unsafe |
|---|---|---|
| koma-app | composition root, startup, GPU/device setup, single instance | only GPU-setup module, if Slint's API requires |
| koma-ui | Slint UI, theme tokens, view-models, navigation, focus, motion, window chrome | no |
| koma-core | domain types, commands/events, traits, use-cases (no IO) | no |
| koma-db | SQLite, migrations, repositories, FTS, settings | no |
| koma-library | scan, change detection, filename parser, matcher, jobs | no |
| koma-metadata | TMDB, Fanart.tv, MDBList, NFO providers; merge | no |
| koma-artwork | fetch/decode/resize/cache, BlurHash, colours | no |
| koma-net | HTTP, rate limits, retries, cache | no |
| koma-sources | VFS + protocol clients, RandomAccess | no (a protocol needing FFI requires an ADR) |
| koma-player | engine FSM, clock, threads, Playable/segments, frame scheduler | no |
| koma-ffmpeg | FFmpeg bindings wrapper | **yes** |
| koma-render | wgpu pipeline, shaders, HW interop, video layer | **yes** (interop module) |
| koma-audio | output, DSP, passthrough | **yes** (passthrough module) |
| koma-subs | parsers, renderer, libass bridge, OpenSubtitles | **yes** (libass module) |
| koma-platform | OS integrations | **yes** |
| xtask | dev automation and gates | no |
Planned: `koma-servers` (phase 2), `koma-cast` (phase 4), `koma-sync` (later).

## Threads
UI (Slint event loop; owns the surface; runs the frame scheduler and video draw in the rendering notifier)
· Tokio pool (IO) · demux · video decode · audio decode · audio callback (real-time) · background jobs
(scan, thumbnails) on Tokio/blocking pool. There is no separate presenter thread.

## Main flows
- **Play:** UI command → core resolves item → title resolver builds Playable → player opens segments via
  `koma-sources` RandomAccess → FFmpeg demux/decode (HW) → GPU frame queue → each vsync the frame
  scheduler picks a frame → `koma-render` draws video + subtitles as underlay → Slint draws UI → present.
- **Scan:** source change → parser → probe → matcher (TMDB) → artwork/ratings jobs → DB → UI snapshot.
- **Media server (phase 2):** server sync job → items with `origin = server` → DB → UI; progress written back.
- **Fix match:** UI sheet → metadata search → user picks → DB update → affected views refresh.
