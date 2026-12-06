# ADR-0037: Linux audio output and the IEC 61937 packer (spike S4, Linux part)

- **Status:** Accepted for Linux (2026-12-07); the Windows and macOS parts of spike S4 are not yet run
- **Date:** 2026-12-07
- **Proposed by:** Claude, from spike S4 · **Approval:** Claude, with the owner's delegation of 2026-12-07
  ([owner requirements §11](../requirements/owner-requirements.md#11-owner-decisions-of-2026-12-03), item 6)
- **Related:** refines [ADR-0014](0014-audio-output-and-passthrough.md) (the Linux output path and how the packer is
  tested; ADR-0014 links here), [ADR-0010](0010-licensing-policy.md), [ADR-0022](0022-spikes-outside-the-gated-workspace.md), [ADR-0031](0031-concurrency-and-lifecycle.md), [ADR-0034](0034-packaging-and-installers.md)

## Context
[ADR-0014](0014-audio-output-and-passthrough.md) decodes everything to PCM, outputs it through `cpal` and packs
passthrough audio as IEC 61937 in Rust with spec tests. Spike S4 asks two questions
([roadmap](../roadmap.md#phase-0--spikes)): does multichannel PCM play correctly on every OS, and does an IEC 61937
packer pass spec tests. This ADR records the Linux part.

Facts checked on 2026-12-06 and 2026-12-07:
- `cpal` 0.18.2 (2026-08-16, Apache-2.0) has three Linux hosts: ALSA (always built; needs the ALSA development files
  at build time), PipeWire (feature `pipewire`; links `libpipewire-0.3` through `bindgen`) and PulseAudio (feature
  `pulseaudio`; the pure-Rust protocol client `pulseaudio` 0.3.2, MIT, so no PulseAudio C library). The PipeWire and
  PulseAudio hosts are new in 0.18.0 (2026-06-06); with both features the default host order is PipeWire, then
  PulseAudio, then ALSA (`cpal` CHANGELOG and `src/platform/mod.rs`). Every crate under `cpal` with these features
  has a permissive licence (MIT, Apache-2.0, BSD, ISC, Zlib or Unicode-3.0; `cargo metadata`).
- `cpal` has no channel-layout API: the meaning of each channel in a frame is decided by the host. Its PulseAudio
  host declares fixed positions per channel count (`src/host/pulseaudio/mod.rs`): 2 channels FL FR; 3 FL FR FC;
  4 FL FR RL RR; 5 FL FR FC RL RR; 6 FL FR FC LFE RL RR; 7 FL FR FC LFE RL RR RC; 8 FL FR FC LFE RL RR SL SR. Its
  PipeWire host declares no positions (`src/host/pipewire/stream.rs`). Its ALSA host leaves the order to ALSA, whose
  6-channel order is FL FR RL RR FC LFE.
- IEC 61937 is a paid standard. The owner supplied the public preview of IEC 61937-1:2021 (clauses 1 to 6.1.8:
  burst preamble Pa, Pb, Pc, Pd, burst-info fields, extended data-type, payload bit order and stuffing). The data-type
  table (part 2) and the codec mappings (parts 3, 5 and 9) are not available to the project.

## Decision
1. **PCM output on Linux uses `cpal`'s PulseAudio host.** It was tested through `pipewire-pulse` on a PipeWire
   desktop; plain PulseAudio servers speak the same protocol **[Verify]**. Koma always sets the buffer size:
   `BufferSize::Fixed(480)` frames at 48 kHz **[Call]** (callbacks of 512 to 960 frames and ≈ 15 ms of latency, as
   reported by `cpal`). `BufferSize::Default` is never used on this host: `cpal` reported ≈ 2 s of latency with it.
2. **Fallback without a sound server:** `cpal`'s ALSA host on the `default` device, with Koma's channels in ALSA's
   order (FL FR RL RR FC LFE SL SR) **[Call]**. Only ALSA's `pipewire` and `pulse` plugins were tested, not a
   system without a sound server, where `default` is often a stereo device **[Verify]**. The `pipewire` feature is
   not enabled.
3. **Channel positions:** Koma's mixer writes each frame in the positions the host declares for the device's channel
   count (Context above). For 2, 6 and 8 channels the order matches FFmpeg's stereo, 5.1 and 7.1 layouts (the surround
   pair of FFmpeg's 5.1, side or back, goes to the host's rear pair), and it played correctly on every sink tested. Other counts differ from FFmpeg's layouts
   (FFmpeg's 6.1 has side channels, the host's 7 channels have a rear centre) and were not tested, so Koma remixes
   every source layout into the declared positions and never writes FFmpeg's order unchanged.
4. **Devices:** Koma plays to the default device unless the user picks one. A stream on the default device follows
   the system default; a stream on a chosen device stays there. Koma reads the device's channel count from
   `default_output_config()` and downmixes or upmixes itself ([ADR-0014](0014-audio-output-and-passthrough.md));
   it does not rely on the sound server's downmix.
5. **IEC 61937 packer:** the burst structure comes from the IEC 61937-1 preview (unit-tested against it, as ADR-0014
   asks). The codec mappings — data-types, repetition periods, Pd units, the DTS-HD header and the TrueHD MAT layout
   — were found from each codec's frame headers and FFmpeg's `spdif` muxer output, so the spike shows agreement
   with FFmpeg, not with the standard's parts 2, 3, 5 and 9 **[Verify]**. FFmpeg's code (LGPL) is never copied. The
   production packer (phase 3, `koma-audio` passthrough) is rewritten test-first and compared byte for byte with
   committed fixtures made by FFmpeg's muxer, from short synthetic streams made with FFmpeg's encoders (AC-3,
   E-AC-3, DTS core, TrueHD). The encoders cannot make DTS-HD, E-AC-3 with dependent substreams or TrueHD with
   timing jumps; those cases need redistributable samples (licence still open) or streams built from the codec
   headers. The owner's media and FFmpeg's test-suite files stay local.
6. **Not decided here:** how bitstreams reach an HDMI receiver on each OS (passthrough output, phase 3, experimental
   per ADR-0014). S4 could not test it: there is no receiver.

## Consequences
- Linux builds need the ALSA development files (`libasound2-dev`), because `cpal` always builds its ALSA host;
  the CI image and the Flatpak runtime must provide them when `koma-audio` is added (phase 1 step 4) **[Verify]**.
  Leaving out the `pipewire` feature avoids `bindgen`, `libclang` and `libpipewire-0.3-dev` in builds.
- Packaging ([ADR-0034](0034-packaging-and-installers.md)) changes with `koma-audio`: the `.deb` depends on the
  package with `libasound.so.2` (`libasound2t64` on Ubuntu 26.04.1), and the Flatpak manifest gets
  `--socket=pulseaudio`.
- The PulseAudio host is young (`cpal` 0.18.0). Koma pins `cpal` exactly and repeats S4's channel-order check
  (virtual sinks, below) on every `cpal` update and before each release on the hardware matrix.
- `koma-audio` handles `ErrorKind::DeviceChanged` and `ErrorKind::DeviceNotAvailable` from the error callback; on
  the PulseAudio host a removed device moves the stream to the default device without an error.
- A/V sync takes the output delay from `OutputCallbackInfo` timestamps. On the PulseAudio host `cpal` reported
  1.5 to 2 times the requested buffer, and every run began with a 0 ms value; whether the timestamps match the moment
  sound leaves the device was not measured **[Verify]**.
- The Windows (WASAPI) and macOS (CoreAudio) parts of S4 wait for the owner's machines and check the same channel
  order and buffer behaviour there. Their results go into a new ADR, because an accepted ADR is not rewritten
  ([ADR-0001](0001-record-architecture-decisions.md)).

## Alternatives considered
- **`cpal`'s PipeWire host:** rejected for now. Without channel positions PipeWire links channels by index: on a
  5.1 sink in ALSA order the centre went to a rear speaker, and on a stereo sink centre, LFE and surrounds were
  silently dropped. Revisit when `cpal` sets positions.
- **`cpal`'s ALSA host through the sound server's ALSA plugin as the main path:** works with a reorder table, but
  adds a plugin layer and more latency through the `pulse` plugin (≈ 12.8 ms at 240-frame periods); kept only as
  the fallback.
- **Koma's own PipeWire or PulseAudio client:** rejected; the PulseAudio host already gives explicit positions,
  following of the default device and fixed buffers.

## Spike results
**Linux, 2026-12-06 to 2026-12-07** (the dev laptop: Ubuntu 26.04.1, PipeWire 1.6.2 with WirePlumber 0.5.13 and
`pipewire-pulse`; `cpal` 0.18.2 with the `pipewire` and `pulseaudio` features; Rust 1.95.0). Spike code is
throwaway and not in the repository ([ADR-0022](0022-spikes-outside-the-gated-workspace.md)).

Every physical output of the laptop is stereo, including HDMI to the Odyssey G40B (ALSA reports 2 channels at 32,
44.1 and 48 kHz from the monitor). Multichannel output was therefore measured on virtual PipeWire sinks with 5.1,
5.1 in ALSA order, 7.1 and stereo layouts: each written channel carried its own tone, the sink's monitor was
recorded with the sink's own channel map, and Goertzel filters showed which tone reached which channel. Latency is
what `cpal` reports (playback timestamp minus callback timestamp); PipeWire's quantum is the number of frames it
processes per cycle.

| Check | PulseAudio host | PipeWire host | ALSA host (`pipewire` or `pulse` plugin) |
|---|---|---|---|
| 5.1 and 7.1 sinks, FFmpeg order written | correct | correct | ALSA order: centre and LFE land on the rear pair, rear on centre and LFE; side pair correct |
| 5.1 sink in ALSA order | correct | wrong (linked by index) | not run |
| 6 channels to a stereo sink | downmixed by the server: centre and surrounds −3 dB, LFE −9 dB | only front left and right heard | not run |
| Stereo to a 7.1 sink | front pair only, no upmix | front pair only, no upmix | not run |
| Latency reported by `cpal` | ≈ 1.93 s at `Default` (callbacks up to 96 000 frames); 11 ms at `Fixed(256)`, 15 ms at 480, 29.5 ms at 960 (callbacks from the next power of two up to twice the requested size) | 21.3 ms at `Default` (1 024-frame quantum); 5.3 ms at 256; 480 rounded down to 256 and 960 to 512 | 6.2 ms (`pipewire`), 12.6–12.9 ms (`pulse`), 240-frame periods |
| Sink removed while playing | stream moves to the default device after a 74.5 ms gap, no error | stream stops, `DeviceNotAvailable` | stream moves to the default device, no error (`pipewire` plugin only) |
| Default device changed | default stream follows; a stream on a chosen device stays | follows (`DeviceChanged` reported); chosen device stays | follows; chosen device stays |
| 10 minutes, 8 channels, three hosts at once | no errors; frames matched the clock; longest callback gap 21.5 ms | no errors; gap 21.2 ms; quantum fell to 128 frames while the ALSA client ran | no errors; gap 7.5 ms |

The PipeWire host also reports `DeviceNotAvailable` every time a stream is dropped.

**IEC 61937 packer.** The spike packer was compared with FFmpeg 8.0.1's `spdif` muxer (`libavformat` 62.3.100).
Test streams: synthetic tones encoded with FFmpeg's encoders through GStreamer 1.28.2, the AC-3 and E-AC-3 stereo
tracks of two of the owner's own files (first 4 MB, local only), and FFmpeg test-suite samples (`fate-suite`,
local only). Output is 16-bit words stored little-endian, as S16LE stereo PCM. "Identical" means byte for byte;
where a stream ends or starts mid-frame, FFmpeg sends that partial frame as one more burst and the spike packer
skips it, so those outputs match once that burst is left out.

| Codec | Burst format found | Streams | Result |
|---|---|---|---|
| AC-3 | data-type 0x01, bit-stream mode in Pc bits 8–10; one frame per burst; repetition 1 536 frames; Pd counts bits | synthetic 5.1 at 448 kb/s, 48 kHz; synthetic 2.0 at 44.1 kHz; the owner's 2.0 track (ends mid-frame) | identical |
| E-AC-3 | data-type 0x15; frames gathered until independent substream 0 has six audio blocks (dependent substreams and an AC-3 core included); repetition 6 144 frames; Pd counts bytes | synthetic 5.1 and 2.0; the owner's 2.0 track (ends mid-frame); test-suite 7.1 (AC-3 core plus dependent substream), 5.1 at 1 536 kb/s, 5.1 and 2.0 with spectral extension (the 2.0 file starts mid-frame), 2.0 at 192 kb/s | identical |
| DTS | data-type 0x0B, 0x0C or 0x0D for 512, 1 024 or 2 048 samples; repetition = samples; Pd counts bits; core only (extension substream dropped) | synthetic 5.1 at 1 509 kb/s; test-suite DTS-ES, DTS-HD Master Audio 7.1 core, DTS:X core (two frames) | identical |
| DTS-HD | data-type 0x11, Pc bits 8–12 = log2(repetition / 512); 12-byte header (`01 00 00 00 00 00 00 00 FE FE` and the frame length) before the whole frame; preamble plus payload padded to 16-byte units; repetition = samples × interface rate ÷ core rate | test-suite DTS-HD Master Audio 7.1 at 768 and 192 kHz, DTS:X 7.1.4 at 768 kHz (two frames) | identical |
| TrueHD | data-type 0x16; 61 440-byte bursts, Pd 61 424; MAT start code (20 bytes) after the preamble, middle code (12 bytes) at payload offset 30 708, end code (16 bytes) at payload offset 61 408; access units on a grid of 2 560 bytes per 1/1 200 s from each unit's input timing; after a timing jump the next unit follows at once and the grid restarts | synthetic 2.0 and 5.1; test-suite Atmos 7.1, mono, a stream with timing jumps | identical |

Not exercised: access units that cross the middle code or a frame boundary (no sample had units that large), the
stuffing limit for a timing jump (the spike's choice, half a MAT frame, **[Verify]**), 44.1 kHz and 96 kHz TrueHD,
14-bit DTS, DTS frames too large for a core burst, pause and null bursts (IEC 61937-1 clause 7, not in the preview)
and the MPEG and AAC data-types. Unit tests checked the preview's facts directly: sync words, burst-info bit
positions, the preamble in two IEC 60958 frames, MSB-first payload words and zero stuffing of an odd last byte.
