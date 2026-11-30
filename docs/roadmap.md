# Roadmap

Phases are ordered; each ends **shippable** = installable, unsigned (until the owner provides
certificates) builds for all tier-1 platforms produced by CI, with all gates green. Scope per phase follows
the [design doc §5](superpowers/specs/2026-12-01-koma-design.md#5-product-scope). Dates are deliberately absent.

## Phase 0 — Spikes
Throwaway code in the git-ignored `spikes/` folder ([ADR-0022](adr/0022-spikes-outside-the-gated-workspace.md));
outcomes recorded as ADRs.

| Spike | Question | Go criterion |
|---|---|---|
| S1 | Zero-copy HW decode into a wgpu device shared with Slint | Imported textures displayed without CPU copies on Linux AMD (internal panel) and NVIDIA (HDMI), Windows, macOS |
| S2 | Slint (Skia on wgpu) performance and quality | Scripted 60 s scenario (5,000-poster grid, shelf scroll, push/pop and sheet animations over playing 4K HEVC 10-bit) at native resolution. **Pass:** zero missed vsyncs at native refresh on the 165 Hz and 240 Hz displays + text/AA visual check. **Owner decides:** clean only at 120 Hz. **Fail:** misses at 120 Hz |
| S3 | HDR output | HDR10 to the Odyssey G40B (Linux; Windows if it can be connected there); EDR on MacBook Air; SDR UI composited at correct reference white; swapchain format control under Slint |
| S4 | Audio | Multichannel PCM on all OSes; IEC 61937 packer passes spec tests |
| S5 | Frosted-glass OSD | Blur of the video layer under the control bar with Slint on top at full frame rate; sheet/menu fallback material |

## Phase 1 — Core player and library (local + SMB)
Build order (each step is a tested crate before integration):
1. Workspace, `xtask` gates, CI, signing-ready packaging skeleton ([ADR-0023](adr/0023-release-signing-readiness.md)).
2. `koma-core` domain types and traits.
3. `koma-ffmpeg` wrapper.
4. `koma-player` headless (Playable, FSM, clock, scheduler) with `koma-audio` PCM output.
5. `koma-render` (SDR, HDR10/HLG tone mapping, HW interop).
6. `koma-subs` (embedded, sidecar, ASS).
7. `koma-ui` shell + theme tokens + focus engine + motion; window chrome.
8. `koma-db` and `koma-library` (scan, parser, matcher).
9. `koma-metadata`, `koma-artwork`, `koma-net` (TMDB, Fanart.tv).
10. `koma-sources` (local, SMB) and `koma-platform`.
11. Integration in `koma-app`: Home, Library, Files, detail, search, player UI (gear menu, settings sheet,
    HUD, scrub thumbnails, Loop, Up Next), Fix match, settings incl. About/attribution/licences, splash.

## Phase 2 — Parity core
Dolby Vision (P5/P8, then P7), HDR10+, HDR output, refresh switching/VRR, PiP, file associations, Edit Home Screen,
collections, playlists, rating, shuffle, share, MDBList ratings, OpenSubtitles ("Get More…"),
NFS/FTP/SFTP/WebDAV/direct URL, media servers (Plex, Emby, Jellyfin) and UPnP/DLNA.

## Phase 3 — Premium-tier polish
Cloud sources (Google Drive, Dropbox, OneDrive, Box, pCloud, Yandex.Disk), offline downloads ("Synced"),
Advanced Upscaling (FSR 1 etc.), Ambient Mode, audio passthrough (experimental), parental controls,
trailers, skip intro/credits, self-update.

## Phase 4 — Beyond
AI upscaling, MEGA and the further cloud services (Aliyun Drive, 123 Drive, 115 Drive, Baidu NetDisk,
GuangYaPan), casting (AirPlay, Google Cast), Blu-ray resolver, Trakt, TV-mode layout, cross-device sync.
