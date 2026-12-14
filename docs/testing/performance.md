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
