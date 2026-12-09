# Spikes S1 and S4 on Windows and macOS — session plan

- **Date:** 2026-12-07
- **Status:** deferred by the owner on 2026-12-09: they have no access to the Windows PC or the MacBook Air for now;
  phase 1 continues on Linux, and this plan runs when the machines are available
- **For:** Claude Code running on the owner's Windows 11 PC and MacBook Air, in a clone of this repository
- **Related:** [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md) (S1, still Proposed), [ADR-0037](../../adr/0037-linux-audio-output-and-iec61937-packer.md) (S4 Linux part), [ADR-0022](../../adr/0022-spikes-outside-the-gated-workspace.md), [ADR-0032](../../adr/0032-ffmpeg-build-and-shipping.md), [ADR-0033](../../adr/0033-ffmpeg-raw-bindings.md), [roadmap](../../roadmap.md#phase-0--spikes)

The Linux parts of S1 and S4 are done. This plan runs the rest on the owner's machines, so that the frame hand-off of
ADR-0005 is proven on every OS before the Windows and macOS hardware-decode paths of `koma-ffmpeg` and `koma-render`
are built on it, and so that Windows and macOS multichannel output is settled before `koma-audio` relies on it. It was
meant to run before phase 1 step 3; since its deferral (2026-12-09) it runs before those paths.
Spike code goes into the git-ignored `spikes/` folder and is never committed (ADR-0022); only the results are.

The facts below come from reading the sources of the pinned crates and FFmpeg 8.0's headers and `configure` on
2026-12-07. Items under **Check** are not confirmed and are what the session finds out.

## 1. Every session
1. Read AGENTS.md, [progress](../../progress.md), ADR-0005 (the Linux results and the hand-off contract), ADR-0037,
   ADR-0032, ADR-0033 and the S1 and S4 rows of the roadmap. If phase 1 step 3 has landed, also read the `koma-ffmpeg`
   README: use its pinned FFmpeg version and build in place of §2's where they differ, and check S1 against the
   hand-off as built. If step 4 has landed, also read the `koma-audio` README and check S4 against its Windows and
   macOS output path.
2. Record the machine for the hardware matrix: OS version and build, CPU, GPU and driver version, each display
   (model, resolution, refresh rate, HDR or EDR), and each audio output device. On Windows this closes V-75.
3. Install the toolchain from `rust-toolchain.toml` with `rustup`. Fetch the sample listed in
   [sample media](../../testing/sample-media.md#public-samples) and check its SHA-256.
4. Before any change to system settings (speaker layout, default device, display mode) or any driver install other
   than the two approved in §4, ask the owner. Never switch display modes or refresh rates without asking.
5. Keep personal data out of the results: no user names in paths, no media file names.

## 2. Prerequisites
### Windows 11
- Visual Studio Build Tools with the MSVC compiler and the Windows SDK: Rust's MSVC target and
  `ffmpeg-sys-next`'s build script (it compiles and runs a C check against the FFmpeg headers) need them.
- LLVM for `libclang` (`bindgen`); set `LIBCLANG_PATH` if it is not in `C:\Program Files\LLVM\lib`.
- FFmpeg 8.0 as an LGPL shared build with headers and import libraries. GPL builds are not used. Recommended: BtbN's
  `ffmpeg-n8.0.1-66-g27b8d1a017-win64-lgpl-shared-8.0.zip` (release `autobuild-2026-02-28-12-59`, a `release/8.0`
  branch build). Set `FFMPEG_DIR` to the unpacked folder and put its `bin` on `PATH` when running.
  **Check:** `ffmpeg -hwaccels` lists `d3d11va` and `d3d12va`, and the generated bindings contain
  `AVD3D12VADeviceContext` (`ffmpeg-sys-next` binds the D3D contexts only when `libclang` finds `d3d11.h` and
  `d3d12.h`; otherwise they are silently missing). Never use the `build` feature of `ffmpeg-sys-next`: it forces
  static linking (ADR-0032).
### macOS
- Xcode Command Line Tools (C compiler, `libclang`).
- FFmpeg 8.0.1 built from source; Homebrew's FFmpeg is a GPL build and is not used:
  `./configure --prefix=<dir> --enable-shared --disable-static --disable-doc --enable-videotoolbox --enable-audiotoolbox`.
  Point `PKG_CONFIG_PATH` (or `FFMPEG_DIR`) at the prefix. **Check:** `ffmpeg -hwaccels` lists `videotoolbox`.

## 3. S1 — zero-copy decode into wgpu
Go criterion (roadmap): imported textures are displayed without CPU copies; Skia works on the device Koma creates;
the hand-off contract and the synchronisation of ADR-0005 hold (no use-after-free, no per-frame allocation in Koma's
hand-off code). Measure as on Linux: decode rate, conversion GPU time, missed UI frames and late video frames over
30 s at native refresh, allocations per run, and validation-layer output.

### Common facts
- Slint 1.19.1's Skia renderer runs on wgpu's D3D12 backend on Windows and its Metal backend on macOS with
  `WGPUConfiguration::Manual` (features `unstable-wgpu-30` and `renderer-skia`); Skia shares wgpu's queue on both.
- Slint shows a wgpu texture only if it is `Rgba8Unorm` or `Rgba8UnormSrgb` with `TEXTURE_BINDING` and
  `RENDER_ATTACHMENT`, so the Linux design stays: one conversion pass from the decoder planes into that texture.
- Raw handles: `wgpu::Device::as_hal`, `wgpu::Queue::as_hal` and `wgpu::Adapter::as_hal`; a hal texture becomes
  a `wgpu::Texture` through `Device::create_texture_from_hal`, whose initial state must match the real one.

### Windows (D3D12)
- wgpu creates the `ID3D12Device` itself (D3D12 has no `device_from_raw` in wgpu-hal 30). Get it with
  `raw_device()` and give it to FFmpeg as `AVD3D12VADeviceContext.device`, after adding a reference: FFmpeg
  releases it when its device context is freed.
- **Path A, D3D12VA on wgpu's device:** each frame is an `AVD3D12VAFrame` (texture plus a fence and value). Wrap
  the texture with `wgpu::hal::dx12::Device::texture_from_raw` (NV12 is always available on D3D12; P010 if the
  format check passes; or one plane at a time with `with_plane_slice`). Before Koma's conversion submit, call
  `add_wait_fence(fence, value)` on the hal queue. **Check:** the resource state FFmpeg leaves the texture in.
- **Path B, D3D11VA on FFmpeg's own device:** create the D3D11 device on the same adapter (match the LUID), give
  the decoder array texture the shared NT-handle flags, open it on D3D12 with `OpenSharedHandle`, and synchronise
  with a shared fence (`ID3D11Device5::CreateFence` with the shared flag, `Signal` after decoding under FFmpeg's
  lock, `add_wait_fence` on the D3D12 queue). Needs the `windows` crate 0.62 with the Direct3D11, DXGI and
  Security features. **Check:** drivers accept shared flags on a decoder array texture.
- Compare A and B (decode rate, correctness, validation) and recommend one for ADR-0005.
- Run with the D3D12 debug layer and GPU-based validation. **Check:** Slint tells Skia that an imported texture is
  in the present state while wgpu has moved it to a shader-resource state; see whether the debug layer reports it.

### macOS (Metal)
- Decode with FFmpeg's VideoToolbox device; each frame carries a `CVPixelBuffer`. Take its IOSurface and create
  one `MTLTexture` per plane with `newTextureWithDescriptor:iosurface:plane:` on the raw `MTLDevice` (R8 and RG8
  for 8-bit, R16 and RG16 for 10-bit; Metal has no NV12 or P010 format in wgpu). Wrap each with
  `wgpu::hal::metal::Device::texture_from_raw`, whose drop callback releases the `CVPixelBuffer`.
- Use the same `objc2-metal` 0.3 release as wgpu-hal 30, so the types match. **Check:** the Rust name of the
  IOSurface method and the cargo feature that enables it.
- Synchronisation: VideoToolbox gives no GPU event; a frame is complete when FFmpeg returns it. **Check** this.
  Keep each `CVPixelBuffer` alive until the GPU work that samples it has completed (`Queue::on_submitted_work_done`);
  wgpu's hazard tracking orders Koma's conversion and Skia's sampling on the shared queue.
- Do not drop the wgpu device from a thread-local destructor: that aborts on macOS.

## 4. S4 — multichannel PCM through `cpal` 0.18.2
Questions: does 5.1 and 7.1 reach the right speakers; what happens to 6 or 8 channels on a stereo device; latency
and callback sizes at `Default` and `Fixed(480)`; device removal and default-device changes; a 10-minute run with
no errors. Method as on Linux: one tone per written channel, a recording of what the device received, Goertzel
filters per channel (ADR-0037).

### Windows (WASAPI)
- `cpal` uses shared mode only and always sets the channel mask to 0 (`KSAUDIO_SPEAKER_DIRECTOUT`); write `f32`
  samples so the format is `WAVEFORMATEXTENSIBLE`. Any channel count opens (automatic conversion). `Fixed(n)` sets
  the buffer duration; callbacks follow the device period, and their size varies.
- **Check (the main question):** what the Windows audio engine does with a channel-mask-0 stream of 6 or 8 channels
  on a 5.1 or 7.1 endpoint and on a stereo one: maps by index, mixes, or drops. If it is wrong, Koma needs the
  channel mask set, through a `cpal` change or its own WASAPI code; record that as a decision.
- Setup: if the PC's onboard audio offers 5.1 or 7.1 under the speaker setup of the Sound control panel, use it
  (no speakers need to be connected) and record with `cpal`'s WASAPI loopback capture of that device. If no
  endpoint offers multichannel, install VB-CABLE (closed-source donationware; approved by the owner on 2026-12-07
  for this fallback only) and check that it offers 6 and 8 channels.
### macOS (CoreAudio)
- `cpal` writes interleaved channels with no channel layout; sample channel *i* goes to device channel *i*, and
  which speaker that is depends on the layout set in Audio MIDI Setup (**Check**). Opening a stream changes the
  device's physical format system-wide to one with enough channels; note it. `Fixed(n)` sets the device-wide
  buffer frame size.
- Setup: the built-in speakers are stereo. Install BlackHole 16ch (GPL-3.0; a local test tool only, never shipped
  or linked; approved by the owner on 2026-12-07) and remove it afterwards if the owner asks. Then set Configure Speakers
  to 5.1 and to 7.1, play, record the device with `cpal`, and restore the settings afterwards.

The IEC 61937 packer is pure code and is not re-run here; its production tests run in CI on every OS.

## 5. Recording the results
- **S1:** add the Windows and macOS parts to ADR-0005's Spike results (it is still Proposed). If the go criterion
  holds on all three OSes, ADR-0005 is accepted (its status names the spike as the approval); if not, record what
  failed and propose the alternative.
- **S4:** a new ADR for Windows and macOS audio output that refines ADR-0014; ADR-0037 is accepted and is not
  rewritten.
- Update the roadmap S1 and S4 rows, progress, the hardware matrix (each machine's GPU, displays and audio), the
  verify register (new [Verify] rows, and V-03 and V-75 when measured) and the design doc where a fact changed.
- One pull request per session, with `cargo xtask ci` run locally on that machine, an independent review and
  green `gate` checks before merging (AGENTS.md §2, §6).
