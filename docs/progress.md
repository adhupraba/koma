# Progress

Where work stands and where to pick up. Read this first; update it in every pull request.

Last updated: 2026-12-23

## Now
- Phase 1 step 6c (subtitle playback) is complete ([plan](superpowers/plans/2026-12-22-phase1-step6c-subtitle-playback.md), eight pull requests, all merged). 6c-1 (tasks 1 to 3) gives `koma-ffmpeg` attachments, codec headers and `SubtitleDecoder` with PGS, VobSub, DVB and `mov_text` clips (V-102 closed) and `koma-core` the track sources, subtitle commands and events. 6c-2 (tasks 4 and 5) adds the decoded-text ASS header, `Session::reset_track` and bitmap composition with bilinear scaling to `koma-subs`, and sidecar tracks and BCP 47 languages to `koma-player`. 6c-3 (task 6) makes the demux thread read every subtitle track into a bounded packet store, with the font attachments, each track's decoder and the video's geometry, and lets `koma-ffmpeg` give a packet a buffer of its own. 6c-4 (task 7) adds the canvas queue between the subtitle thread and the thread that shows the pictures, the upcoming picture times and the canvas layout; nothing drew through them before plan task 8. 6c-5 (task 8) adds the subtitle worker: it draws ASS and decoded text with libass ahead of the pictures, numbers decoded lines anew and feeds a line read again once; the engine starts the thread since task 11. Task 8 is committed and reviewed. Its diff has 101 `koma-player` mutants against the cap of about 75, and they are kept in one pull request. 6c-6 (task 9) makes the worker read a selected sidecar whole and draw it: ASS as it is, other text formats in the viewer's style. Task 9 is committed and reviewed (32 `koma-player` mutants); the player calls it since task 11. 6c-7 (tasks 10 and 11) adds subtitle selection, delay and style to the player and starts the subtitle thread with the engine: `Player::frame_at` gives the canvas that belongs to the picture, `Player::set_subtitle_output` takes the surface size and a change is told with `PlayerEvent::Subtitles`. Tasks 10 and 11 are committed and reviewed (49 `koma-player` mutants). The viewer draws them from 6d on. 6c-8 (tasks 12 and 13) shows PGS, VobSub and DVB subtitles and measures the render time of one subtitle picture ([results](testing/performance.md#step-6c-subtitle-render-time-2026-12-22)): a typeset picture and a caption are well within a 24 fps frame, a full-frame bitmap that changes every frame is not.
- Phase 1 step 6d (subtitle rendering, [plan](superpowers/plans/2026-12-22-phase1-step6d-subtitle-rendering.md)): pull request 6d-1a (tasks 1 and 3) adds the subtitle canvas upload (`Renderer::set_subtitles`) and the `f64` reference for the subtitle pass to `koma-render`. Nothing draws the canvas before 6d-1b.
- Phase 1 step 6d, continued: pull request 6d-1b (tasks 2, 4 and 5) adds the linear-light subtitle pass to `koma-render`, checked against the `f64` reference on a real adapter, `koma_player::subtitle_image` to lend the renderer a canvas, and the `sub` case of the measure example. It does not itself make `koma-viewer` show subtitles; the plan's later tasks do.
- Phase 1 step 6b (libass stack, subtitle bridge and canvas) is complete ([plan](superpowers/plans/2026-12-20-phase1-step6b-libass.md)): 6b-1a (#74) added the pinned libass 0.17.5 stack with three carried upstream patches in FFmpeg revision 4 ([ADR-0052](adr/0052-subtitles-rendered-through-libass.md), CI and Flatpak build module), 6b-1b (#81) bundled the four static Instrument Sans faces with `koma-subs::fonts` and face-metric font sizes (24/32/42 em → 32/43/56 points, V-101 closed), 6b-2a (#84) added the safe libass FFI bridge behind one sendable `Session` (private `Library`/`Renderer`/`Track`, `ass_set_extract_fonts(lib, 0)` [Call], checked bitmap slices, V-95 closed, V-108 closed), synthetic subtitle media (`subs-ass-font.mkv` + 8 sidecars), and `libass_script`/`libass_chunk` fuzz targets (9 targets total, 180 min weekly job), and 6b-2b (#85) added `colour.rs` (`YCbCrMatrix` adjustment, `VideoMatrix`/`VideoColour`/`video_colour`), while 6b-2c added `SubtitleCanvas` (premultiplied RGBA8 sRGB gamma-space blending with `f64` reference tests), the fontconfig measurement (cold 696.29 ms, warm 7.37 ms; V-103 closed), and final 6b docs. Step 6a (parsers and sidecar matching) was completed earlier (#73, #75, #76, #77, #79, #80, #82).
- Phase 1 step 5c (dynamic peak, ambient light and the glass backdrop) is complete, including the glow cost follow-up (pull requests #64 to #70 and #71): #64 added the `peak` tracker and readback ring, #65 and #66 the compute convert with histogram counting and per-draw uniforms, #67 the ambient-light copy and glow, #68 and #69 the glass blur kernel and glass passes, 5c-5 (#70) the `koma-viewer` keys for ambient light (`A`), dynamic peak (`D`) and the glass test panel (`G`), the `--glow`/`--glass` start flags, `--measure` over all five pass pairs, the generated `hdr10-cuts.mkv` clip and the measurements in [performance](testing/performance.md#step-5c-passes-ambient-light-glass-and-the-viewer-2026-12-20), and #71 the glow cost follow-up ([performance](testing/performance.md#glow-cost-follow-up-2026-12-20)). The owner's visual check of 5a and 5c is recommended before step 11 (the player), on both displays (see [Waiting on the owner](#waiting-on-the-owner)).
- Phase 1 step 5b (Linux zero-copy hardware decoding) is complete after pull requests 5b-1 (#49: `koma-core::hw` hardware tokens and [ADR-0049](adr/0049-unforgeable-hardware-tokens-in-core.md)), 5b-2a (#51: FFmpeg 9.1 Vulkan 1.4 and VA-API/libdrm build), 5b-2b (#52: `koma-ffmpeg` Linux Vulkan Video and VA-API decode), 5b-3 (#53: `koma-render` NV12/P010 convert, shared GPU setup and zero-copy Linux import), #56 (`GpuFrame::from_surface`), #60 (Task 7: `koma-player` hardware decode, frame retirement, staging and seek skipping) and #61 (Task 8: Vulkan queue isolation and the `koma-viewer` wiring), merged on `main` by 2026-12-19. They add `koma-player` hardware frame retirement (`ReleaseTicket`/`defer_release`), off-UI-thread `Staging`, accurate-seek `skip_non_ref`, Vulkan queue isolation, `koma-viewer`/`play --hw` wiring and the 4K measurements in [performance](testing/performance.md#hardware-decoding-and-4k-playback-2026-12-16): decode/render parity is within ±1 code value on H.264, HEVC 10-bit HDR10, VP9 and AV1 on both GPUs; open, keyframe seek and viewer UI p99 meet their budgets. NVIDIA Vulkan Video meets the exact-seek median (454–470 ms) but its longest is 558–567 ms, and AMD VA-API exact seeks remain above the 500 ms budget because FFmpeg's hardware decoders ignore `skip_frame` (see [Deferred findings](#deferred-findings)).
- The mutation gate budget is 15 minutes per shard and CI runs both shards with cargo-mutants `--in-place` in its throwaway checkout ([ADR-0050](adr/0050-mutation-budget-900-s-and-in-place-ci.md)); local runs keep the safe copy mode. Since #67 (2026-12-19) **Windows sets the limit for any change to `koma-render`**: Windows CI runs the GPU tests on WARP, a CPU rasteriser, and each mutant re-runs the `koma-render` test binary, so the cost is a fixed per-run test time (baseline 89 to 266 s between runners) times the mutants rather than the mutant count alone. #66's Windows shards took 804.6 and 895.4 s with 72 mutants; #67's took 800.1 s and, on one run, 1143.1 s (643.0 s when re-run); #69 failed at 983.5 and 946.8 s with 21 mutants per shard until its GPU tests were shrunk, then passed at 760.7 and 816.2 s. Keep `koma-render` mutants per pull request small; macOS (#61: 824.2 s for 37 mutants per shard of `koma-render`, `koma-player` and `koma-viewer`) is the next limit.
- Phase 1 step 5a (`koma-render`, `koma-player::source_frame` and the development viewer `koma-viewer`; pull requests 5a-1 #42, 5a-2a #45, 5a-2b #46, 5a-3 #47 and PR 5a-4 `koma-viewer`) is merged on `main` (2026-12-15): `koma-render` converts planar YUV to linear light, tone-maps HDR10/HLG to SDR, scales (Catmull-Rom/bilinear) and dithers to sRGB with GPU tests verified against an `f64` reference ([ADR-0045](adr/0045-gpu-code-tested-against-a-reference.md)); `koma-viewer` ([ADR-0046](adr/0046-development-viewer-crate.md)) measured 4K playback on AMD 780M and RTX 4060 ([results](testing/performance.md#results)); the owner's visual check of `REFERENCE_WHITE` and `KNEE` is recommended before step 11 (the player), on both displays, under [Waiting on the owner](#waiting-on-the-owner).
- Phase 1 step 3a (the FFmpeg build) is done since 2026-12-10: pull request #15 added the pin file and the pure recipe, #14 added `cargo xtask ffmpeg build` and `ffmpeg env`, the gates refusing a stale build, and the CI steps, and the `koma-ffmpeg` crate (a run-time version and licence check over `ffmpeg-sys-next`) followed in its own pull request. The change was split because the macOS mutation run of the whole of it took 785.9 s against the 600 s budget. CI builds FFmpeg cold in 4 to 7 minutes per OS and caches it by the pin file; the cold Windows build under `Enter-VsDevShell` and the macOS install-name and run-path checks have passed.
- Phase 1 step 3 (`koma-ffmpeg` and the local file source) is done since 2026-12-12 (pull request #24): `koma-ffmpeg` opens a demuxer over `RandomAccess`, reads packets, seeks, decodes video and audio in software into reusable frames and converts samples to `f32`, with fuzz targets run by a weekly job; `koma-sources` reads local files. See the [step 3 spec](superpowers/specs/2026-12-09-koma-ffmpeg-step3-design.md), the [3b plan](superpowers/plans/2026-12-10-phase1-step3b-ffmpeg-wrapper.md) and the [crate README](../crates/koma-ffmpeg/README.md).
- Phase 1 step 4 has started (2026-12-12): the [step 4 design](superpowers/specs/2026-12-12-koma-player-step4-design.md) (one pure engine core with thin threads, chosen by the owner) and [ADR-0040](adr/0040-pcm-audio-pipeline.md) (the audio pipeline, with unchanged pitch at every speed). Step 4a, `koma-audio`, is merged (pull requests #25 to #28): everything from decoded samples to the sound device, with the audio clock. The tone example has played on virtual outputs and, on 2026-12-12, on a laptop's speakers without an underrun, its clock at most 1.7 ms off. Step 4b, `koma-player`, completes it: the player's commands and events, the Playable of a film's files, the queues between the threads, the clocks, the engine core, which takes every decision, the threads that demux, decode the picture and decode the sound, and the `Player` that joins them exist. Measured on 2026-12-13 ([results](testing/performance.md#results)): 4K opens within its budget and plays without waiting at up to 2×, but seeks miss theirs with software decoding.
- Phase 1 step 1 (workspace, gates, CI, packaging, releases) is done since 2026-12-06: [plan 1a](superpowers/plans/2026-12-03-phase1-step1a-workspace-gates-ci.md) and [plan 1b](superpowers/plans/2026-12-06-phase1-step1b-packaging-release.md); see [roadmap, phase 1 step 1](roadmap.md#phase-1--core-player-and-library-local--smb).
- The Linux parts of spikes S1 and S2 are done. [ADR-0003](adr/0003-slint-ui-with-skia-wgpu.md) and [ADR-0025](adr/0025-video-and-ui-composition.md) (phase 1) are accepted; [ADR-0005](adr/0005-zero-copy-hw-decode-into-wgpu.md) waits for the Windows and macOS parts of S1.
- The Linux part of spike S4 (audio) is done since 2026-12-07: [ADR-0037](adr/0037-linux-audio-output-and-iec61937-packer.md) picks `cpal`'s PulseAudio host with a fixed buffer for Linux and records a spike packer that matched FFmpeg's `spdif` muxer byte for byte on the tested streams.
- Phase 1 step 2 (`koma-core` playback types) is done since 2026-12-07: [spec](superpowers/specs/2026-12-07-koma-core-playback-types-design.md), [plan](superpowers/plans/2026-12-07-phase1-step2-koma-core.md), [crate README](../crates/koma-core/README.md). `koma-core` holds media time, source paths, the Playable and the `RandomAccess` byte-stream contract; later steps add their own types to it.
- The Windows and macOS parts of spikes S1 and S4 are deferred since 2026-12-09 and have not been run: the owner has no access to the Windows PC or the MacBook Air for now. Phase 1 continues on Linux in the meantime (see Next action).
- CI splits the mutants of a change in two shards per OS since 2026-12-13 ([ADR-0041](adr/0041-mutation-gate-shards.md), budget and in-place mode in [ADR-0050](adr/0050-mutation-budget-900-s-and-in-place-ci.md)): `gate / <os>` runs the first and `mutants / <os>` the second, each within the 900 s budget, both with cargo-mutants `--in-place` in the throwaway checkout, so a pull request may hold more mutants. Since 2026-12-22 every mutant's tests run with `cargo test` and stop at the first failing test ([ADR-0054](adr/0054-cargo-test-with-fail-fast-for-every-mutant.md)), replacing cargo-nextest ([ADR-0042](adr/0042-mutation-tests-with-nextest.md), [ADR-0053](adr/0053-cargo-test-for-fast-mutation-suites.md)); local Linux samples of 776 mutants took 41 % less time with the same outcomes, and the effect on Windows and macOS is not yet measured in CI. Since 2026-12-23 test builds of one crate reuse the workspace build through the dev-only crate `koma-features`, dependencies carry no debug information, and `koma-render` with `naga`, `wgpu-core` and `wgpu-hal` is built with `opt-level = 1` ([ADR-0055](adr/0055-shared-test-build.md)); measured on Linux only.

## Next action
Phase 1 step 6 (`koma-subs`) has completed 6a and 6b ([6a plan](superpowers/plans/2026-12-20-phase1-step6a-subtitle-parsers.md), [6b plan](superpowers/plans/2026-12-20-phase1-step6b-libass.md), [ADR-0052](adr/0052-subtitles-rendered-through-libass.md)). 6c is implemented (see [Now](#now) for what is merged). Next: merge what is left of 6c, then 6d (`koma-render` subtitle pass and `koma-viewer` wiring, plus owner visual check V-97). The [step 6 design](superpowers/specs/2026-12-20-koma-subs-step6-design.md) is written and reviewed. The owner's visual check of 5a and 5c is recommended before step 11 (the player), on both displays (see [Waiting on the owner](#waiting-on-the-owner)). The owner chose on 2026-12-19 to keep the roadmap's phases: HDR10+ and Dolby Vision stay in phase 2, EWA-Lanczos and FSR 1 in phase 3. Until the Windows and macOS parts of S1 and S4 have run
([session plan](superpowers/plans/2026-12-07-spikes-s1-s4-windows-macos.md)), ADR-0005 stays Proposed, no step builds the Windows or macOS hardware-decode hand-off, and step 4 leaves Windows and macOS multichannel output open. Packaging Koma's FFmpeg build and the sound output in every package format (ADR-0038, ADR-0037) is a task of its own before step 11. Spike S6 (SMB) comes before step 10.

## In flight
- **macOS CI is temporarily off** (2026-12-23, owner request), until the owner asks to turn it back on: `gate / macos`, `mutants / macos` and `package / macos` do not run and are not required, so nothing checks the macOS build, gates, mutants or installer on pull requests or pushes to `main`. To restore, uncomment the macOS matrix entries in `ci.yml` and `package.yml` and add the three checks back to the "main protection" ruleset (`.github/rulesets/main-protection.json` still lists them).
- Phase 1 step 6c ([plan](superpowers/plans/2026-12-22-phase1-step6c-subtitle-playback.md)) is complete: all eight pull requests are merged.
- The mutation gate runs the mutated module's tests first ([ADR-0056](adr/0056-mutated-module-tests-first.md), 2026-12-23): 50 `koma-render` mutants went from 26 s to 9 s of test time on Linux with the same outcomes. CI has to show the effect on Windows.
- `cargo deny` no longer reports duplicate crate versions or the unused `libfuzzer-sys` licence exception ([ADR-0058](adr/0058-duplicate-versions-listed-on-demand.md), 2026-12-23); `cargo tree -d` lists duplicates.
- The `koma-player` wake-up tests check a flag instead of timing a thread park, which may return early and failed
  once on Windows (2026-12-23).

## Waiting on the owner
Open owner rows of the [verify register](verify-register.md):
- V-01: the MacBook Air runs macOS 26 or later.
- V-03: MacBook Air display, EDR headroom and refresh rate.
- V-04: can the Odyssey G40B be connected to the Windows PC for HDR tests.
- V-32: SignPath Foundation accepts binaries with Slint's Royalty-free terms.
- V-34: cost and terms of the commercial Slint licence (only if option 3 is picked).
- V-51: Flathub verification if the repository moves to an organisation.
- V-52: Windows signing provider and Microsoft Artifact Signing eligibility.
- V-75: record the Windows PC's display in the hardware matrix.
- V-84: a Mac with only the Xcode command line tools lets bindgen find libclang.
- Say whether the tone example (`cargo run -p koma-audio --example tone`), played on the laptop's speakers on 2026-12-12, came from the left before the right.
- V-87: listen to speech and music on real speakers at 0.25× to 2× (`cargo run --release -p koma-player --example play -- <file> --speed 250`, up to `--speed 2000`), and run the same example once on battery power. Plan 4b's last two checks wait for this.
- V-97: judge the subtitle style tokens (`subtitle-white` #FFFFFF, `subtitle-yellow` #FFE27A, `subtitle-outline` #000000 @ 85%, `subtitle-box` #0C0609 @ 75%, 5 px outline, 24/32/42 em at the 1080-line reference) over real video in the owner's visual check in phase 1 step 6d/11.
- Combined step 5a and 5c visual check (step 5 design §5.7, run with dynamic peak on per §7.8), moved after step 5c so it is done once, recommended before step 11 (the player), on both displays: under the owner's delegation of 2026-12-20 Claude decided that `REFERENCE_WHITE` 0.9 and `KNEE` 0.75 stay (no measurement shows a problem) and that the glow levels and the glass look follow the mock-up; run `koma-viewer` on the 4K Jellyfish sample, an SDR film and `crates/koma-ffmpeg/tests/media/hdr10-meta.mkv` and `hdr10-cuts.mkv` on both displays (the 165 Hz AMD panel and the 240 Hz NVIDIA Odyssey) and judge colour, highlights, banding and motion; the owner may also judge with their own HDR films (their names stay out of the repository); compare dynamic and static peak with `D`; watch the cuts, the slow highlight and the flashes of `hdr10-cuts.mkv`; judge each glow level (`A`, or `--glow`) against the mock-up; and judge the glass test panel (`G`, or `--glass`) against the mock-up's blur.
- Run the Windows and macOS parts of spikes S1 and S4 on the owner's machines ([session plan](superpowers/plans/2026-12-07-spikes-s1-s4-windows-macos.md)):
  deferred by the owner on 2026-12-09 until they have access to the machines again. They come before ADR-0005 is
  accepted, before the Windows and macOS hardware-decode paths are built and before Windows and macOS multichannel
  output is settled in `koma-audio`.

## Deferred findings
Phase 1 step 6d, pull request 6d-1a (2026-12-23):
- The `koma-render` tests now open one Vulkan instance, because a second one crashed the Vulkan loader in CI ([crate README](../crates/koma-render/README.md#how-to-test)); the three `koma-player` tests that need a GPU share one device since 6d-1b (closed, [ADR-0057](adr/0057-one-test-device-from-open-device.md)).

Step 6c, pull request 6c-8 (2026-12-22):
- After a seek into unread parts of a file, a cue that began before the seek's keyframe is missing until the next cue.
- Subtitle times after an MPEG-TS time jump use the correction of the sound and picture read so far.
- A negative subtitle delay longer than the demuxer's read-ahead shows cues late.
- A film of several files uses the fonts of the first part opened.
- A full-frame bitmap of noise that changes every frame takes about 98 ms to compose into a 3840 × 2160 canvas, against 41.7 ms for a 24 fps frame, so such an animation would show late pictures; a single full-frame cue takes longer than two frame intervals (83 ms) too. `READY` stays 2: no ring size helps a sustained load above one frame interval, and a single cue is normally drawn ahead in steady playback ([results](testing/performance.md#step-6c-subtitle-render-time-2026-12-22)). If real files need it, compose only what changed or scale on the GPU in 6d.
- A full-frame animated PGS track shows blanks once the 64 MiB of decoded pictures are full. Later: stop decoding there instead of keeping cues without their pictures.
- The 96 `koma-player` mutants of plan task 12 are kept in one pull request, above the cap of about 75; the macOS shards of the mutation gate may run near the 900 s budget.

Step 6c, pull request 6c-7 (2026-12-22):
- A sidecar read that ignores its interrupt holds the subtitle thread, which is not replaced: no subtitles show, also for later films, until the player is dropped.
- The commands to a held subtitle thread pile up in its mailbox, and each new film's command keeps that film's subtitle store, with its packets (up to 32 MiB) and fonts (up to 64 MiB).

Step 6c, pull request 6c-6 (2026-12-22):
- A style change reads the file of a non-ASS sidecar again, so it fails when the file is gone by then.
- Each command that reaches the subtitle thread restarts a slow sidecar read at byte 0. This matters once there are network sources.

Step 6c, pull request 6c-5 (2026-12-22):
- 101 mutants in one pull request, above the cap of about 75 `koma-player` mutants; the macOS shards of the mutation gate may run near the 900 s budget.

Step 6c, pull request 6c-3 (2026-12-22):
- In a file whose times jump (MPEG-TS), subtitle lines read after a jump and before picture or sound have closed it can all get one start, at the end of what was read. Each line takes a copy of the jump correction, so none learns from the one before. A later reading of the same packet replaces its start. A repeat of the same content with the same file times replaces the first copy until it is read again.

Step 6c, pull request 6c-2 (2026-12-22):
- `compose_bitmaps` takes about 38 ms for one opaque full-frame image scaled to 4K and 100 to 118 ms for one of noise, and grows with each overlapping image; a 24 fps frame lasts 41.7 ms. Plan task 13 measured it, see 6c-8 above.
- No caller passes sidecars to the player until step 6d.

Step 6c, pull request 6c-1 (2026-12-22):
- V-102 closed: `koma-ffmpeg` decodes subtitles, tested with a hand-written PGS stream, `subs-bitmap.mkv` (PGS, VobSub, DVB) and `subs-movtext.mp4`, including a display set split over several packets.
- VobSub stores its end time in units of 1,024 ticks of 90 kHz, so FFmpeg reads the clip's 600 ms cue as 591 ms.
- No MPEG-TS clip with subtitles is tested; a PGS display set split over several packets is covered through the `sup` demuxer only.
- The subtitle reading and decoding added to the `demux` fuzz target has only been run on its seed inputs.

Step 6b completion (2026-12-22):
- Bitmap canvas blending with bilinear scaling was deferred to step 6c and is done in 6c-2 (`SubtitleCanvas::compose_bitmaps`).
- The three carried libass 0.17.5 upstream patches remain until libass 0.17.6 ships. The Flatpak libass entry is a build module only (phase 1 installers bundle no native libraries; V-44).
- Fontconfig first-cache cold render measured 696.29 ms (warm 7.37 ms) on 2026-12-22 on Ubuntu 26.04.1 / Ryzen 7 7840HS with `/tmp/opencode/koma-fontconfig/fonts.conf` (`tests/first_render.rs`, V-103 closed); `Session::new` must stay off the UI thread.
- `colour.rs` note from PR #85 review: composing `f64` maps once vs an 8-bit intermediate can differ by up to 2 codes on extreme inputs (`[0, 255, 102]` BT.601 TV → BT.709 TV), whereas ADR-0052 text mentions ≤ 1 code.
- `ass_writer.rs` was left untouched; libass 0.17.5 `ass.c:503-507` trims trailing `' '`, `'\t'` and `'\r'` from `Dialogue:` lines (verified by the 64-case round-trip proptest, V-95 closed).
- V-100 (GPG fingerprints on the projects' own key pages) remains Open.

Step 6a, pull request 6a-4 (2026-12-21):
- ADR-0026's "fuzz target when a parser is written" rule is met by the shared PR 6a-4 because the fuzz manifest is one file; all five subtitle targets land together there ([ADR-0026](adr/0026-security-model.md)).

Glow cost follow-up, pull request #71 (2026-12-20):
- **Exact box average kept.** Quarter sampling (sum only pixels with even x and y) would cut the real-frame glow-on GPU sum p50 cost to about +0.06 ms, but it errs by up to 6 codes on 4K footage with up to 4 codes of frame-to-frame change (about 2 to 3 codes after the Balanced level 0.5), by 23 codes on SD footage, and by up to about 105 codes on synthetic 320 × 240 test clips, visible as flicker in the bars; the owner's "not noticeable" condition fails ([performance](testing/performance.md#glow-cost-follow-up-2026-12-20), [step 5 design §9](superpowers/specs/2026-12-13-koma-render-step5-design.md#9-open-items)).
- **Ambient-cell hoist kept.** Cells are found per row and column instead of per pixel; with real 4K VA-API frames on the AMD 780M at p50 the glow cost falls from +0.52 to +0.43 ms in table C (convert 2.548 → 2.464 ms), while a later session (table D) gives +0.63 ms (hoist off 1.833, hoist balanced 2.461), so the cost is quoted as +0.43 to +0.63 ms p50; glow off is unchanged (convert p50 2.029 → 2.030 ms). That is over the 0.25 ms per-feature budget and is accepted by the ruling because the only cheap reduction (quarter sampling) flickers; its cause is not known. GPU sum p99 with glow is 7.47 ms, above the 6.06 ms period of the 165 Hz AMD panel (a redraw at every refresh can miss there) and far inside the 33.4 ms period of the 29.97 fps video.
- **V-92 stays open (P010 SDR reproduces the glow cost).** The cost reproduces in the A2 session on the synthetic P010 SDR frame (`semi10-sdr-glow` against `semi10-sdr`: +0.83 ms convert p50, 1.417 → 2.244 ms), but not on NV12 SDR (section B) or on P010 PQ in the A2 session; the `semi-pq` baseline moved between sessions (convert p50 1.182 ms in table B, 2.328 ms in A2), so the P010 PQ no-rise result is qualified as in the A2 session; RADV shader statistics rule out register pressure (both convert compute shaders use 32 VGPRs and 108 SGPRs, no spilled registers, no scratch, 5120 bytes of LDS, about 1000 instructions), so the cause is not known. The exact box average stays (quarter sampling flickers); the ruling is unchanged.
- **V-93 not reproduced.** In 28 runs on the RTX 4060 with clocks logged (P0, 2010 MHz graphics; memory 7001–8001 MHz), the slow convert p99 mode (about 1.2 ms) never appeared with either build; with glow, glass and dynamic peak on, convert p99 rises 0.11 ms and convert + scale p99 about 0.18 ms, within the 0.25 + 0.1 ms per-feature budget. Closed as not reproduced; the cause of the earlier runs is unknown.
- **V-88 confirmed on Linux Vulkan for both GPUs** ([ADR-0051](adr/0051-slint-backdrop-blur-in-encoded-srgb.md)): reading Slint's source (2026-12-19) shows Slint picks a `UNORM` surface on Linux (`wgpu_30_surface.rs:104-113`); on Linux Vulkan for both GPUs the spike measured that `Rgba8Unorm` and `Bgra8Unorm` match the encoded Gaussian reference of a hard edge under Slint 1.19.1's `backdrop-blur: 8px` within 1 code (73 codes from the linear one) and that the white half stays 255 up to the window edge. Windows (DX12) and macOS (Metal) are open as V-94; the spike lived in the git-ignored `spikes/` folder and is not committed.
- **FXC/DXC measured; stay on FXC.** On Windows CI (`windows-latest`, alternating, 162 `koma-render` tests) DXC took 80.6 s and 82.2 s against FXC's 111.4 s and 106.9 s, saving about 27 s of 107–111 s (25 %); tests that build a `Renderer` drop from about 10 s to 5–7 s, while the slowest WARP-bound tests do not change. Koma uses FXC anyway (wgpu's `Dx12Compiler::Auto` falls back to FXC; `WGPU_DX12_COMPILER` is read by `Dx12Compiler::from_env` and `BackendOptions::from_env_or_default` and Slint calls the latter, but Koma builds its own instance with default backend options (`new_without_display_handle`) and hands Slint `WGPUConfiguration::Manual` (`crates/koma-viewer/src/gpu.rs`); checked 2026-12-20). Windows CI is inside the 900 s budget; moving to DXC needs shipping `dxcompiler.dll` and `dxil.dll` or `static-dxc` with an ADR and a `deny.toml` licence exception. Revisit when a Windows shard nears 900 s, or when first-frame shader compilation is measured on the owner's Windows PC.
- Decided by Claude under the owner's delegation of 2026-12-20.

Phase 1 step 5c, pull request #70 (2026-12-20):
- The RTX 4060 misses the 0.25 + 0.1 ms per-feature budget at p99 with the glow on: convert p99 is about 1.2 ms in most runs (0.64 in some) against 0.52 ms off, so convert + scale p99 rises about 0.7 ms, although the whole draw stays at 1.8 ms p99 within the 3 ms budget. The cause is not known; a clock or power-state effect is suspected (then open as [V-93](verify-register.md); bimodal per run). An A/B of the code before and after the per-lane ambient sum change (5 runs each, alternating) gave the same numbers, so it only shows that the per-lane change did not cause it, and the effect predates the per-lane change ([performance](testing/performance.md#step-5c-passes-ambient-light-glass-and-the-viewer-2026-12-20)). Resolved 2026-12-20: V-93 was not reproduced in 28 runs; see Glow cost follow-up, pull request #71, above.
- **Owner decision, resolved 2026-12-20:** on the AMD 780M with real 4K VA-API frames (semi-planar convert), glow Balanced raises convert p50 by 0.69 ms (1.84 → 2.54) and p99 by 0.39 to 0.87 ms across three runs, over the 0.25 ms budget, while the synthetic planar frame meets it after the per-lane sums. Not explained yet: the remaining candidate is the semi-planar convert itself (register pressure or occupancy with summing on) (then open as [V-92](verify-register.md)); the 4K Jellyfish sample has no colour tags, so it is treated as SDR and SDR frames count no histogram, and the flush pattern depends only on cell geometry, the same as the synthetic 3840 × 2160 frame. A semi-planar synthetic case in the `measure` example would separate the causes. Spec 7.7: a cheaper reduction is chosen only if it shows no shimmer; the owner decides. Resolved 2026-12-20: V-92 stays open (in the A2 session the cost reproduces on the synthetic P010 SDR frame, +0.83 ms convert p50; the `semi-pq` baseline moved between sessions, convert p50 1.182 ms in table B and 2.328 ms in A2, so the P010 PQ no-rise result is qualified as in the A2 session; RADV shader statistics rule out register pressure, cause not known), and the exact box average is kept because quarter sampling flickers; see Glow cost follow-up, pull request #71, above (real-frame cost +0.43 to +0.63 ms at p50 after the hoist, over the 0.25 ms budget and accepted because quarter sampling flickers, GPU sum p99 with glow 7.47 ms against the 6.06 ms 165 Hz period and 33.4 ms video period).
- V-88 was open ([V-88](verify-register.md)): a 2026-12-20 attempt could not read back the composited Skia surface of a `koma-viewer` window on GNOME Wayland (it needs the interactive screenshot portal, no non-interactive readback exists in the viewer, and Slint's headless testing backend uses the software renderer); the owner's visual check compares the glass panel against the mock-up. Resolved 2026-12-20: confirmed on Linux Vulkan for both GPUs ([ADR-0051](adr/0051-slint-backdrop-blur-in-encoded-srgb.md)); Windows and macOS remain open as V-94.
- Since #70, `koma-viewer`'s `gpu_sum` adds all five pass pairs (5a/5b figures added three; the ambient-sum and glass pairs are about 0 when off), so the totals are not comparable to the 5a/5b tables without noting it.
- `hdr10-cuts.mkv` is 4 s (96 frames), not the plan's 3 s: three flashes 0.5 s apart do not fit after 2.5 s of segments.

Phase 1 step 5c, pull request 5c-4 (2026-12-20):
- Windows CI runs the `koma-render` GPU tests on WARP, a CPU rasteriser, and every mutant re-runs them, so #69's Windows gate shard took 946–983 s with 21 mutants. The owner chose faster tests on CPU adapters: the GPU tests now use smaller pictures that keep every case (partial tiles, both ambient sum paths, bars, odd sizes), 5.7× faster on a 2-core lavapipe. No ambient cell now spans three convert tiles (only 4K did; same loop). The glass refusal tests stay slow on WARP because each case builds a `Renderer`; check the Windows shard times on the next pull requests that touch `koma-render`.
- **Owner decision (2026-12-20), resolved:** the DX12 shader compiler could have been the remaining cost. Koma enables wgpu's `dx12` without `static-dxc` and ships no `dxcompiler.dll`, so wgpu probably falls back to FXC ("old, slow and unmaintained"), on Windows CI and in the app (first-frame shader compilation). First measure: one Windows CI run with `WGPU_DX12_COMPILER=fxc` and one with `dxc` (DXC 1.8.2502 or later on the PATH), comparing baseline test times. Only if FXC is confirmed as the cost, move to DXC; building it in (`static-dxc`) needs an ADR and a licence exception, because DXC's licence is NCSA-style and `deny.toml` allows NCSA only for `fuzz/`. Probe result (2026-12-20): stayed on FXC — DXC saved about 27 s of 107–111 s on Windows CI and CI is inside the 900 s budget; see Glow cost follow-up, pull request #71, above, for the numbers and the revisit condition.
- `glass::check` validates size, format and usage, as spec §7.6 names, but accepts a glass texture with several mip levels or array layers, multisampling or a non-2D dimension; wgpu would then fail validation after recording starts. The picture target's check has the same gap. Callers make plain 2D textures; tighten both checks together later.
- No test reads back the glass after a `draw_gpu` (hardware frame) draw; the path shares `scale_and_output` with the tested `draw`. The owner's visual check after 5c covers it.
- The glass passes' cost is within budget on both GPUs (spec §9: at most 0.6 ms on the 780M and 0.3 ms on the 4060): the glass backdrop p99 is 0.490 to 0.576 ms on the AMD 780M and 0.239 to 0.246 ms on the RTX 4060 on the synthetic 4K frame; in the viewer it is 0.338 to 0.358 ms on the AMD 780M and 0.096 ms on the RTX 4060 ([performance](testing/performance.md#step-5c-passes-ambient-light-glass-and-the-viewer-2026-12-20)).
- The glass reference tolerance assumes 8-bit sub-texel filtering precision and explains a measured bias of about −0.1 code by round-toward-zero `f16` writes; neither is checked against the Vulkan spec ([V-91](verify-register.md)).

Phase 1 step 5c, pull request 5c-3 (2026-12-19):
- The ambient sums added four contended workgroup atomics per pixel to the convert pass; the per-lane sums of commit `perf(render): sum ambient light per lane first` (2026-12-20) brought the AMD 780M synthetic glow-on convert + scale p99 rise from 1.10 to 1.43 ms down to 0.23 to 0.25 ms, within the 0.25 + 0.1 ms budget. With real VA-API frames the AMD 780M still pays +0.69 ms at convert p50 (owner item above), and on the RTX 4060 the glow-on convert + scale p99 rise of about 0.7 ms misses the per-feature budget at p99 (cause not known; a clock or power-state effect is suspected, [V-93](verify-register.md)) and predates the per-lane change ([performance](testing/performance.md#step-5c-passes-ambient-light-glass-and-the-viewer-2026-12-20)). Resolved 2026-12-20: the hoist leaves +0.43 to +0.63 ms p50 on the AMD 780M, over the 0.25 ms per-feature budget and accepted because quarter sampling flickers, and V-93 was not reproduced; see Glow cost follow-up, pull request #71, above.
- The glow path through `draw_gpu` (hardware frames) shares `run_convert` but has no test with hardware frames; the owner's visual check after 5c covers it.

Phase 1 step 5c, pull request 5c-2b (2026-12-19):
- Under `VK_LAYER_KHRONOS_validation`, both convert shaders report `VUID-StandaloneSpirv-None-10684`, because naga 30.0.2 decorates the workgroup histogram array with `ArrayStride` (gfx-rs/wgpu#7696). RADV and NVIDIA run the shaders and count exactly. Re-check on every wgpu upgrade ([V-90](verify-register.md)).
- `VUID-vkCmdDraw-None-09600` appears 10 times per `play --hw` run. It is already there before 5c-2b (on 3299d43's Task 3 code), so its cause is older. It has not been investigated.
- On the RTX 4060 the compute convert costs up to 0.06 ms p99 more than the 5a fragment convert when nothing is counted. It is kept for every draw (spec §9 [Call]).

Phase 1 step 5c, pull request 5c-1 (2026-12-19):
- Spec §7.4 names two cut thresholds, but gives frames below the lower one (`CUT_LOW`, 0.03) and frames between the two the same behaviour: averaged in, unable to start a cut. `peak` therefore decides with `CUT_HIGH` alone and keeps `CUT_LOW` as a documented constant with no effect. If the owner meant the band to behave differently (for example, not easing the peak there), the tracker needs a small change.
- `PeakTracker::update` does not guard against `NaN` stats; its only producer, `FrameStats::from_histogram`, cannot give one. The GPU glue of 5c-2 must feed it nothing else.
- `readback::Ring` indexes its slots directly; an index that `acquire` did not return panics. 5c-2's map callbacks must carry the index `acquire` gave.

Phase 1 step 5b, Task 8 (whole-branch review, 2026-12-19):
- The Vulkan import cache drops a pool's textures only when the next pool's first frame arrives, so after a film closes it can hold textures whose images FFmpeg has freed. `koma-viewer` drops its renderer before the `Player`; `koma-app` must do the same, or the cache must evict when the pool is freed.
- `koma-viewer`'s `window.rs` calls `Player::defer_release` after every submitted hardware draw; the rule is wiring in a coverage-excluded file, so no test fails if it goes. `koma-app` should put draw and release behind one tested call.
- AMD 780M misses the 3 ms GPU budget on 4K Bicubic (p99 about 6 ms, at the 165 Hz period); measure again with the 5c passes (step 5 design §7.7) and revisit with the phase-3 scalers.

Phase 1 step 5b, Task 7 (whole-branch review, 2026-12-18):
- `koma-player`'s tests check that a staged `Slot` is there, not that its bytes match `source_frame` (plan Task 7 Step 1); `koma-render`'s staging tests cover the bytes.
- The in-flight ring holds up to 16 frames while `EXTRA_HW_FRAMES` counts 3 in flight; a renderer that keeps more submissions open can run the decoder's surface pool dry.

- **Rendering without a GPU (owner, 2026-12-13):** when no hardware GPU API is available, Koma must still play by rendering on the
  CPU, through a software GPU (WARP on Windows, lavapipe on Linux; every supported Mac has Metal) instead of only showing the message box
  of [platforms](platforms.md#when-a-requirement-is-not-met). Not in step 5a; designed with the GPU selection of 5b or with safe mode in
  step 11, whichever comes first, after measuring what a software GPU can play.
Phase 1 step 4b (measurements, 2026-12-13):
- Measure the engine on battery power.

Phase 1 step 5b (hardware decoding measurements, 2026-12-16):
- With hardware decoding, 4K open (118–176 ms), keyframe seeks (47–63 ms) and NVIDIA Vulkan Video exact-seek median (454–470 ms) meet their budgets; NVIDIA exact-seek worst (558–567 ms) and AMD VA-API exact seeks (614–620 ms median, 753–764 ms worst) still miss the 500 ms budget. FFmpeg's VA-API and Vulkan decoders ignore `skip_frame` (`AVDISCARD_NONREF`), so every picture from the 7–8 s keyframe to the target is decoded; skipping compressed non-reference pictures before the hardware decoder would need slice/picture-header parsing and is left for later.

Phase 1 step 4b (threads, 2026-12-13):
- After a panic of the engine thread the `Player` reports `Error(Failed)` and takes no more commands. Starting a new engine in its place needs the epochs to go on counting, because the picture queue forgets by epoch; until then `koma-app` must make a new `Player` (review of pull request 4b-5).
- After a seek back to 0 in MPEG-TS, FFmpeg starts at the first picture, so the sound before it is not heard again. It takes a recording that begins in the middle of a group of pictures, and at most the length of that group is lost; opening the file anew would fix it.
- A picture that starts exactly where a part starts and claims to last 2 ms or less is dropped (`Playing::sort` in `video.rs`); read in the review of pull request #31, not seen in a file.

Phase 1 step 4 (design, 2026-12-12):
- Night mode: the UI spec lists it in the audio settings and nothing defines it. Define it before the settings are built (step 11).

Phase 1 step 3b, PR 3b-6 (whole-branch review, 2026-12-12):
- Step 4 or 5: `libdav1d` row padding may be uninitialised under `plane`'s `&[u8]` (V-85, see the [koma-ffmpeg README](../crates/koma-ffmpeg/README.md#invariants)).
- CI: the gate never builds `--features fuzz` or `fuzz/`; `fuzz/Cargo.lock` is covered by neither Dependabot nor the `cargo deny` advisories; the FFmpeg restore, build and save steps are copied three times (a composite action later).
- Tests: no end-to-end test of FFmpeg's generic stream-limit message (`streams-257.mkv` reaches the Matroska one); `send_packet` after `send_end_of_stream` is untested; the test helper `decode()` turns a read error into the end of the file; the zero padding of short input in `samples.rs` is unpinned; no end-to-end test decodes a negative pts.

Phase 1 step 3b, PR 3b-3 (plan, 2026-12-10):
- Forward FFmpeg's log to `tracing` with redaction (ADR-0028); `koma_ffmpeg::init()` silences it for now and only notices the stream-limit message.

Phase 1 step 3b, PR 3b-1 (whole-branch review, 2026-12-10):
- Step 4: `koma-player` must not block stop, seek or shutdown on a local open, read or size call; see the [koma-sources README](../crates/koma-sources/README.md).

Phase 1 step 3a (whole-branch review, 2026-12-10):
- Add a Windows post-install check that `lib/avcodec.lib` exists (`link_check` is `None` on Windows).
- A UNC workspace path becomes `\\server\share\...` and `msys_path` cannot convert it; unsupported, could be refused next to the whitespace check.
- Style and wording: vague "not a small number" pin message; no empty check on `dav1d.options`; `words(&["-S"])` and `step()` against literals; curl hint wording; MSYS2 probes run before `MSYSTEM` is set; `map(String::as_str)` duplication; the separator is inferred from the root; `normalize` drops `..` above the root; dead `Err` channel in `build`; magic command counts in the gates tests; the dev shell is entered on a CI cache hit; `vswhere` without `-products` or `-requires`.

Phase 1 step 2, from the [final whole-branch review on PR #11](https://github.com/adhupraba/koma/pull/11#issuecomment-7464444586):
- `Debug` of `VPath`, and of `Segment`, `Chapter`, `Track` and `Playable` through it, prints paths and titles; log them
  only through ADR-0028's `Redacted` wrapper once it exists.
- The time-base round-trip property draws denominators from 1 000 only; bound the ticks per base to bring back 1/1,
  1/25 and 1/30. Its regression file keeps a seed of the abandoned strategy.
- Step 10: decide whether `StaleNetworkFileHandle` and `ResourceBusy` map to `SourceError::Unavailable`.

Step 4a (`koma-audio`):
- When `koma-app` links `koma-audio`: the `.deb` depends on `libasound2t64`, the Flatpak gets `--socket=pulseaudio` (ADR-0037), and V-76.
- ALSA without a sound server, and the channel order on real 5.1 and 7.1 devices, have not been tried.

Plan 1b: labelled items (M2 to M14) come from the [final whole-branch review on PR #7](https://github.com/adhupraba/koma/pull/7#issuecomment-7459479057), the others from the plan's per-task reviews:
- SBOM covers the host target only (`--target all`, M2).
- Check that every seeded cargo-packager tool exists after seeding (M3).
- A previous Windows install can satisfy the installed-file check on a developer machine (M5).
- `koma` reads arguments with `std::env::args`; switch to `args_os` when paths become arguments (M6).
- PowerShell paths break on a user name with an apostrophe (M7).
- Uncached release builds before the first public release (M8).
- `tools::seed` is unused outside tests (M9).
- DMG has no Applications link and the app is not stapled inside (M12).
- `koma.flatpak` has no version in its name (M14).
- sign-windows: add a test for an empty password with the other variables set, and keep the `io::ErrorKind` when signtool cannot start.
- check-identity parsing: unreadable files are reported as missing, `id:` is matched at line start, metainfo `<name>` is matched as text.
- cargo-packager is compiled on a cache miss.
- PFX and signtool paths are passed through `GITHUB_ENV` (paths, not secrets).
- release-check reports every git failure as "not on origin/main".
- The notarytool submission id is parsed with sed.
- Weak negative assertion in `empty_signing_identity_signs_ad_hoc`.
- `System::remove_dir_all` no longer removes files (callers pass folders).

Plan 1a (from the plan's reviews; merged in [PR #2](https://github.com/adhupraba/koma/pull/2)):
- Exclusion-glob matchers disagree on a trailing `dir/**`.
- Heading-slug edge cases (`_emphasis_`, entities, closing hashes, image alt text).
- Checkout `persist-credentials` in ci.yml.
- Spec wording "list ≡ exclusion regex".
- Tool versions in CONTRIBUTING are not pinned.

## How to update this file
- Update it in the same pull request as the change it describes.
- Keep "Now" and "Next action" current.
- "In flight" lists open pull requests and the active plan with its task number.
- Remove a deferred finding when it is fixed.
- Inside a plan, each task's commit ticks that task's checkboxes in the plan file, so the plan plus `git log` show the resume task. The git-ignored `.superpowers/` ledgers are local scratch, not the record.
