# Platform requirements

What Koma needs to run, per tier ([design doc §3](superpowers/specs/2026-12-01-koma-design.md#3-constraints)).
Values marked **[Verify]** are confirmed on the hardware matrix before the first release; **[Call]** values are
Claude's proposals.

## Graphics APIs
Slint's Skia renderer on wgpu draws with **Direct3D 12** on Windows, **Metal** on macOS and **Vulkan** on Linux; it
never uses OpenGL (Skia-on-wgpu supports Metal, D3D12 and Vulkan only, `i-slint-renderer-skia-1.19.1/wgpu_30_surface.rs:665-692`;
Slint's wgpu setup avoids GL, `i-slint-core-1.19.1/graphics/wgpu_30.rs`, checked 2026-12-01). A Linux machine or
virtual machine without a working Vulkan driver therefore cannot show Koma's interface.

## Minimums

| Platform | Tier | OS | GPU and drivers | Composition ([ADR-0025](adr/0025-video-and-ui-composition.md)) |
|---|---|---|---|---|
| Windows x86_64 | 1 | Windows 11, a release Microsoft still supports **[Call]** | Direct3D 12 GPU and driver (minimum feature level **[Verify]**); hardware decode through D3D11VA or D3D12VA | one layer, SDR output; HDR output in phase 2 |
| macOS, Apple Silicon | 1 | the version the owner's MacBook Air runs (macOS 26 or later **[Verify]**) | Metal (every Apple Silicon Mac); VideoToolbox | one layer, SDR output; EDR in phase 2 |
| Linux x86_64, Wayland | 1 | glibc of the oldest Ubuntu LTS still supported at release time for the AppImage **[Call]**; Flatpak with the freedesktop runtime | Vulkan driver (Mesa RADV/ANV, NVIDIA proprietary; minimum versions **[Verify]**); VA-API or Vulkan Video for decoding (NVIDIA: Vulkan Video, S1) | one layer, SDR output; HDR output in phase 2 |
| Linux x86_64, X11 | 1 | as above | as above | one layer, SDR only (also in phase 2) |
| macOS 14–15, Windows 10 22H2 | best effort | macOS 14–15 (release builds only; pull-request CI macOS is off); Windows 10 22H2 (not CI-built); not tested on hardware | as the Windows and macOS rows above | one layer, SDR output; HDR on Windows and EDR on macOS in phase 2 |
| Windows arm64 | best effort | Windows 11 on Arm (CI runs on `windows-11-arm`); minimum **[Call]** | Direct3D 12 GPU and driver (minimum feature level **[Verify]**); hardware decode not validated | one layer, SDR output; CI builds, tests and packages an arm64 NSIS installer on every pull request and release, no mutation testing, not tested on owner hardware; no hardware-decode, HDR, audio or performance guarantee ([ADR-0077](adr/0077-linux-and-windows-arm64-support.md)) |
| Linux arm64 | best effort | as Linux x86_64 (CI package jobs on Ubuntu 22.04 arm64) | Vulkan driver as Linux x86_64; hardware decode not validated | one layer, SDR output; CI builds, tests and packages `.deb` and AppImage on every pull request and release, no mutation testing, not tested on owner hardware; no hardware-decode, HDR, audio or performance guarantee ([ADR-0077](adr/0077-linux-and-windows-arm64-support.md)); Flatpak is Linux x86_64 only |
| Intel Macs, macOS 13 and older | not targeted | — | — | — |

Software decoding is the fallback whenever no hardware decoder handles a stream; it works on every supported
GPU but costs CPU and battery.

## When a requirement is not met
Koma does not crash. When no hardware GPU is available, `koma_render::open_device` falls back to a
`wgpu::DeviceType::Cpu` software adapter (`lavapipe` on Linux, `WARP` on Windows) paired with software decoding so the
film still plays ([ADR-0049](adr/0049-unforgeable-hardware-tokens-in-core.md)). If no supported GPU API (hardware or
software) is available, Koma shows a native message box that names the missing requirement and links to this page
([ADR-0028](adr/0028-diagnostics-without-telemetry.md)). A failed hardware decoder falls back to software decoding;
`--safe-mode` forces software decoding and the single-layer composition.
