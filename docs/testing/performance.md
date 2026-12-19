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
| UI-thread work | ≤ 2 ms per frame at p99 at 240 Hz **[Call]**; in phase 1 every video frame is a UI frame, so this budget also protects playback | Tracy spans around event handling, layout and rendering |
| Playback cadence | zero dropped or repeated frames beyond the display-rate policy in 10 min of 4K HEVC 10-bit | renderer statistics (the HUD's dropped-frame counter) |
| Idle | no redraws while nothing animates and nothing plays; CPU < 1 % **[Call]** | redraw counter; OS CPU sampling |
| Start-up | first interactive frame ≤ 1.5 s cold, ≤ 0.8 s warm **[Call]** | timestamp from process start to first presented frame |
| Open to first video frame | ≤ 500 ms local, ≤ 1.5 s SMB on wired LAN **[Call]** | command to first presented frame |
| Seek | keyframe seek ≤ 150 ms; accurate seek on release ≤ 500 ms for local 4K HEVC **[Call]** | command to first presented frame at the target |
| Library queries | shelf query p95 ≤ 10 ms at 10,000 items and ≤ 30 ms at 50,000; search results ≤ 50 ms p95 at 50,000 **[Call]** | criterion benchmarks on generated databases |
| Scanning | ≥ 20 files/s parse and probe on a local SSD **[Call]** | scan of a generated folder tree |
| Memory | RSS ≤ 400 MB browsing a 10,000-item library **[Call]** | OS memory sampling |
| VRAM | artwork texture cache ≤ 256 MiB **[Call]** | cache byte counter |
| Playback cost | CPU ≤ 10 % of one core for 4K HEVC 10-bit with hardware decoding **[Call]** | OS CPU sampling during the 10-minute test |
| Package size | recorded per release; a budget is set after the first packaged build | artefact sizes |

## Measurement protocol
- **Conditions:** release build; mains power; display at its native refresh rate; other applications closed;
  three runs, median reported, worst run kept.
- **Frame timing per OS:** PresentMon on Windows, Core Animation/Metal presentation timestamps on macOS, the
  Wayland presentation-time protocol on Linux **[Verify]** each tool per OS in phase 1 step 11 (V-26); Slint's
  Windows and X11 frame timer rounds the refresh period down to whole milliseconds (4 ms at 239.76 Hz, `i-slint-backend-winit-1.19.1/frame_throttle.rs:13-28, 53-61`),
  so intervals are judged against vsync, not against the timer.
- **Tooling:** a `cargo xtask perf` command (built in phase 1) runs the scripted scenarios and writes results to a
  committed baseline file per machine class (for example `linux-laptop-amd`), never with personal machine names.
- **CPU-only benchmarks** (parser, scheduler, database queries) run in a scheduled CI job against the stored
  baseline; a regression of more than 15 % **[Call]** fails that job, not the commit gate, because shared runners
  are noisy. GitHub-hosted runners have no GPU, so GPU budgets are measured only on the hardware matrix.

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
