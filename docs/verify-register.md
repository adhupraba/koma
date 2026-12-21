# [Verify] register

Every open **[Verify]** in the repository, in one table (AGENTS.md §8). When you add a [Verify] marker, add a row;
when a fact is confirmed, record the source and date where the marker was, remove the marker and move the row to
"Closed". "Owner" is who resolves it: the project owner (hardware, accounts, decisions) or Claude (research,
spikes, implementation checks). Spikes are listed in the [roadmap](roadmap.md#phase-0--spikes). Last reviewed
2026-12-22.

## Open

| ID | Assumption | Where | Resolved by | Owner | Status |
|---|---|---|---|---|---|
| | **Platforms and hardware** | | | | |
| V-01 | The owner's MacBook Air M5 runs macOS 26 or later | [design §3](superpowers/specs/2026-12-01-koma-design.md#3-constraints), [platforms](platforms.md) | phase 1 start (read from the machine) | Owner | Open |
| V-02 | Support status of macOS 14–15 for the toolchain and dependencies | [design §3](superpowers/specs/2026-12-01-koma-design.md#3-constraints) | phase 1 packaging | Claude | Open |
| V-03 | MacBook Air display: EDR headroom and refresh rate | [owner requirements §8](requirements/owner-requirements.md#8-owners-test-hardware), [hardware matrix](testing/hardware-matrix.md), design §14 (S2) | before the step 11 measurement on macOS | Owner | Open |
| V-04 | The Odyssey G40B can be connected to the Windows PC for HDR tests | design §14 (S3) | before S3 (phase 2) | Owner | Open |
| V-05 | Minimum Direct3D 12 feature level for wgpu and Skia | [platforms](platforms.md) | S1 | Claude | Open |
| V-06 | Minimum Vulkan driver versions (Mesa, NVIDIA) | [platforms](platforms.md) | S1 | Claude | Open |
| V-07 | Wayland compositors (GNOME, KDE) offer the colour management needed for HDR | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7 or S8); GNOME 50.1 does (S7, 2026-12-02), KDE unchecked | Claude | Open, deferred to phase 2 |
| | **Video and UI composition** | | | | |
| V-70 | Glass over playing video (the blurred video frame with the player shades redrawn) matches the mock-up's glass over video | [ADR-0025](adr/0025-video-and-ui-composition.md) | Claude's side-by-side check against the mock-up when the player UI is built (owner delegated, 2026-12-06), phase 1 step 11 | Claude | Open |
| V-94 | Every tier-1 surface Slint picks on Windows (DX12) and macOS (Metal) is `UNORM` (`Rgba8Unorm` or `Bgra8Unorm`; it falls back to the surface's first format otherwise), so Skia blurs `backdrop-blur` in sRGB-encoded values, and Skia's default backdrop tile mode clamps at the edges. Confirmed on Linux Vulkan for both GPUs (V-88 closed); Windows and macOS were not run | [ADR-0051](adr/0051-slint-backdrop-blur-in-encoded-srgb.md), [step 5 design §7.6](superpowers/specs/2026-12-13-koma-render-step5-design.md#76-glass-backdrop) | re-run the V-88 spike (hard-edge readback under `backdrop-blur`) on Windows DX12 and macOS Metal | Claude | Open |
| V-90 | naga's SPIR-V for a `var<workgroup>` array carries `ArrayStride` (VUID-StandaloneSpirv-None-10684); drivers tolerate it today | [koma-render README](../crates/koma-render/README.md#invariants) | re-check on every wgpu/naga upgrade ([gfx-rs/wgpu#7696](https://github.com/gfx-rs/wgpu/issues/7696)) | Claude | Open |
| V-91 | Bilinear sampling on RADV and NVIDIA filters with at least 8-bit sub-texel precision (Vulkan guarantees 4 bits), and the measured −0.1 code bias of the glass passes comes from round-toward-zero `f16` render-target writes | [koma-render `testing.rs`](../crates/koma-render/src/testing.rs) (`GlassCode`, `assert_glass_near`) | read the Vulkan spec and driver limits (`subTexelPrecisionBits`) on each tier-1 adapter; check the CI adapters when the glass tests run there | Claude | Open |
| V-92 | The AMD 780M's glow cost on real 4K VA-API frames reproduces on the synthetic P010 SDR frame in the A2 session (`semi10-sdr-glow` against `semi10-sdr`: +0.83 ms convert p50, 1.417 → 2.244 ms), but not on NV12 SDR (section B) or on P010 PQ in the A2 session; the `semi-pq` baseline moved between sessions (convert p50 1.182 ms in table B, 2.328 ms in A2), so the P010 PQ no-rise result is qualified as in the A2 session; RADV shader statistics rule out register pressure (both convert compute shaders use 32 VGPRs and 108 SGPRs, no spilled registers, no scratch, 5120 bytes of LDS, about 1000 instructions), so the cause is not known. The real-frame cost is +0.43 to +0.63 ms p50, over the 0.25 ms per-feature budget and accepted because quarter sampling flickers | [performance](testing/performance.md#glow-cost-follow-up-2026-12-20), [progress](progress.md#deferred-findings) | profile the P010 SDR glow-on convert (for example with RADV's or the vendor's profiler) before any change | Claude | Open |
| V-08 | Which wgpu 30 backends implement the HDR surface colour spaces | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7 or S8); Linux Vulkan: PQ in `Rgb10a2Unorm`, no scRGB (S7, 2026-12-02) | Claude | Open, deferred to phase 2 |
| V-09 | Windows: scRGB or HDR10 swap chain; for two layers, a DirectComposition video visual under the UI swap chain in one window | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7 or S8) | Claude | Open, deferred to phase 2 |
| V-10 | macOS: EDR with a float, extended-range layer; for two layers, a `CAMetalLayer` under Slint's layer | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7 or S8) | Claude | Open, deferred to phase 2 |
| V-11 | Layer geometry changes apply atomically with the UI frame on each OS (two layers only) | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7) | Claude | Open, deferred to phase 2 |
| V-12 | Every OS allows presenting the video layer from a dedicated thread (two layers only) | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7) | Claude | Open, deferred to phase 2 |
| V-13 | The SDR interface appears at the display's SDR reference white over HDR video | [ADR-0025](adr/0025-video-and-ui-composition.md) | phase 2 (S7 or S8, then S3) | Claude | Open, deferred to phase 2 |
| V-63 | The picture-in-picture window shares the wgpu device and shows the same video picture | [UI spec §2.9](design/ui-spec.md#29-player) | phase 2 (PiP) | Claude | Open |
| | **Decoding** | | | | |
| V-15 | Decoder-to-renderer synchronisation per OS (D3D fences, DMA-BUF sync, IOSurface) | [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) | S1 (Linux done 2026-12-06; Windows and macOS open) | Claude | Open |
| V-67 | The conversion and glass-blur passes record a wgpu command encoder per video frame, which allocates inside wgpu; how the no-per-frame-allocation rule applies (S1 counted only Koma's hand-off code; step 5a keeps Koma's own render path allocation-free in steady state while wgpu's command encoder still allocates internally, 2026-12-14) | [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md#spike-results) | phase 1 step 5 | Claude | Open |
| V-85 | dav1d writes the row padding (between the visible width and the stride) of the pictures FFmpeg's `libdav1d` wrapper allocates with plain `av_malloc`; if not, `VideoFrame::plane` exposes uninitialised bytes under a `&[u8]` | [koma-ffmpeg README](../crates/koma-ffmpeg/README.md#invariants) | phase 1 step 4 or 5: read dav1d's source, then give only each row's visible bytes or zero the pool | Claude | Open |
| V-86 | Why cargo-mutants' baseline build is slow on the hosted macOS runner: 82 s on 2026-12-12 with the shared `target/` (2 s on Linux, 1 s on Windows), 55 to 340 s before; re-measured with `--in-place` ([ADR-0050](adr/0050-mutation-budget-900-s-and-in-place-ci.md)) on 2026-12-19 and still slow: #60 264 and 306 s, #61 192 and 197 s per macOS shard (Linux 23 to 83 s), against 297 and 354 s in copy mode on #55, so copying the tree does not explain it | [testing strategy](testing/strategy.md) | find what the macOS baseline build spends its time on (for example cargo `--timings` in the mutation job, or whether the cached `target/` is used) before a change near the 900 s per-shard budget on macOS | Claude | Open |
| V-69 | Frame scheduler lead: how far ahead of the target vsync a video frame is prepared so none is late at 240 Hz (a plain timer to the next frame time left 21 of 834 late on NVIDIA) | [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md#spike-results) | phase 1 steps 4–5 | Claude | Open |
| | **Audio** | | | | |
| V-76 | The Flatpak runtime provides the ALSA development files that `cpal` needs to build (CI installs `libasound2-dev` itself since 2026-12-12) | [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#consequences) | when `koma-app` links `koma-audio` | Claude | Open |
| V-77 | The stuffing limit after a TrueHD timing jump (half a MAT frame) matches receivers' expectations; FFmpeg's test sample pins only a 30-unit jump | [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#spike-results) | phase 3 passthrough (production packer) | Claude | Open |
| V-79 | The IEC 61937 codec mappings (data-types, repetition periods, Pd units, the DTS-HD header, the TrueHD MAT layout) match the standard's parts 2, 3, 5 and 9; the spike only matched FFmpeg's `spdif` muxer | [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#decision) | phase 3 passthrough: a tester with a receiver, or the standard's parts if the project obtains them | Claude | Open |
| V-80 | `cpal`'s `OutputCallbackInfo` timestamps on the PulseAudio host match when sound leaves the device (it reported 1.5 to 2 times the requested buffer and a 0 ms first value) | [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#consequences) | phase 1 A/V sync work (measured offset per [strategy](testing/strategy.md#3-test-layers)) | Claude | Open |
| V-81 | `cpal`'s PulseAudio host behaves the same on a plain PulseAudio server as on `pipewire-pulse` (channel positions, fixed buffer, device events) | [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#decision) | phase 1 step 4 (`koma-audio`), on a PulseAudio session | Claude | Open |
| V-82 | The ALSA fallback works on a system without a sound server (the `default` device's channel count and order) | [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md#decision) | phase 1 step 4 (`koma-audio`), on a system without PipeWire or PulseAudio | Claude | Open |
| V-87 | Koma's tempo stage sounds good on real speech and music at 0.25× to 2×; only synthetic signals were measured | [ADR-0040](adr/0040-pcm-audio-pipeline.md#consequences) | phase 1 step 4b: the owner listens with the developer example | Owner | Open |
| | **Slint UI** | | | | |
| V-72 | Text, anti-aliasing and motion smoothness of `koma-ui` match the mock-up and the private reference captures (the visual half of S2's pass criterion, which the Linux spike did not run) | [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#decision), [ADR-0024](adr/0024-marquee-visual-design.md), [mock-up](design/mockup/README.md) | Claude's side-by-side check against the mock-up and the private captures when the screens exist (owner delegated, 2026-12-06): phase 1 step 11 exit criterion, on each OS | Claude | Open |
| V-73 | A trackpad gesture with horizontal drift on a horizontal `Flickable` row loses its vertical part (no axis lock) | [Slint mapping](design/slint-mapping.md) | phase 1 step 7 (`koma-ui` shelf rows) | Claude | Open |
| V-16 | Natural line heights in Slint match Chrome's (1.19 em, 1.22 em) | [theme tokens §5](design/theme-tokens.md#5-typography), [Slint mapping](design/slint-mapping.md) | phase 1 step 7 (`koma-ui` text, checked against the mock-up) | Claude | Open |
| V-17 | Cost of real backdrop blur per element at 1080p and 4K | [Slint mapping](design/slint-mapping.md) | phase 1 step 11 exit criterion (S2 scenario rerun on `koma-ui`, [roadmap](roadmap.md#phase-1--core-player-and-library-local--smb)) (Linux UI-thread cost measured in S2 on 2026-12-06; GPU time per element, 4K, Windows and macOS open) | Claude | Open |
| V-18 | Backdrop blur under `transform-scale` and during fades | [Slint mapping](design/slint-mapping.md) | phase 1 step 7 (`koma-ui` sheets and fades) | Claude | Open |
| V-19 | Zero-length round-cap dashes draw dots (bulb frames) | [Slint mapping](design/slint-mapping.md) | phase 1 step 7 (`koma-ui` theme and components) | Claude | Open |
| V-20 | Look of the system font fallback for non-Latin text on each OS | [i18n](i18n.md), [Slint mapping](design/slint-mapping.md) | phase 1 step 7 (`koma-ui` text), each OS | Claude | Open |
| V-21 | macOS window buttons stay centred across resize, full screen and display changes | [ADR-0020](adr/0020-window-chrome-and-resizing.md) | phase 1 step 7 (window chrome in `koma-ui`) | Claude | Open |
| V-22 | Windows: Koma's maximise button handles hover, press and click as non-client messages | [ADR-0020](adr/0020-window-chrome-and-resizing.md) | phase 1 step 7 (window chrome in `koma-ui`) | Claude | Open |
| V-23 | Reading GNOME's button layout from inside Flatpak (settings portal) | [ADR-0020](adr/0020-window-chrome-and-resizing.md), [UI spec §1](design/ui-spec.md#1-global-structure) | phase 1 step 7 (window chrome in `koma-ui`) | Claude | Open |
| V-24 | Look of a frameless window on GNOME Wayland (shadow, corners) | [ADR-0020](adr/0020-window-chrome-and-resizing.md) | phase 1 step 7 (window chrome in `koma-ui`) | Claude | Open |
| V-25 | GNOME reduced-motion setting through the settings portal; a zero-duration Slint animation completes at once | [ADR-0016](adr/0016-motion-system.md) | phase 1 step 7 (motion in `koma-ui`) and a headless test | Claude | Open |
| V-26 | Frame-timing tools per OS (PresentMon, Core Animation timestamps, Wayland presentation time) | [performance](testing/performance.md) | per OS in phase 1 step 11, with `cargo xtask perf` (Linux: Wayland presentation feedback works, S2, 2026-12-06) | Claude | Open |
| V-65 | Cause of the one-frame hitch every 10 s on both GPUs in every S2 run (not the spike's statistics timer, decoding or conversion) | [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#spike-results) | phase 1 step 11 exit criterion (S2 scenario rerun on `koma-ui`, [roadmap](roadmap.md#phase-1--core-player-and-library-local--smb)) | Claude | Open |
| V-66 | Cause of the AMD misses at the video frame interval during scrolls and animations (hypothesis: the integrated GPU shares its time and memory bandwidth with the compositor) | [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#spike-results) | phase 1 step 11 exit criterion (S2 scenario rerun on `koma-ui`, [roadmap](roadmap.md#phase-1--core-player-and-library-local--smb)) | Claude | Open |
| V-28 | Artwork colours need lightness clamping to keep text contrast on `room` | [theme tokens §4](design/theme-tokens.md#4-contrast-wcag-2x-computed-2026-12-01) | phase 1, with real posters | Claude | Open |
| | **Licences and dependencies** | | | | |
| V-68 | Licence and redistribution terms of the Jellyfish test clips | [sample media](testing/sample-media.md#public-samples) | before a clip is committed or fetched by CI | Claude | Open |
| V-78 | Licence and redistribution terms of the FFmpeg test-suite audio files used by spike S4 | [sample media](testing/sample-media.md#public-samples) | before a file is committed or fetched by CI | Claude | Open |
| V-29 | Licences of libass's dependencies (FriBidi, FreeType, HarfBuzz, fontconfig) | [ADR-0015](adr/0015-subtitle-stack.md), design §7.6 | phase 1 integration | Claude | Open |
| V-30 | CDLA-Permissive-2.0 data (webpki-roots) if it appears in the tree | [ADR-0010](adr/0010-licensing-policy.md) | when it appears | Claude | Open |
| V-31 | FFmpeg's "LGPL 2.1 or later" is GPL-3.0-compatible (only for licence option 2) | [ADR-0010](adr/0010-licensing-policy.md) | only if the owner picks option 2 | Claude | Open |
| V-32 | SignPath Foundation accepts binaries with Slint's Royalty-free terms | [ADR-0010](adr/0010-licensing-policy.md), [signing](release/signing.md) | before the first signed release | Owner | Open |
| V-74 | SignPath can sign each file separately as `cargo-packager` calls `sign-windows` (application, uninstaller, installer) | [ADR-0035](adr/0035-windows-signing-provider.md), [signing](release/signing.md) | before the first signed release | Claude | Open |
| V-84 | A Mac with only the Xcode command line tools (no Homebrew `llvm`) lets `ffmpeg-sys-next`'s bindgen find a libclang. clang-sys searches the `xcode-select --print-path` toolchain directory (clang-sys README, checked 2026-12-10), but whether the command line tools alone ship `libclang.dylib` is unconfirmed; bindgen's requirements page names `brew install llvm` | [koma-ffmpeg README](../crates/koma-ffmpeg/README.md#how-to-test), [CONTRIBUTING](../CONTRIBUTING.md) | the macOS session of S1/S4 | Owner | Open |
| V-75 | Record the Windows PC's display (model, resolution, refresh rate) in the hardware matrix | [hardware matrix](testing/hardware-matrix.md), [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#decision) | before phase 1 step 11 | Owner | Open |
| V-33 | Linux distributions' licence rules for packaging Koma | [ADR-0010](adr/0010-licensing-policy.md) | when packaging for a distribution | Claude | Open |
| V-34 | Cost and terms of the commercial Slint licence | [ADR-0010](adr/0010-licensing-policy.md) | only if the owner picks option 3 | Owner | Open |
| V-35 | Licences of the Fluent crates | [i18n](i18n.md) | phase 1 (`koma-ui`) | Claude | Open |
| V-36 | Script coverage of the bundled fonts | [i18n](i18n.md) | phase 1 | Claude | Open |
| V-37 | Protocol crates per source (SMB first, via S6) | [design §9](superpowers/specs/2026-12-01-koma-design.md#9-sources) | S6, then per source | Claude | Open |
| V-38 | `souvlaki` for media keys and now playing | [design §10.3](superpowers/specs/2026-12-01-koma-design.md#103-input-and-focus--adr-0013) | phase 1 | Claude | Open |
| V-39 | `cargo-about` for third-party notices | [design §12](superpowers/specs/2026-12-01-koma-design.md#12-cross-cutting) | phase 1 | Claude | Open |
| | **Network** | | | | |
| V-40 | HTTP client crate on rustls | [ADR-0029](adr/0029-network-tls-and-credentials.md) | phase 1 (`koma-net`) | Claude | Open |
| V-41 | System proxy support per OS with that client | [ADR-0029](adr/0029-network-tls-and-credentials.md) | phase 1 | Claude | Open |
| V-42 | `keyring` works through the Secret portal in Flatpak | [ADR-0029](adr/0029-network-tls-and-credentials.md) | phase 1 | Claude | Open |
| | **Build, packaging and release** | | | | |
| V-43 | FFmpeg configure flag list against the pinned version. The step 3 subset was checked against FFmpeg 9.1's `configure` on 2026-12-09 (threads, zlib and dav1d enabled explicitly under `--disable-autodetect`) and builds on all three OSes in CI; the Linux hardware flags (`--enable-vulkan`, `--enable-vaapi`, `--enable-libdrm` with pinned `Vulkan-Headers` 1.4.341.0) were checked against FFmpeg 9.1's `configure` on 2026-12-15, leaving Windows and macOS hardware flags until their S1 spikes run | [ADR-0038](adr/0038-ffmpeg-build-adds-libswresample.md), [step 5b design §6.4](superpowers/specs/2026-12-13-koma-render-step5-design.md#64-ffmpeg-linux-hardware-build-xtask-and-koma-ffmpeg) | Windows and macOS S1 spikes (remaining hardware flags) | Claude | Open |
| V-44 | Bundle layouts for the FFmpeg libraries with `cargo-packager`. Since step 3b the build has four libraries: `libswresample` ships wherever `libavcodec` does, which needs it for the DSD and Opus decoders | [ADR-0038](adr/0038-ffmpeg-build-adds-libswresample.md) | phase 1 packaging | Claude | Open |
| V-45 | LGPL relinking instructions for a signed macOS bundle | [ADR-0038](adr/0038-ffmpeg-build-adds-libswresample.md) | before the first signed release | Claude | Open |
| V-46 | Hosted arm64 runners for each OS on public repositories. Labels `ubuntu-24.04-arm` and `windows-11-arm` exist (actions/runner-images README, 2026-12-06); best-effort arm64 packages are built with phase 1 step 11, when FFmpeg is bundled per architecture | [ADR-0030](adr/0030-supply-chain-and-release-engineering.md) | phase 1 step 11 | Claude | Open |
| V-47 | Pinning or building Skia from source for releases and offline Flatpak builds | [ADR-0030](adr/0030-supply-chain-and-release-engineering.md), [design §12](superpowers/specs/2026-12-01-koma-design.md#12-cross-cutting) | phase 1 packaging | Claude | Open |
| V-49 | Store channels (the Windows installer is decided: NSIS, owner 2026-12-06) | [ADR-0030](adr/0030-supply-chain-and-release-engineering.md), [ADR-0034](adr/0034-packaging-and-installers.md) | the first public release | Claude | Open |
| V-51 | Flathub verification if the repository moves to an organisation | [ADR-0023](adr/0023-release-signing-readiness.md) | Flathub submission | Owner | Open |
| V-52 | Microsoft Artifact Signing eligibility and price; which Windows signing provider to use. Only the PFX path exists in `sign-windows`: since 2023-06-01 publicly trusted code-signing keys live in hardware (CA/Browser Forum Code Signing Baseline Requirements §6.2.7.4.2, effective 2023-06-01, checked 2026-12-06), so a provider adds its own branch to `sign-windows` when chosen | [signing](release/signing.md), [ADR-0034](adr/0034-packaging-and-installers.md), [ADR-0035](adr/0035-windows-signing-provider.md) | at signing time | Owner | Open |
| V-53 | Velopack for self-update | [design §12](superpowers/specs/2026-12-01-koma-design.md#12-cross-cutting) | phase 3 | Claude | Open |
| V-71 | Koma's final mark and app icon (the packages ship a placeholder: a `house` rounded square with an `accent` disc) | [koma-app icons](../crates/koma-app/icons/README.md), [ADR-0034](adr/0034-packaging-and-installers.md) | before the first public release (designed by Claude with the owner's delegation, 2026-12-06) | Claude | Open |
| | **Services** | | | | |
| V-54 | MDBList terms of use (attribution, caching) | [third-party services](integrations/third-party-services.md) | phase 2 | Claude | Open |
| V-55 | MDBList `tomatoes` = critics and `audience` = audience score | [third-party services](integrations/third-party-services.md) | phase 2 | Claude | Open |
| V-56 | IntroDB.app / TheIntroDB.org terms, API and licence | [third-party services](integrations/third-party-services.md), design §5 | phase 3 | Claude | Open |
| V-57 | Plex account and API terms | [third-party services](integrations/third-party-services.md) | phase 2 | Claude | Open |
| V-58 | Source for in-app trailers | design §5 | phase 3 | Claude | Open |
| V-59 | API access for the phase 4 cloud services | design §5 | phase 4 | Claude | Open |
| V-60 | Feasibility and terms of AirPlay and Google Cast sending from desktop | design §5 | phase 4 | Claude | Open |
| V-61 | OpenSubtitles hash definition (size plus first and last 64 KiB) | [privacy](privacy.md) | phase 2 | Claude | Open |
| | **Subtitles** | | | | |
| V-96 | `chardetng` 1.0.0 detects real-world legacy subtitle files (Windows-1252, CP1251, Shift_JIS, GBK, Big5) as reliably as the generated multi-sentence test texts; UTF-16 BOM/NUL handling is test-covered | [text](../crates/koma-subs/src/text.rs), [README](../crates/koma-subs/README.md) | resolved on the owner's real subtitle samples | Claude | Open |
| V-97 | The subtitle style tokens (`subtitle-white` #FFFFFF, `subtitle-yellow` #FFE27A, `subtitle-outline` #000000 @ 85%, `subtitle-box` #0C0609 @ 75%, 5 px outline, 24/32/42 em at the 1080-line reference) read well over real video | [style.rs](../crates/koma-subs/src/style.rs), [README](../crates/koma-subs/README.md) (values from [theme tokens §1](design/theme-tokens.md#1-palette)) | the owner's visual check in phase 1 step 6d/11 | Owner | Open |
| V-98 | HarfBuzz minimal options on MSVC and macOS (`-Dsubset/-Draster/-Dvector/-Dgpu` etc. plus `-Dgpu_demo=disabled` and `-Dauto_features=disabled`) build on both | [ffmpeg.toml](../xtask/ffmpeg.toml), [recipe.rs](../xtask/src/ffmpeg/recipe.rs) | 6b-1a CI jobs; close with run/date | Claude | Open |
| V-99 | macOS install names and `LC_RPATH` (`@loader_path`) for Meson-built FreeType/HarfBuzz/FriBidi and autotools libass (`otool -D`/`otool -L` show `@rpath/...`, `otool -l` shows `@loader_path`) | [recipe.rs](../xtask/src/ffmpeg/recipe.rs) | 6b-1a macOS CI job; close with observed names | Claude | Open |
| V-100 | GPG fingerprints of the pinned tarballs on the projects' own pages (keys checked from keyservers only; HarfBuzz/FriBidi publish no signature) | [ffmpeg.toml](../xtask/ffmpeg.toml), [pins.rs](../xtask/src/ffmpeg/pins.rs) | check each project's own key page | Claude | Open |
| V-101 | libass 0.17.5 sizes `Fontsize` by OS/2 win ascent+descent (GDI metrics) and `fontsize_for_em` matches the em size in the round-trip render test (`H` against `OS/2.sCapHeight × em_px`); resolved by Task 5's measurement; record the measured ratio (expected 1.336) and close with date | [style.rs](../crates/koma-subs/src/style.rs) | 6b Task 5's libass round-trip render test measures `H` cap height against `OS/2.sCapHeight × em_px` at 1920×1080 with `TextStyle` Large; Task 7 closes it with the measured ratio | Claude | Open |
| V-104 | Flatpak 26.08 development files/nasm for the libass build module (fallback: pinned `nasm` module before `libass`) | [Flatpak manifest](../packaging/flatpak/io.github.adhupraba.koma.yml) | Flatpak job; close with result | Claude | Open |
| V-105 | Windows Meson libass build: `--wrap-mode=nofallback`, `-Dauto_features=disabled`, native `--pkg-config-path`, native UCRT64 `pkgconf.exe` (`C:\msys64\ucrt64\bin\pkgconf.exe`) selected by `PKG_CONFIG` works on Windows `.pc` paths, and libass options build under MSVC | [build.rs](../xtask/src/ffmpeg/build.rs), [recipe.rs](../xtask/src/ffmpeg/recipe.rs) | first green Windows 6b-1a CI run; close with run/date (fallback: pinned PyPI `pkgconf` wheel if UCRT64 fails) | Claude | Open |
| V-106 | the ten font MIME types in `fonts.rs` match the IANA font registrations and the types real Matroska font attachments carry (confirm when `fonts.rs` lands in Task 4; mark `[Verify]` in the code until confirmed); record source and date and close if Task 4 confirmed it | [fonts.rs](../crates/koma-subs/src/fonts.rs) | Task 4 confirmed the list on 2026-12-21 against the IANA `font.csv` registry, the Matroska attachments specification, FFmpeg `codec_desc.c`, MKVToolNix 89.0 NEWS and mpv `sd_ass.c`; Task 7 closes it | Claude | Open |
| V-107 | the macOS system `/usr/bin/patch` (Xcode command line tools) and Windows MSYS2 `patch` accept `--forward --batch --fuzz=0` | [recipe.rs](../xtask/src/ffmpeg/recipe.rs) | 6b-1a CI runs; close with result | Claude | Open |
| V-108 | `koma-subs/build.rs` finds the libass import library/DLL installed by Meson/MSVC on Windows in `FFMPEG_DIR\lib` | [build.rs](../crates/koma-subs/build.rs) | 6b-2a Windows CI run; close with observed path | Claude | Open |

## Closed on 2026-12-22
Closed by step 6b Task 5 (PR 6b-2a), the libass 0.17.5 bridge round-trip tests.

| Former assumption | Outcome | Recorded in |
|---|---|---|
| V-95: `ass_writer` escaping (`\{`, `\}`, `\` followed by U+2060, `\h`), placement tags and the Default style render in libass 0.17.5 as the tests assume; U+2060 renders invisibly with the bundled Instrument Sans and placement tags land as computed | confirmed: `ass_writer_round_trip_renders_the_expected_events` verifies event count, timing, text, U+2060 invisibility (Character-image width equal within ±1 px against a raw `a\b` line) and `\an8\pos(960,270)` / `\an1\pos(384,864)` placement bounds; `ass_writer_events_round_trip_through_libass` (64-case proptest) verifies `n_events`, centisecond-rounded `Start`/`Duration` and escaped text through `ASS_Event` (accounting for libass 0.17.5 `ass.c:503-507` stripping trailing `' '`, `'\t'` and `'\r'`) | [ffi/mod.rs](../crates/koma-subs/src/ffi/mod.rs), [ass_writer.rs](../crates/koma-subs/src/ass_writer.rs) |

## Closed on 2026-12-20
Closed by the glow cost follow-up, pull request #71 (the V-88 spike lived in the git-ignored `spikes/` folder, not committed per ADR-0022, and is recorded in ADR-0051).

| Former assumption | Outcome | Recorded in |
|---|---|---|
| V-88: every tier-1 surface Slint picks is `UNORM`, so Skia blurs `backdrop-blur` in sRGB-encoded values, and Skia's default backdrop tile mode clamps at the edges | confirmed for Linux: reading Slint's source on 2026-12-19 shows Slint picks a `UNORM` surface on Linux (`wgpu_30_surface.rs:104-113`); on Linux Vulkan for both GPUs the spike measured per format that `Rgba8Unorm` and `Bgra8Unorm` match the `f64` Gaussian reference of a hard edge under Slint 1.19.1's full-window `backdrop-blur: 8px` within 1 code when blurred in sRGB-encoded values (73 codes from the linear reference), and that the white half stays 255 up to the window edge (clamped); `Rgba8UnormSrgb` is closer to linear (8 codes from linear, 73 from encoded) and Slint does not pick it for windows. Windows (DX12) and macOS (Metal) were not run and stay open as V-94 | [ADR-0051](adr/0051-slint-backdrop-blur-in-encoded-srgb.md), [step 5 design §7.6](superpowers/specs/2026-12-13-koma-render-step5-design.md#76-glass-backdrop) |
| V-93: The RTX 4060's glow-on convert p99 rise (bimodal per run, over the per-feature budget) is a clock or power-state effect; the before/after A/B of the per-lane ambient sum change only shows that the change did not cause it | not reproduced in 28 runs with clocks logged (P0, 2010 MHz graphics; memory 7001–8001 MHz): the slow convert p99 mode (about 1.2 ms) never appeared with either build, and with glow, glass and dynamic peak on convert p99 rises 0.11 ms and convert + scale p99 about 0.18 ms, within the 0.25 + 0.1 ms per-feature budget; cause of the earlier runs unknown | [performance](testing/performance.md#glow-cost-follow-up-2026-12-20), [progress](progress.md#deferred-findings) |

## Closed on 2026-12-19
Closed by the measurement of step 5c, pull request 5c-2.

| Former assumption | Outcome | Recorded in |
|---|---|---|
| V-89: writing `koma-render`'s `Rgba16Float` intermediate from a compute shader (step 5c option 1b) does not make the passes that read it slower than a fragment shader's output would, for example through AMD's colour compression | confirmed: the scale pass is no slower after the compute write on either GPU (with nothing counted, scale p99 within −0.08 to +0.04 ms of the fragment convert's on the AMD 780M and within ±0.02 ms on the RTX 4060), and counting adds −0.37 to +0.04 ms to convert + scale at p99 (`measure`, 4K synthetic frame, 2026-12-19); the AMD 780M figures are within its run-to-run noise of about ±0.5 ms, larger than the 0.25 ms threshold (the same 5a PQ convert measures 1.952 ms p50 with Bicubic and 2.870 ms with Bilinear), and at p50 counting adds +0.27 ms (AMD Bicubic), −0.75 ms (AMD Bilinear) and +0.03 to +0.04 ms (RTX 4060), nothing counted +0.30 ms (AMD Bicubic); 1b is kept as option 1's extra pass is estimated at 0.4 to 0.9 ms | [performance](testing/performance.md#compute-convert-with-histogram-counting-step-5c-2026-12-19), [step 5 design §9](superpowers/specs/2026-12-13-koma-render-step5-design.md#9-open-items) |

## Closed on 2026-12-13
Closed by the GPU probe of step 5a.

| Former assumption | Outcome | Recorded in |
|---|---|---|
| V-27: golden-image shader tests run on lavapipe and WARP in hosted CI | confirmed for adapters, and the tests became reference tests: the probe (draft pull request #41, 2026-12-13, wgpu 30.0.2) found llvmpipe, WARP and the Apple Paravirtual Metal adapter, each with an exact read-back; GPU tests compare with an `f64` reference, not golden images | [ADR-0045](adr/0045-gpu-code-tested-against-a-reference.md) |

## Closed on 2026-12-10
Closed by the macOS gate of pull request #14.

| Former assumption | Outcome | Recorded in |
|---|---|---|
| V-83: the `otool -l` output format the macOS run-path check reads (`cmd LC_RPATH`, then `path @loader_path (offset N)`) | confirmed: `cargo xtask ffmpeg build` on the hosted macOS arm64 runner passed the `otool -L` install-name check and the `otool -l` run-path check on the real libavcodec (run 48539738749, 2026-12-10) | [xtask README](../xtask/README.md#platform-facts-about-the-ffmpeg-build) |

## Closed on 2026-12-06
Closed by applying the rulesets on `main` (phase 1 step 1), by the Linux part of spike S1, by the decision after
spike S2 (ADR-0003), by the packaging and release setup (plan 1b) and by its first dry-run release.

| Former assumption | Outcome | Recorded in |
|---|---|---|
| V-62: a ruleset bypass limited to pull requests exempts the owner from the code-owner ruleset only, never from the required checks | yes: GraphQL `bypassActors` names role 5 `admin` with mode `PULL_REQUEST` on "code owner review"; "main protection" has no bypass actors and the REST API reports `current_user_can_bypass: never` for it | [CONTRIBUTING](../CONTRIBUTING.md#repository-settings), [ADR-0011](adr/0011-trunk-based-development.md) |
| V-48: SBOM tool (CycloneDX) and its output | `cargo-cyclonedx` 0.5.10 wrote `koma-0.1.0.cdx.json`, found in the `release-dist` artefact of the first dry-run release (`release.yml` run 47668286724, 2026-12-06): CycloneDX 1.3, root component `koma-app` 0.1.0, 11 components. It covers the host target only; covering the other targets is tracked as item M2 of the [final review of plan 1b on PR #7](https://github.com/adhupraba/koma/pull/7#issuecomment-7459479057) | [ADR-0030](adr/0030-supply-chain-and-release-engineering.md), [release.yml](../.github/workflows/release.yml) |
| V-50: `cargo-packager` signing hooks | secret-gated signing and notarisation steps in `release.yml` and `cargo xtask sign-windows`; steps skip without secrets | [ADR-0034](adr/0034-packaging-and-installers.md), [signing](release/signing.md) |
| V-64: S2 at 120 Hz on both Linux displays, the gate's fallback bar | withdrawn: ADR-0003 was accepted after S2 without it, and the zero-miss bar moved to `koma-ui` at native refresh (Claude, with the owner's delegation, 2026-12-06) | [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md#spike-results) |
| V-14: Linux NVIDIA decode path, NVDEC/CUDA or Vulkan Video | Vulkan Video on the wgpu device shared with Slint: 272.7 fps decode of 4K HEVC 10-bit, zero-copy, clean under Vulkan synchronisation validation (S1, 2026-12-06) | [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md#spike-results), [design §7.3](superpowers/specs/2026-12-01-koma-design.md#73-hardware-decode-and-zero-copy--adr-0005) |

## Closed on 2026-12-01
Closed by the enterprise documentation review and the Slint 1.19.1 capability review (sources in the linked
documents).

| Former assumption | Outcome | Recorded in |
|---|---|---|
| FTS5 is enabled in the bundled SQLite build | yes: `libsqlite3-sys` 0.40.0 builds with `-DSQLITE_ENABLE_FTS5` | [ADR-0006](adr/0006-sqlite-library-database.md) |
| FFmpeg's D3D12 decoder is available | yes, since FFmpeg 7.0 (maturity compared in S1) | [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) |
| Slint accepts an application-created wgpu device | yes: `WGPUConfiguration::Manual` (Skia on such a device is still checked in S1) | [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md) |
| Slint can pick an HDR swap-chain format | no: 8-bit surface only, so HDR output needs a surface of Koma's own (phase 2) | [ADR-0025](adr/0025-video-and-ui-composition.md) |
| Backdrop blur sees the video | only when the video is an `Image` in the Slint scene (the phase-1 composition); not with two layers | [ADR-0025](adr/0025-video-and-ui-composition.md) |
| Variable-font weights work in Slint, or static instances are needed | they work; no static instances needed | [ADR-0017](adr/0017-fonts-and-icons.md) |
| macOS window buttons can be positioned through winit | no: native `NSWindow` code in `koma-platform` | [ADR-0020](adr/0020-window-chrome-and-resizing.md) |
| Windows 11 snap layouts work through Slint's winit backend | no: Koma answers `WM_NCHITTEST` with `HTMAXBUTTON` itself | [ADR-0020](adr/0020-window-chrome-and-resizing.md) |
| Frameless chrome through Slint's winit backend | yes for frameless windows, dragging and resizing; button layout and snap layouts need native code | [ADR-0020](adr/0020-window-chrome-and-resizing.md) |
