# Performance budgets and measurement

Implements [design doc §10.5](../superpowers/specs/2026-12-01-koma-design.md#105-performance-budgets). Spike S2 recorded
the first Linux numbers (2026-12-06, [ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md#spike-results); spike S7 recorded
early ones in [ADR-0025](../adr/0025-video-and-ui-composition.md)); after that every release is measured on the owner's hardware
([hardware matrix](hardware-matrix.md)).

## Budgets
Values marked **[Call]** are Claude's starting proposals; spikes may adjust them with the owner's agreement.

| Area | Budget | How it is measured |
|---|---|---|
| UI frame pacing | zero missed vsyncs at native refresh in the S2 scenario, met by `koma-ui` on each tier-1 machine's display (the 165 Hz panel and the 240 Hz Odyssey on Linux, the Windows PC's display, the MacBook Air's panel) as the exit criterion of phase 1 step 11 ([ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md#decision)); 120 fps floor on high-refresh displays | frame-interval histogram per OS |
| UI-thread work | ≤ 2 ms per frame at p99 at 240 Hz **[Call]**; in phase 1 every video frame is a UI frame, so this budget also protects playback | processor time of the UI thread per frame (`cargo xtask perf`, [definition](#step-11-pull-request-9-frame-times-with-real-cards-2027-01-01)); time spent waiting is not in it |
| Playback cadence | zero dropped or repeated frames beyond the display-rate policy in 10 min of 4K HEVC 10-bit | renderer statistics (the HUD's dropped-frame counter) |
| Idle | no redraws while nothing animates and nothing plays; CPU < 1 % **[Call]** | redraw counter; OS CPU sampling |
| Start-up | first interactive frame ≤ 1.5 s cold, ≤ 0.8 s warm **[Call]** | timestamp from process start to first presented frame |
| Open to first video frame | ≤ 500 ms local, ≤ 1.5 s SMB on wired LAN **[Call]** | command to first presented frame |
| Seek | keyframe seek ≤ 150 ms; accurate seek on release ≤ 500 ms for local 4K HEVC **[Call]** | command to first presented frame at the target |
| Library queries | shelf query p95 ≤ 10 ms at 10,000 items and ≤ 30 ms at 50,000; search results ≤ 50 ms p95 at 50,000 **[Call]** | the example `measure` of `koma-db` on generated databases ([results](#library-queries-2026-12-24), [step 11](#library-queries-of-step-11-2026-12-29)) |
| Scanning | ≥ 20 files/s parse and probe on a local SSD **[Call]** | scan of a generated folder tree |
| Memory | RSS ≤ 400 MB browsing a 10,000-item library **[Call]** | OS memory sampling |
| VRAM | artwork texture cache ≤ 256 MiB **[Call]** | cache byte counter |
| Playback cost | CPU ≤ 10 % of one core for 4K HEVC 10-bit with hardware decoding **[Call]** | OS CPU sampling during the 10-minute test |
| Package size | recorded per release; a budget is set after the first packaged build | artefact sizes |

## Measurement protocol
- **Conditions:** release build; mains power; display at its native refresh rate; other applications closed;
  three runs, median reported, worst run kept.
- **Frame timing per OS:** PresentMon on Windows, Core Animation/Metal presentation timestamps on macOS, the
  Wayland presentation-time protocol on Linux (works, 2027-01-01: every frame of every run was answered); the
  Windows and macOS tools **[Verify]** in phase 1 step 11 (V-26). Slint's
  Windows and X11 frame timer rounds the refresh period down to whole milliseconds (4 ms at 239.76 Hz, `i-slint-backend-winit-1.19.1/frame_throttle.rs:13-28, 53-61`),
  so intervals are judged against vsync, not against the timer.
- **Tooling:** `cargo xtask perf [--save <class>]` ([xtask README](../../xtask/README.md), Linux only so far) runs the
  scripted scenes three times and, with `--save`, writes the table to a committed baseline file per machine class
  (`docs/testing/perf/<class>.md`, for example [`linux-laptop-amd`](perf/linux-laptop-amd.md)), never with personal
  machine names. It opens a normal window and takes about 4 minutes; the desktop and the pointer are left alone, Koma
  is closed and `DRI_PRIME` picks the GPU; `KOMA_PERF_FULLSCREEN` makes the window full screen. Check the GPU in the table: a wrong one is not the machine class's.
- **CPU-only benchmarks** (parser, scheduler, database queries) run in a scheduled CI job against the stored
  baseline; a regression of more than 15 % **[Call]** fails that job, not the commit gate, because shared runners
  are noisy. GitHub-hosted runners have no GPU, so GPU budgets are measured only on the hardware matrix.
- **Examples:** `cargo run --release --example …` activates dev-dependencies, so an example is built with the unified
  third-party features of `koma-features` ([ADR-0055](../adr/0055-shared-test-build.md)); the program and its packages
  are not.

## Results
### Engine without a window, software decoding (2026-12-13)
`cargo run --release -p koma-player --example play` on the Linux development laptop (AMD Ryzen 7 7840HS, mains power), with a virtual sound device.
The film is a public 4K HEVC 10-bit sample of 30 s at 120 Mb/s, without sound, whose keyframes lie 7 to 8 s apart. The times end when the picture is
ready for the display, not when it is presented.

| What | 4K sample | Budget | H.264 320×240 clip with AAC |
|---|---|---|---|
| Open to the first picture | 285 to 320 ms | 500 ms | 9 to 10 ms |
| Keyframe seek (a drag), median and longest of 10 | 250 to 279 ms, 363 ms | **150 ms: missed** | not measured |
| Exact seek, median and longest of 10 | 1.4 to 1.6 s, 2.9 s | **500 ms: missed** | 3 to 4 ms, 4 ms |
| Waits for data at 0.25×, 1× and 2× | none | none | none |
| Pictures skipped in the 4K runs | 0 to 4 in 102 to 734 | none | 0 |

An exact seek decodes every picture since the keyframe, here up to 250, and software decodes about 90 of them in a second. FFmpeg's own command-line tool
was no faster on the same stretch, so the limit is the decoder and not the engine. Measure both seeks again with hardware decoding (phase 1 step 5).
Battery power has not been measured yet.

### GPU render passes and 4K upload (2026-12-14)
`cargo run --release -p koma-render --example measure` on the Linux development laptop (AMD Ryzen 7 7840HS / Radeon 780M RADV Mesa 26.2.4 with `DRI_PRIME=0`, NVIDIA GeForce RTX 4060 Laptop GPU driver 595.112.07 with `DRI_PRIME=1`; mains power).
Synthetic 3840 × 2160 10-bit 4:2:0 HDR10 PQ frame (~24.9 MB) rendered into a 2560 × 1600 `Rgba8Unorm` target, 600 frames after 30 warm-up frames.

| GPU & mode | Scaler | Upload / video write (p50 / p99) | UI thread total (p50 / p99) | GPU convert (p50 / p99) | GPU scale (p50 / p99) | GPU output (p50 / p99) | GPU sum (p50 / p99) |
|---|---|---|---|---|---|---|---|
| AMD 780M, direct `upload` | Bicubic | 1.95 / 4.26 ms | 2.17 / 4.48 ms | 1.84 / 2.21 ms | 2.30 / 2.69 ms | 0.29 / 0.39 ms | 4.43 / 5.07 ms |
| AMD 780M, direct `upload` | Bilinear | 1.87 / 4.19 ms | 2.05 / 4.43 ms | 2.11 / 2.46 ms | 1.08 / 1.24 ms | 0.29 / 0.41 ms | 3.49 / 3.98 ms |
| AMD 780M, 6-slot `Staging` | Bicubic | 2.14 / 4.73 ms (video thread) | **0.28 / 0.66 ms** | — | — | — | 4.51 / 5.19 ms |
| AMD 780M, 6-slot `Staging` | Bilinear | 2.12 / 4.73 ms (video thread) | **0.26 / 0.47 ms** | — | — | — | 4.30 / 4.52 ms |
| RTX 4060, direct `upload` | Bicubic | 2.27 / 3.90 ms | 2.36 / 4.23 ms | 0.48 / 0.48 ms | 0.23 / 1.43 ms | 0.06 / 0.10 ms | 0.77 / 1.97 ms |
| RTX 4060, direct `upload` | Bilinear | 2.26 / 3.70 ms | 2.35 / 3.92 ms | 0.52 / 0.54 ms | 0.12 / 0.16 ms | 0.07 / 0.09 ms | 0.70 / 0.75 ms |
| RTX 4060, 6-slot `Staging` | Bicubic | 2.28 / 5.11 ms (video thread) | **0.13 / 0.49 ms** | — | — | — | 0.88 / 0.92 ms |
| RTX 4060, 6-slot `Staging` | Bilinear | 2.27 / 3.74 ms (video thread) | **0.12 / 0.52 ms** | — | — | — | 0.78 / 0.83 ms |

Because direct `upload` exceeded 1 ms at p99 on the AMD 780M (4.26 ms) and pushed UI-thread work past its 2 ms budget, `koma-render` provides `Staging` + `Renderer::upload_staged` to run the 25 MB copy on the video thread. Staged UI-thread work lands well under the 2 ms budget on both GPUs (0.66 ms p99 AMD, 0.49 ms p99 NVIDIA). On the AMD 780M, the three GPU passes sum to 4.43 ms p50 / 5.07 ms p99 for direct 4K Bicubic (4.51 / 5.19 ms staged), above the 3 ms p99 GPU budget in [step 5 design §5.7](../superpowers/specs/2026-12-13-koma-render-step5-design.md#57-testing) (well under the 6.06 ms 165 Hz frame period and 16.6 ms 60 fps video period).

### Viewer 4K playback on both GPUs (2026-12-14)
`cargo run --release -p koma-viewer -- <4K sample> --measure 8` on the Linux development laptop (AMD Radeon 780M with `DRI_PRIME=0`, NVIDIA GeForce RTX 4060 Laptop GPU with `DRI_PRIME=1`; mains power). The public 4K HEVC 10-bit 29.97 fps 120 Mb/s sample rendered into an 80 % work-area window (`2048 × 1152` physical pixels, `Scaler::Bicubic`, redrawing only on fresh video frames or resize; first 10 frames dropped as warm-up).

| GPU | UI frames (8 s) | UI thread (p50 / p99) | GPU convert (p50 / p99) | GPU scale (p50 / p99) | GPU output (p50 / p99) | GPU sum (p50 / p99) |
|---|---|---|---|---|---|---|
| AMD 780M (`DRI_PRIME=0`) | 1623 | 0.01 / 3.29 ms | 2.76 / 3.08 ms | 2.26 / 2.52 ms | 0.19 / 0.22 ms | 5.22 / 5.71 ms |
| RTX 4060 (`DRI_PRIME=1`) | 1807 | 0.01 / 2.95 ms | 0.36 / 0.39 ms | 1.16 / 1.69 ms | 0.02 / 0.06 ms | 1.55 / 2.07 ms |

- **UI thread budget (≤ 2 ms p99):** p50 is 8–12 µs when skipping redundant draws on unchanged frames; p99 (3.29 ms AMD, 2.95 ms NVIDIA) misses the 2 ms budget because `koma-viewer` uploads borrowed 25 MB software frames directly on the UI thread via `Renderer::upload` (`Player::frame_at` lends `&VideoFrame`). Staged upload (`Staging` + `upload_staged` above) already fits at 0.66 ms p99 AMD / 0.49 ms p99 NVIDIA, and step 5b replaces the software copy with zero-copy hardware surfaces (`GpuFrame`).
- **GPU budget (≤ 3 ms p99 `[Call]`):** RTX 4060 meets it at 2.07 ms p99; AMD 780M lands at 5.71 ms p99 on 4K Bicubic (within the 6.06 ms 165 Hz display period and 33.4 ms video frame period).

### Hardware decoding and 4K playback (2026-12-16)
Linux development laptop (AMD Ryzen 7 7840HS, mains power, release build): AMD Radeon 780M with RADV Mesa 26.2.4 (`DRI_PRIME=0`, VA-API) and NVIDIA GeForce RTX 4060 Laptop GPU with driver 595.112.07 (`DRI_PRIME=1`, Vulkan Video). The 4K clip is the public 4K HEVC 10-bit 29.966 fps 120 Mb/s sample described in [sample media](sample-media.md#public-samples), whose keyframes lie 7 to 8 s apart. These runs opened the hardware decoders with 12 extra surfaces; pull request #60 raised that to 14 (2026-12-18), which only adds surfaces.

**Decode and render parity.** A throwaway local spike decoded the first picture of each generated clip with hardware decoding and with software decoding on one thread, rendered both through `koma-render` into an `Rgba8Unorm` target (`Scaler::Bilinear`, `Encoding::Srgb8`), read the pixels back and took the largest per-channel difference:

| Clip | Codec and size | AMD 780M VA-API max diff | RTX 4060 Vulkan Video max diff |
|---|---|---|---|
| `h264-aac.mp4` | H.264 8-bit, 320 × 240 | 1 | 1 |
| `hdr10-meta.mkv` | HEVC Main 10 HDR10 (PQ), 320 × 240 | 1 | 0 |
| synthetic VP9 clip | VP9 8-bit, 320 × 240, 2 s (generated locally, not committed) | 1 | 1 |
| `av1-flac.mkv` | AV1 8-bit, 320 × 240 | 1 | 1 |

All are within ±2 code values. `play --hw` decoded every picture in hardware with 0 stalls across those four codecs on both GPUs; `WGPU_ADAPTER_NAME=llvmpipe` ran the software fallback cleanly.

**`play --hw` 4K seeks (3 runs; median of the three run medians, worst value kept).** Each run does 10 `--scrub` drags (keyframe picture, then an exact seek on release while playing) across the sample.

| GPU & backend | Open to first picture | Keyframe scrub (10 per run) | Exact seek (10 per run) | Pictures / skipped |
|---|---|---|---|---|
| AMD 780M, VA-API | 123.4 ms (worst 124.9 ms) — **budget 500 ms met** | 49.8 ms median, 60.5 ms worst — **budget 150 ms met** | 617.8 ms median, 764.1 ms worst — **budget 500 ms missed** | 382–383, all hardware; 1–2 skipped; 0 stalls |
| RTX 4060, Vulkan Video | 175.7 ms (worst 176.2 ms) — **budget 500 ms met** | 52.1 ms median, 62.7 ms worst — **budget 150 ms met** | 464.2 ms median, 567.1 ms worst — median **met**, longest missed | 381–382, all hardware; 0–3 skipped; 0 stalls |

The remaining exact-seek miss is the cost of decoding from the keyframe to the target: FFmpeg's VA-API and Vulkan decoders do not honour `AVDISCARD_NONREF` (`skip_frame`), so every picture from the 7–8 s GOP start to the target reaches the hardware decoder. NVIDIA's faster decoder meets the median budget; AMD's VA-API decode rate puts its median above 500 ms. Windows and macOS hardware decode is not built yet ([ADR-0005](../adr/0005-zero-copy-hw-decode-into-wgpu.md)).

**`koma-viewer --measure 8` 4K playback (3 runs; median reported, worst p99 in parentheses).** Hardware modes use zero-copy `Renderer::draw_gpu`; `--no-hw` uses the 8-slot `Staging` ring off the UI thread. All 14 runs across the modes below exited cleanly.

| GPU & mode | UI frames (8 s) | UI p50 / p99 (worst p99) | GPU convert p50 / p99 | GPU scale p50 / p99 | GPU output p50 / p99 | GPU sum p50 / p99 (worst p99) |
|---|---|---|---|---|---|---|
| AMD 780M, VA-API zero-copy | 1860 | 0.005 / 0.784 ms (0.810) | 2.617 / 2.940 ms | 2.532 / 2.826 ms | 0.201 / 0.237 ms | 5.345 / 5.893 ms (6.414) |
| AMD 780M, staged software (`--no-hw`) | 1694 | 0.010 / 0.656 ms (0.709) | 3.007 / 3.199 ms | 2.551 / 2.816 ms | 0.232 / 0.264 ms | 5.801 / 6.166 ms (6.196) |
| RTX 4060, Vulkan Video zero-copy | 1885 | 0.006 / 0.451 ms (0.475) | 0.288 / 0.348 ms | 0.353 / 0.409 ms | 0.018 / 0.019 ms | 0.662 / 0.750 ms (0.787) |
| RTX 4060, staged software (`--no-hw`) | 1877 | 0.017 / 0.639 ms (0.645) | 0.312 / 0.334 ms | 0.355 / 0.399 ms | 0.017 / 0.018 ms | 0.685 / 0.740 ms (0.861) |

`llvmpipe` software-GPU fallback (`WGPU_ADAPTER_NAME=llvmpipe`, 320 × 240 H.264 clip, `--measure 2`, two runs): 453–456 UI frames, UI p50 0.005 ms / p99 0.248 ms (worst 0.256 ms), GPU sum p50 1.518 ms / p99 2.552 ms (worst 3.023 ms).

- **UI-thread budget (≤ 2 ms p99):** all GPU hardware and staged-software modes meet it with wide margin (worst 0.810 ms AMD zero-copy, 0.645 ms NVIDIA staged software).
- **GPU budget (≤ 3 ms p99 `[Call]`):** RTX 4060 meets it in both modes (0.787/0.861 ms worst); AMD 780M misses it on 4K Bicubic: p99 medians of 5.893 ms (zero-copy) and 6.166 ms (staged software), worst runs 6.414 ms and 6.196 ms. The staged median and both worst runs pass the 6.06 ms period of the 165 Hz display and the zero-copy median comes within 0.2 ms of it, so a redraw at every refresh can miss there; they stay far inside the 33.4 ms period of the 29.97 fps video, so every video picture is drawn in time. llvmpipe at 320 × 240 lands at 2.552 ms p99 median (3.023 ms worst).

### Compute convert with histogram counting, step 5c (2026-12-19)
`measure <case> <scaler>` (`cargo run --release -p koma-render --example measure`, one case per process) on the Linux development laptop (AMD Ryzen 7 7840HS / Radeon 780M RADV Mesa 26.2.4 with `DRI_PRIME=0`, NVIDIA GeForce RTX 4060 Laptop GPU driver 595.112.07 with `DRI_PRIME=1`, Vulkan; mains power; release build). The baseline is `main` at 47468f1 (the 5a fragment convert) with the same measuring code; the branch is the step 5c compute convert (pull request 5c-2). Synthetic 3840 × 2160 10-bit 4:2:0 frame (a vertical ramp of codes 64 to 940, few histogram bins per tile, so close to the worst case for the atomics) uploaded directly and drawn into a 2560 × 1600 `Rgba8Unorm` target, 600 frames after 30 warm-up frames. Cases: PQ with every draw a new frame and dynamic peak on, so every frame counts (600 of 600 in each run); PQ with dynamic peak off; the same planes tagged BT.709 SDR, which count nothing. In the table, "compute, PQ, counting" is case `pq-counting`, "PQ" and "PQ, not counting" are `pq`, and "SDR" is `sdr` (the 5a baseline has no `pq-counting` case).

**Method.** Each case runs in its own process, 2 s apart, with the baseline and the branch alternating which goes first, three runs per case; cells give the median of the three runs' p50 and p99 in ms, with the worst run's p99 in parentheses. Running all cases one after another in one process biased the RTX 4060 by the order of the cases (its clocks drift during a run: reversing the order moved the counting Bicubic convert + scale p99 from 0.76 to 1.05 ms), so those runs are not used; nor are runs that overlapped another process's GPU work (about 1.1 ms spikes on the RTX 4060). The ambient-sum and glass pairs of the branch's ten timestamps time empty passes (0.000 ms) until those passes exist.

| GPU & convert | Scaler | GPU convert (p50 / p99) | GPU scale (p50 / p99) | GPU output (p50 / p99) | Convert + scale (p50 / p99, worst p99) | GPU sum (p50 / p99) |
|---|---|---|---|---|---|---|
| AMD 780M, 5a fragment, PQ | Bicubic | 1.952 / 2.602 | 2.055 / 2.248 | 0.250 / 0.282 | 4.029 / 4.705 (4.708) | 4.276 / 4.968 |
| AMD 780M, 5a fragment, SDR | Bicubic | 1.855 / 2.176 | 2.125 / 2.325 | 0.263 / 0.310 | 4.012 / 4.351 (4.444) | 4.277 / 4.639 |
| AMD 780M, compute, PQ, counting | Bicubic | 2.225 / 2.414 | 2.105 / 2.217 | 0.270 / 0.301 | 4.303 / 4.608 (4.615) | 4.575 / 4.898 |
| AMD 780M, compute, PQ, not counting | Bicubic | 2.292 / 2.320 | 2.043 / 2.166 | 0.279 / 0.303 | 4.331 / 4.455 (4.458) | 4.611 / 4.743 |
| AMD 780M, compute, SDR | Bicubic | 1.395 / 1.426 | 2.135 / 2.360 | 0.288 / 0.308 | 3.478 / 3.620 (3.809) | 3.767 / 3.913 |
| AMD 780M, 5a fragment, PQ | Bilinear | 2.870 / 2.911 | 0.926 / 0.969 | 0.287 / 0.317 | 3.797 / 3.870 (3.978) | 4.082 / 4.167 |
| AMD 780M, 5a fragment, SDR | Bilinear | 2.129 / 2.209 | 0.934 / 1.049 | 0.293 / 0.320 | 3.065 / 3.239 (3.296) | 3.357 / 3.551 |
| AMD 780M, compute, PQ, counting | Bilinear | 1.952 / 2.393 | 1.080 / 1.134 | 0.292 / 0.318 | 3.044 / 3.500 (3.504) | 3.344 / 3.800 |
| AMD 780M, compute, PQ, not counting | Bilinear | 2.291 / 2.320 | 0.878 / 0.978 | 0.282 / 0.317 | 3.169 / 3.252 (3.291) | 3.452 / 3.553 |
| AMD 780M, compute, SDR | Bilinear | 1.394 / 1.439 | 0.925 / 1.040 | 0.288 / 0.318 | 2.326 / 2.466 (2.475) | 2.610 / 2.765 |
| RTX 4060, 5a fragment, PQ | Bicubic | 0.475 / 0.475 | 0.238 / 0.247 | 0.060 / 0.061 | 0.712 / 0.722 (0.913) | 0.773 / 0.783 |
| RTX 4060, 5a fragment, SDR | Bicubic | 0.282 / 0.291 | 0.250 / 0.258 | 0.061 / 0.061 | 0.531 / 0.541 (0.543) | 0.592 / 0.604 |
| RTX 4060, compute, PQ, counting | Bicubic | 0.512 / 0.513 | 0.238 / 0.250 | 0.061 / 0.061 | 0.750 / 0.762 (1.093) | 0.811 / 0.824 |
| RTX 4060, compute, PQ, not counting | Bicubic | 0.489 / 0.490 | 0.236 / 0.248 | 0.060 / 0.061 | 0.725 / 0.737 (0.763) | 0.786 / 0.798 |
| RTX 4060, compute, SDR | Bicubic | 0.340 / 0.354 | 0.246 / 0.256 | 0.061 / 0.061 | 0.587 / 0.601 (0.601) | 0.648 / 0.662 |
| RTX 4060, 5a fragment, PQ | Bilinear | 0.475 / 0.475 | 0.116 / 0.122 | 0.062 / 0.062 | 0.591 / 0.597 (0.598) | 0.653 / 0.659 |
| RTX 4060, 5a fragment, SDR | Bilinear | 0.282 / 0.290 | 0.123 / 0.129 | 0.062 / 0.063 | 0.404 / 0.417 (0.417) | 0.467 / 0.479 |
| RTX 4060, compute, PQ, counting | Bilinear | 0.512 / 0.513 | 0.113 / 0.117 | 0.062 / 0.063 | 0.625 / 0.629 (0.630) | 0.688 / 0.692 |
| RTX 4060, compute, PQ, not counting | Bilinear | 0.489 / 0.491 | 0.113 / 0.117 | 0.062 / 0.063 | 0.601 / 0.606 (0.621) | 0.664 / 0.684 |
| RTX 4060, compute, SDR | Bilinear | 0.340 / 0.354 | 0.113 / 0.118 | 0.063 / 0.063 | 0.453 / 0.466 (0.467) | 0.517 / 0.529 |

- **Counting (option 1b, V-89):** with counting, convert + scale p99 differs from the 5a PQ draw by −0.097 ms (AMD Bicubic), −0.370 ms (AMD Bilinear), +0.040 ms (RTX Bicubic) and +0.032 ms (RTX Bilinear), within the 0.25 ms allowed by the plan **[Call]**, so 1b is kept and the option-1 fallback is not built. Caveat: the first frames of a fresh process on the AMD 780M carry clock ramp-up spikes, which raise the 5a PQ Bicubic p99; against the 5a SDR Bicubic run (4.351 ms) counting is +0.257 ms, at the limit. These AMD differences are not exact: its run-to-run noise is about ±0.5 ms, larger than the 0.25 ms threshold (the 5a PQ convert does the same work under both scalers yet measures 1.952 ms p50 with Bicubic against 2.870 ms with Bilinear, and the branch's not-counting PQ Bicubic convert p50 ranged from 1.158 to 2.293 ms over its three runs). At p50, convert + scale with counting differs from the 5a PQ draw by +0.274 ms (AMD Bicubic), −0.753 ms (AMD Bilinear), +0.038 ms (RTX Bicubic) and +0.034 ms (RTX Bilinear); with nothing counted by +0.302 ms (AMD Bicubic) and −0.628 ms (AMD Bilinear). 1b stays kept because option 1's extra pass is estimated at 0.4 to 0.9 ms ([step 5 design §7.3](../superpowers/specs/2026-12-13-koma-render-step5-design.md#73-approaches-considered-for-dynamic-peak-owner-decisions-2026-12-19-option-1-then-1b-after-review)), more than these differences.
- **Scale after a storage write (V-89):** the scale pass reading the compute-written intermediate is no slower than after the fragment convert on either GPU: with nothing counted its p99 is within −0.08 to +0.04 ms of 5a's on the AMD 780M and within ±0.02 ms on the RTX 4060. In the AMD Bilinear counting runs scale rose 0.17 ms at p99 while their convert fell 0.52 ms (a clock-state effect; the same storage write with nothing counted shows no rise), so convert + scale was still 0.37 ms faster.
- **Nothing counted:** on the AMD 780M the compute convert is 0.25 to 0.77 ms faster at p99 than the 5a fragment convert + scale (SDR convert 1.426 against 2.176 ms); on the RTX 4060 it is 0.009 to 0.060 ms slower (SDR convert 0.354 against 0.291 ms). Every draw keeps the compute convert ([step 5 design §9](../superpowers/specs/2026-12-13-koma-render-step5-design.md#9-open-items)).
- **GPU budget (≤ 3 ms p99 `[Call]`):** unchanged; RTX 4060 meets it (0.824 ms worst case); AMD 780M still misses it on 4K (4.898 ms p99 Bicubic with counting, 3.800 ms Bilinear).

### Step 5c passes: ambient light, glass and the viewer (2026-12-20)
`cargo run --release -p koma-render --example measure` and `cargo run --release -p koma-viewer -- <4K Jellyfish sample> --measure 8` on the Linux development laptop (AMD Ryzen 7 7840HS / Radeon 780M RADV Mesa 26.2.4 with `DRI_PRIME=0`, NVIDIA GeForce RTX 4060 Laptop GPU driver 595.112.07 with `DRI_PRIME=1`, Vulkan; mains power; release build), branch `feat/step5c-5-viewer`. Synthetic 3840 × 2160 10-bit 4:2:0 frame (a vertical ramp of codes 64 to 940) into a 2560 × 1600 `Rgba8Unorm` target, 600 frames after 30 warm-up frames. Case `pq-glow-glass` is the PQ frame with dynamic peak on, the ambient level at 0.5 (Balanced), the glass shown and sigma 24 px. Except where noted in the before/after table, these runs were taken before the per-lane ambient sum change, which touches only the glow-on path.

**Method.** Each `measure` case runs in its own process, 2 s apart, with the cases alternating order; cells give the median of the runs' p50 and p99 in ms, with the worst run's p99 in parentheses. The before runs of the per-lane change (`perf(render): sum ambient light per lane first`) are three runs; the after runs are three on the AMD 780M and five on the RTX 4060. The viewer runs use an 80 % work-area window (2048 × 1152 physical pixels, `Scaler::Bicubic`, hardware decoding: Vulkan Video on the RTX 4060, VA-API on the AMD 780M; first 10 frames dropped); the RTX 4060 is one run each and the AMD 780M is the median of three.

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, pq-counting, Bicubic | 1.269 / 1.702 (1.757) | 2.282 / 2.551 (2.566) | 0.286 / 0.357 (0.370) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.606 / 4.102 (4.127) | 3.894 / 4.420 (4.436) |
| AMD 780M, pq (peak off), Bicubic | 1.069 / 1.695 (1.724) | 2.190 / 2.367 (2.560) | 0.285 / 0.318 (0.355) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.300 / 3.920 (4.084) | 3.590 / 4.210 (4.380) |
| AMD 780M, sdr, Bicubic | 1.132 / 1.431 (1.474) | 2.282 / 2.500 (2.589) | 0.286 / 0.353 (0.379) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.449 / 3.822 (3.947) | 3.736 / 4.128 (4.235) |
| AMD 780M, pq-counting, Bilinear | 1.950 / 2.253 (2.422) | 1.077 / 1.221 (1.255) | 0.292 / 0.359 (0.370) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.021 / 3.355 (3.513) | 3.315 / 3.689 (3.827) |
| AMD 780M, pq (peak off), Bilinear | 1.973 / 2.323 (2.326) | 0.985 / 1.101 (1.129) | 0.294 / 0.359 (0.365) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 2.973 / 3.336 (3.346) | 3.268 / 3.641 (3.649) |
| AMD 780M, sdr, Bilinear | 1.431 / 1.543 (1.552) | 1.080 / 1.205 (1.251) | 0.298 / 0.365 (0.415) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 2.515 / 2.701 (2.760) | 2.814 / 3.019 (3.100) |
| RTX 4060, pq-counting, Bicubic | 0.524 / 0.669 (0.670) | 0.234 / 0.275 (0.282) | 0.060 / 0.061 (0.061) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.759 / 0.946 (0.950) | 0.819 / 1.007 (1.012) |
| RTX 4060, pq (peak off), Bicubic | 0.501 / 0.502 (0.502) | 0.233 / 0.887 (1.413) | 0.060 / 0.092 (0.095) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.734 / 1.387 (1.914) | 0.795 / 1.449 (1.975) |
| RTX 4060, sdr, Bicubic | 0.342 / 0.351 (0.352) | 0.237 / 0.246 (0.247) | 0.060 / 0.062 (0.062) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.578 / 0.589 (0.589) | 0.639 / 0.650 (0.652) |
| RTX 4060, pq-counting, Bilinear | 0.524 / 0.670 (0.670) | 0.116 / 0.152 (0.153) | 0.062 / 0.063 (0.097) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.639 / 0.820 (0.821) | 0.702 / 0.884 (0.884) |
| RTX 4060, pq (peak off), Bilinear | 0.501 / 0.502 (0.502) | 0.115 / 0.118 (0.118) | 0.062 / 0.063 (0.063) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.616 / 0.618 (0.619) | 0.678 / 0.682 (0.682) |
| RTX 4060, sdr, Bilinear | 0.342 / 0.350 (0.351) | 0.116 / 0.118 (0.118) | 0.062 / 0.063 (0.063) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.458 / 0.466 (0.467) | 0.521 / 0.530 (0.530) |

**Glow and glass before and after the per-lane ambient sums** (commit `perf(render): sum ambient light per lane first`). Before (3 runs):

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, pq-glow-glass, Bicubic (before) | 2.459 / 3.196 (3.210) | 2.282 / 2.435 (2.555) | 0.284 / 0.318 (0.360) | 0.007 / 0.011 (0.011) | 0.421 / 0.490 (0.514) | 4.800 / 5.534 (5.639) | 5.534 / 6.334 (6.380) |
| AMD 780M, pq-glow-glass, Bilinear (before) | 2.472 / 3.328 (3.384) | 1.069 / 1.232 (1.295) | 0.285 / 0.359 (0.392) | 0.007 / 0.010 (0.012) | 0.417 / 0.534 (0.536) | 3.567 / 4.455 (4.464) | 4.303 / 5.196 (5.211) |

After (AMD 3 runs; RTX 5 runs):

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, pq-counting, Bicubic | 1.363 / 1.892 (1.947) | 2.294 / 2.582 (2.639) | 0.285 / 0.377 (0.411) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.646 / 4.286 (4.437) | 3.931 / 4.595 (4.755) |
| AMD 780M, pq-glow-glass, Bicubic | 1.412 / 2.185 (2.284) | 2.285 / 2.613 (2.649) | 0.285 / 0.353 (0.388) | 0.007 / 0.010 (0.011) | 0.423 / 0.542 (0.563) | 3.728 / 4.534 (4.641) | 4.453 / 5.289 (5.484) |
| AMD 780M, pq-counting, Bilinear | 2.291 / 2.410 (2.432) | 1.081 / 1.290 (1.304) | 0.296 / 0.391 (0.399) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.371 / 3.607 (3.666) | 3.668 / 3.940 (4.031) |
| AMD 780M, pq-glow-glass, Bilinear | 2.203 / 2.670 (2.842) | 1.082 / 1.290 (1.359) | 0.288 / 0.388 (0.389) | 0.009 / 0.013 (0.014) | 0.453 / 0.576 (0.580) | 3.293 / 3.832 (3.945) | 4.050 / 4.701 (4.759) |
| RTX 4060, pq-counting, Bicubic (5 runs) | 0.522 / 0.524 (0.525) | 0.234 / 0.266 (0.270) | 0.060 / 0.061 (0.061) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.756 / 0.790 (0.795) | 0.817 / 0.851 (0.856) |
| RTX 4060, pq-glow-glass, Bicubic (5 runs) | 0.577 / 1.198 (1.227) | 0.283 / 0.312 (0.316) | 0.056 / 0.062 (0.062) | 0.006 / 0.007 (0.197) | 0.224 / 0.246 (0.246) | 0.860 / 1.511 (1.540) | 1.146 / 1.802 (1.837) |
| RTX 4060, pq-counting, Bilinear (5 runs) | 0.522 / 0.523 (0.525) | 0.115 / 0.119 (0.157) | 0.062 / 0.068 (0.068) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 0.637 / 0.640 (0.680) | 0.699 / 0.723 (0.744) |
| RTX 4060, pq-glow-glass, Bilinear (5 runs) | 0.614 / 1.248 (1.260) | 0.174 / 0.196 (0.197) | 0.061 / 0.063 (0.063) | 0.006 / 0.006 (0.007) | 0.229 / 0.239 (0.239) | 0.788 / 1.439 (1.468) | 1.084 / 1.741 (1.769) |

- **Glass backdrop p99:** AMD 780M 0.490 to 0.576 ms (budget 0.6), RTX 4060 0.239 to 0.246 ms (budget 0.3): within budget.
- **Ambient glow on, AMD 780M:** before, convert + scale p99 rose 1.10 to 1.43 ms over pq-counting (convert p50 1.27 → 2.46 ms) from contended workgroup atomics; after the per-lane sums it rises 0.23 to 0.25 ms (convert p50 +0.05 ms), within the 0.25 + 0.1 ms budget (sums + glow in scale).
- **Ambient glow on, RTX 4060:** p50 rises only 0.03 to 0.09 ms, but convert p99 is about 1.2 ms in most runs (0.64 in some) against 0.52 ms off, so convert + scale p99 rises about 0.7 ms, **over the 0.25 + 0.1 ms per-feature budget**. The cause is not known: a clock or power-state effect is suspected (then open as V-93; bimodal per run). An A/B of the code before and after the per-lane change (5 runs each, alternating) gave the same numbers, so it only shows the per-lane change did not cause it. RTX total p99 stays at 1.8 ms, within the 3 ms whole-draw budget. Open finding. Follow-up (2026-12-20): V-93 was not reproduced in 28 runs with clocks logged, so the RTX glow cost stays within budget ([glow cost follow-up](#glow-cost-follow-up-2026-12-20)).
- **With glow, glass and dynamic peak off:** on the final shader the AMD 780M Bicubic GPU sum p99 is 4.525 ms for PQ (budget: no slower than 4.743 ms, met) and 4.083 ms for SDR (against 3.913 ms, +0.17 ms, within the 780M's run-to-run noise of about ±0.5 ms); the earlier runs gave PQ 4.210 ms and SDR 4.128 ms. RTX: PQ 1.449 (one run's scale spike) / SDR 0.650 ms.
- **The 3 ms whole-draw budget:** RTX meets it; AMD 780M still misses at 4K (as in 5a/5b).

**Viewer `koma-viewer <4K Jellyfish sample> --measure 8 [--glow balanced --glass]`** (80 % work-area window, 2048 × 1152 physical px, Bicubic, hardware decoding: Vulkan Video on RTX, VA-API on AMD; first 10 frames dropped):

| GPU, settings | ui_p50_ms | ui_p99_ms | gpu_convert_p50_ms | gpu_convert_p99_ms | gpu_scale_p50_ms | gpu_scale_p99_ms | gpu_output_p99_ms | gpu_ambient_sum_p99_ms | gpu_glass_p50_ms | gpu_glass_p99_ms | gpu_sum_p50_ms | gpu_sum_p99_ms | frames |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| RTX 4060, glow off, glass hidden (1 run, Vulkan Video) | 0.006 | 0.597 | 0.352 | 0.407 | 0.361 | 0.462 | 0.022 | 0.000 | 0.000 | 0.000 | 0.736 | 0.874 | 1900 |
| RTX 4060, glow Balanced, glass shown (1 run) | 0.006 | 0.709 | 0.431 | 0.477 | 0.358 | 0.449 | 0.022 | 0.009 | 0.092 | 0.096 | 0.908 | 1.007 | 1894 |
| AMD 780M, glow off, glass hidden (median of 3, VA-API) | 0.006 | 0.877 | 1.852 | 2.346 | 2.630 | 3.049 | 0.260 | 0.000 | 0.000 | 0.000 | 4.690 | 5.760 | not recorded |
| AMD 780M, glow Balanced, glass shown (median of 3) | 0.005 | 0.923 | 2.538 | 2.749 | 2.636 | 3.394 | 0.247 | 0.019 | 0.294 | 0.351 | 5.687 | 6.505 | not recorded |

- **UI thread p99:** at most 1.02 ms with glow and glass on (budget 2 ms): met on both GPUs.
- **Glass p99 in the viewer:** RTX 0.096 ms, AMD 0.338 to 0.358 ms (smaller window than the synthetic target).
- **AMD 780M with real 4K VA-API frames (semi-planar convert):** glow Balanced raises convert p50 by 0.69 ms (1.84 → 2.54) and p99 by 0.39 to 0.87 ms across three runs, over the 0.25 ms budget, although the synthetic planar frame meets it after the per-lane change. Not explained yet: the remaining candidate is the semi-planar convert itself (register pressure or occupancy with summing on) (then open as V-92); the 4K Jellyfish sample has no colour tags, so it is treated as SDR and SDR frames count no histogram, and the flush pattern depends only on cell geometry, the same as the synthetic 3840 × 2160 frame. A semi-planar synthetic case in the `measure` example would separate the causes. Spec 7.7: a cheaper reduction is chosen only if it shows no shimmer, and is the owner's [Call]. Open owner item. Follow-up (2026-12-20): in the A2 session the cost reproduces on the synthetic P010 SDR frame (+0.83 ms convert p50), RADV shader statistics rule out register pressure, and the cause is not known, so V-92 stays open; after the ambient-cell hoist the real-frame cost is +0.43 to +0.63 ms at p50, over the 0.25 ms per-feature budget and accepted because the only cheap reduction (quarter sampling) flickers, and GPU sum p99 with glow is 7.47 ms, above the 6.06 ms 165 Hz panel period but far inside the 33.4 ms video frame period ([glow cost follow-up](#glow-cost-follow-up-2026-12-20)).
- **GPU sum in the viewer, AMD:** 4.69 to 4.79 ms p50 / 5.41 to 5.88 ms p99 off; 5.66 to 5.70 / 6.30 to 6.67 ms on. RTX 0.74 / 0.87 off, 0.91 / 1.01 on. Note: since #70 the viewer's gpu_sum adds all five pass pairs (5a/5b figures added three; the ambient-sum and glass pairs are about 0 when off).

**Glow off on the final shader** (AMD 780M, 3 runs alternating, measured 2026-12-20 after the per-lane change):

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, pq (peak off), Bicubic (final shader) | 1.680 / 2.024 (2.063) | 2.167 / 2.353 (2.373) | 0.288 / 0.335 (0.349) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.803 / 4.235 (4.248) | 4.080 / 4.525 (4.538) |
| AMD 780M, sdr, Bicubic (final shader) | 1.240 / 1.468 (1.586) | 2.267 / 2.431 (2.431) | 0.290 / 0.341 (0.358) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.458 / 3.768 (3.886) | 3.746 / 4.083 (4.184) |
| AMD 780M, pq (peak off), Bilinear (final shader) | 2.306 / 2.403 (2.405) | 0.983 / 1.078 (1.093) | 0.296 / 0.361 (0.373) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.287 / 3.403 (3.403) | 3.584 / 3.713 (3.721) |
| AMD 780M, sdr, Bilinear (final shader) | 1.423 / 1.581 (1.587) | 1.068 / 1.167 (1.207) | 0.297 / 0.320 (0.323) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 2.491 / 2.663 (2.670) | 2.789 / 2.965 (2.971) |

With glow, glass and dynamic peak off, AMD Bicubic GPU sum p99 is 4.525 ms for PQ (budget: no slower than 4.743 ms, met) and 4.083 ms for SDR (against 3.913 ms, +0.17 ms, within the 780M's run-to-run noise of about ±0.5 ms). The PQ convert p50 (1.680 ms Bicubic, 2.306 ms Bilinear) differs from the earlier runs (1.069 / 1.973 ms) within that noise.

### Glow cost follow-up (2026-12-20)

Follow-up to the step 5c owner items, decided by Claude under the owner's delegation of 2026-12-20 ("if it is not noticable to the human eye, you can take the cheap solution. but make sure that the main performance does not take a hit. you can run the FXC/DXC in this run if needed."). AMD 780M and RTX 4060 on the Linux development laptop, release build; synthetic 3840 × 2160 10-bit 4:2:0 frames and the public 4K Jellyfish sample rendered into a 2560 × 1600 `Rgba8Unorm` target (synthetic) or the viewer's 80 % work-area window (real frames), as in the step 5c section. The per-lane ambient sums of the previous section are in both builds unless noted; the "hoist" moves the ambient cell lookup out of the per-pixel work, one lookup per column and one per row.

**Synthetic planar and semi-planar cases, before the hoist (table A).** 3 runs alternating, median p50 / median p99 with the worst p99 in parentheses, in ms:

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, sdr, Bicubic | 1.150 / 1.374 (1.382) | 2.322 / 2.501 (2.569) | 0.289 / 0.340 (0.343) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.483 / 3.820 (3.887) | 3.774 / 4.126 (4.237) |
| AMD 780M, sdr-glow, Bicubic | 1.190 / 1.677 (1.691) | 2.316 / 2.544 (2.685) | 0.288 / 0.332 (0.360) | 0.008 / 0.011 (0.012) | 0.000 / 0.000 (0.000) | 3.552 / 4.100 (4.133) | 3.848 / 4.405 (4.468) |
| AMD 780M, semi-sdr, Bicubic | 1.034 / 1.332 (1.370) | 2.300 / 2.550 (2.599) | 0.286 / 0.324 (0.332) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.336 / 3.850 (3.934) | 3.624 / 4.136 (4.224) |
| AMD 780M, semi-sdr-glow, Bicubic | 0.971 / 1.782 (1.790) | 2.301 / 2.543 (2.668) | 0.285 / 0.313 (0.341) | 0.007 / 0.009 (0.009) | 0.000 / 0.000 (0.000) | 3.276 / 4.114 (4.229) | 3.570 / 4.411 (4.531) |
| AMD 780M, semi-pq, Bicubic | 1.215 / 1.609 (1.624) | 2.210 / 2.433 (2.450) | 0.288 / 0.334 (0.336) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.460 / 3.890 (3.919) | 3.751 / 4.192 (4.210) |
| AMD 780M, semi-pq-glow, Bicubic (dynamic peak on: measure example before the P010 fix) | 1.396 / 2.171 (2.308) | 2.308 / 2.521 (2.542) | 0.287 / 0.330 (0.333) | 0.007 / 0.010 (0.011) | 0.000 / 0.000 (0.000) | 3.697 / 4.583 (4.644) | 3.990 / 4.893 (4.944) |

**Same cases after the per-row/column ambient cell hoist (table B).** 3 runs alternating, same format:

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, sdr, Bicubic (hoisted) | 1.174 / 1.432 (1.573) | 2.301 / 2.480 (2.524) | 0.288 / 0.322 (0.338) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.450 / 3.833 (3.870) | 3.729 / 4.144 (4.168) |
| AMD 780M, sdr-glow, Bicubic (hoisted) | 1.332 / 2.120 (2.454) | 2.316 / 2.551 (2.594) | 0.290 / 0.335 (0.350) | 0.008 / 0.013 (0.014) | 0.000 / 0.000 (0.000) | 3.651 / 4.494 (4.816) | 3.947 / 4.822 (5.152) |
| AMD 780M, semi-sdr, Bicubic (hoisted) | 1.094 / 1.472 (1.482) | 2.300 / 2.638 (2.723) | 0.286 / 0.336 (0.352) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.397 / 3.994 (4.139) | 3.677 / 4.324 (4.466) |
| AMD 780M, semi-sdr-glow, Bicubic (hoisted) | 0.990 / 1.782 (2.025) | 2.288 / 2.551 (2.784) | 0.284 / 0.318 (0.326) | 0.007 / 0.010 (0.012) | 0.000 / 0.000 (0.000) | 3.291 / 4.189 (4.193) | 3.583 / 4.468 (4.496) |
| AMD 780M, semi-pq, Bicubic (hoisted) | 1.182 / 1.629 (2.368) | 2.199 / 2.401 (2.436) | 0.287 / 0.332 (0.334) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.428 / 3.910 (4.610) | 3.716 / 4.206 (4.914) |
| AMD 780M, semi-pq-glow, Bicubic (hoisted; dynamic peak on: measure example before the P010 fix) | 1.437 / 2.237 (2.689) | 2.286 / 2.455 (2.485) | 0.286 / 0.322 (0.325) | 0.007 / 0.011 (0.011) | 0.000 / 0.000 (0.000) | 3.734 / 4.526 (4.888) | 4.028 / 4.827 (5.172) |

**Findings A/B.** On synthetic frames the glow-only pairs change convert p50 by −0.10 to +0.16 ms (table A −0.06 to +0.04 ms, table B −0.10 to +0.16 ms) and raise convert p99 by +0.30 to +0.45 ms in table A and +0.31 to +0.69 ms in table B. The `semi-pq-glow` rows of tables A and B were measured with dynamic peak on (the measure example before the P010 fix), so they include histogram counting as well as the glow and are not glow-only; with them included the convert p99 rise reaches +0.56 ms in A (A +0.30 to +0.56 ms, B +0.31 to +0.69 ms; B's `semi-pq-glow` row +0.61 ms). Three runs cannot separate these rises from the 780M's run-to-run noise of about ±0.5 ms. Convert + scale p99 rises up to 0.66 ms (table B `sdr`: 3.833 → 4.494) against the 0.25 + 0.1 ms per-feature budget, so the synthetic glow is not within the p99 budget either. The semi-planar layout alone does not reproduce the real-frame p50 rise: table A2 shows it on P010 SDR specifically in the A2 session, while RADV shader statistics rule out register pressure, the cause is not known and V-92 stays open. The hoist does not change the synthetic numbers beyond the run-to-run noise.

**P010 cases, hoisted shader (table A2).** Added after the code review: the real 4K sample decodes to P010 and is treated as SDR. AMD 780M, Bicubic, 3 runs alternating, median p50 / median p99 with the worst p99 in parentheses, in ms. The `semi-pq` baseline moved between sessions (convert p50 1.182 ms in table B, 2.328 ms here). Cases `semi10-sdr` and `semi10-sdr-glow` are the P010 SDR pair, `semi-pq` and `semi-pq-glow` the P010 PQ pair:

| GPU, case, scaler | Convert | Scale | Output | Ambient sum | Glass | Convert + scale | GPU sum |
|---|---|---|---|---|---|---|---|
| AMD 780M, semi10-sdr, Bicubic (hoisted) | 1.417 / 1.517 (1.519) | 2.183 / 2.435 (2.445) | 0.296 / 0.320 (0.325) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 3.617 / 3.863 (3.872) | 3.915 / 4.155 (4.184) |
| AMD 780M, semi10-sdr-glow, Bicubic (hoisted) | 2.244 / 2.464 (2.469) | 2.212 / 2.434 (2.446) | 0.290 / 0.318 (0.318) | 0.011 / 0.014 (0.014) | 0.000 / 0.000 (0.000) | 4.467 / 4.844 (4.852) | 4.763 / 5.152 (5.165) |
| AMD 780M, semi-pq, Bicubic (hoisted) | 2.328 / 2.370 (2.370) | 2.094 / 2.294 (2.307) | 0.293 / 0.319 (0.319) | 0.000 / 0.000 (0.000) | 0.000 / 0.000 (0.000) | 4.396 / 4.617 (4.645) | 4.684 / 4.932 (4.978) |
| AMD 780M, semi-pq-glow, Bicubic (hoisted) | 2.300 / 2.770 (2.774) | 2.121 / 2.309 (2.311) | 0.284 / 0.313 (0.314) | 0.010 / 0.013 (0.014) | 0.000 / 0.000 (0.000) | 4.437 / 4.964 (4.972) | 4.715 / 5.256 (5.265) |

**Findings A2.** In the A2 session, on the P010 SDR synthetic frame (`semi10-sdr` against `semi10-sdr-glow`) the glow raises convert p50 from 1.417 to 2.244 ms (+0.83 ms) and p99 from 1.517 to 2.464 ms; this reproduces the real-frame cost of section C (which is smaller there, +0.43 to +0.63 ms at p50 after the hoist). On the P010 PQ frame (`semi-pq` against `semi-pq-glow`, same dynamic-peak setting, so only the glow differs) the glow changes convert p50 from 2.328 to 2.300 ms (no rise) and p99 from 2.370 to 2.770 ms. The `semi-pq` baseline moved between sessions: convert p50 is 1.182 ms in table B but 2.328 ms in A2 for the same case and hoisted shader, so the P010 PQ result is qualified as in the A2 session. On NV12 SDR (section B) it has no p50 cost. RADV shader statistics (`RADV_DEBUG=shaderstats`, `semi10-sdr-glow` run, AMD 780M): both convert compute shaders use 32 VGPRs and 108 SGPRs, no spilled registers, no scratch, 5120 bytes of LDS (about 1000 instructions). That leaves high occupancy, so register pressure (V-92's candidate) is ruled out; the cause of the P010 SDR glow cost is not known. The semi-planar layout is not cleared: in the A2 session the cost shows with P010 + SDR specifically, and V-92 stays open. The ruling in D is unchanged: the exact box average stays because the cheap reduction flickers.

**Real 4K VA-API frames (table C).** The 4K Jellyfish sample (untagged, treated as SDR), `koma-viewer --measure 8`, AMD 780M, 3 runs alternating, median with the per-run values in parentheses, in ms:

| Build, glow | Convert p50 | Convert p99 | GPU sum p50 | GPU sum p99 |
|---|---|---|---|---|
| main, off | 2.029 (1.89, 2.03, 2.03) | 2.968 (3.20, 2.49, 2.97) | 5.701 (5.38, 5.71, 5.70) | 6.609 (6.66, 6.41, 6.61) |
| hoist, off | 2.030 (2.20, 1.94, 2.03) | 2.666 (2.68, 2.62, 2.67) | 5.661 (6.06, 5.56, 5.66) | 6.980 (7.27, 6.44, 6.98) |
| main, balanced | 2.548 (2.55, 2.54, 2.56) | 3.051 (3.05, 3.15, 3.04) | 6.378 (6.38, 6.31, 6.60) | 7.203 (7.20, 7.17, 7.70) |
| hoist, balanced | 2.464 (2.48, 2.46, 2.46) | 3.031 (3.01, 3.03, 3.42) | 6.125 (6.31, 6.13, 6.04) | 7.469 (7.47, 7.60, 7.09) |

**Findings C.** Glow off is unchanged by the hoist (convert p50 2.029 → 2.030 ms). With glow Balanced the hoist lowers convert p50 from 2.548 to 2.464 ms (runs 2.54–2.56 against 2.46–2.48), so the glow's real-frame cost fell from +0.52 to +0.43 ms at p50 in this session; a later session (table D) gives +0.63 ms (hoist off 1.833, hoist balanced 2.461), so the cost is quoted as +0.43 to +0.63 ms p50. (The 5c-5 measurement of +0.69 ms included the glass panel shown; this table has glow only.) The +0.43 to +0.63 ms at p50 on the AMD 780M with real 4K frames is over the 0.25 ms per-feature budget; the ruling accepts it because the only cheap reduction, quarter sampling, flickers, and its cause is not known. GPU sum p99 with glow is 7.47 ms (table C), above the 6.06 ms period of the 165 Hz AMD panel (a redraw at every refresh can miss there) and far inside the 33.4 ms period of the 29.97 fps video.

**Quarter-sampling probe (table D; experiment, reverted, never committed).** Sum only pixels with even x and y, real frames, AMD 780M, viewer, median (runs):

| Build, glow | Convert p50 | Convert p99 | GPU sum p50 |
|---|---|---|---|
| hoist, balanced | 2.461 (2.46, 2.46, 2.46) | 3.217 | 6.005 |
| quarter, balanced | 1.927 (1.92, 1.93, 1.93) | 3.361 | 5.409 |
| quarter, off (1 run) | 1.893 (1.89) | 2.981 | 5.382 |
| hoist, off (1 run) | 1.833 (1.83) | 3.512 | 5.348 |

Quarter sampling would cut the glow-on GPU sum p50 cost to about +0.06 ms (5.409 against 5.348 ms with the hoist off); convert p50 is 1.927 ms against 1.893 ms with quarter sampling and 1.833 ms with the hoist off (off rows are 1 run each). Visibility check: CPU, float32, every frame decoded at full resolution with the system FFmpeg, BT.709 or BT.2020 matrix, BT.1886 2.4 or PQ normalised to 1000 cd/m² for linear light, 48 × 24 cells with Koma's cell mapping `pixel * 48 / width`, both averages encoded with the sRGB OETF to 8-bit codes, before the glow level and the blur. The ambient values have no temporal smoothing (they follow each frame), so the frame-to-frame change of the error is what would show as shimmer:

| Clip | Size, frames | Max abs error (codes) | Worst-frame p99.9 (codes) | Max frame-to-frame change (codes) |
|---|---|---|---|---|
| 4K Jellyfish sample | 3840 × 2160, 300 | 6.278 | 4.127 | 4.091 |
| HDR10 cuts clip | 640 × 360, 96 | 6.095 | 5.564 | 6.034 |
| HDR10 metadata clip | 320 × 240, 10 | 105.560 | 105.558 | 106.181 |
| HEVC 10-bit features clip | 320 × 240, 51 | 106.706 | 105.558 | 96.388 |
| SD BT.601 clip | 720 × 576, 10 | 23.350 | 9.824 | 23.350 |
| H.264 clip with AAC | 320 × 240, 50 | 105.579 | 105.558 | 95.113 |
| HLG clip | 320 × 240, 10 | 105.558 | 105.558 | 108.931 |

(320 × 240 test clips have cells of about 7 × 10 pixels.) All values are 8-bit sRGB codes before the glow level and blur.

**Ruling D.** Keep the exact box average (with the hoist). Quarter sampling errs by up to 6 codes on 4K footage with up to 4 codes of frame-to-frame change (about 2 to 3 codes after the Balanced level 0.5), by 23 codes on SD footage, and by up to about 105 codes on synthetic 320 × 240 test clips, visible as flicker in the bars, so the owner's "not noticeable" condition fails. The glow-on cost of +0.43 to +0.63 ms at p50 on the AMD 780M with real 4K frames stays (table C +0.43 ms; table D's later session +0.63 ms), over the 0.25 ms per-feature budget and accepted because the only cheap reduction, quarter sampling, flickers; glow off is unchanged. GPU sum p99 with glow is 7.47 ms, above the 6.06 ms period of the 165 Hz AMD panel (a redraw at every refresh can miss there) and far inside the 33.4 ms period of the 29.97 fps video.

**RTX 4060, V-93 (table E, summarised).** Synthetic frames, Bicubic, 16 runs alternating `pq` / `pq-glow-glass` with `nvidia-smi` sampling every 50 ms (hoisted build), plus an A/B of main against hoisted `pq-glow-glass` with 6 + 6 runs alternating: 28 runs in total. Ranges of the per-run medians in ms:

| Build, case | Runs | Convert p50 / p99 | Convert + scale p50 / p99 |
|---|---|---|---|
| hoisted, pq | 8 | 0.495 / 0.496–0.498 | 0.728–0.729 / 0.737–0.754 |
| hoisted, pq-glow-glass | 8 | 0.609 / 0.61–0.612 | 0.906–0.913 / 0.916–0.932 |
| main, pq-glow-glass | 6 | 0.641 / 0.643–0.676 | 0.939–0.940 / 0.948–0.985 |
| hoist, pq-glow-glass | 6 | 0.609 / 0.61–0.611 | 0.907 / 0.916–0.931 |

**Findings E.** In 28 runs the slow mode (convert p99 about 1.2 ms) never appeared, with either build; clocks stayed at P0, 2010 MHz graphics (memory 7001–8001 MHz at the P3/P0 switches at start). With glow, glass and dynamic peak on, convert p99 rises 0.11 ms and convert + scale p99 about 0.18 ms (0.737–0.754 → 0.916–0.932 ms), within the 0.25 + 0.1 ms per-feature budget. The hoist saves a steady 0.03 ms convert p50 on the RTX (0.641 → 0.609). V-93 is not reproduced: closed as not reproduced, cause of the earlier runs unknown.

**FXC against DXC on Windows CI (table F).** Throwaway workflow on branch `probe/dxc-timing`, run 50591210822, `windows-latest`, deleted afterwards. wgpu 30's default `Dx12Compiler::Auto` loads `dxcompiler.dll` from the DLL search path and falls back to FXC (`wgpu-hal-30.0.2` `dx12/instance.rs:64-90`); Koma builds without `static-dxc` and ships no DXC, so it uses FXC. `WGPU_DX12_COMPILER` is read by `Dx12Compiler::from_env` and `BackendOptions::from_env_or_default` (`wgpu-types-30.0.2/src/backend.rs:565-566, 816+`), and Slint calls the latter (`i-slint-core-1.19.1/graphics/wgpu_30.rs:21`), but Koma builds its own instance with default backend options (`new_without_display_handle`) and hands Slint `WGPUConfiguration::Manual` (`crates/koma-viewer/src/gpu.rs`), so its choice is the default `Auto` (checked 2026-12-20). Same runner, `cargo nextest run -p koma-render` (162 tests), alternating:

| Compiler | Run 1 | Run 2 |
|---|---|---|
| FXC | 111.4 s | 106.9 s |
| DXC | 80.6 s | 82.2 s |

DXC v1.10.2611 (SHA-256 checked, on PATH) saves about 27 s of 107–111 s (25 %). Tests that build a `Renderer` (shader compilation) drop from about 10 s to 5–7 s; the slowest tests (about 20 s: glass refusal tests, histogram reference, exact box average) are WARP-bound and do not change.

**Ruling F.** Stay on FXC for now. DXC saves about 27 s of 107–111 s and Windows CI is inside the 900 s budget (#70: gate 7m42s, mutants 5m22s); moving to DXC means shipping `dxcompiler.dll` and `dxil.dll` (DXC's NCSA-style licence; `dxil.dll` under a Microsoft licence) or building in `static-dxc`, each needing an ADR and a `deny.toml` licence exception; CI-only DXC would test a compiler users do not get. Revisit when a Windows shard nears 900 s, or when first-frame shader compilation is measured on the owner's Windows PC.

### Step 6c: subtitle render time (2026-12-22)
`cargo test --release -p koma-subs --test render_time -- --ignored --nocapture --test-threads=1` on the Linux
development laptop (AMD Ryzen 7 7840HS / Radeon 780M, 16 threads, Ubuntu 26.04.1 LTS, Linux 7.0.0-48-generic),
CPU only. Three runs; load average 1.45 before the first, with a desktop file indexer using about a third of one
core. Each case is 240 pictures. Cells give the median of the three runs, with the worst run's maximum in
parentheses, in ms. A picture of a 24 fps film lasts 41.7 ms.

| Case | Mean | p95 | Maximum |
|---|---|---|---|
| Typeset: 20 events at once (`\pos`, `\blur2`, `\t(\frz360)`, `\k`), libass render and compose, 1920 × 1080 | 8.27 | 10.05 | 11.92 (16.19) |
| Bitmap: 1200 × 140 caption of noise, scaled into 3840 × 2160 | 7.91 | 9.43 | 9.70 (9.73) |
| Bitmap: full 1920 × 1080 rectangle of noise, scaled into 3840 × 2160 | 97.72 | 99.80 | 101.05 (101.84) |

- The typeset case includes libass's first render (fonts already in the fontconfig cache) in its first picture.
- The bitmap cases time `compose_bitmaps` alone, taking two pictures in turn; turning the decoder's palette
  rectangle into a `BitmapImage` is not timed.
- A full-frame image of noise that changes every frame does **not** meet 41.7 ms.

**Canvas ring (spec §6.4).** At most two changes wait (`READY` = 2), so with the visible and the drawn one there
are at most four canvases: 33.2 MB at 1920 × 1080 and 132.7 MB at 3840 × 2160 (width × height × 4 bytes each).
Two 24 fps frame intervals (83.3 ms) cover the maximum of the typeset and caption cases, not the full-frame
noise case (101.8 ms). `READY` is kept **[Call]**: with content that changes on every picture the worker is at most two changes ahead, which covers the typeset and caption cases; no ring size helps a sustained load above 41.7 ms per picture. In steady playback a single full-frame cue can be drawn up to six pictures ahead, so it is normally on time; it can be late after a seek or a burst.

### Step 6d: subtitle pass and upload (2026-12-22)
Linux development laptop (AMD Ryzen 7 7840HS / Radeon 780M RADV Mesa 26.2.4 with `DRI_PRIME=0`, NVIDIA GeForce RTX
4060 Laptop GPU driver 595.112.07 with `DRI_PRIME=1`, Vulkan; release build), one GPU at a time, three runs each.
The desktop was in use; load average 1.1 to 3.3. Cells give the median of the three runs as p50 / p99 in ms.

**Render pass.** `measure sub` (a 2560 × 120 two-line cue box on a 2560 × 1600 canvas) against `measure pq`, each in
its own process, in alternating order. The worst run's p99 is in parentheses. The `pq` subtitle pass is 0.000 ms.

| GPU | Scaler | Subtitle pass | Convert + scale, `sub` | Convert + scale, `pq` | `set_subtitles`, cue box |
|---|---|---|---|---|---|
| AMD 780M | Bicubic | 0.043 / 0.061 (0.063) | 4.212 / 4.594 | 4.112 / 4.608 | 0.025 / 0.055 |
| AMD 780M | Bilinear | 0.045 / 0.063 (0.070) | 3.323 / 3.503 | 3.357 / 3.490 | 0.025 / 0.061 |
| RTX 4060 | Bicubic | 0.011 / 0.012 (0.012) | 0.732 / 0.754 | 0.730 / 0.739 | 0.110 / 0.130 |
| RTX 4060 | Bilinear | 0.017 / 0.018 (0.018) | 1.005 / 1.043 | 0.775 / 0.840 | 0.111 / 0.138 |

On the RTX 4060 with the bilinear scaler, convert + scale is 0.23 ms slower at p50 in `sub` than in `pq` (1.005 against
0.775 ms); the other three rows differ by 0.1 ms or less. The cause is not traced.

The pass meets its budget of 0.1 ms p50 on both GPUs. A full 3840 × 2160 box (33 MB) takes much longer to upload on the
UI thread: 2.2 to 3.6 ms p50 and 2.9 to 4.5 ms p99 on the AMD 780M, 3.0 to 8.8 ms p50 and 5.1 to 11.6 ms p99 on the
RTX 4060. The two ends are the example's two scaler passes; the upload does not depend on the scaler, so the spread is
variation between parts of a run.

**Viewer.** `koma-viewer <clip> --measure 8` in a normal window of 3072 × 1728 physical pixels, hardware decoding.
The clips are synthetic 3840 × 2160 10-bit HEVC at 24 fps, not committed: an ASS sidecar of 20 events spread over the
whole picture, all turning, with blur and karaoke; a full-frame 1920 × 1080 PGS picture that changes every second; and
one that changes every frame. "Off" is the same clip with subtitles off. GPU columns are p50 / p99.

| GPU | Clip | UI frames | UI thread p50 / p99 (worst p99) | Subtitle pass | GPU sum |
|---|---|---|---|---|---|
| AMD 780M | typeset ASS, off | 1284 | 0.006 / 0.802 (0.831) | 0.000 / 0.000 | 5.192 / 5.584 |
| AMD 780M | typeset ASS | 1151 | 0.008 / **3.890** (3.951) | 0.507 / 0.586 | 5.864 / 6.317 |
| AMD 780M | full-frame PGS, off | 1282 | 0.005 / 0.777 (0.840) | 0.000 / 0.000 | 5.193 / 5.881 |
| AMD 780M | full-frame PGS, each second | 1246 | 0.005 / 1.114 (1.355) | 1.004 / 1.154 | 6.157 / 6.736 |
| AMD 780M | full-frame PGS, each frame | 1226 | 0.006 / **3.665** (3.675) | 0.000 / 1.059 | 5.546 / 6.572 |
| RTX 4060 | typeset ASS, off | 1303 | 0.007 / 0.526 (0.536) | 0.000 / 0.000 | 0.895 / 1.205 |
| RTX 4060 | typeset ASS | 1302 | 0.010 / **3.067** (3.103) | 0.154 / 0.183 | 0.963 / 1.198 |
| RTX 4060 | full-frame PGS, off | 1300 | 0.007 / 0.547 (0.548) | 0.000 / 0.000 | 0.913 / 1.243 |
| RTX 4060 | full-frame PGS, each second | 1301 | 0.007 / 0.623 (0.653) | 0.229 / 0.262 | 1.132 / 1.536 |
| RTX 4060 | full-frame PGS, each frame | 1301 | 0.007 / **3.282** (3.547) | 0.000 / 0.225 | 0.892 / 1.294 |

- **UI-thread budget (≤ 2 ms p99):** missed with typeset ASS and with a full-frame picture that changes every frame.
  The changes of the one-second clip are under 1 % of the UI frames, so its p99 does not show what one upload costs.
- The every-frame clip was blank in the screenshots taken about 3 s in, and its pass p50 of zero says most draws had
  no subtitle. This matches the step 6c deferred finding about decoded full-frame pictures filling their 64 MiB limit
  **[Call]** (the cause was not traced here), so its figures cover only part of the run as drawn. The one-second clip
  stayed on screen through 19 s.
- With either subtitle clip the AMD 780M's GPU sum p99 (6.3 to 6.7 ms) is above the 6.06 ms period of its 165 Hz
  panel; without subtitles it is 5.6 to 5.9 ms.
- The typeset script of the step 6c render-time test, run again, takes 8.32 to 8.41 ms mean, 10.02 to 10.34 ms p95 and
  12.32 ms at most on the subtitle thread at 1920 × 1080.

**Decision.** A large changed box is over the UI budget for typeset ASS as well as for bitmaps. Nothing is changed in
step 6d; it was fixed as its own change ([below](#staged-subtitle-upload-in-the-viewer-2026-12-24)). Real files have not
been measured.

### Staged subtitle upload in the viewer (2026-12-24)
The subtitle thread copies each canvas into an upload buffer, and the UI thread only records the copy to the texture
([design](../superpowers/specs/2026-12-24-subtitle-upload-design.md)). Same laptop and drivers as in step 6d: release build,
`koma-viewer <clip> --measure 8` in a normal window of 3072 × 1728 physical pixels on the 165 Hz panel, hardware
decoding, mains power, balanced profile, one GPU at a time, three runs each, staged and direct in alternating order.
"Direct" is the same code with the ring switched off, so that the UI thread uploads the canvas as before.

The clips are those of step 6d with their subtitles as the default track, and without sound. "Light" is a synthetic
1920 × 1080 H.264 SDR clip at 24 fps with the same typeset script. "Off" is the clip without its subtitle track.
Cells are p50 / p99 in ms, medians of the three runs, with the worst run's p99 in parentheses. "Changes" are only the UI
frames in which the subtitles changed, also to nothing: about 190 a run for typeset, 9 for each second (8 uploads) and 62 to 69
for each frame (49 to 52 uploads), so for those two the p99 is the longest one or nearly so. All four columns leave out the first 10 samples
of a run when there are more than 20.

| GPU | Clip | UI thread, direct | UI thread, staged | Changes, direct | Changes, staged |
|---|---|---|---|---|---|
| AMD 780M | typeset ASS | 0.008 / **3.611** (3.816) | 0.010 / 1.004 (1.063) | 2.758 / 4.001 | 0.549 / 1.129 (1.737) |
| AMD 780M | full-frame PGS, each second | 0.005 / 1.210 (**2.273**) | 0.005 / 0.865 (0.956) | 2.647 / 6.886 | 0.566 / 1.774 (1.895) |
| AMD 780M | full-frame PGS, each frame | 0.006 / **3.469** (3.660) | 0.006 / 1.079 (1.154) | 2.798 / 4.183 | 0.613 / 1.155 (1.326) |
| AMD 780M | light, typeset ASS | 0.007 / **3.338** (3.616) | 0.012 / 0.880 (0.951) | 2.659 / 4.019 | 0.701 / 1.013 (1.188) |
| AMD 780M | typeset, off | 0.005 / 0.807 (0.870) | 0.005 / 0.785 (0.788) | – | – |
| RTX 4060 | typeset ASS | 0.010 / **2.979** (3.057) | 0.013 / 0.679 (0.708) | 2.627 / 3.110 | 0.536 / 0.751 (0.754) |
| RTX 4060 | full-frame PGS, each second | 0.007 / 0.622 (0.677) | 0.007 / 0.567 (0.622) | 2.763 / 2.973 | 0.413 / 0.574 (0.595) |
| RTX 4060 | full-frame PGS, each frame | 0.007 / **3.233** (3.260) | 0.007 / 0.672 (0.715) | 2.921 / 3.750 | 0.531 / 0.768 (0.938) |
| RTX 4060 | light, typeset ASS | 0.011 / **2.796** (2.847) | 0.013 / 0.626 (0.633) | 2.487 / 2.925 | 0.498 / 0.770 (0.941) |
| RTX 4060 | typeset, off | 0.007 / 0.539 (0.553) | 0.007 / 0.533 (0.548) | – | – |
| RTX 4060 | light, off | 0.007 / 0.491 (0.545) | 0.007 / 0.484 (0.495) | – | – |

- **The UI-thread budget (≤ 2 ms p99) is met** with every clip on both GPUs, also in the worst run and when only the
  frames with a change are counted. Single frames are still longer: with the ring up to 3.5 ms on the AMD 780M and
  14.8 ms on the RTX 4060. Frames like these also come without subtitles (up to 3.1 and 9.2 ms); the cause is not traced.
- **No direct upload** happened with the ring in any run: every canvas was staged, also in the first second.
- **GPU sum** (p50 / p99, direct → staged): typeset 5.880 / 6.154 → 5.888 / 6.484 ms (AMD) and 0.969 / 1.197 →
  1.030 / 1.308 ms (RTX); each frame 5.535 / 6.686 → 5.515 / 6.942 and 0.941 / 1.459 → 0.959 / 1.479 ms; light 3.121 / 3.371 →
  3.269 / 3.470 and 0.599 / 0.804 → 0.616 / 0.874 ms. The p99 is up to 0.33 ms higher with the ring for typeset on the AMD
  780M, where single runs of one build differ by up to 0.27 ms. On the AMD 780M the light clip's
  p50 is 0.15 ms higher in every run, all of it in the scale pass (1.85 → 2.01 ms), and on the RTX 4060 the typeset clip's scale pass is 0.04 ms longer:
  more than the runs differ. The copy is recorded right after that pass; whether it causes this was not traced. The copy has no timestamps of its own.
  The GPU sum with subtitles stays above the 6.06 ms period of the AMD laptop's 165 Hz panel at p99, as before.
- **Drawing and staging** were timed on the subtitle thread with temporary code that is not in the repository, two runs
  per clip, with the first 5 changes of each run left out here and given below. Mean / p95 / maximum in ms, each the worse of the two runs; the first column includes the second:

| GPU | Clip | Draw and stage | Stage only |
|---|---|---|---|
| AMD 780M | typeset ASS | 28.35 / 31.23 / 36.44 | 2.48 / 3.56 / 8.40 |
| AMD 780M | light, typeset ASS | 29.67 / 33.28 / 34.72 | 2.25 / 3.50 / 4.38 |
| RTX 4060 | typeset ASS | 25.48 / 29.07 / 31.55 | 2.09 / 2.66 / 3.17 |
| RTX 4060 | light, typeset ASS | 29.29 / 36.47 / 41.98 | 2.09 / 2.99 / 6.50 |

  A 24 fps picture lasts 41.7 ms: in this steady state one change of about 1,510 was longer. The typeset script then fits, but with little room, and it
  would not fit 30 fps every time. The time goes into drawing, not into staging. The full-frame picture that
  changes each second takes 35 to 38 ms, and at most 40.0 ms (four changes per run).
- **The first changes are slower and often late.** Of the 60 left out above (5 in each of 12 runs, the full-frame clip included), 24
  took over 41.7 ms to draw and stage, and 12 of those also without the staging. Highest of the two runs per clip, in ms:

| GPU | Clip | Draw and stage | Stage only |
|---|---|---|---|
| AMD 780M | typeset ASS | 96.3 | 36.2 |
| AMD 780M | light, typeset ASS | 60.5 | 29.7 |
| AMD 780M | full-frame PGS, each second | 106.5 | 40.5 |
| RTX 4060 | typeset ASS | 66.4 | 24.1 |
| RTX 4060 | light, typeset ASS | 56.0 | 14.5 |
| RTX 4060 | full-frame PGS, each second | 61.5 | 13.5 |

  The slow staging is probably the making of the ring's five buffers, at the first canvas and again when a box does not fit; this was not
  traced. The subtitles are late then, not the video. These runs made a new ring at each canvas size. Now the ring stays when the size
  changes; no figure here was measured again with that, and resizing the window has not been measured.

- **The slow RTX 4060 of the design was not met.** The copy-only benchmark took 15 ms for a direct upload on an otherwise
  idle card. In the viewer the light clip's direct upload took 2.5 ms p50. `nvidia-smi`, sampled every 200 ms, showed P0 or P3
  with a PCIe 4.0 x8 link in the light clip's runs beyond their first second, because the viewer draws at every refresh. Three more
  runs without the sampling gave the same (UI p99 2.822 ms direct, 0.600 ms staged). A change while the card sleeps, such as a
  style change after a long pause, has not been measured.

**Limits.** One laptop, Linux, XWayland, synthetic clips, 8 s runs. The desktop was in use by a file indexer (load average 1.0 to 2.0).
The clip that changes every frame shows only about 50 pictures and is then blank, as in step 6d. Real files, Windows, macOS, battery power and
software decoding have not been measured.

### The buttons of a row (2026-12-24)
The scene "shelf, wheel" of the gallery's `--measure`, with the pointer over the row, so that its buttons show. "First version" is
58d50af, where the fill and fade of the buttons were bound to the row's offset. Now they are bound to a copy that changes only
when a button comes or goes.

On the AMD 780M at 165 Hz (`DRI_PRIME=0`, normal window, mains power, balanced profile), six runs each in rotating order, lowest to
highest run:

| | Frames in 4 s | UI thread p50, ms | UI thread p99, ms |
|---|---|---|---|
| `main` (51af6d3) | 495 to 498 | 1.23 to 1.26 | 2.32 to 2.89 |
| first version (58d50af) | 654 to 658 | 1.24 to 1.41 | 2.54 to 2.76 |
| final code (fab405c) | 534 to 540 | 1.26 to 1.31 | 2.43 to 2.86 |

The first version drew 32 % more frames than `main`, the final code 8 % more: Slint draws once more after a frame in which a binding
of a visible element may have changed, and the copy removes most of those. A frame of the final code takes about 0.03 ms more at the
median than on `main`; at p99 the runs overlap. The budget of 2 ms at p99 is missed, as on `main`.

The final code in a virtual X server of 1440 × 900 with a software GPU (lavapipe) at 60 Hz, three runs each in turn, UI thread per
frame in ms. Only the comparison counts:

| | Frames in 4 s | p50 | p99 |
|---|---|---|---|
| `main` (51af6d3) | 247 / 247 / 247 | 1.80 / 1.82 / 1.72 | 3.11 / 3.01 / 2.81 |
| first version | 245 / 246 / 246 | 2.16 / 2.10 / 2.09 | 3.19 / 3.61 / 3.29 |
| final code | 245 / 246 / 246 | 2.18 / 1.95 / 2.01 | 3.29 / 3.68 / 3.42 |

At 60 Hz every refresh draws a frame anyway, so the extra frames do not show here. With the software GPU a frame with the buttons takes
about 0.2 ms more at the median and 0.2 to 0.7 ms more at p99 than on `main`; the AMD GPU does not show this. At rest nothing is drawn,
as before.

### GPU time of the interface (2026-12-24)
`koma-ui`'s gallery with `--measure`, release, on the Linux development laptop: 2560 × 1600 panel at 165 Hz (6.06 ms per
frame) driven by the AMD 780M, mains power, balanced profile, the code of `9ff6ecc`. A throwaway Vulkan layer put a timestamp
around every queue submission (Skia's and wgpu's); a frame's GPU time is their sum, without the gaps between them. Three
runs per GPU in the normal window (1921 × 1201), one maximised (2560 × 1557). A second agent checked the figures against
the raw data.

| GPU, window | p50 by scene | Highest scene p99 | Longest frame | Frames over 6.06 ms | Late frames per run |
|---|---|---|---|---|---|
| AMD 780M, normal | 0.47–2.28 ms | 2.76 ms | 4.15 ms | 0 | 31–48 of about 3,420 |
| RTX 4060, normal | 0.15–0.77 ms | 2.89 ms | 3.18 ms | 0 | 177–307 of about 3,100 |
| AMD 780M, maximised | 0.76–3.71 ms | 4.56 ms | 5.43 ms | 0 | 68 of 3,349 (one run) |
| RTX 4060, maximised | 0.17–0.88 ms | 8.17 ms | 8.24 ms | 21 of 3,911 | 358 of 2,940 (one run) |

- **No GPU work needs to be saved now** for the interface alone at 165 Hz in the normal window. The AMD GPU stayed at
  800 of 2700 MHz. Maximised, the reserve is smaller, and the RTX 4060 went over the period in two sheet scenes while in a
  reduced power state (cause not proven).
- **The RTX 4060's frames are copied over PCIe to the AMD GPU**, which drives the panel. The copy is not in the figures
  (about 4.6 ms calculated at PCIe generation 1). It has about five times as many late frames as the AMD GPU; its low power
  states slow both drawing and copy, and the two shares were not separated.
- The maximised RTX count of late frames is too low, as the median interval of its tabs scene was itself 8.98 ms.
  `nvidia-smi` read the clocks every 100 ms in every RTX run; what that does to late frames is not known.
- **Not to be assumed:** a frame below 6.06 ms of GPU time is not thereby on time (from its first submission until the GPU
  was done, some frames took longer); the wheel scenes turn the wheel every 8 ms and say nothing about 165 Hz. Not
  measured: video under the interface, 240 Hz, battery power, the compositor.

### Dragging the scroll bar (2026-12-24)
The scene "grid, bar dragged" of `cargo run --release -p koma-ui --example gallery -- --measure` pulls the thumb of the page
with 10,000 items down by 1 px every 8 ms and back up. One pixel is about 590 px of the page, nearly two of its rows, so nearly
every step creates about two rows of cards. Same laptop and settings as [below](#step-7-the-interfaces-frames-2026-12-23) (AMD GPU, normal window,
balanced profile), but the display ran at 240 Hz. Two runs; in a third the window got no frames from the second scene on,
probably because it was hidden, so it is left out. ms, p50 / p99 / longest of each run:

| Scene | Interval | Drawing | UI thread |
|---|---|---|---|
| grid, bar dragged | 8.00 / 8.47 / 16.45; 8.00 / 8.59 / 16.30 | 1.88 / 2.65 / 3.34; 1.95 / 2.58 / 3.94 | 2.76 / 4.13 / 4.70; 2.86 / 4.20 / 5.05 |
| grid, wheel | 4.17 / 5.25 / 12.37; 4.17 / 4.84 / 9.01 | 1.01 / 1.59 / 9.12; 1.02 / 1.42 / 2.44 | 1.56 / 2.77 / 3.20; 1.55 / 2.81 / 3.80 |

- The budget of 2 ms at p99 is **missed**, as in the other scenes, and here the median misses it too.
- Not tried: giving the elements of the cards that go to those that come, instead of creating new ones. It could save most of
  the difference, but an element would then change its item while it may have the focus, so it is not a small change.

### Step 7: the interface's frames (2026-12-23)
`cargo run --release -p koma-ui --example gallery -- --measure` plays each scene for 4 s and closes the window. Linux
development laptop (AMD Ryzen 7 7840HS / Radeon 780M, RADV, `DRI_PRIME=0`), a normal Wayland window of 1440 × 900 on the
165 Hz panel at scale 1.33, mains power, balanced power profile. Four runs, in turn with runs of the code before (below); load
average 5.6 when they began, just after a build, and 0.5 at the end. A throwaway library was loaded that marks the end of each
frame; it adds about 0.03 ms to a frame here. A cell gives, in ms, the median of the runs' p50 and p99 and, in
parentheses, the p99 of the worst run and the longest single value of all runs.

- **Interval:** from one frame's start to the next, while something moves. A held arrow key that moves the focus to a card in
  view draws one frame and then none until the key repeats; that pause is not counted.
- **Drawing:** between Slint's notifications before and after rendering, without submitting and presenting.
- **UI thread:** the processor time of the thread from the end of drawing one frame to the end of drawing the next, for
  every frame (`/proc/thread-self/schedstat` at the time): submitting and presenting the earlier frame, events, layout,
  drawing. Time spent waiting, as for the display, is not in it.
- **First frame:** the same for the first frame after an action, which creates the page, sheet or menu: median, and the
  longest of all runs in parentheses.
- **Late:** intervals of more than 1.5 times the median, which stand for missed vsyncs; presentation times were not read.
  Median of the runs, and the worst run in parentheses. The wheel scenes turn the wheel every 8 ms on a display of 6.06 ms and
  draw only then, so they say nothing about missed vsyncs.

Noted 2027-01-01: these figures read a processor time that the kernel brings up to date only at its scheduler tick
(1 ms on this laptop), so the time of a single frame could be off by almost 1 ms. The gallery reads
`CLOCK_THREAD_CPUTIME_ID` since [pull request 9](#step-11-pull-request-9-frame-times-with-real-cards-2027-01-01).

| Scene | Frames | Interval | Drawing | UI thread | First frame | Late |
|---|---|---|---|---|---|---|
| idle, home | none | – | – | – | – | – |
| shelf, wheel | 497 | 8.01 / 8.53 (10.98, 14.55) | 0.59 / 1.20 (1.22, 2.44) | 1.28 / 2.24 (2.33, 4.10) | – | – |
| push and pop | 338 | 6.06 / 12.12 (12.32, 18.04) | 0.97 / 2.25 (2.59, 5.56) | 1.65 / 3.63 (4.55, 6.85) | 2.92 (4.81) | 6 (9) |
| tabs | 340 | 6.06 / 10.29 (10.73, 17.83) | 1.14 / 2.88 (4.05, 7.49) | 1.93 / 4.15 (5.55, 8.67) | 3.17 (5.66) | 5 (7) |
| sheet | 362 | 6.07 / 11.34 (12.17, 17.42) | 0.64 / 2.61 (2.70, 7.86) | 1.37 / 4.26 (4.47, 9.56) | 4.11 (9.56) | 5 (8) |
| glass sheet | 360 | 6.06 / 11.59 (12.26, 18.88) | 0.64 / 2.76 (2.88, 4.88) | 1.32 / 4.30 (4.66, 6.44) | 3.62 (6.44) | 5 (9) |
| menu | 337 | 6.06 / 11.99 (12.10, 20.97) | 0.56 / 2.26 (2.70, 3.16) | 1.33 / 4.27 (4.65, 5.10) | 3.72 (5.10) | 8 (10) |
| grid, wheel | 505 | 8.01 / 8.46 (8.58, 13.09) | 1.08 / 1.87 (1.96, 2.87) | 1.82 / 2.93 (3.29, 4.09) | – | – |
| grid, arrow held | 648 | 6.07 / 6.83 (10.16, 18.97) | 1.13 / 2.09 (2.16, 2.94) | 1.94 / 3.08 (3.13, 3.79) | – | 2 (7) |
| grid, pushed page | 335 | 6.05 / 9.63 (11.66, 18.39) | 1.17 / 2.57 (2.99, 3.25) | 1.90 / 4.14 (5.14, 6.08) | 3.58 (6.08) | 5 (7) |
| menu over grid | 330 | 6.05 / 12.06 (12.38, 13.39) | 0.77 / 2.98 (3.10, 3.93) | 1.55 / 5.04 (5.25, 6.18) | 4.25 (6.18) | 12 (13) |
| glass sheet over grid | 361 | 6.06 / 11.92 (12.14, 16.59) | 0.76 / 2.12 (2.44, 3.95) | 1.47 / 4.20 (4.46, 5.68) | 3.61 (5.68) | 4 (8) |
| idle, grid | none | – | – | – | – | – |

- **Idle:** met; not one frame in 4 s, on both pages.
- **After the parity fixes** (`feat/ui-mock-parity`, 2026-12-23): three runs each of `main` and the branch in turn, same laptop, without the marking library. The median UI thread p99 of a scene is between 0.7 ms lower and 0.3 ms higher than on `main`, within the noise of runs of the same code; late frames likewise. No scene got measurably slower, and the budget is still missed.
- **UI thread (≤ 2 ms p99):** **missed** in every scene: 2.2 to 5.0 ms, 5.6 ms in the worst run, and 9.6 ms for the longest
  frame, the first sheet. The median is within the budget. S2 had 3.4 ms on this GPU
  ([ADR-0003](../adr/0003-slint-ui-with-skia-wgpu.md#spike-results)). The frames that create a page, sheet or menu set the
  p99: they take 2.9 to 4.3 ms at the median. The first figures of this section (2.6 to 4.5 ms) left them out.
- **Zero missed vsyncs:** **missed**; 2 to 12 late frames in a scene of 330 to 648, 13 in the worst run, without the wheel
  scenes. The number changes from run to run by as much. Phase 1 step 11 judges this budget.
- **10,000 items:** a grid or shelf creates only what is near the view. Scrolling the grid costs about 0.5 ms more at the
  median than scrolling the shelf page.

**A covered page is one picture.** While a sheet or menu is there, Slint keeps the page below it as a texture
(`cache-rendering-hint`, set by `PageBridge.covered`) and does not walk its items again. Runs without and with it, in turn,
four each, all frames of a scene together (1,332 to 1,448), UI thread in ms. These are the runs of the table above, from the
library's marks and without its own 0.03 ms, so the longest values are that much lower:

| Scene | p50 | p95 | p99 | Frames over 2 ms | Longest of each run |
|---|---|---|---|---|---|
| sheet | 1.68 → 1.38 | 2.51 → 2.29 | 4.04 → 4.12 | 26 % → 12 % | 4.5 to 7.3 → 6.9 to 9.5 |
| glass sheet | 1.64 → 1.31 | 2.39 → 2.11 | 4.17 → 4.31 | 21 % → 7 % | 5.0 to 6.2 → 5.0 to 6.4 |
| menu | 1.63 → 1.34 | 2.50 → 2.17 | 4.26 → 4.28 | 19 % → 6 % | 3.8 to 4.9 → 3.9 to 5.1 |
| menu over grid | 1.91 → 1.47 | 2.85 → 2.38 | 4.81 → 5.04 | 40 % → 9 % | 4.6 to 5.4 → 4.6 to 6.2 |
| glass sheet over grid | 1.93 → 1.43 | 2.73 → 2.25 | 4.49 → 4.18 | 39 % → 10 % | 4.5 to 5.9 → 4.5 to 5.7 |

The mean of a run, over all frames that follow another within 100 ms, falls from 1.82 to 1.68 ms (median of the four runs). The
p99 of these scenes does not fall. The first sheet of a run takes longer, once: 5.7 → 8.4 ms, the mean of the four runs.

In the scenes without a sheet or menu the mean per frame changes by −0.03 to +0.10 ms. That is mostly noise: between runs of the
same code this mean differs by up to 0.27 ms. The tab change may really be a little slower: its p50 went from 1.79 to 1.92 ms and its
frames over 2 ms from 29 % to 43 %, and in all runs of that day with the change the p50 was 1.87 to 1.99 ms (six runs), without
it 1.70 to 1.88 ms (eleven runs). With one row less beyond the view as well (below), it was 1.71 to 1.97 ms (six runs). The cause
is not known.

The texture is as large as the window (9 MB here). Slint lets go of it when it next draws the page without a cover; whether Skia
keeps that memory for later was not checked. Not measured either: a page that changes while it is covered, as by a spinner or a
picture that fades in. It is then drawn into the texture again for each frame, which should cost at least as much as drawing it without one.

**The picture stays the same.** 17 still scenes at scale 1 and 1.33, drawn by the software GPU (lavapipe, Xvfb) before and
after the change: identical without a sheet or menu; with one, at most 0.1 % of the pixels differ, by one level of 255. After the
window was made smaller under a sheet at scale 1.33, 8 pixels differ by up to 9 levels.

**The window buttons may cost up to about 0.1 ms per frame.** The gallery before task 17 (window with a frame, no buttons), with
its first version, and now, after the tooltip's change handler went from every control to those with a tooltip: five runs each in
turn on 2026-12-23, same machine and settings as above, without the throwaway library, load average 4.5 at the start, just after
a build, and 0.7 at the end. A cell gives before / first version / now: UI thread in ms, median of the runs; the longest value and
the late frames are of all five runs:

| Scene | p50 | p99 | Longest | Late frames |
|---|---|---|---|---|
| shelf, wheel | 1.23 / 1.29 / 1.27 | 2.73 / 2.92 / 2.80 | 3.56 / 3.46 / 4.19 | – |
| push and pop | 1.63 / 1.70 / 1.65 | 4.42 / 4.03 / 4.34 | 7.39 / 6.21 / 7.32 | 28 / 25 / 24 |
| tabs | 1.80 / 1.84 / 1.85 | 5.02 / 5.41 / 5.18 | 8.57 / 8.62 / 9.46 | 27 / 25 / 26 |
| sheet | 1.37 / 1.43 / 1.37 | 4.48 / 4.58 / 4.78 | 8.64 / 9.46 / 6.62 | 27 / 28 / 29 |
| glass sheet | 1.42 / 1.36 / 1.31 | 4.56 / 4.25 / 4.30 | 6.42 / 5.81 / 7.15 | 38 / 22 / 19 |
| menu | 1.18 / 1.20 / 1.29 | 4.41 / 4.28 / 4.38 | 5.29 / 5.47 / 5.13 | 46 / 42 / 40 |
| grid, wheel | 1.82 / 1.86 / 1.86 | 3.30 / 3.34 / 3.34 | 4.85 / 4.20 / 4.19 | – |
| grid, arrow held | 1.89 / 2.06 / 1.94 | 3.40 / 3.55 / 3.52 | 4.51 / 4.71 / 4.19 | 10 / 9 / 14 |
| grid, pushed page | 1.86 / 1.93 / 1.95 | 4.40 / 4.90 / 4.46 | 5.67 / 6.79 / 5.98 | 18 / 17 / 19 |
| menu over grid | 1.46 / 1.51 / 1.50 | 4.55 / 4.80 / 5.11 | 6.03 / 6.16 / 6.20 | 37 / 31 / 38 |
| glass sheet over grid | 1.46 / 1.53 / 1.57 | 4.60 / 4.14 / 4.09 | 6.23 / 6.22 / 5.48 | 20 / 24 / 25 |

- **Held arrow key:** 1.76 to 2.10 ms at the median before, 1.92 to 2.11 with the first version, 1.86 to 2.13 now. It is now slower
  than before in three of the five rounds; in three earlier rounds the first version was slower in all, by about 0.1 ms. The
  difference is as large as that between runs of the same code.
- **All scenes:** the p50 is now higher than before in nine of eleven, by 0.02 to 0.11 ms, equal in one and lower in one. The mean
  over all scenes and runs went from 1.56 to 1.60 ms, that of the p99 from 4.11 to 4.17 ms. Late frames went from 251 to 234.
- So a small cost is likely and not ruled out by these runs. That moving the handler made anything faster is not shown either.
- Idle still draws no frame.

**Where the time goes.** One run of all scenes before the change, sampled by the UI thread's processor time (a throwaway
library, loaded with `LD_PRELOAD`, that takes a stack at each `SIGPROF` of a `CLOCK_THREAD_CPUTIME_ID` timer and marks the end of
each frame; symbols from `addr2line`; 8,998 samples; `perf` is not allowed on this machine). ms per frame; the sampling itself
adds about 0.2:

| Part | Usual frame | Slowest 3 % (from 2.79 ms) |
|---|---|---|
| Slint's `WGPUSurface::render`, all of the following | 1.51 | 2.74 |
| Walking and drawing the items | 0.89 | 1.94 |
| … of that, text (its layout is cached) | 0.25 | 0.62 |
| … of that, images | 0.10 | 0.37 |
| Skia's flush | 0.22 | 0.44 |
| Handing the work to the GPU and presenting | 0.26 | 0.37 |

`koma-ui`'s own Rust code takes about 1 %. Waiting for the display is not in these times: they are processor time.

**What Slint 1.19.1 allows** (read in its sources on 2026-12-23):

- Every frame draws the whole window. `Surface::use_partial_rendering` is false unless a surface overrides it, and
  `WGPUSurface` does not (`i-slint-renderer-skia-1.19.1/lib.rs`, `wgpu_30_surface.rs`); it also passes a buffer age of 0.
- Each frame visits every element, also those that draw nothing, such as a `TouchArea`, and those out of view
  (`i-slint-core-1.19.1/item_rendering.rs`, `render_item_children`). A card has 15.
- Each frame makes three submissions: clearing, Skia's work and one before presenting. The present mode is always
  `AutoVsync`.

**Tried and not kept** (UI thread; each in turn with the code before, two runs unless noted):

| What | Result |
|---|---|
| Each card as a texture | grid by wheel p50 2.00 → 1.50 ms, but tab change p99 3.9 → 7.8 ms: a new page makes all its textures in one frame |
| Each page always as a texture | push and pop p50 1.51 → 0.88 ms, but tab change p99 5.0 → 7.6 ms and push and pop p99 4.5 → 5.2 ms |
| One row or item beyond the view instead of two (four runs) | mean 1.68 → 1.67 ms: no difference |
| One codegen unit; with link-time optimisation too | mean 1.81 → 1.78 and 1.79 ms: no difference |
| `jemalloc` for memory (`LD_PRELOAD`) | mean 1.81 → 1.75 ms |
| The focus ring created only for the focused element (one run, before the first frames were counted) | no difference |

**What is left, for the owner.** Nothing in `koma-ui` alone is known to bring the p99 to 2 ms, because one frame has to
create and draw a whole page, sheet or menu.

| Option | Gain | Cost |
|---|---|---|
| Another budget, such as 2 ms at p95 and no missed vsync | p95 is 2.0 to 2.7 ms now | a decision; at 240 Hz a frame has 4.17 ms, and the frames that create something can take longer |
| Partial drawing on wgpu in Slint | not measured; helps where little changes (hover, menus, spinners), not in scrolling, tab changes or pushes | a change in Slint: to be accepted there, or a fork to maintain |
| Fewer submissions per frame in Slint | below 0.3 ms, the whole of handing over and presenting | the same |
| Another memory allocator | about 0.06 ms | a dependency in C and an ADR |
| Cards as textures, made over several frames | up to 0.5 ms in the grid | cards of a new page appear one after the other, which changes the look; graphics memory |

The power profile stayed at balanced: between frames the core's speed changed by a factor of two, measured by a fixed loop
after each frame. The next part measures its share.

**Second search: half of the time is the resting processor** (branch `perf/ui-thread-budget`, 2026-12-23 and 24; same laptop and
settings, load average 0.4 to 1.5 at the start of each run). Runs in which the window got no frames, probably because it was hidden, were
left out and repeated. All values are the UI thread's ms per frame, p50 / p99 unless said
otherwise.

*Processor at rest or kept awake.* The UI thread was bound to one core; in the second case an endless loop of the lowest priority
(`SCHED_IDLE`) ran on that core too, so that it neither slept nor slowed down. It gives way to the UI thread and is not counted. The same
program, the median of three runs each:

| Scene | At rest | Kept awake |
|---|---|---|
| shelf, wheel | 1.22 / 2.25 | 0.64 / 1.42 |
| tabs | 2.04 / 5.00 | 0.93 / 3.81 |
| menu | 1.44 / 4.59 | 0.55 / 3.19 |
| grid, wheel | 1.82 / 2.96 | 1.00 / 2.15 |
| mean of the eleven scenes | 1.58 / 4.12 | 0.76 / 2.91 |

*A frame in which nothing changes.* The window was only asked to draw again (throwaway scenes, two runs; the range is of the two):

| Page | Every 6 ms, p50 / p99 | Every 250 ms: median, longest of 14 |
|---|---|---|
| without content, only the top bar | 0.78 / 2.1 | 2.1 to 2.9, 3.4 to 4.3 |
| Home | 1.1 to 1.2 / 2.4 | 2.9 to 3.9, 5.2 to 6.3 |
| Films (grid) | 1.3 / 2.6 | 3.4 to 4.3, 5.1 to 5.4 |

So the first frame after a rest takes 2 to 3 ms even when the page is empty and nothing is created. In the scenes that open something, such frames
are 2 to 4 % of all, so they set the p99. **No change in `koma-ui` can meet 2 ms at p99 in these scenes on this machine at this power setting.** Even with
the processor kept awake, most scenes miss it.

*The slow frames.* Stacks of the UI thread about every 0.15 to 0.2 ms of its processor time (throwaway library; 68 first frames, 3.87 ms on average; the parts
overlap only where said):

| Part of a first frame | ms |
|---|---|
| Creating the elements, with the texts' sizes that their layout asks for | 0.4 (0.9 when a sheet or menu opens) |
| Walking and drawing the items, with property evaluation | 1.7 |
| … of that, texts | 0.5 |
| Skia's flush | 0.3 |
| Clearing submission, getting the next picture, presenting | 0.5 |
| Events, timers and change handlers | 0.6 |
| Not attributed, about | 0.4 |

**Kept:**

- **The focus ring asks first whether rings show at all** (`control.slint`). Slint draws a cached page again when a property that its
  drawing read may have changed, also when the value stays the same. The ring read `focused`, so each closing sheet or menu, which gives
  the focus back, drew the covered page once more: 1.5 ms of the 3.8 ms of that frame, 0.6 ms after the change (one profile each,
  over four scenes). With the keyboard in use the ring really changes, and the page is still drawn again. In turn, every control of the page
  now reads whether rings show: changing between keyboard and pointer under a sheet or menu draws the covered page again, once for each
  change (from reading the code, not measured).
- **The gallery's pictures are textures.** A picture made with `Image::from_rgb8` has no cache key, so Slint converts and uploads it
  again for each element that shows it (`i-slint-renderer-skia-1.19.1/cached_image.rs`): over 1 ms of the 4.8 ms of a tab's second frame, which
  went to 2.2 ms (Films) and 3.3 ms (Home). This makes the gallery like the app is to be, not the interface faster: **step 11 has to upload artwork as
  textures off the UI thread**.

| Three runs each | Before | Ring | Ring and textures |
|---|---|---|---|
| kept awake: p99, mean of the eleven scenes | 2.91 | 2.72 | 2.64 |
| kept awake: first frames, median, mean of the eight scenes that have them | 2.69 | 2.28 | 2.30 |
| normal: p99, mean of the eleven scenes | 4.11 | – | 4.24 |
| normal: first frames, median, mean of the eight scenes | 3.67 | – | 4.17 |
| normal: late frames, all runs | 142 | – | 141 |

With the processor kept awake the changes gain 0.3 to 0.4 ms. At the normal setting no gain can be shown: the first frames of single runs differ from 3.6 to 4.3 ms
before and from 3.6 to 4.4 ms after the changes. The budget is still missed in every scene (p99 2.7 to 5.3 ms). In one of the 16
still scenes at each of the scales 1 and 1.33 (lavapipe, Xvfb), the scrolled grid, 16 and 725 pixels differ by at most 1 and 3 levels of 255; at 1.33 two runs of the old code
differ as much. The controls page differs only at its turning spinner, as two runs of the old code do. All others are identical, also those with the focus ring.

**Not kept:** no items beyond the view, the most that creating them later could give: p99 2.74 → 2.47 ms, grid p50 1.02 → 0.89 ms (kept awake,
two runs each; not measured at the normal setting). Scrolling needs these items, and the budget would still be missed. Asking the scheduler for a fast core (`uclampset -m 1024`, two runs): no difference; the processor picks its own speed here
(`amd-pstate-epp`).

| Further option | Gain | Cost |
|---|---|---|
| Judge the budget with the first frame after a rest left out, or at p95 | the frames of a running animation are 1.2 to 2.0 ms at the median | a decision; the grid's p99 while scrolling, 3.4 ms, is still above |
| Keep the processor awake while something moves (a loop of low priority) | p99 about 30 % lower, medians halved | power and heat, a workaround for each system; not tried in the app; not recommended |
| Another power profile | not measured | the user's choice, not the app's |
| Reuse one hidden sheet and menu instead of creating them | at most the 0.9 ms of creating | more state to reset, memory; does not reach the budget |

### Library queries (2026-12-24)
`cargo run --release -p koma-db --example measure` on the Linux development laptop (AMD Ryzen 7 7840HS, mains power, balanced power profile, load average about 2.6), three runs with 200 questions each. Made-up
libraries: half films, nearly half episodes (24 a show), 2 % other videos; a quarter of the shows is watched, a quarter was never started, and two thirds of everything else have a state; 1 % of the files are missing, and three
folders are left out, one with a seventh of the films. The median and the 95th percentile are the median of the three runs, the longest is that of all. A row of 60 includes its cards; a grid is the ids of all titles. ms:

| Question | 10,000 items: p50 / p95 / longest | 50,000 items: p50 / p95 / longest |
|---|---|---|
| Row: recently added | 4.1 / 4.3 / 6.3 | 15.1 / 16.6 / 18.5 |
| Row: unwatched | 5.8 / 6.2 / 8.5 | 18.9 / 20.5 / 23.5 |
| Row: continue watching | 1.7 / 1.8 / 3.8 | 6.7 / 7.1 / 9.7 |
| Films by title, all | 2.2 / 2.3 / 4.0 | 12.4 / 13.1 / 15.1 |
| Films by year, unwatched | 3.0 / 3.3 / 6.3 | 18.7 / 20.8 / 23.8 |
| Shows by title, unwatched (the slowest list) | 3.5 / 3.9 / 8.4 | 22.1 / 24.4 / 30.5 |
| Episodes of a show, with cards | 1.2 / 1.2 / 3.0 | 5.2 / 5.5 / 7.5 |
| Folder: the root of the source | 1.1 / 1.2 / 2.9 | 6.6 / 7.1 / 9.6 |
| Counts of the Library page | 2.9 / 3.1 / 5.2 | 16.2 / 18.1 / 19.3 |
| **Budget for a list, p95** | **10** | **30** |
| Search "s" (12,600 hits at 50,000) | 3.4 / 3.6 / 5.7 | 19.0 / 20.8 / 25.8 |
| Search "glass harbour" | 1.0 / 1.0 / 1.1 | 6.4 / 6.8 / 8.8 |
| Search with a Chinese letter (232 hits at 50,000) | 2.1 / 2.1 / 2.7 | 13.7 / 15.0 / 16.9 |
| **Budget for a search, p95** | – | **50** |
| While another thread writes one long batch: row, recently added | 4.4 / 4.7 / 9.9 | 15.5 / 17.3 / 18.9 |
| The same: row, unwatched | 6.1 / 6.5 / 9.4 | 19.1 / 20.8 / 22.3 |

- Every budget is met in every run, and a batch makes the rows at most a few tenths of a millisecond slower at the median.
- Looking up what is hidden takes about 5 of the milliseconds of each list at 50,000 items here, twice in a row with cards. With little hidden it takes far less.
- The example prints the 95th percentile that the budgets name, and needs no benchmark crate **[Call]**. Rows are narrow so far: step 9 adds details and artwork to them, so measure again then.

### Library scan and probe (2026-12-24)
`cargo run --release -p koma-ffmpeg --example scan -- --bench 200` on the Linux development laptop (AMD Ryzen 7 7840HS, local SSD, release build), three runs against 200 synthetic files copied from `crates/koma-ffmpeg/tests/media/` (`h264-aac.mp4`, `hdr10-meta.mkv`, `hlg.mkv`, `hevc10-features.mkv`) into nested film and show folders inside a temporary directory:

| Run | Added | Jobs completed | Deferred | Scan + parse | Jobs (fingerprint + probe) | Total | Throughput |
|---|---|---|---|---|---|---|---|
| 1 | 200 | 400 | 0 | 37.1 ms (5,385.8 files/s) | 354.8 ms | 391.9 ms | 510.3 files/s |
| 2 | 200 | 400 | 0 | 32.7 ms (6,107.9 files/s) | 326.6 ms | 359.4 ms | 556.5 files/s |
| 3 | 200 | 400 | 0 | 34.4 ms (5,808.1 files/s) | 324.7 ms | 359.1 ms | 556.9 files/s |

- **Budget:** at least 20 files/s (scan, parse, fingerprint and probe on local SSD). Median total throughput is **556.5 files/s** (about 27.8× the budget), with zero deferred jobs. Note that the synthetic clips are small (under 128 KiB), so fingerprinting hashes each whole file; larger real files hash only the first and last 64 KiB (ADR-0062).
- A separate read-only trial on a local user video folder (8 files, 3 films, 2 shows, 5 episodes, 0 other, 0 errors, counts only) completed scan, fingerprint and probe in 142.5 ms (56.1 files/s).

### Library queries with metadata and artwork (2026-12-25)
`cargo run --release -p koma-db --example measure` on the Linux development laptop (AMD Ryzen 7 7840HS, release build, 200 iterations per query) after extending `library.db` schema v1 with nullable metadata/artwork columns (`overview`, `tagline`, `rating_tenths`, `certification`, `runtime_secs`, `poster_hash`, `backdrop_hash`, `logo_hash`, `blurhash`, `wash_rgb`, `credits_json`) and `item_genres` (two genres populated on every generated item):

| Query (ms: p50 / p95 / longest) | 10,000 items | 50,000 items |
|---|---|---|
| Row: recently added (60 cards) | 4.26 / 5.82 / 6.21 | 14.44 / 15.38 / 17.17 |
| Row: unwatched (60 cards) | 6.74 / 8.87 / 10.26 | 18.22 / 19.19 / 21.28 |
| Row: shows (60 cards) | 4.37 / 6.12 / 9.03 | 14.54 / 15.62 / 17.97 |
| Row: continue watching (60 cards) | 1.66 / 1.74 / 3.52 | 6.41 / 6.75 / 9.16 |
| Slowest grid (`Show, Title, InProgress`) | 4.25 / 4.52 / 6.61 | 22.31 / 24.10 / 30.24 |
| Details of an item (`item_details`) | 0.01 / 0.01 / 0.04 | 0.01 / 0.01 / 0.03 |
| **Budget for a list, p95** | **10** | **30** |
| Search "s" (12,634 hits at 50,000) | 4.11 / 4.34 / 6.61 | 21.45 / 24.37 / 25.10 |
| Search "glass harbour" | 1.04 / 1.09 / 2.79 | 5.97 / 6.43 / 8.19 |
| Search with a Chinese letter (232 hits at 50,000) | 3.03 / 3.26 / 5.25 | 15.92 / 17.14 / 19.32 |
| **Budget for a search, p95** | – | **50** |
| While another thread writes one long batch: recently added | 4.50 / 4.72 / 6.15 | 15.34 / 16.28 / 22.88 |
| The same: unwatched | 6.59 / 6.97 / 8.64 | 19.28 / 20.75 / 24.85 |

- Every budget is met with headroom at both 10,000 and 50,000 items. `item_details` takes 0.01 ms p95 at both sizes.
- Database write time during the benchmark was 3.6 s for 10,000 items and 19.3 s for 50,000 items (concurrent batch sizes: 8,079 and 26,514 files).
- Single run (unlike the three-run median table above). `titles()`, `cards()`, and `search()` do not yet project the new metadata/artwork columns (only `items` row width increased); re-measure when step 11 adds artwork and wash projection to `cards()`.

### Library queries with cached hidden sets (2026-12-25)
`cargo run --release -p koma-db --example measure` on the Linux development laptop (AMD Ryzen 7 7840HS, release build, 200 iterations per query, single run) after caching hidden file and item ids in per-reader memory `TEMP` tables (`temp.hidden_files`, `temp.hidden` indexed by rowid), invalidated only when `library.db` `data_version` changes or `user.sources` / excluded `user.source_folders` change:

| Query at 50,000 items (ms: p50 / p95 / longest) | Standard (1% gone, 3 excluded folders) | Half-hidden (25,000 files in removed source; episodes/other) |
|---|---|---|
| Cold rebuild (`temp.hidden_files` + `temp.hidden`) | — | 17.87 (one time) |
| Row: recently added (60 cards) | 1.29 / 1.34 / 5.07 | 2.57 / 2.73 / 4.45 |
| Row: unwatched (60 cards) | 3.45 / 3.68 / 5.67 | 6.05 / 6.49 / 8.31 |
| Row: shows (60 cards) | 1.33 / 1.38 / 3.05 | 2.56 / 2.60 / 2.79 |
| Row: continue watching (60 cards) | 0.26 / 0.28 / 1.27 | 0.25 / 0.27 / 0.74 |
| Row: recently added after `set_position` | — | 2.63 / 3.01 / 5.18 |
| Grid: `Show, Added, all` | 1.61 / 1.75 / 2.13 | 2.13 / 2.33 / 3.97 |
| Grid: `Show, Added, Unwatched` | 12.09 / 14.32 / 15.15 | 8.34 / 9.01 / 11.30 |
| Grid: `Show, Added, InProgress` | 12.11 / 12.92 / 15.19 | 7.31 / 7.86 / 9.48 |
| Slowest grid (`Show, Title, InProgress`) | 13.82 / 29.94 / 34.65 | — |
| Library counts | 9.81 / 10.70 / 12.53 | — |
| Search "s" (12,634 hits) | 14.08 / 15.04 / 17.87 | — |
| Search with a Chinese letter (232 hits) | 12.51 / 13.62 / 15.58 | — |
| **Budget for a list, p95** | **30** | **30** |

- All rows and filtered show grids at 50,000 items with 25,000 hidden files now run in **0.25–8.34 ms p50** (down from 60–110 ms p50 before caching), well within the 30 ms budget, including immediately after `set_position` writes to `user.db`.
- Standard 50,000-item Home rows improved roughly 5×–24× (`recently added` 14.44 → 1.29 ms p50; `continue watching` 6.41 → 0.26 ms p50).
- Single run; `cards()` does not yet project metadata/artwork columns (re-measure in step 11).

## Library queries of step 11 (2026-12-29)
`cargo run --release -p koma-db --example measure` on the Linux development laptop (AMD Ryzen 7 7840HS, mains power,
balanced power profile, a desktop session open with other programs running, load average 9.1 at the start of the first run
and 2.2 to 2.3 at the start of the others, bundled SQLite 3.55.0 from `libsqlite3-sys` 0.41.0), three runs with 200
questions each. The made-up libraries of
[2026-12-24](#library-queries-2026-12-24) now also have two of 19 genres for each title, metadata for shows, a probe for
each file (20 to 150 minutes), favourites, and one film in ten without metadata. Titles are added in batches of 500, ten
batches a day, and the titles of one batch share their `added` time: there are 20 such times at 10,000 items and 100 at
50,000. A library that one scan has just written is [below](#after-a-first-scan). The median and the 95th percentile are
the median of the three runs, the longest is that of all. A row includes its cards; a grid is the ids of all titles.
"Half hidden" is 50,000 files of which 25,000 are in a removed source. ms, p50 / p95 / longest:

| Question | 10,000 items | 50,000 items | 50,000 items, half hidden |
|---|---|---|---|
| Row: recently added | 1.3 / 1.4 / 3.5 | 1.4 / 1.5 / 6.0 | 3.8 / 4.1 / 6.6 |
| Row: unwatched | 2.6 / 2.9 / 4.7 | 3.1 / 3.4 / 5.3 | 6.9 / 7.5 / 9.9 |
| Row: shows | 1.4 / 1.4 / 3.0 | 1.4 / 1.5 / 3.3 | 3.8 / 4.1 / 6.7 |
| Row: top rated | 0.4 / 0.5 / 2.2 | 0.5 / 0.6 / 2.0 | 0.5 / 0.5 / 2.1 |
| Row: documentaries | 0.7 / 0.8 / 2.8 | 1.9 / 2.1 / 3.8 | 1.6 / 1.8 / 3.5 |
| Row: continue watching | 3.4 / 3.8 / 5.7 | 15.5 / 17.4 / 19.7 | 10.9 / 12.6 / 15.0 |
| The hero, 5 titles | 3.6 / 4.0 / 6.0 | 16.4 / 18.4 / 20.3 | 16.6 / 18.6 / 21.3 |
| Films grid, the slowest order and filter | 2.3 / 2.5 / 4.3 | 14.0 / 16.0 / 18.7 | 6.3 / 7.3 / 9.4 |
| Shows grid, the slowest order and filter | 2.4 / 2.6 / 4.6 | 14.7 / 16.6 / 19.2 | 11.1 / 12.5 / 16.1 |
| Films of one genre, the slowest order | 0.7 / 0.7 / 2.1 | 3.8 / 4.2 / 6.7 | 1.8 / 2.0 / 3.8 |
| Favourites | 1.8 / 2.0 / 3.7 | 12.2 / 13.9 / 18.2 | 6.1 / 6.6 / 9.0 |
| Other videos | 0.0 / 0.0 / 0.2 | 0.0 / 0.1 / 0.1 | 0.1 / 0.1 / 0.1 |
| Genres of films | 4.5 / 4.8 / 6.5 | 24.1 / 26.4 / 31.0 | 11.5 / 12.9 / 15.0 |
| Genres of shows | 1.0 / 1.1 / 2.8 | 5.6 / 6.3 / 8.9 | 5.0 / 5.5 / 7.7 |
| Episode to play | 0.1 / 0.1 / 0.2 | 0.1 / 0.1 / 0.2 | 0.1 / 0.1 / 0.2 |
| Next episode | 0.0 / 0.0 / 0.1 | 0.0 / 0.0 / 0.3 | 0.0 / 0.0 / 0.1 |
| Episodes of a show, with cards | 0.1 / 0.1 / 0.3 | 0.1 / 0.1 / 0.2 | 0.1 / 0.1 / 0.3 |
| Cards of 60 shows | 1.2 / 1.3 / 3.0 | 1.3 / 1.4 / 3.0 | 1.3 / 1.4 / 3.0 |
| Folder: the root of the source | 0.9 / 1.0 / 2.6 | 5.4 / 5.9 / 8.1 | 2.7 / 2.9 / 5.5 |
| Counts of the Library page | 2.0 / 2.1 / 3.9 | 11.0 / 12.6 / 15.1 | 9.4 / 10.2 / 14.6 |
| **Budget for a list, p95** | **10** | **30** | **30** |
| Both kinds by length, all (no limit) | 2.5 / 2.6 / 4.5 | 15.6 / 17.6 / 19.3 | 10.9 / 12.0 / 14.5 |
| Both kinds by length, unwatched (no limit) | 4.1 / 4.7 / 6.7 | 26.0 / 28.8 / 31.2 | 17.1 / 19.4 / 22.4 |
| Both kinds by length, in progress (no limit) | 4.0 / 4.6 / 6.6 | 26.6 / 29.1 / 34.6 | 15.8 / 17.7 / 20.3 |
| Search "s" | 2.9 / 3.3 / 5.0 | 15.8 / 17.7 / 21.3 | 12.9 / 14.1 / 17.9 |
| Search with a Chinese letter | 2.5 / 2.7 / 4.5 | 13.7 / 15.4 / 17.8 | 11.5 / 12.9 / 17.0 |
| **Budget for a search, p95** | – | **50** | **50** |

While another thread writes one long batch:

| Question | 10,000 items | 50,000 items |
|---|---|---|
| Row: recently added | 1.5 / 1.7 / 5.0 | 1.5 / 1.7 / 3.4 |
| Row: unwatched | 2.8 / 3.1 / 4.8 | 3.3 / 3.6 / 5.3 |
| Row: shows | 1.5 / 1.6 / 3.3 | 1.6 / 1.7 / 3.4 |
| Row: top rated | 0.6 / 0.6 / 2.2 | 0.6 / 0.7 / 1.3 |
| Row: documentaries | 0.8 / 0.9 / 1.8 | 2.1 / 2.3 / 4.6 |
| Row: continue watching | 3.8 / 4.4 / 6.1 | 16.1 / 18.2 / 21.9 |
| The hero, 5 titles | 4.1 / 4.6 / 6.2 | 17.1 / 19.1 / 21.6 |

With half of the files hidden, looking up what is hidden takes 19.5 ms once, and the row recently added after
`set_position` takes 3.9 / 4.8 / 6.8. With half of 10,000 files hidden, the genres of films take 1.8 / 2.0 / 3.7 and those of
shows 0.6 / 0.7 / 2.3.

- Every list that a screen asks for is within its budget in every run, in these libraries, half hidden and
  [after a first scan](#after-a-first-scan).
- The unwatched and in-progress grids of both kinds, with no limit, were measured only in the order by length. They are at
  the budget of 30 ms with 50,000 items: in these runs their medians are 28.8 to 29.9 ms at p95 with one run at 30.7, and
  earlier runs of the same day had up to 38.6 ms under load. They are recorded as over the budget and do not stop the
  change. The other orders of these grids were not measured; the trial of the
  [plan](../superpowers/plans/2026-12-28-phase1-step11-3-db-reads.md) had the order by title at 33.7 ms (p95, SQLite from
  Python).
- Continue watching also offers the next episode since step 11 and costs far more than the 0.3 ms of
  [2026-12-25](#library-queries-with-cached-hidden-sets-2026-12-25). The first form of the query was over the budget at
  50,000 items (128 ms at p95 in a first run), because it searched for the next episode once for every played episode. It
  now picks the last played episode of a show first and searches once per show.
- No index on `user.db` was added.

Writing the made-up library (median of three runs, taken in turn), without and with version 2 of `library.db` (the
length column, its triggers and the new indexes):

| Items | Version 1, as on `main` | Version 2 |
|---|---|---|
| 10,000 | 3.8 s | 8.2 s |
| 50,000 | 25.5 s | 49.6 s |

Version 2 about doubles the time to write a library from nothing. It still writes about 1,000 files a second here, and
the budget for scanning is 20.

Opening a version 1 library, which migrates it to version 2, took 64 ms at 10,000 items and 330 ms at 50,000 (median of
three, timed by hand with a throwaway program); opening it again took 1 ms. `library.db` is not backed up
([ADR-0027](../adr/0027-data-lifecycle.md)).

### After a first scan
A first scan can give every title the same `added` time. `measure` also asks every question on such libraries, in which
six further genres have one film and one show each, those added to the library first. The same three runs. ms,
p50 / p95 / longest:

| Question | 10,000 items | 50,000 items |
|---|---|---|
| Row: recently added | 1.4 / 1.5 / 3.0 | 1.4 / 1.5 / 5.4 |
| Row: continue watching | 3.4 / 3.8 / 7.5 | 15.6 / 17.7 / 21.1 |
| The hero, 5 titles | 3.6 / 4.1 / 7.9 | 16.3 / 18.3 / 22.4 |
| Genres of films | 4.2 / 4.6 / 6.3 | 23.8 / 26.3 / 40.7 |
| Genres of shows | 1.0 / 1.1 / 1.9 | 5.4 / 5.9 / 8.9 |
| **Budget for a list, p95** | **10** | **30** |

- The genres and their pictures come from one pass over the titles, grouped by genre and `added` time, with no lookup
  for each genre. A genre that few titles have does not change their cost. Many different `added` times do: in the
  independent review, with 25,000 films, p95 was 24.5 ms with one shared time and 38.2 ms with a time of its own for each
  film. The libraries of 50,000 items measured here hold about 21,500 visible films; a library of 50,000 films took
  about 52 ms at p95 in the review, over the budget.
- Two forms with a lookup for each genre were over the budget. Among the titles added at the latest time, from the highest
  id down, the genres of films took 18.0 ms at p95 with 10,000 items and 99.5 ms with 50,000 after a first scan (one run;
  the independent review measured up to 467 ms). Through the index `item_genres_by_genre` they took 86.5 ms with 50,000
  items in the libraries above and 111.6 ms half hidden (three runs), because a genre was walked from the highest id down
  and the genres of the episodes came first.

## Library writes of step 11 (2026-12-29)
Step 11, pull request 4 adds version 3 of `library.db` (what a file name says, a provider's ids and credits, the time of
a show) and the writes that go with it. The made-up libraries of
[the reads](#library-queries-of-step-11-2026-12-29) now also give every title a provider's title, ids, a release date
and 20 credits, and the episodes of a show different times. Same laptop (AMD Ryzen 7 7840HS, mains power, balanced power
profile, a desktop session open with other programs running, among them a browser and the desktop's file indexer, which
used about half a core when it was looked at before the runs), load average 1.8 to 2.5 at the start of each run, bundled
SQLite 3.55.0. Three runs of
`cargo run --release -p koma-db --example measure` (the release binary, started directly), taken in turn with three of
`main`'s. The median and the 95th percentile are the median of the three runs, the longest is that of all. ms,
p50 / p95 / longest:

| Question | 10,000 items | 50,000 items | 50,000 items, half hidden |
|---|---|---|---|
| Row: recently added | 1.4 / 1.4 / 3.1 | 1.4 / 1.5 / 6.3 | 3.7 / 4.0 / 6.6 |
| Row: unwatched | 2.6 / 2.8 / 4.6 | 3.1 / 3.3 / 5.1 | 6.9 / 7.5 / 10.3 |
| Row: shows | 1.3 / 1.4 / 1.6 | 1.4 / 1.5 / 3.2 | 3.7 / 4.1 / 5.9 |
| Row: top rated | 0.4 / 0.5 / 1.8 | 0.5 / 0.5 / 1.1 | 0.5 / 0.5 / 1.0 |
| Row: documentaries | 0.7 / 0.7 / 2.4 | 1.9 / 2.0 / 3.8 | 1.5 / 1.6 / 2.1 |
| Row: continue watching | 3.4 / 3.7 / 6.5 | 15.8 / 18.2 / 22.3 | 11.2 / 13.1 / 17.4 |
| The hero, 5 titles | 3.6 / 3.9 / 5.9 | 16.5 / 19.0 / 26.0 | 16.6 / 19.1 / 23.3 |
| Films grid, the slowest order and filter | 2.2 / 2.4 / 4.5 | 13.8 / 15.6 / 19.1 | 6.2 / 6.9 / 9.7 |
| Shows grid, the slowest order and filter | 2.3 / 2.4 / 4.2 | 15.0 / 17.1 / 20.7 | 11.1 / 12.7 / 16.7 |
| Films of one genre, the slowest order | 0.6 / 0.7 / 2.4 | 3.8 / 4.1 / 5.9 | 1.8 / 1.9 / 3.8 |
| Favourites | 1.8 / 1.9 / 3.7 | 12.1 / 13.5 / 17.1 | 6.0 / 6.7 / 9.5 |
| Other videos | 0.0 / 0.0 / 0.0 | 0.0 / 0.1 / 0.1 | 0.1 / 0.1 / 0.6 |
| Genres of films | 4.3 / 4.5 / 6.9 | 24.5 / 27.5 / 33.3 | 11.1 / 12.2 / 16.1 |
| Genres of shows | 1.0 / 1.1 / 3.0 | 5.8 / 6.1 / 10.3 | 5.0 / 5.3 / 9.3 |
| Episode to play | 0.1 / 0.1 / 0.2 | 0.1 / 0.1 / 0.5 | 0.1 / 0.1 / 0.3 |
| Next episode | 0.0 / 0.0 / 0.1 | 0.0 / 0.0 / 0.1 | 0.0 / 0.0 / 0.1 |
| Episodes of a show, with cards | 0.2 / 0.2 / 0.3 | 0.2 / 0.2 / 0.2 | 0.1 / 0.1 / 0.3 |
| Cards of 60 shows | 1.2 / 1.2 / 2.9 | 1.3 / 1.3 / 2.3 | 1.3 / 1.3 / 3.1 |
| Folder: the root of the source | 0.9 / 0.9 / 2.6 | 5.4 / 5.9 / 8.1 | 2.6 / 2.8 / 5.0 |
| Counts of the Library page | 1.9 / 2.3 / 4.0 | 10.8 / 12.6 / 18.1 | 9.2 / 9.8 / 15.2 |
| **Budget for a list, p95** | **10** | **30** | **30** |
| Both kinds by length, all (no limit) | 2.4 / 2.6 / 4.8 | 15.6 / 17.5 / 19.9 | 10.9 / 11.6 / 15.6 |
| Both kinds by length, unwatched (no limit) | 4.0 / 4.3 / 6.8 | 25.9 / 28.8 / 32.0 | 16.9 / 19.4 / 24.9 |
| Both kinds by length, in progress (no limit) | 4.0 / 4.2 / 7.6 | 26.0 / 29.3 / 31.9 | 15.6 / 17.8 / 21.5 |
| Search "s" | 2.9 / 3.2 / 5.7 | 15.6 / 18.0 / 26.5 | 12.5 / 13.6 / 20.6 |
| Search with a Chinese letter | 2.5 / 2.8 / 4.7 | 13.5 / 15.5 / 19.5 | 11.1 / 13.3 / 17.9 |
| **Budget for a search, p95** | – | **50** | **50** |

While another thread writes one long batch:

| Question | 10,000 items | 50,000 items |
|---|---|---|
| Row: recently added | 1.5 / 1.6 / 3.3 | 1.6 / 1.7 / 5.3 |
| Row: unwatched | 2.7 / 2.9 / 4.8 | 3.2 / 3.4 / 5.8 |
| Row: shows | 1.5 / 1.6 / 3.4 | 1.6 / 1.7 / 4.4 |
| Row: top rated | 0.6 / 0.7 / 1.5 | 0.6 / 0.7 / 1.0 |
| Row: documentaries | 0.8 / 0.9 / 1.7 | 2.0 / 2.2 / 3.9 |
| Row: continue watching | 3.8 / 4.1 / 7.3 | 16.1 / 18.9 / 22.0 |
| The hero, 5 titles | 4.1 / 4.5 / 7.0 | 16.9 / 19.3 / 24.3 |

After a first scan, where every title has the same `added` time:

| Question | 10,000 items | 50,000 items |
|---|---|---|
| Row: recently added | 1.4 / 1.4 / 3.2 | 1.4 / 1.5 / 5.0 |
| Row: continue watching | 3.4 / 3.7 / 6.3 | 15.7 / 18.1 / 23.1 |
| The hero, 5 titles | 3.6 / 3.8 / 7.1 | 16.4 / 19.4 / 23.6 |
| Genres of films | 4.0 / 4.4 / 6.3 | 24.0 / 26.2 / 35.2 |
| Genres of shows | 1.0 / 1.0 / 2.9 | 5.5 / 5.8 / 10.2 |
| Both kinds by length, in progress (no limit) | 3.9 / 4.2 / 6.6 | 25.8 / 29.0 / 38.8 |
| **Budget for a list, p95** | **10** | **30** |

With half of 50,000 files hidden, the row recently added after `set_position` takes 3.9 / 4.6 / 6.5 and looking up
what is hidden takes 19.0 ms once. With half of 10,000 files hidden, the genres of films take 1.8 / 1.9 / 3.7 and
those of shows 0.6 / 0.6 / 1.6.

- Every list that a screen asks for is within its budget in every run, in these libraries, half hidden and after a first
  scan.
- The unwatched and in-progress grids of both kinds by length, with no limit, stay at the budget of 30 ms with 50,000
  items, as recorded for the reads: after a first scan one run had 31.0 ms at p95 for the grid in progress, and runs of
  `main` had up to 30.4 ms.
- Against `main` the lists are the same within the noise, with one exception: the search for "win" at 10,000 items takes
  1.1 ms at p95 against 0.6 ms. The cause was not investigated. A likely one, not checked, is that saving metadata now
  writes the title, which replaces the row of the title in the search index.

Writing the made-up library, median of three runs. `main` stores no provider's title and no credits, so the figures
also hold the cost of writing those:

| Items | As on `main` (version 2) | Version 3 | Factor |
|---|---|---|---|
| 10,000 | 7.5 s | 9.8 s | 1.3 |
| 50,000 | 37.1 s | 52.3 s | 1.4 |

The times of `main` differ from those of the reads above (49.6 s for 50,000 items), which were taken under other load.
Credits and triggers were not timed apart.

Opening a version 2 library, which migrates it to version 3, took 56 ms at 10,000 items (14 MB) and 260 ms at 50,000
(72 MB), the median of three with a throwaway program; opening it again took 1 ms. The libraries were written by
`main`, so their items have no credits.

What the user and the player change, each timed on its own and each run changing something, so that `user.db` waits for
the disk. `measure` times the marks and `save_metadata` 200 times, `keep_name` once on each of 20 films and 5 shows.
There is no budget for them. Median of three separate runs of these timings alone, ms, p50 / p95 / longest:

| Change | 10,000 items | 50,000 items |
|---|---|---|
| `set_watched` on a show of 24 episodes | 0.8 / 1.1 / 4.1 | 0.7 / 1.1 / 7.6 |
| The same and its undo | 1.5 / 1.8 / 7.5 | 1.4 / 1.9 / 4.4 |
| `finish` | 0.6 / 0.7 / 2.1 | 0.4 / 0.7 / 5.3 |
| `save_metadata` of a film | 0.3 / 0.4 / 5.9 | 0.2 / 0.3 / 3.3 |
| `keep_name` on a film with two versions | 2.4 / 6.5 / 10.1 | 2.4 / 6.6 / 6.7 |
| `keep_name` on a show of 300 matched episodes | 77 / 80 / 81 | 80 / 82 / 84 |

`library.db` does not wait for the disk at a commit (`synchronous = NORMAL`), `user.db` does (`FULL`).

Version 3 then got an index on the episodes of a show by `added`, for the triggers that keep the time of a show.
Measured with it, by a build of `measure` that only writes the library and then runs its long shows, three runs each
taken in turn, load average 2.0 to 4.8 at the start of a run:

| Step, median of three runs | `main` (version 2) | Version 3 without the index | Version 3 |
|---|---|---|---|
| Writing 10,000 items | 7.5 s | 10.6 s | 9.9 s |
| Writing 50,000 items | 37.4 s | 52.3 s | 52.3 s |
| Two shows of 5,000 episodes made one, in the 10,000 library | 16 ms | 5.0 s | 141 ms (42 ms in a later run) |
| The same in the 50,000 library | 16 ms | 5.0 s | 41 ms |
| Cleaning up their 10,000 files, 10,000 library | 2.4 s | 9.1 s | 3.5 s |
| The same in the 50,000 library | 2.7 s | 9.6 s | 3.4 s |

Writing is 1.3 and 1.4 times that of `main`, under the limit of 1.5. Why the merge takes longer in the smaller
library was not investigated. One full run of `measure` with the index, load average 1.9 at its start and 2.3 at its end, had every list that a
screen asks for within its budget; the highest p95 at 50,000 items was 29.5 ms (both kinds by length, in progress,
after a first scan).

## Artwork service of step 11, pull request 6a (2026-12-29)
Linux development laptop (AMD Ryzen 7 7840HS, 14 GiB, Ubuntu 26.04.1, mains power, balanced power profile, rustc 1.95.0,
release build), with a desktop session in which a file indexer (about 70 % of one core during all runs) and a web browser
of the owner ran. The programs were built first and then run one at a time under the lock that the gates use, so nothing of
Koma compiled beside them. Load average at the start of a run: 3.6 to 8.3, its own threads included.

### Decoding and scaling a picture
`cargo run --release -p koma-artwork --example measure -- decode <folder>`: made-up pictures (JPEG quality 90 and lossy
WebP quality 90 of noise, PNG of noise and of gradients with a little noise; 4096 × 2048 is the largest picture that is
accepted, 32 MiB as RGBA) into all nine boxes at the scales 1, 1.33 and 2, ten runs each, one thread and two at once, a
process of its own for each file, box and number of threads. One run of the whole table. Times are over all boxes; the
peak is the resident memory of the process, with the file and the program in it.

| Picture | File MiB | Medians, 1 thread, ms | Longest, 1 thread | Longest, 2 threads | Peak MiB, 1 thread | Peak MiB, 2 threads |
|---|---|---|---|---|---|---|
| Poster 780 × 1170, JPEG | 1.6 | 15 to 33 | 46 | 48 | 24 | 44 |
| Poster 780 × 1170, progressive JPEG | 0.7 | 21 to 37 | 50 | 54 | 24 | 44 |
| Poster 780 × 1170, WebP | 0.7 | 50 to 68 | 79 | 84 | 23 | 41 |
| Backdrop 1920 × 1080, JPEG | 3.7 | 37 to 51 | 58 | 56 | 31 | 55 |
| Backdrop 1920 × 1080, progressive JPEG | 1.6 | 46 to 59 | 68 | 69 | 25 | 46 |
| Backdrop 1920 × 1080, WebP | 1.7 | 114 to 132 | 136 | 138 | 24 | 42 |
| Backdrop 1920 × 1080, PNG of noise | 7.9 | 2 to 17 | 22 | 23 | 31 | 50 |
| Backdrop 1920 × 1080, photo-like PNG | 3.0 | 10 to 27 | 32 | 32 | 25 | 45 |
| 4096 × 2048, JPEG | 14.9 | 140 to 350 | 364 | 374 | 152 | 286 |
| 4096 × 2048, progressive JPEG | 6.5 | 193 to 410 | 433 | 433 | 151 | 293 |
| 4096 × 2048, WebP | 6.7 | 458 to 665 | 691 | 695 | 140 | 271 |
| 4096 × 2048, PNG of noise | 32.0 | 26 to 216 | 227 | 226 | 175 | 316 |
| 4096 × 2048, photo-like PNG | 12.3 | 49 to 268 | 275 | 279 | 141 | 266 |

- **The longest is 695 ms, above the 500 ms of the shutdown** (decision D18 of the plan): the 4096 × 2048 WebP into the
  backdrop box at scale 1.33. Only that file passed 500 ms. Its decoding alone takes about 470 ms (into the smallest box),
  so a check between decoding and scaling would save at most about a third.
- A picture that Koma stores is wider or higher than 1920 px, or larger than 2 MiB, only when the smaller copy would not
  be shorter (`koma-artwork`, `shrink`); the 4096 × 2048 rows are that case.

### Uploading the pictures of one frame
`cargo run --release -p koma-render --example measure art`, `DRI_PRIME=0` (Radeon 780M, RADV Mesa 26.2.4) and
`DRI_PRIME=1` (RTX 4060 Laptop GPU, driver 595.112.07), three runs each, no window. 600 frames at 60 a second for each
case, the first 30 not timed. The time is what the UI thread does for the pictures of one frame: recording the copies,
retiring the textures of two frames before, and submitting, which also frees what the GPU is done with. Two threads stage
pictures without pause beside it. "The copies" are eight 4K texture copies submitted in the same frame, a stand-in for
work on the GPU; their submit is in the frame's time, and the pictures' part is also given alone.

The first runs, with 8 MiB and 64 pictures a frame, missed the 0.5 ms (p99) of V-125, so `FRAME_BYTES` and
`FRAME_PICTURES` of `koma-artwork` were lowered to 4 MiB and 16, and measured again:

| One frame, p99 ms: median of three runs (lowest to highest) | AMD, 8 MiB and 64 | AMD, 4 MiB and 16 | NVIDIA, 8 MiB and 64 | NVIDIA, 4 MiB and 16 |
|---|---|---|---|---|
| The frame alone, idle | – | 0.17 (0.17 to 0.19) | – | 0.72 (0.57 to 0.86) |
| Posters 200 × 300 (34, then 16), idle | 0.56 (0.52 to 0.66) | 0.41 (0.39 to 0.42) | 3.19 (2.88 to 3.52) | 1.81 (1.80 to 2.21) |
| List rows 64 × 96 (64, then 16), idle | 0.82 (0.81 to 0.85) | 0.38 (0.35 to 0.39) | 4.68 (3.75 to 4.70) | 1.82 (1.77 to 2.28) |
| One backdrop 1920 × 1080, idle | 0.58 (0.57 to 0.60) | 0.57 (0.56 to 0.58) | 4.39 (3.96 to 4.41) | 3.70 (3.62 to 3.88) |
| The frame alone, with the copies | – | 0.32 (0.32 to 0.33) | – | 0.66 (0.66 to 0.69) |
| Posters, with the copies | 0.80 (0.79 to 0.82) | 0.62 (0.59 to 0.62) | 2.07 (1.75 to 3.28) | 1.30 (1.29 to 1.38) |
| List rows, with the copies | 1.17 (1.09 to 1.21) | 0.57 (0.56 to 0.57) | 2.33 (2.32 to 2.44) | 1.06 (0.99 to 1.37) |
| One backdrop, with the copies | 0.90 (0.85 to 0.94) | 0.86 (0.79 to 0.88) | 1.88 (1.75 to 1.89) | 1.68 (1.60 to 1.89) |
| Posters, with the copies, pictures part only | 0.42 (0.36 to 0.44) | 0.28 (0.27 to 0.31) | 0.62 (0.57 to 0.66) | 0.36 (0.34 to 0.38) |
| List rows, with the copies, pictures part only | 0.54 (0.50 to 0.57) | 0.25 (0.24 to 0.27) | 0.85 (0.79 to 0.86) | 0.32 (0.28 to 0.32) |
| One backdrop, with the copies, pictures part only | 0.34 (0.28 to 0.36) | 0.28 (0.26 to 0.29) | 0.52 (0.48 to 0.63) | 0.57 (0.54 to 0.62) |

- **On the Radeon 780M** posters and list rows now stay below 0.5 ms on an idle GPU. **A 1920 × 1080 backdrop does not**
  (0.57 ms): it is one picture of 7.9 MiB, which goes whole whatever the frame budget is. With the copies the whole frame
  is above 0.5 ms, of which the copies' own submit is about 0.25 to 0.5 ms; the pictures' part is at most 0.31 ms.
- **On the RTX 4060 no constant met 0.5 ms in these runs:** a frame without any picture already took 0.57 to 0.86 ms
  (p99). That empty frame ran beside the two threads that stage without pause, while the workers of the app decode in
  between, and empty frames on the idle card also reached 12 to 19 ms (maximum). The idle card was slower than the loaded
  one; why was not looked into. Staging a backdrop takes 34 ms (median) on the idle card and 9 ms on the loaded one, on
  the worker's thread.
- Single trials on the Radeon, not repeated: 4 MiB and 32 pictures left list rows at 0.53 ms, and 2 MiB and 16 pictures
  gave posters 0.30 ms, which is not needed.
- No frame on the Radeon waited for the GPU. On the RTX 4060 up to 7 of 600 did, with the copies.
- The longest single frame was 3.8 ms on the Radeon and 41 ms on the RTX 4060 (a backdrop on the idle card).
- **Not in these times:** Slint's own work for new textures (a Skia image for each element, the transition), decoding
  video, presenting, and anything else the UI thread does. Pull request 9 measures real frames.

#### Freeing on another thread
The same day, the same laptop and programs, with stricter conditions: the pictures of each frame are staged by a thread of
their own, not by the one that is timed, and the two other threads pause 15 ms after each picture, as long as decoding
takes. `StagedPicture::record` gives back the upload buffer, and each case ran twice in a row: **this thread** drops the
buffers at once and the retired textures in `Queue::on_submitted_work_done` (as above), **another thread** gets the
textures and the buffers from that callback and drops them there. Three runs on each card, 600 frames a case.

| One frame, p99 ms: median of three runs (lowest to highest) | AMD, this thread | AMD, another | NVIDIA, this thread | NVIDIA, another |
|---|---|---|---|---|
| The frame alone, idle | 0.20 (0.19 to 0.20) | 0.20 (0.20 to 0.20) | 0.25 (0.19 to 0.26) | 0.27 (0.25 to 0.28) |
| 16 posters, idle | 0.53 (0.52 to 0.63) | 0.42 (0.42 to 0.44) | 1.72 (1.59 to 1.87) | 1.27 (1.23 to 1.31) |
| 16 list rows, idle | 0.44 (0.43 to 0.47) | 0.37 (0.36 to 0.37) | 1.06 (0.90 to 1.12) | 0.68 (0.66 to 0.73) |
| One backdrop, idle | 0.40 (0.36 to 0.42) | 0.41 (0.36 to 0.44) | 5.69 (5.62 to 5.72) | 6.35 (6.20 to 6.60) |
| The frame alone, with the copies | 0.33 (0.33 to 0.34) | 0.34 (0.32 to 0.35) | 0.43 (0.35 to 0.46) | 0.52 (0.43 to 0.56) |
| 16 posters, with the copies | 0.82 (0.76 to 0.83) | 0.63 (0.60 to 0.64) | 1.20 (1.06 to 1.44) | 0.88 (0.88 to 0.90) |
| 16 list rows, with the copies | 0.63 (0.62 to 0.64) | 0.53 (0.49 to 0.55) | 1.29 (1.17 to 1.54) | 0.85 (0.76 to 0.98) |
| One backdrop, with the copies | 0.59 (0.58 to 0.61) | 0.57 (0.56 to 0.57) | 1.92 (1.82 to 2.04) | 2.18 (1.68 to 2.39) |

- **Another thread is better for posters and list rows on both cards,** by 16 % to 36 % at p99; the three runs of the two
  ways do not overlap. So `record` now gives back the buffer, and the service of pull request 6b drops what the GPU has
  finished with on its workers. On the idle Radeon 780M posters come from 0.53 to 0.42 ms, so that they now meet the
  0.5 ms that they missed under these conditions.
- **It does not help a backdrop** (one picture), and on the idle RTX 4060 the median backdrop frame became slower,
  about 1.0 to 2.3 ms, and the p99 a little higher, 5.7 to 6.4 ms. Why was not looked into. A backdrop on the idle
  Radeon now stays below 0.5 ms either way (0.40 ms; 0.57 ms under the conditions above).
- An empty frame now takes 0.19 to 0.56 ms (p99) on the RTX 4060, not 0.57 to 0.86 ms: the higher figures came from two
  threads that staged without pause.
- On the RTX 4060 the maximum of a frame was up to 37 ms (a backdrop on the idle card), either way.
- The two ways ran in a fixed order, this thread first, which these runs cannot tell from the effect. The empty frames,
  which the change does not touch, differ by little on the Radeon 780M and in no one direction there. On the RTX 4060
  "another thread" was slower for them in all six pairs, and with the 4K copies the first way waited for the GPU 5 to 8
  times in a run and the second never, also without pictures. So the order of the runs may matter on the RTX 4060. The
  Radeon results are clean, and the decision rests on them.

### Adding a frame's pictures to the cache
`cargo run --release -p koma-artwork --example measure -- cache`: 2,000 frames of new list rows (64 × 96) into a full
cache of 10,922, the same calls five times, each step with its shortest time.

| Rows a frame | What else is wanted | Median ms | p99 ms | Largest of the shortest | Longest single call of each of the five runs |
|---|---|---|---|---|---|
| 64 | nothing | 0.022 | 0.025 | 0.026 | 1.67, 1.09, 1.53, 1.12, 1.23 |
| 64 | the 64 oldest | 0.028 | 0.032 | 0.033 | 0.97, 1.31, 1.14, 1.49, 1.92 |
| 16 | nothing | 0.006 | 0.007 | 0.007 | 1.66, 1.47, 0.97, 0.82, 1.34 |
| 16 | the 16 oldest | 0.007 | 0.008 | 0.009 | 0.78, 1.26, 0.80, 0.83, 1.62 |

The p99 is far within its 0.2 ms. One call in each run takes 0.8 to 1.9 ms: it is the growth of the cache's `HashMap`. A
trial that reserved 28,000 places at the start had a longest call of 0.05 to 0.30 ms. Nothing was reserved, because no
limit is missed and it happens once in a session.

## Artwork service of step 11, pull request 6b (2026-12-29)
Linux development laptop (AMD Ryzen 7 7840HS, 14 GiB, Ubuntu 26.04.1, mains power, balanced power profile, rustc 1.95.0,
release build), with a desktop session in which a file indexer (about 73 % of one core) and a web browser of the owner
ran. The program was built first, and five runs followed one another under the lock that the gates use, so nothing of Koma
compiled beside them. Load average at the start of a run: 3.3 to 3.7.

`cargo run --release -p koma-app --example artwork`: the service's own work on the UI thread with a full cache of 10,944
list rows of 64 × 96, over 2,000 steps of scrolling by a screen (64 new rows, four frames of 16) and by a quarter (16 new
rows, one frame). `before_frame` is timed when it hands over a full frame of 16. The program uses no GPU, so there are no
figures for each graphics card: **uploading, creating and freeing textures and Slint's work are not in these times**.

| Scrolling | Call | Median ms | p99 ms: median of five runs (lowest to highest) | Longest of all runs ms |
|---|---|---|---|---|
| By a screen | `want` | 0.034 | 0.144 (0.109 to 0.145) | 0.35 |
| By a screen | `before_frame` | 0.021 | 0.083 (0.078 to 0.086) | 2.34 |
| By a quarter | `want` | 0.031 | 0.130 (0.096 to 0.134) | 0.43 |
| By a quarter | `before_frame` | 0.025 | 0.093 (0.086 to 0.106) | 1.77 |

- The service's own work has a p99 below 0.15 ms for each call.
- Every run had a frame of 1.3 to 2.3 ms. Why was not looked into.
- The upload times of pull request 6a did not hold this work. On the idle Radeon 780M they were 0.37 to 0.42 ms (p99); with
  the service's part a frame may pass 0.5 ms. Percentiles do not add up, and the two were not measured together (V-125).

## The enrichment job of step 11, pull request 5c (2026-12-29)
Two costs that the job pays: listing the folder of a title, which a film in a flat folder pays twice (match and
details), and a write into a full picture store. AMD Ryzen 7 7840HS, SK hynix NVMe disk, Linux 7.0, rustc 1.95.0,
release builds, a desktop session with other programs running, load average 2.5 to 2.7 after 90 s without a build of
the project. The data is made up, on the local disk, and flushed to it before the timing. The measurement code was
removed after the runs.

| Measured, five times | ms, median (smallest to largest) |
|---|---|
| `LocalSource::list_with_stat` of a folder with 1,000 videos of one byte, names and data in the page cache | 1.30 (1.26 to 1.99) |
| First `DiskCache::put` of 100 KiB into a store of 30,000 files of 4 KiB, which lists the folder | 79 (76 to 83) |
| The next one | 1.6 (1.4 to 2.2) |
| A write that passes the limit: it lists, sorts and removes 3,000 files | 128 (125 to 131) |

- **The listing is far below the 100 ms** at which pull request 7 would get a finding. Not measured: a cold cache, a
  network share, a slow disk, Windows and macOS.
- **The writes run on the job thread,** not on the one of the interface. A full store pays the last figure once for
  each 3,000 files written, about 10 % of its size.

## The next job of step 11, pull request 7e-1 (2026-12-30)
`next_job` runs under the lock of `library.db`, once for each job. With Koma's SQLite (bundled, 3.55.0) its plan was
`MULTI-INDEX OR` over the index of `(kind, target)` with a temporary B-tree for the order: every ready job of the kinds
asked for was read and sorted to give one. It now reads along `jobs_order` (`INDEXED BY`), and the test
`the_next_job_is_found_by_its_order` holds that plan.

`cargo run --release -p koma-db --example measure -- jobs` on 2026-12-30, the Linux development machine (AMD Ryzen 7
7840HS), release builds, a load average of 5 to 9 on 16 threads. Made-up queues of up to 100,000 jobs written straight
into the table, 200 calls each. Five runs of the program with the old query in turn with five of the new one: median of
the runs for p50 and p95, longest of all. A job that is held back is a match whose kind is not asked for, as offline; the
matches come before the enrichments in the order of the queue. ms, p50 / p95 / longest:

| Queue | Before | After |
|---|---|---|
| 50,000 fingerprints and 50,000 probes, all ready | 11.26 / 11.91 / 14.92 | 0.01 / 0.01 / 0.14 |
| 50,000 matches held back, 50,000 enrichments ready | 5.39 / 5.66 / 7.77 | 3.84 / 4.02 / 5.95 |
| 100,000 jobs, all waiting: the answer is that there is none | 6.26 / 6.53 / 8.35 | 5.02 / 5.27 / 7.06 |
| 100,000 matches held back, 1 enrichment ready | 0.02 / 0.04 / 0.24 | 8.59 / 9.05 / 10.98 |
| 50,000 matches held back, 1,000 enrichments ready | 0.12 / 0.12 / 1.07 | 3.92 / 4.12 / 5.76 |
| 50,000 matches held back, nothing else | 0.02 / 0.02 / 0.08 | 3.93 / 4.15 / 5.80 |

- **Gained:** the full queue of a first scan, which paid 11 ms for each job.
- **Lost:** with many jobs held back and few ready, a call got slower, from 0.02 ms to 4 ms with 50,000 held back and to
  9 ms with 100,000. The old plan searched only the kinds that were asked for; the new one steps over every job that is
  held back or waits. That is so offline, without a key and in a pause of the provider.
- To look at with the measurements of step 11, Task 25: an index that starts with `kind`, `(kind, priority DESC, id)`,
  with the next version of the schema, and one search for each kind that is asked for. Not measured.

### The lock time of a refresh
`queue_all_details` queues every title in one statement, so it holds the lock of `library.db` from its start to the end
of its commit. `cargo run --release -p koma-db --example measure -- refresh`, the same day and machine, a load average of
2 to 5: the made-up library of 50,000 files of [the reads](#library-queries-of-step-11-2026-12-29) with 50,000 of its
titles marked as matched, the database on disk, 200 calls for each row, three runs of the program: median of the runs for
p50 and p95, longest of all. ms:

| 50,000 titles | p50 | p95 | longest |
|---|---|---|---|
| Into an empty queue | 42.77 | 46.62 | 51.34 |
| Each title waits after a failure already | 48.09 | 50.77 | 60.62 |

Within the 200 ms that the plan gives it.

## `set_playing` lock contention (2026-12-30)
Pre-7h measurement from the [plan of pull request 7](../superpowers/plans/2026-12-29-phase1-step11-7-sources-and-scans.md)
(Task 25) and [ADR-0076](../adr/0076-fair-mutex-for-library-db-writer.md) on the Linux development machine (AMD Ryzen 7
7840HS), release build, 50,000-file library, alternating `set_playing(Some)` and `set_playing(None)` for 500 calls
spaced 20 ms apart. Limits **[Call]**: p99 ≤ 100 ms, longest ≤ 250 ms. The temporary benchmark
(`crates/koma-db/examples/set_playing.rs`) was removed after the runs.

| Load | `std::sync::Mutex` (1 run; p50 / p99 / max ms) | `parking_lot::FairMutex` (5 runs; median p50 / worst p99 / worst max ms) | Result |
|---|---|---|---|
| A: none | 0.031 / 0.198 / 0.228 *(5-run: 0.051 / 0.228 / 0.456)* | 0.050 / 0.180 / 0.490 | pass |
| B: clean-up of 10,000 removed files (50 steps of 200) | 0.043 / 0.181 / **2,985.939** | 0.059 / 39.463 / **71.217** | pass |
| C: 50,000 episode matches (no network) | 0.072 / **260.869** / **508.392** | 0.169 / **9.422** / **12.349** | pass |
| D: B + C + scan batches of 64 | call 0 starved > 2m55s (cancelled) | 2.927 / **56.231** / **77.017** | pass |

Under `std::sync::Mutex`, Linux futex barge-in starved `set_playing` for all 50 consecutive clean-up steps in Load B
and indefinitely in Load D. Switching `Databases::library` to `parking_lot::FairMutex` ([ADR-0076](../adr/0076-fair-mutex-for-library-db-writer.md))
eliminates starvation while keeping all three background writers advancing (Load D per run: 50 clean-up steps,
952–1,111 matches, 1,897–2,221 scan batches). Native Windows confirmation awaits the Windows PC (Wine translates locks
onto Linux futexes).

## Step 11, pull request 7h (2026-12-31)
Measured on the Linux development laptop (AMD Ryzen 7 7840HS, release builds, unprivileged warm page cache;
`max_user_watches` = 65,536). Temporary benchmark examples (`measure_7h.rs`, `measure_7h_app.rs`) were removed after
recording these numbers. Already-measured rows from earlier pull requests are cited alongside: `list_with_stat`
(1.30 ms warm for 1,000 videos, [5c](#the-enrichment-job-of-step-11-pull-request-5c-2026-12-29)), `next_job`
([7e-1](#the-next-job-of-step-11-pull-request-7e-1-2026-12-30)), `queue_all_details`
(42.8–60.6 ms at 50,000 titles, [refresh](#the-lock-time-of-a-refresh)), and `set_playing`
([FairMutex](#set_playing-lock-contention-2026-12-30)). Quiet-minute wake-ups (`<= 5/min` per idle watch thread) are
enforced by unit test `watch_thread::tests::a_quiet_minute_has_few_wake_ups`.

| What | Dataset / setup | Result (ms) | Budget **[Call]** | Status |
|---|---|---|---|---|
| UI message `change` | 50k writes + 1,000 updates/s (500 calls) | p50 0.0011, p99 0.0029, max 0.0201 | 0.1 p99 | pass |
| UI message `show` | same | p50 0.0008, p99 0.0013, max 0.0015 | 0.1 p99 | pass |
| UI message `scan` | same | p50 0.0010, p99 0.0022, max 0.0029 | 0.1 p99 | pass |
| UI message `take` | same | p50 0.0003, p99 0.0010, max 0.0439 | 0.1 p99 | pass |
| Initial scan of 10,000 videos | 2,000 folders (unsorted; one with 3,000 files) | 4,126.96 | noted | noted |
| Warm unchanged scan of 10,000 videos | same tree, 3 runs | p50 44.71, max 46.52 | 1,000 warm | pass |
| Scan of 16 folders in 50,000 library | 25 videos/folder, 5 runs | p50 28.73, p95 28.85, max 72.50 | 200 | pass |
| `FolderWatcher::new` (2,000 folders) | local SSD, warm | 27.00 | 500 | pass |
| `FolderWatcher::new` (20,000 folders) | local SSD, warm (`max_user_watches` 65,536) | 299.86 | noted | noted |
| `WatchPlan::push_event` (100,000 events) | 500 folders in one burst | 38.71 (`FullRescan`) | <= 16 folders kept | pass |
| `Files` view read under writes | 50,000 items, continuous 64-file batches | p50 2.68, p95 2.82, max 3.16 | 50 p95 | pass |
| `Folder` view read under writes | same | p50 0.50, p95 0.55, max 1.91 | 50 p95 | pass |
| `Library` view read under writes | same | p50 16.86, p95 17.32, max 18.20 | 50 p95 | pass |
| `clean_up` 10,000 removed source | 50 steps of 200, second source shares half | total 2,368.56; step p50 43.31, p99 75.30, max 75.57 | 100 p99 / step | pass |
| `clean_up` 50,000 removed source | 250 steps of 200, second source shares half | total 12,245.40; step p50 42.27, p99 85.40, max 96.71 | 100 p99 / step | pass |
| `continue_watching` with 50,000 orphans | 100 calls, limit 60 | p50 8.49, p95 8.99, max 15.11 | 30 p95 | pass |
| `retry_source` | 50,000 items, 5 runs | p50 23.75, p95 24.25, max 25.47 | 200 | pass |
| `DiskCache::sweep` upkeep | 30,000 entries, warm | 199.79 | noted | noted |
| Stage 3 shutdown during scan | 50 tries, local SSD | p50 34.45, p99 37.27, max 39.09 | 500 | pass |
| Stage 3 shutdown during clean-up | 50 tries, local SSD | p50 12.38, p99 13.10, max 13.52 | 500 | pass |
| Stage 3 shutdown during in-flight HTTP | 50 tries, slow loopback server (`NetClient`) | p50 17.36, p99 18.31, max 18.43 | 500 | pass |

Cold-cache scans (dropping the Linux page cache requires root privileges) and dead network mounts were not measured.

## Step 11, pull request 7i (2026-12-31)
Measured on the Linux development laptop (AMD Ryzen 7 7840HS, release builds, warm page cache). The temporary
`beside_changed` benchmark example (`bench_beside_7i.rs`) and `target/release` were removed after recording these
numbers.

### Scan and probe before and after 7i
`cargo run --release -p koma-ffmpeg --example scan -- --bench 200` (200 synthetic files, 3 runs; budget 20 files/s):

| Build | Run 1 | Run 2 | Run 3 |
|---|---|---|---|
| Before 7i (`c10cba5`) | scan 88.1 ms (2,270.4 files/s), jobs 358.3 ms, total 446.4 ms (448.1 files/s) | scan 84.8 ms (2,357.4 files/s), jobs 322.7 ms, total 407.6 ms (490.7 files/s) | scan 81.8 ms (2,445.8 files/s), jobs 329.7 ms, total 411.5 ms (486.1 files/s) |
| After 7i (`f5cf955`) | scan 93.2 ms (2,145.9 files/s), jobs 368.7 ms, total 461.9 ms (433.0 files/s) | scan 87.6 ms (2,283.1 files/s), jobs 347.9 ms, total 435.5 ms (459.2 files/s) | scan 84.7 ms (2,359.9 files/s), jobs 340.5 ms, total 425.2 ms (470.3 files/s) |

All runs pass the 20 files/s budget by more than 20×.

### `beside_changed` with 50,000 items
50,000 distinct matched films (`F{i}/Film{i} (2020).mkv`), 5 runs (budget **[Call]** 200 ms):

| Call | p50 (ms) | p95 (ms) | max (ms) | Status |
|---|---|---|---|---|
| 1 file (200 calls/run) | 0.09 | 0.11 | 6.31 | pass |
| 64 files (50 calls/run, `BATCH_SIZE`) | 0.42 | 0.44 | 4.34 | pass |

## Step 11, pull request 9: frame times with real cards (2027-01-01)
The first measurement of the program's own window: `cargo xtask perf --save linux-laptop-amd`, whose table is
below (the [baseline](perf/linux-laptop-amd.md) file has been [replaced since](#step-11-after-pull-request-9b-the-built-in-panel-windowed-and-full-screen-2027-01-02)). The `perf` example of `koma-app` plays nine scenes over a made-up library of
5,000 films and 5,000 shows of one episode with 5,000 different 500 × 750 posters.

**Conditions.** Linux development laptop (AMD Ryzen 7 7840HS / Radeon 780M, RADV), normal Wayland window of 1921 × 1201
physical pixels at scale 1.33 on the built-in panel at 165 Hz (the only screen), mains power, balanced power profile,
animations on, release build. A web browser, a terminal and the desktop's file indexer were running; load average 0.8 to
2.4. Three runs; values are the median of the runs and, in parentheses, the worst.

**UI thread** is the processor time of the thread (`CLOCK_THREAD_CPUTIME_ID`) from the end of drawing one frame to the
end of drawing the next: submitting and presenting the earlier frame, events, layout, drawing and the script's own timer
calls. Time spent waiting, as for a lock or the display, is not in it. **Worst** is the longest single frame, so that the
frame that opens a menu or sheet shows. **Pictures** is the wall time of the picture hook (uploads, retired textures and
the pictures given to the cards). **Missed vsyncs** are counted from the display's times, while something moved. **Late
frames** are intervals over 1.5 times the scene's own median, so a scene that is slow throughout has none.

| Scene | UI thread p99 (ms) | UI thread worst (ms) | Pictures p99 (ms) | Missed vsyncs | Frames |
|---|---|---|---|---|---|
| grid-wheel | 5.40 (5.56) | 6.24 (6.68) | 0.21 (0.22) | 4 (5) | 655 |
| list-wheel | 5.24 (5.39) | 6.08 (6.14) | 0.12 (0.17) | 1 (1) | 659 |
| grid-arrow | 5.46 (5.59) | 15.83 (17.81) | 0.25 (0.27) | 4 (4) | 647 |
| grid-bar | 5.57 (5.68) | 6.74 (9.26) | 0.21 (0.21) | 2 (2) | 657 |
| folder-push | 4.76 (4.86) | 5.01 (5.67) | 0.18 (0.19) | 0 (1) | 339 |
| tabs | 5.89 (6.83) | 6.80 (7.09) | 0.01 (0.01) | 3 (4) | 345 |
| sort-menu | 5.42 (5.80) | 6.90 (7.62) | 0.01 (0.01) | 1 (1) | 239 |
| add-sheet | 4.69 (4.92) | 7.70 (10.26) | 0.01 (0.01) | 3 (4) | 363 |
| idle | no frames | | | | 0 |

- **Budgets.** UI thread p99 ≤ 2 ms: **missed** in every scene, 4.69 to 5.89 ms. Zero missed vsyncs: **missed**, 0 to 5 in
  a scene of 239 to 659 frames. Idle: met, no frame in 5 s. Memory ≤ 400 MB browsing 10,000 items: met, 154.5 MB
  (156.0), the largest resident size read at the ends of the scenes, not a peak during one.
- **Pictures** (V-125): p99 0.12 to 0.25 ms in the four scenes that load posters (`grid-wheel`, `list-wheel`,
  `grid-arrow`, `grid-bar`), under the 0.5 ms; over only the frames with picture work, p99 was 0.17 to 0.37 ms. A frame
  held a few posters, far fewer than the 16 that V-125 allows. One frame of one run took 11.3 ms in the hook: the long
  `grid-arrow` frame below, in run 2 (cause not looked for). `tabs`, `sort-menu` and `add-sheet` loaded no picture (film and show *n* share a poster), so their
  0.01 ms says nothing about the budget.
- **One long frame** in `grid-arrow`, at the same place in all three runs (frame 258), took 13.4 to 17.8 ms of processor
  time. In run 2, 11.3 ms of it was in the picture hook; in runs 1 and 3 the time went outside drawing and the hook. The
  cause was not looked for.
- **The first frame of a menu or sheet:** 6.6 to 7.6 ms of processor time for the sort menu and 5.2 to 10.3 ms for the
  sheet (drawing took up to 16 ms of wall time).
- **The wheel's distance** comes from the time (3 px per ms), so a slower build scrolls as far.
- **A second set** of three runs, meant for the RTX 4060, ran on the AMD GPU because the NVIDIA driver did not load
  (kernel module 595.112.07 against libraries 595.112.13), and its table was thrown away. Its UI-thread p99 medians were
  3.82 to 5.73 ms, each within 0.87 ms of the first set: differences under about 1 ms between two sets are noise.

**Comparison with the gallery**, on the same night, GPU and window size: `cargo run --release -p koma-ui --example gallery
-- --measure`, three runs, UI thread p99 in ms, median. The pages differ (made-up cards in the gallery, 10,000 items), so
only the kind of scene is the same. The wheel scenes are left out: the two turn the wheel differently.

| `perf` scene | p99 | Gallery scene | p99 | Difference |
|---|---|---|---|---|
| grid-arrow | 5.46 | grid, arrow held | 5.14 | +0.32 |
| grid-bar | 5.57 | grid, bar dragged | 5.31 | +0.26 |
| folder-push | 4.76 | grid, pushed page | 8.51 | -3.75 |
| tabs | 5.89 | tabs | 6.54 | -0.65 |
| sort-menu | 5.42 | menu over grid | 6.35 | -0.93 |
| add-sheet | 4.69 | glass sheet over grid | 6.16 | -1.47 |

The gallery's own figures of [step 7](#step-7-the-interfaces-frames-2026-12-23) are lower (grid, arrow held 3.08); they
were read with a coarser clock on another day, and why they differ was not looked into.

**Added by pull request 9b:** the `tabs` row is not like for like either (8 grid openings against 4), and `sort-menu`
and `folder-push` have the same weakness
([why](#why-tabs-looked-slower-than-the-gallery-pull-request-9b-2027-01-02)). So do not read -0.65, -0.93 or -3.75 as the
program being faster.

**Decision** (the plan's rules, [pull request 9](../superpowers/plans/2027-01-01-phase1-step11-9-perf.md#what-happens-with-the-result)):
rule 2 (the pictures' part over 0.5 ms at p99) does not hold, so `FRAME_PICTURES` stays 16. Rule 1 holds: the program is
at most 0.32 ms above the gallery at p99 in scenes of the same kind (0.43 ms against the gallery's best run). So the
result is recorded, step 11 goes on with pull request 10, and pull request 22 judges the budget. The budget stays missed.

**Not measured** then (the RTX 4060 followed on 2027-01-02, [below](#step-11-pull-request-9-the-rtx-4060-2027-01-02), and
[full screen](#step-11-after-pull-request-9b-the-built-in-panel-windowed-and-full-screen-2027-01-02) after it): the RTX 4060, the 240 Hz screen, a maximised or full-screen window, a desktop with nothing else open,
battery power, Windows and macOS, video below the interface, shelves of Home and the 60 s run of S2.

## Step 11, pull request 9: the RTX 4060 (2027-01-02)
The measurement that pull request 9 could not make: `DRI_PRIME=1 cargo xtask perf --save linux-laptop-nvidia`, whose
table is below (the [baseline](perf/linux-laptop-nvidia.md) file has been [replaced since](#step-11-after-pull-request-9b-the-built-in-panel-windowed-and-full-screen-2027-01-02)), at `c1836ea`.

**Conditions.** The same laptop, restarted, with NVIDIA GeForce RTX 4060 Laptop GPU driver 595.112.13 (kernel module and
libraries match). Normal Wayland window of 1440 × 900 physical pixels at scale 1.00 on the external 240 Hz screen (1920 ×
1080, on the output wired to the NVIDIA GPU; refresh 4.17 ms in every sample), with the built-in panel on beside it. Mains
power, balanced power profile, animations on, release build. A web browser, terminals, an AI agent and the desktop's file
indexer were open, load average about 1; no keyboard or pointer input during the runs. `nvidia-smi` was read about
every 5 s. The samples name the RTX 4060 as the adapter and `nvidia-smi` listed the measuring process on it. **Not
comparable with the Radeon table:** another screen, refresh rate, scale and window size in pixels.

| Scene | UI thread p99 (ms) | UI thread worst (ms) | Pictures p99 (ms) | Missed vsyncs | Frames |
|---|---|---|---|---|---|
| grid-wheel | 5.06 (5.21) | 9.16 (31.55) | 0.14 (0.14) | 40 (51) | 918 |
| list-wheel | 4.72 (4.86) | 6.68 (8.13) | 0.09 (0.09) | 25 (29) | 930 |
| grid-arrow | 5.08 (5.40) | 6.60 (7.21) | 0.18 (0.19) | 35 (39) | 907 |
| grid-bar | 5.44 (5.53) | 8.13 (8.44) | 0.12 (0.13) | 41 (43) | 897 |
| folder-push | 3.83 (4.09) | 4.54 (4.71) | 0.08 (0.11) | 29 (37) | 460 |
| tabs | 6.22 (6.40) | 6.82 (7.24) | 0.01 (0.01) | 19 (28) | 464 |
| sort-menu | 4.41 (9.19) | 10.15 (52.96) | 0.01 (0.02) | 31 (42) | 289 |
| add-sheet | 3.20 (3.33) | 11.73 (46.79) | 0.01 (0.01) | 11 (18) | 510 |
| idle | no frames | | | | 0 |

- **Budgets.** UI thread p99 ≤ 2 ms: **missed** in every scene, 3.20 to 6.22 ms; in six of the eight it is also over the
  display's 4.17 ms. Zero missed vsyncs: **missed**, 11 to 41 in a scene. Idle: met. Memory ≤ 400 MB: met, 307.0 MB
  (328.7), about twice the Radeon's 154.5 MB (cause not looked for).
- **Pictures** (V-125): p99 0.08 to 0.18 ms in the five scenes that load posters, under the 0.5 ms. Over only the
  frames with picture work (over 10 µs in the hook) it was 0.14 to 1.91 ms by run: over 0.5 ms in two of the three runs
  of `list-wheel` (1.89 and 1.91 ms), where fewer than 100 such frames make the p99 the longest one. Single frames took
  up to 2.1 ms in the hook.
- **Long frames.** The worst frames of `grid-wheel`, `sort-menu` and `add-sheet` (31.5, 53.0 and 46.8 ms of processor
  time) are all in run 1, each in the first or second frame of its scene; runs 2 and 3 had none over 15 ms. Cause not
  looked for. The long `grid-arrow` frame of the Radeon runs did not appear.
- **Validation run.** `perf --check` under Vulkan's validation layer passed in the same kind of window: all 263 textures
  of the first size were retired after the scale changed, the teardown was clean, and the layer reported only
  `VUID-vkCmdPipelineBarrier-pImageMemoryBarriers-02819` (10 messages; Skia's barrier, V-140).

**Comparison with the gallery**, right after, same GPU and screen: the gallery's `--measure`, three runs, UI thread p99
in ms, median. As on the Radeon the pages differ and the wheel scenes are left out. The gallery does not print its
window's size, so that was not checked.

| `perf` scene | p99 | Gallery scene | p99 | Difference |
|---|---|---|---|---|
| grid-arrow | 5.08 | grid, arrow held | 4.82 | +0.26 |
| grid-bar | 5.44 | grid, bar dragged | 5.90 | -0.46 |
| folder-push | 3.83 | grid, pushed page | 6.15 | -2.32 |
| tabs | 6.22 | tabs | 4.83 | +1.39 (**not the same kind of scene**, see below) |
| sort-menu | 4.41 | menu over grid | 4.37 | +0.04 |
| add-sheet | 3.20 | glass sheet over grid | 3.70 | -0.50 |

An earlier attempt lost two of its three gallery runs because the owner was using the desktop and the window drew almost
no frames; all three were made again, and only the second set is used.

**Decision** (the plan's [rules](../superpowers/plans/2027-01-01-phase1-step11-9-perf.md#what-happens-with-the-result),
replaced on 2027-01-02 after pull request 9b): rule 2 is about the AMD GPU and does not apply. Rule 1 **holds like for
like**: the +1.39 ms of `tabs` comes from comparing unlike scenes
([below](#why-tabs-looked-slower-than-the-gallery-pull-request-9b-2027-01-02)), so no fix for the gap and no new ADR.
`FRAME_PICTURES` stays 16. The 2 ms budget stays missed, and pull request 22 judges it. (The first reading of this table,
that rule 1 did not hold and rule 3 applied, was wrong.)

**Not measured** then (the built-in panel and full screen [followed](#step-11-after-pull-request-9b-the-built-in-panel-windowed-and-full-screen-2027-01-02)):
the Radeon on the 240 Hz screen, the RTX 4060 on the built-in panel, a maximised or full-screen window,
a desktop with nothing else open, battery power, Windows and macOS.

### Why `tabs` looked slower than the gallery (pull request 9b, 2027-01-02)
Measured on the same laptop, RTX 4060 and window, with temporary instrumentation that is not in the repository.

The two `tabs` scenes do different work. The `perf` scene switches between Films and Shows, so each of its 8 switches
opens a poster grid. The gallery switches between Films and Home, so only 4 of its 8 do. Both scenes have 429 to 470
frames, where the p99 is the 5th longest frame, and opening a grid costs two long frames. So the p99 is a typical grid
opening in the program, and in the gallery the longest frame that is not one of its 4 grid openings. In each of the three
saved runs, all 8 second frames of a switch are among the 10 longest frames of `tabs`, and the p99 frame is one of them.

Changing only the other tab in the program (3 scenes each, alternating in one process):

| `perf` scene | Grids opened | p99 of the 3 scenes (ms) |
|---|---|---|
| Films and Shows (as in `perf`) | 8 | 6.48, 6.72, 6.42 |
| Films and Home (the gallery's pattern) | 4 | 3.90, 3.94, 3.66 |

This shows that the number of grid openings decides the p99. It does not show that the program is faster than the
gallery: the program's Home is still an empty page.

The gallery frame by frame (3 scenes with p99 4.95, 6.09 and 5.54; the second had a stall of 487 ms and is left out).
Counting the 4 grid openings twice, in place of the Home ones, gives a p99 of 6.25 and 6.15 ms. This is computed, not
played. The program has 6.22 in the baseline and a median of 6.2 over nine scenes (5.57 to 6.72). So like for like the
difference is about +0.2 ms or less, inside the 0.5 ms of rule 1.

The same event in both, Films opened from Home:

| Median (ms) | Program (n = 12) | Gallery (n = 8) |
|---|---|---|
| First frame | 3.38 | 4.15 |
| Second frame | 5.80 | 6.25 |

Films opened from Shows is dearer in the program (second frame 6.58 ms, n = 8), as two grids are drawn while they fade;
the gallery has no such switch.

On the Radeon both scenes had fewer frames (342 to 347 in the program at 165 Hz), where the p99 is the 4th longest frame
and can still be a grid opening in the gallery. This is inferred from the frame counts; the gallery was not recorded frame
by frame there.

**A rule for later comparisons.** When a scene creates something N times, those frames are its longest, and it draws fewer
than about 100 × N frames, its p99 is one of the creation frames. Compare such scenes only with equal numbers of equal
actions, or compare the creation frames themselves. `sort-menu` (10 actions against the gallery's 14) and `folder-push`
(another kind of page) have the same weakness.

**Where a grid opening's time goes** (processor-time samples every 1 ms over 60 switches, so about ±0.1 ms a part): most
of it is Slint creating, shaping and drawing 35 new cards, with components that the gallery uses too. Shaping and drawing
text is the largest part of the second frame (about 1.3 ms of 3.4 ms of drawing). The program's own work is about 0.5 ms
of that frame. Steady fade frames already take about 1.9 ms at p50, so opening a grid within 2 ms would need the cards
spread over several frames or fewer texts shaped at once. That is a design question for pull request 22.

**One saving found, which is not the cause of the gap.** A poster card created its 12 progress bulbs even when they were
hidden, 420 unseen bulbs for 35 cards without progress. It now creates them only when a bulb is lit. Tried before the
change was made, with the same condition in a temporary build (runs in the order B A B A, 6 scenes and 48 switches each):

| Median (ms) | Bulbs always | Bulbs on demand |
|---|---|---|
| First frame of a grid opening | 4.12 | 3.23 |
| Second frame | 6.21 | 5.83 (within noise) |
| p99 of a scene | 6.18 | 5.68 (within noise) |

No p99 gain is claimed, and the 2 ms budget is not reached. The tables above were measured before the change; the
baselines were [measured again after it](#step-11-after-pull-request-9b-the-built-in-panel-windowed-and-full-screen-2027-01-02). The trial
did not cover cards that have progress, scrolling or the Radeon.

**Limits.** One machine and one evening, with a browser and other programs open. One sampling run drew no frame and was
repeated; the first run of the program saw input and has one stall. The gallery side rests on 2 clean scenes, and its p99
with 8 grid openings is computed. The p99 of the unchanged program scene moved by 1.15 ms between scenes that day.

## Step 11, after pull request 9b: the built-in panel, windowed and full screen (2027-01-02)
`cargo xtask perf --save <class>` again on both GPUs, with the cards that create their bulbs only when lit, and for the
first time in a full-screen window (`KOMA_PERF_FULLSCREEN=1`, [README](../../crates/koma-app/README.md#frame-measurement);
the owner approved perf runs on 2027-01-02). Four sets of three runs, one GPU at a time, at `52c9fa2`. The tables are
[Radeon](perf/linux-laptop-amd.md), [RTX 4060](perf/linux-laptop-nvidia.md),
[Radeon full screen](perf/linux-laptop-amd-fullscreen.md) and
[RTX 4060 full screen](perf/linux-laptop-nvidia-fullscreen.md).

**Conditions.** The same laptop, with **only the built-in panel** (2560 × 1600 at 165 Hz, scale 1.33, as configured; no
display setting was changed). The 240 Hz screen was not connected, so the RTX 4060 rendered for a panel that the Radeon
drives. NVIDIA driver 595.112.13. Mains power, balanced power profile, animations on, release build. Normal window of
1921 × 1201 physical pixels, full screen of 2560 × 1600. No input during any set (the desktop's idle time grew through
all four); in full screen the resting pointer was necessarily inside the window. The AI agent that ran the sets was open;
load average 1.1 to 2.9 at the start of a set. `nvidia-smi` was read about every 5 s in all four sets and listed the
measuring process in the RTX 4060 sets only; every sample names its adapter. Every answered frame had a refresh of
6.06 ms, and the kernel log held no GPU message during the sets.

UI thread p99 in ms / missed vsyncs, medians of three runs:

| Scene | Radeon window | RTX 4060 window | Radeon full screen | RTX 4060 full screen |
|---|---|---|---|---|
| grid-wheel | 5.12 / 2 | 6.80 / 54 | 6.82 / 11 | 8.82 / 106 |
| list-wheel | 5.33 / 1 | 6.14 / 39 | 7.17 / 15 | 7.90 / 46 |
| grid-arrow | 4.94 / 2 | 5.83 / 66 | 6.57 / 23 | 8.15 / 134 |
| grid-bar | 5.22 / 4 | 6.32 / 55 | 7.07 / 69 | 10.86 / 183 |
| folder-push | 4.34 / 1 | 4.92 / 36 | 6.25 / 3 | 5.32 / 53 |
| tabs | 5.55 / 3 | 6.30 / 13 | 6.34 / 4 | 7.40 / 28 |
| sort-menu | 4.95 / 2 | 7.24 / 30 | 5.56 / 3 | 8.00 / 42 |
| add-sheet | 3.04 / 1 | 4.54 / 24 | 5.11 / 0 | 4.60 / 30 |
| idle | no frames | no frames | no frames | no frames |
| Resident memory (MB) | 202.8 | 330.7 | 204.9 | 371.6 |

- **Budgets.** UI thread p99 ≤ 2 ms: **missed** in every scene of every set, 3.04 to 10.86 ms. Zero missed vsyncs:
  **missed**, up to 4, 66, 69 and 183 in a scene of the four sets. Idle: met. Memory ≤ 400 MB: met. Pictures (V-125):
  p99 over all frames at most 0.30 ms (worst run 0.32), under the 0.5 ms.
- **Pictures over only the frames with picture work** (over 10 µs in the hook), p99 by run in the five scenes that load
  posters: Radeon 0.17 to 0.51 ms in the window and 0.14 to 0.36 ms full screen, RTX 4060 0.13 to 1.84 ms and 0.19 to
  3.31 ms. That is over 0.5 ms in 1 of the Radeon's 30 scene runs and in 4 of the RTX 4060's 30, each time through one or
  two frames; the median of three runs is at most 0.44 ms in every scene.
- **RTX 4060 on this panel:** higher p99 than the Radeon in every window scene, and many more missed vsyncs. Its frames
  have to cross to the GPU that drives the panel; whether that is the cause was not looked into.
- **Full screen** (1.8 times the pixels of the window) raised the p99 in every scene on both GPUs (by 0.06 to 4.54 ms)
  and often the missed vsyncs.
- **Long frames** (over 15 ms of processor time): the Radeon's one `grid-arrow` frame in some runs (up to 16.3 ms; in
  window run 2, 11.3 ms of it was in the picture hook, as on 2027-01-01); on the RTX 4060, 15.0 to 25.6 ms near the start of `grid-wheel` and `sort-menu`, mostly in a set's first run.
- **Against the earlier sets:** the Radeon's window p99 is lower than [on 2027-01-01](#step-11-pull-request-9-frame-times-with-real-cards-2027-01-01)
  in seven scenes and 0.09 ms higher in `list-wheel`. No gain is claimed for the bulbs: the change was not isolated,
  the sets are about four hours apart, and the resident memory rose from 154.5 to 202.8 MB (cause not looked for). The
  [RTX 4060 set of the 240 Hz screen](#step-11-pull-request-9-the-rtx-4060-2027-01-02) is not comparable with these.

**Not measured:** either GPU on the 240 Hz screen after the change (the Radeon never), a maximised window, a desktop with
nothing else open, battery power, Windows and macOS.
