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
