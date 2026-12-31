# Hardware test matrix

Owner-provided hardware (see [owner requirements §8](../requirements/owner-requirements.md#8-owners-test-hardware)).
Local development and testing happen directly on each of these machines (the owner switches between them).
CI uses GitHub-hosted runners, which have no usable GPU/HDR/audio hardware — those checks run here.

| Platform | Machine | GPU / decode path to test | Display | Notes |
|---|---|---|---|---|
| Linux x86_64 (Ubuntu, Wayland and an X11 session) | dev laptop | **AMD Phoenix1 iGPU** drives the internal panel → VA-API → Vulkan | internal panel (XWayland reported 3840x2400@165) | primary dev box |
| Linux x86_64 (same laptop) | dev laptop | **NVIDIA RTX 4060 Mobile** drives HDMI → Vulkan Video | Samsung Odyssey G40B: native 1920x1080, 60/120/239.76 Hz, HDR10 (PQ), BT.2020, ≈ 400 nit | HDR and 240 Hz tests |
| Windows 11 x86_64 | owner PC | D3D11VA and/or D3D12 decode | to be recorded | tier 1 |
| macOS (Apple Silicon) | MacBook Air M5 (2026), 13-inch class | VideoToolbox → Metal | built-in; XDR/EDR headroom and refresh rate **[Verify]** | tier 1 at the macOS version it runs; EDR path |
| macOS 14–15, Windows 10 | — | — | — | best effort: macOS 14–15 built by release CI only (pull-request CI macOS is off); Windows 10 22H2 not CI-built; not tested on hardware |
| Windows arm64, Linux arm64 | — | — | — | best effort: CI runs the gates (no mutation testing) and builds and checks the packages on every pull request and release; no owner hardware, so hardware decode, HDR, audio and performance are unvalidated ([ADR-0077](../adr/0077-linux-and-windows-arm64-support.md)) |
| Audio PCM, Linux | dev laptop | — | built-in speakers, USB earphones, HDMI to the Odyssey G40B | every output is stereo (the Odyssey's HDMI audio: 2 channels at 32, 44.1 and 48 kHz, read through ALSA on 2026-12-06); multichannel order is checked on virtual PipeWire sinks ([ADR-0037](../adr/0037-linux-audio-output-and-iec61937-packer.md#spike-results)) |
| Audio passthrough | — | — | — | no receiver/soundbar: bursts byte-compared with FFmpeg's `spdif` muxer only ([ADR-0037](../adr/0037-linux-audio-output-and-iec61937-packer.md)); "experimental" |

The MacBook Air screen size is inferred from the reference screenshots (1470x956 pt default scaling).

Each release is checked on every owner-hardware row above, including an X11 session, moving the player
between the laptop panel and the external monitor (GPU follows display), and the release checks in
[strategy.md §3](strategy.md#3-test-layers). Not covered by owner hardware: Intel GPUs, KDE and other compositors,
Windows on ARM and Linux on arm64 (CI only builds, tests and packages arm64, [ADR-0077](../adr/0077-linux-and-windows-arm64-support.md))
and HDR on Windows until the monitor is connected there; community testers with the bug-report template and
diagnostics bundle are the plan for those.
