# Roadmap

Phases are ordered; each ends **shippable** = installable, unsigned (until the owner provides
certificates) builds for all tier-1 platforms produced by CI, with all gates green. Scope per phase follows
the [design doc §5](superpowers/specs/2026-12-01-koma-design.md#5-product-scope). Dates are deliberately absent.

## Phase 0 — Spikes
Throwaway code in the git-ignored `spikes/` folder ([ADR-0022](adr/0022-spikes-outside-the-gated-workspace.md));
outcomes recorded as ADRs. Numbers marked **[Call]** are Claude's proposals; the owner may change them before a
spike starts.

| Spike | Question | Go criterion |
|---|---|---|
| S1 | Zero-copy HW decode into a wgpu device shared with Slint | Imported textures displayed without CPU copies on Linux AMD (internal panel) and NVIDIA (HDMI), Windows, macOS; Skia works on the device Koma creates (`WGPUConfiguration::Manual`); the frame hand-off contract and per-OS synchronisation of [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) hold (no use-after-free, no per-frame allocation) |
| S2 | Slint (Skia on wgpu) UI performance and quality | Scripted 60 s scenario (5,000-poster grid as a `ListView` of rows, shelf scroll with mouse, Shift+wheel and trackpads, push/pop of a freshly built page, tab crossfade, menu and sheet overlays with fade-out) over playing 4K HEVC 10-bit, at native resolution, in two-layer mode and in the single-layer fallback. **Pass:** zero missed vsyncs at native refresh on the 165 Hz and 240 Hz displays + text/AA visual check. **Owner decides:** clean only at 120 Hz. **Fail:** misses at 120 Hz. Also recorded: GPU cost of real backdrop blur per element (1080p and 4K, blur 24 and 12), frame-interval histograms per OS, UI-thread time per frame, a screen reader running, window resize during playback on the hybrid laptop, reduced motion, cursor hiding, and a window-chrome check (Windows 11 snap layouts, macOS button position, GNOME Wayland look, Linux button order) |
| S3 | HDR correctness on the video layer (after S7) | HDR10 to the Odyssey G40B (Linux; Windows if it can be connected there); EDR on MacBook Air; PQ and HLG signalled with correct metadata; tone mapping on SDR displays matches the SDR reference; the SDR UI appears at the OS's SDR reference white |
| S4 | Audio | Multichannel PCM on all OSes; IEC 61937 packer passes spec tests |
| S5 | Frosted-glass OSD | **Superseded:** glass over video is fake glass, checked in S7; the cost of real blur over the interface is measured in S2 |
| S6 | Can a pure-Rust SMB client (the `smb` crate, MIT, 0.12.1 published 2026-09-20 per crates.io, cited in the docs review) carry playback? Run before phase 1 step 10 | Against a Windows share and a Samba share on the LAN: sustained reads at least twice the bitrate of the highest-bitrate sample **[Call]**; random-read latency p95 ≤ 50 ms on wired gigabit **[Call]**; playback survives a 10 s network drop without stopping beyond the buffer; SMB3 signing and encryption work; licence MIT-compatible. **Fail:** evaluate libsmb2 (LGPL-2.1, dynamic linking only, needs an FFI ADR); libsmbclient is ruled out by ADR-0010 |
| S7 | Can Koma present an HDR video layer under a transparent Slint window, with fake glass, on each OS? (Linux part run 2026-12-01 to 2026-12-02: layering works, HDR10 PQ offered but real HDR output unverified, UI layer misses ≈ 21 % of frames on GNOME with two layers — see [ADR-0025](adr/0025-video-and-ui-composition.md#spike-results); Windows and macOS not yet run) | On Linux Wayland (NVIDIA HDMI → G40B in HDR; AMD internal panel), Windows 11 and macOS: (1) the video layer shows under the UI with correct alpha and no fringes, and input reaches the UI; (2) PQ content is shown in HDR where the OS is in HDR mode, with the SDR UI at the OS's SDR white; (3) player slide-in, window resize and letterbox changes show no visible misalignment between the layers (frame capture); (4) zero missed vsyncs on the video layer at native refresh while the UI animates menus and a sheet with fake glass, and the UI layer meets S2's bar; (5) the owner judges fake glass against the mock-up's glass over video; (6) the single-layer fallback works on X11 |

## Phase 1 — Core player and library (local + SMB)
Build order (each step is a tested crate before integration):
1. Workspace, `xtask` gates, CI on three OSes, signing-ready packaging skeleton ([ADR-0023](adr/0023-release-signing-readiness.md)), supply-chain setup ([ADR-0030](adr/0030-supply-chain-and-release-engineering.md)).
2. `koma-core` domain types and traits.
3. `koma-ffmpeg` wrapper and the FFmpeg build ([ADR-0032](adr/0032-ffmpeg-build-and-shipping.md)).
4. `koma-player` headless (Playable, FSM, clock, scheduler, interrupts and shutdown per [ADR-0031](adr/0031-concurrency-and-lifecycle.md)) with `koma-audio` PCM output.
5. `koma-render` (SDR, HDR10/HLG tone mapping, HW interop, video layer and single-layer fallback per [ADR-0025](adr/0025-video-and-ui-composition.md)).
6. `koma-subs` (embedded, sidecar, ASS).
7. `koma-ui` shell + theme tokens + focus engine + motion + in-window overlays; window chrome.
8. `koma-db` (two files, migrations with backup, integrity check, [ADR-0027](adr/0027-data-lifecycle.md)) and `koma-library` (scan, parser, matcher).
9. `koma-metadata`, `koma-artwork`, `koma-net` (TMDB, Fanart.tv; TLS and credentials per [ADR-0029](adr/0029-network-tls-and-credentials.md)).
10. `koma-sources` (local, SMB after spike S6) and `koma-platform`.
11. Integration in `koma-app`: Home, Library, Files, detail, search, player UI (gear menu, settings sheet,
    HUD, scrub thumbnails, Loop, Up Next), Fix match, settings incl. About/attribution/licences, splash,
    update notice, diagnostics export and safe mode ([ADR-0028](adr/0028-diagnostics-without-telemetry.md)).

Applies from the first crate: input limits and fuzz targets for each parser ([ADR-0026](adr/0026-security-model.md)),
redacted logging, and the platform minimums in [platforms](platforms.md).

## Phase 2 — Parity core
Dolby Vision (P5/P8, then P7), HDR10+, HDR output, refresh switching/VRR, PiP, file associations, Edit Home Screen,
collections, playlists, rating, shuffle, share, MDBList ratings, OpenSubtitles ("Get More…"),
NFS/FTP/SFTP/WebDAV/direct URL, media servers (Plex, Emby, Jellyfin) and UPnP/DLNA, export and import of user
data.

## Phase 3 — Premium-tier polish
Cloud sources (Google Drive, Dropbox, OneDrive, Box, pCloud, Yandex.Disk), offline downloads ("Synced"),
Advanced Upscaling (FSR 1 etc.), Ambient Mode, audio passthrough (experimental), parental controls,
trailers, skip intro/credits, self-update.

## Phase 4 — Beyond
AI upscaling, MEGA and the further cloud services (Aliyun Drive, 123 Drive, 115 Drive, Baidu NetDisk,
GuangYaPan), casting (AirPlay, Google Cast), Blu-ray resolver, Trakt, TV-mode layout, cross-device sync.
