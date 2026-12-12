# ADR-0040: PCM audio pipeline: own tempo stage, `rubato` and `rtrb`

- **Status:** Accepted
- **Date:** 2026-12-12
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-12 (approach and unchanged pitch at every speed)
- **Related:** refines [ADR-0014](0014-audio-output-and-passthrough.md) and [ADR-0037](0037-linux-audio-output-and-iec61937-packer.md);
  [step 4 design](../superpowers/specs/2026-12-12-koma-player-step4-design.md)

## Context
ADR-0014 names resampling, downmix, boost with a limiter and delay. The UI spec also has playback speed from 0.25× to
2×, which no document covered. Samples must also reach the audio callback without locks.

Crates checked on crates.io and in their sources on 2026-12-12:

| Crate | Licence | Finding |
|---|---|---|
| `cpal` 0.18.2 | Apache-2.0 | chosen by ADR-0037 |
| `rubato` 5.1.1 | MIT or Apache-2.0 | FFT resampler; processing does not allocate |
| `rtrb` 0.4.1 | MIT or Apache-2.0 | single-producer, single-consumer ring without dependencies |
| `wsola` 0.3.0 | MIT | time stretch for any channel count, no `unsafe` |
| `timestretch` 0.17.0 | MIT | time stretch for mono and stereo only |

A throwaway spike ([ADR-0022](0022-spikes-outside-the-gated-workspace.md)) stretched 20 s of synthetic sound at 48 kHz on the development
laptop. "Spur" is the energy more than 12 Hz away from every partial, relative to the total; lower is better. The numbers
span speeds from 0.25× to 2×, without 1×.

| | Chord spur | Voice-like spur | CPU, 2 channels | CPU, 8 channels |
|---|---|---|---|---|
| `wsola` | −27 to −29 dB | −26 to −34 dB | 7 to 8 % of a core | 28 to 34 % |
| `timestretch` | −27 to −36 dB | −32 to −51 dB | 1 to 4 % | not supported |
| WSOLA searching a mono mix (15 ms hop, ±12 ms) | −27 to −29 dB | −26 to −31 dB | 0.4 to 0.5 % | 0.5 to 0.6 % |

All three kept a 440 Hz tone at 440 Hz (bins of 0.7 Hz). The finished stage in `koma-audio`, measured the same way on the same day, has the
spike's spurs, the exact length and no allocation once running. It costs 0.9 % of a core with 2 and with 8 channels, because it
adds up each piece's energy anew, and 12 % for a device at 192 kHz.

## Decision
- **Tempo:** Koma's own WSOLA in `koma-audio`, searching on a mono mix of the channels. At 1× it is bypassed.
- **Resampling:** `rubato`. **Ring to the callback:** `rtrb`, for the samples. Clock markers have two readers, so they sit in a small
  table of atomics instead.
- **Volume, boost and limiter** run in the callback, so a change is heard at once.
- **Delay** shifts the clock and not the samples.

## Consequences
- One short algorithm to maintain instead of a young dependency; it serves every channel count at a small cost.
- On the synthetic voice `timestretch` was cleaner for stereo. Nobody has listened yet: the owner judges speech and music
  with step 4's developer example **[Verify]** (V-87). The tempo stage is one module, so it can be replaced.
- A mono mix cancels channels in opposite phase; the search then finds no best match and the joins are less clean.

## Alternatives considered
- **`wsola`:** same quality, about 30 times the cost of the finished stage at 8 channels.
- **`timestretch`:** would need a second algorithm for multichannel output.
- **FFmpeg's `atempo`:** needs libavfilter, which the build leaves out ([ADR-0038](0038-ffmpeg-build-adds-libswresample.md)).
- **Pitch that follows speed:** simplest, but voices sound wrong; the owner chose unchanged pitch.
