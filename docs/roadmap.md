# Roadmap

Phases are ordered; each ends **shippable** = installable, unsigned (until the owner provides
certificates) builds for all tier-1 platforms produced by CI, with all gates green. Scope per phase follows
the [design doc §5](superpowers/specs/2026-12-01-koma-design.md#5-product-scope). Dates are deliberately absent.

## Phase 0 — Spikes
Throwaway code in the git-ignored `spikes/` folder ([ADR-0022](adr/0022-spikes-outside-the-gated-workspace.md));
outcomes recorded as ADRs. Numbers marked **[Call]** are Claude's proposals; the owner may change them before a
spike starts. S3, S7 and S8 belong to phase 2: they run before HDR output is built
([ADR-0025](adr/0025-video-and-ui-composition.md)).

**Order (owner, 2026-12-03):** S2 and S1 first, on Linux, as one throwaway program (S2 needs real decoded video); phase 1
step 1 is built alongside, since it depends on no spike, while the Windows and macOS parts of the spikes wait for
the owner's machines; then S4; S6 before phase 1 step 10. **Status (2026-12-06):** the Linux parts of S1 and S2 are
run. ADR-0003 was accepted after S2 on 2026-12-06 (Claude, with the owner's delegation): its zero-miss bar, and the
S2 measurements on Windows and macOS, move to `koma-ui` as the exit criterion of step 11. The Windows and macOS parts
of S1 wait for the owner's machines. **S4 (2026-12-07):** the Linux part is run and recorded in
[ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md); its Windows and macOS parts wait for the owner's machines.
**Deferred (owner, 2026-12-09):** the owner has no access to the Windows PC or the MacBook Air for now, so phase 1
continues on Linux from step 3. The Windows and macOS parts of S1 and S4 still run before ADR-0005 is accepted, before
the Windows and macOS hardware-decode paths are built and before Windows and macOS multichannel output is settled in
`koma-audio`. Phase 1 is not done until they have run (hardware decode on every OS, design doc §5).

| Spike | Question | Go criterion |
|---|---|---|
| S1 | Zero-copy HW decode into a wgpu device shared with Slint (Linux part run 2026-12-06: criterion met on AMD and NVIDIA — see [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md#spike-results); Windows and macOS not yet run) | Imported textures displayed without CPU copies on Linux AMD (internal panel) and NVIDIA (HDMI), Windows, macOS; Skia works on the device Koma creates (`WGPUConfiguration::Manual`); the frame hand-off contract and per-OS synchronisation of [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) hold (no use-after-free, no per-frame allocation) |
| S2 | Slint (Skia on wgpu) UI performance and quality (Linux part run 2026-12-06: after fixes 0.17 % (NVIDIA, 240 Hz) and 0.9 % (AMD, 165 Hz) of frames missed, so the zero-miss bar is not met; Slint accepted on 2026-12-06 with the bar moved to `koma-ui`, which also takes the Windows and macOS measurements — see [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#spike-results)) | Scripted 60 s scenario (5,000-poster grid as a `ListView` of rows, shelf scroll with mouse, Shift+wheel and trackpads, push/pop of a freshly built page, tab crossfade, menu and sheet overlays with fade-out) over playing 4K HEVC 10-bit, at native resolution, with the single-layer composition ([ADR-0025](adr/0025-video-and-ui-composition.md)). **Pass:** zero missed vsyncs at native refresh on the 165 Hz and 240 Hz displays + text/AA visual check. **Owner decides:** clean only at 120 Hz. **Fail:** misses at 120 Hz. Also recorded: missed video frames while the UI animates, GPU cost of real backdrop blur per element (1080p and 4K, blur 24 and 12, also over playing video), frame-interval histograms per OS, UI-thread time per frame, a screen reader running, window resize during playback on the hybrid laptop, reduced motion, cursor hiding, and a window-chrome check (Windows 11 snap layouts, macOS button position, GNOME Wayland look, Linux button order) |
| S3 | **Phase 2.** HDR output correctness on the composition chosen by S7 or S8 | HDR10 to the Odyssey G40B (Linux; Windows if it can be connected there); EDR on MacBook Air; PQ and HLG signalled with correct metadata; the SDR UI appears at the OS's SDR reference white. (Tone mapping to SDR is phase 1 work in `koma-render`: GPU reference tests ([ADR-0045](adr/0045-gpu-code-tested-against-a-reference.md)) and a check against the SDR reference on the owner's displays.) |
| S4 | Audio (Linux part run 2026-12-06 to 2026-12-07: multichannel order correct through `cpal`'s PulseAudio host on every virtual sink; through its PipeWire host correct only when the sink's channel order matches (wrong on a 5.1 sink in ALSA order, centre, LFE and surrounds lost on a stereo sink); the spike packer matched FFmpeg's `spdif` muxer byte for byte for AC-3, E-AC-3, DTS, DTS-HD and TrueHD on the tested streams — see [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#spike-results); Windows and macOS not yet run) | Multichannel PCM on all OSes; IEC 61937 packer passes spec tests |
| S5 | Frosted-glass OSD | **Superseded:** the cost of real blur, over the interface and over playing video, is measured in S2; glass over HDR video is a phase-2 question ([ADR-0025](adr/0025-video-and-ui-composition.md)) |
| S6 | Can a pure-Rust SMB client (the `smb` crate, MIT, 0.12.1 published 2026-09-20 per crates.io, cited in the docs review) carry playback? Run before phase 1 step 10 | Against a Windows share and a Samba share on the LAN: sustained reads at least twice the bitrate of the highest-bitrate sample **[Call]**; random-read latency p95 ≤ 50 ms on wired gigabit **[Call]**; playback survives a 10 s network drop without stopping beyond the buffer; SMB3 signing and encryption work; licence MIT-compatible. **Fail:** evaluate libsmb2 (LGPL-2.1, dynamic linking only, needs an FFI ADR); libsmbclient is ruled out by ADR-0010 |
| S7 | **Phase 2 candidate.** Can Koma present an HDR video layer under a transparent Slint window, with fake glass, on each OS? (Linux part run 2026-12-01 to 2026-12-02 with the monitor in SDR and in HDR mode: layering works, HDR10 PQ reaches the monitor, UI layer misses ≈ 21 % of frames on GNOME with two layers — see [ADR-0025](adr/0025-video-and-ui-composition.md#spike-results); the owner's visual check of HDR, Windows and macOS not yet run) | On Linux Wayland (NVIDIA HDMI → G40B in HDR; AMD internal panel), Windows 11 and macOS: (1) the video layer shows under the UI with correct alpha and no fringes, and input reaches the UI; (2) PQ content is shown in HDR where the OS is in HDR mode, with the SDR UI at the OS's SDR white; (3) player slide-in, window resize and letterbox changes show no visible misalignment between the layers (frame capture); (4) zero missed vsyncs on the video layer at native refresh while the UI animates menus and a sheet with fake glass, and the UI layer meets S2's bar; (5) the owner judges fake glass against the mock-up's glass over video; (6) the single-layer composition still works on X11 |
| S8 | **Phase 2 candidate.** Can Koma present one HDR swap chain of its own, with Slint's interface rendered off-screen and composited into it ([ADR-0025](adr/0025-video-and-ui-composition.md))? | In order, stopping at the first failure: (1) Slint offers a public renderer hook in its winit backend, or a minimal patch of the backend passes an audit (screen reader, IME and window chrome behave as in stock Slint); (2) interface, video and composite on one wgpu device on the UI thread hold S2's bar (if not, two devices with cross-device synchronisation are measured); (3) UI animations stay paced while video frames are presented; (4) the owner judges SDR white and HDR highlights on the Odyssey and the MacBook Air; (5) glass over HDR video stays readable |

## Phase 1 — Core player and library (local + SMB)
Build order (each step is a tested crate before integration):
1. Workspace, `xtask` gates, CI on three OSes and the rulesets on `main` ([ADR-0011](adr/0011-trunk-based-development.md)), signing-ready packaging skeleton ([ADR-0023](adr/0023-release-signing-readiness.md)), supply-chain setup ([ADR-0030](adr/0030-supply-chain-and-release-engineering.md)). **Status (2026-12-06):** workspace, `xtask` gates, CI and the rulesets on `main` done ([plan 1a](superpowers/plans/2026-12-03-phase1-step1a-workspace-gates-ci.md)); packaging skeleton, package CI (deb, AppImage, NSIS installer, dmg, Flatpak; first run green on all three OSes) and the release workflow with SBOM and attestations done ([plan 1b](superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md), [ADR-0034](adr/0034-packaging-and-installers.md)); the updated ruleset "main protection" (id 28830149, six required checks: `gate` and `package` on three OSes, no bypass; ten since 2026-12-13 with `mutants` per OS and `flatpak`, ADR-0041 and ADR-0044), the `release` environment (the owner is the required reviewer; deployments only from `main` and `v*` tags) and the first dry-run release (`release.yml` run 47668286724: package on three OSes, Flatpak and publish succeeded; `SHA256SUMS` verified for all six artefacts; SBOM checked; one build attestation per file checked through the REST API, since `gh attestation verify` was not run with the local gh 2.46; `check` is skipped on a manual run, the tag path runs at the first release) are live since 2026-12-06. **Step 1 is done.**
2. `koma-core` domain types and traits. **Status (2026-12-07):** the playback-path types are done (media time, source
   paths, the Playable, the `RandomAccess` byte-stream contract; [spec](superpowers/specs/2026-12-07-koma-core-playback-types-design.md), [plan](superpowers/plans/2026-12-07-phase1-step2-koma-core.md)); later steps add
   their own types to `koma-core` test-first.
3. `koma-ffmpeg` wrapper and the FFmpeg build ([ADR-0038](adr/0038-ffmpeg-build-adds-libswresample.md), superseding ADR-0032). **Status (2026-12-10):** 3a is done: the
   pinned LGPL FFmpeg build with its gates and CI, and `koma-ffmpeg` with a version check ([spec](superpowers/specs/2026-12-09-koma-ffmpeg-step3-design.md),
   [plan 3a](superpowers/plans/2026-12-09-phase1-step3a-ffmpeg-build.md)). **Status (2026-12-12):** 3b is done: `koma-sources` reads
   local files, and `koma-ffmpeg` demuxes, seeks and decodes video and audio through Koma's byte sources, with fuzz
   targets run weekly ([plan 3b](superpowers/plans/2026-12-10-phase1-step3b-ffmpeg-wrapper.md)). **Step 3 is done.**
4. `koma-player` headless (Playable, FSM, clock, scheduler, interrupts and shutdown per [ADR-0031](adr/0031-concurrency-and-lifecycle.md)) with `koma-audio` PCM output ([ADR-0040](adr/0040-pcm-audio-pipeline.md)).
   **Status (2026-12-12):** [designed](superpowers/specs/2026-12-12-koma-player-step4-design.md); 4a (`koma-audio`, [plan](superpowers/plans/2026-12-12-phase1-step4a-koma-audio.md)) is done. **Status (2026-12-13):** 4b (`koma-player`, [plan](superpowers/plans/2026-12-12-phase1-step4b-koma-player.md)) is done: films play with sound and picture in software. **Step 4 is done** on Linux; multichannel output on Windows and macOS waits for spike S4 there, and seeks in 4K miss their [budgets](testing/performance.md#results) until step 5 decodes in hardware.
5. `koma-render` (SDR output, HDR10/HLG tone mapping to SDR, HW interop, single-layer composition and the rules for later HDR output per [ADR-0025](adr/0025-video-and-ui-composition.md)).
   **Status (2026-12-17):** [designed](superpowers/specs/2026-12-13-koma-render-step5-design.md); 5a ([plan](superpowers/plans/2026-12-13-phase1-step5a-koma-render.md)) is built across `koma-core`, `koma-ffmpeg`, `koma-render`, `koma-player` and `koma-viewer` (`5a-1` #42, `5a-2a` #45, `5a-2b` #46, `5a-3` #47 merged; `5a-4` measured on AMD 780M and RTX 4060 and awaiting the owner's visual check). 5b (hardware decoding on Linux; [plan](superpowers/plans/2026-12-15-phase1-step5b-linux-hw-decode.md)) is complete: `5b-1` #49, `5b-2a` #51, `5b-2b` #52, `5b-3` #53 and the split Task 7–8 pull requests add VA-API and Vulkan Video zero-copy decode, queue isolation, staged software fallback and 4K measurements on both GPUs ([results](testing/performance.md#hardware-decoding-and-4k-playback-2026-12-16)). **Status (2026-12-19):** 5c is [designed](superpowers/specs/2026-12-13-koma-render-step5-design.md#7-design-of-5c--dynamic-peak-ambient-light-and-the-glass-backdrop) (2026-12-19): dynamic peak, ambient light and the glass backdrop; the owner kept HDR10+ and Dolby Vision in phase 2 and the advanced scalers in phase 3; Windows and macOS hardware decode waits for their S1 runs. **Status (2026-12-20):** 5c is complete, including the glow cost follow-up (pull requests #64 to #71): dynamic peak, ambient light, the glass backdrop, the viewer keys and test panel, `hdr10-cuts.mkv`, the measurements in [performance](testing/performance.md#step-5c-passes-ambient-light-glass-and-the-viewer-2026-12-20) and the [glow cost follow-up](testing/performance.md#glow-cost-follow-up-2026-12-20) (ambient-cell hoist, exact box average kept because quarter sampling flickers, V-92 open: in the A2 session P010 SDR reproduces the glow cost, registers ruled out, cause not known, V-93 not reproduced, V-88 confirmed on Linux Vulkan in [ADR-0051](adr/0051-slint-backdrop-blur-in-encoded-srgb.md), FXC stays after the DXC probe); the owner's visual check of 5a and 5c is recommended before step 11 (the player), on both displays.
6. `koma-subs` (embedded, sidecar, ASS). **Status (2026-12-21):** 6a is done: `koma-subs` decodes text and parses SRT, WebVTT, TTML and MicroDVD into cues, matches sidecars and writes ASS scripts, `koma-sources` lists folders through `LocalSource::list`, and five subtitle fuzz targets run weekly ([plan](superpowers/plans/2026-12-20-phase1-step6a-subtitle-parsers.md), [README](../crates/koma-subs/README.md)); 6b (libass stack, bridge and canvas), 6c (integration in `koma-ffmpeg`, `koma-core` and `koma-player`) and 6d (`koma-render` pass and `koma-viewer`) are pending.
7. `koma-ui` shell + theme tokens + focus engine + motion + in-window overlays; window chrome.
8. `koma-db` (two files, migrations with backup, integrity check, [ADR-0027](adr/0027-data-lifecycle.md)) and `koma-library` (scan, parser, matcher).
9. `koma-metadata`, `koma-artwork`, `koma-net` (TMDB, Fanart.tv; TLS and credentials per [ADR-0029](adr/0029-network-tls-and-credentials.md)).
10. `koma-sources` (local, SMB after spike S6) and `koma-platform`.
11. Integration in `koma-app`: Home, Library, Files, detail, search, player UI (gear menu, settings sheet,
    HUD, scrub thumbnails, Loop, Up Next), Fix match, settings incl. About/attribution/licences, splash,
    update notice, diagnostics export and safe mode ([ADR-0028](adr/0028-diagnostics-without-telemetry.md)).
    **Exit criterion (phase 1 is not done without it,
    [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#decision)):** the S2 scenario rerun on `koma-ui` and `koma-app`
    with zero missed vsyncs at native refresh on each tier-1 machine's display: the 165 Hz panel and the 240 Hz
    Odyssey on Linux, the Windows PC's display and the MacBook Air's panel (V-03); the visual check of text,
    anti-aliasing and motion smoothness, against the mock-up and the private reference captures
    ([ADR-0024](adr/0024-marquee-visual-design.md), V-72); and window resize during playback on the hybrid laptop and
    cursor hiding. If it is missed, profile and fix; if it is still missed, a new ADR decides (accept a measured bar,
    or change renderer or toolkit). The Windows PC's display is recorded in the
    [hardware matrix](testing/hardware-matrix.md) before then (V-75).

Applies from the first crate: input limits and fuzz targets for each parser ([ADR-0026](adr/0026-security-model.md)),
redacted logging, and the platform minimums in [platforms](platforms.md).

## Phase 2 — Parity core
Dolby Vision (P5/P8, then P7), HDR10+, HDR output (composition chosen by spike S7 or S8, then S3), refresh switching/VRR, PiP, file associations, Edit Home Screen,
collections, playlists, rating, shuffle, share, MDBList ratings, OpenSubtitles ("Get More…"),
NFS/FTP/SFTP/WebDAV/direct URL, media servers (Plex, Emby, Jellyfin) and UPnP/DLNA, export and import of user
data.

## Phase 3 — Premium-tier polish
Cloud sources (Google Drive, Dropbox, OneDrive, Box, pCloud, Yandex.Disk), offline downloads ("Synced"),
Advanced Upscaling (FSR 1 etc.), Ambient Mode beyond the player's ambient light (built in phase 1 step 5c), audio passthrough (experimental), parental controls,
trailers, skip intro/credits, self-update.

## Phase 4 — Beyond
AI upscaling, MEGA and the further cloud services (Aliyun Drive, 123 Drive, 115 Drive, Baidu NetDisk,
GuangYaPan), casting (AirPlay, Google Cast), Blu-ray resolver, Trakt, TV-mode layout, cross-device sync.
