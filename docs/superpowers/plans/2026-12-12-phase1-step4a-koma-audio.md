# Phase 1 step 4a — `koma-audio` — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `koma-audio` turns decoded `f32` samples into sound on the default device: mix, resample, change speed at
unchanged pitch, volume, boost, limiter, pause and flush without clicks, and a clock that says which media time is heard.

**Architecture:** Pure processing on the audio decode thread (`Writer`), a lock-free ring, and a pure `Renderer` that the
device's callback runs. The `cpal` adapter is one file without decisions.

**Tech Stack:** Rust 1.95.0; `cpal` =0.18.2 (feature `pulseaudio` on Linux); `rubato` 5.1.1; `rtrb` 0.4.1; `thiserror` 2;
`proptest` (dev). Versions checked on crates.io on 2026-12-12.

**Spec:** [step 4 design](../specs/2026-12-12-koma-player-step4-design.md), section "koma-audio"; ADR-0014, 0031, 0037, 0040.

## Global Constraints
- The callback path (`Renderer::render` and what it calls) does not allocate, lock, log or panic.
- Samples are interleaved `f32`; a "frame" is one sample per channel. Buffers passed between stages hold whole frames.
- Nothing allocates per buffer once the buffers have grown to their working size.
- Number conversions that Clippy's pedantic lints refuse live in `num.rs`, with a reason on each `#[allow]`.
- 100 % lines and regions, no missed and no timed-out mutants; tests use no sound device and no sleeps.
- Commits per AGENTS.md §6. Four pull requests, because of the macOS mutation budget (about 150 to 200 mutants each):
  4a-1 is Tasks 1 to 4, 4a-2 is Tasks 5 and 6, 4a-3 is Task 7, 4a-4 is Tasks 8 and 9. Each ends with `cargo xtask ci --base origin/main`, a whole-branch
  review and its record on the pull request.

**Task procedure:** write the tests named in the task, see them fail, implement, run `cargo xtask ci`, tick the boxes, commit.

## Pull request 4a-1: processing

### Task 1: the crate and channel layouts
**Files:** Create `crates/koma-audio/{Cargo.toml,README.md,src/lib.rs,src/layout.rs}`. Modify the workspace manifest.

**Produces:** `HostKind::{PulseAudio, Alsa, Other}`; `output_layout(host, channels: usize) -> Vec<ChannelPosition>` (one entry per
device channel); `input_layout(positions: &[ChannelPosition]) -> Vec<ChannelPosition>`.

- [x] **Tests:** PulseAudio's table for 1 to 8 channels (ADR-0037); ALSA's order for 2, 4, 6 and 8; `Other` and counts above 8
  give front left, front right, then `Unknown`; 1 channel is front centre. Known input positions are kept; a layout with
  an `Unknown` or repeated position is replaced by channel count (1, 2, 6, 8), other counts give front left, front right, then `Unknown`.
- [x] **Implement. Commit** `feat(audio): add channel layouts`.

### Task 2: the mixer
**Files:** Create `src/mix.rs`.

**Produces:** `Mixer::new(input: &[ChannelPosition], output: &[ChannelPosition])`; `mix(&self, input: &[f32], out: &mut Vec<f32>)`
appends whole frames.

- [x] **Tests:** equal layouts are bit-exact; 5.1 to stereo (centre, side and back at −3 dB, LFE dropped); side pair to back pair and back;
  7.1 to 5.1 adds the side pair to the rear pair at −3 dB; mono to stereo at −3 dB per speaker; stereo to 7.1 leaves the other channels silent;
  stereo to mono; NaN and infinite samples become 0; `Unknown` inputs are silent and `Unknown` outputs stay silent.
- [x] **Implement. Commit** `feat(audio): mix any layout to the device's`.

### Task 3: the resampler
**Files:** Create `src/resample.rs`, `src/error.rs`.

**Produces:** `Resampler::new(from: u32, to: u32, channels: usize) -> Result<Resampler, AudioError>`; `push(&mut self, input: &[f32], out: &mut
Vec<f32>)`, `finish(&mut self, out)`, `reset(&mut self)`; `AudioError` (`thiserror`, non-exhaustive).

- [x] **Tests:** equal rates are bit-exact; a 1 kHz sine at 44.1 kHz gives the 48 kHz sine within −60 dB, in phase (the start-up
  delay is gone); input in pieces of any size gives the same output as one push; `finish` gives round(n × to / from) frames; `reset` behaves as new;
  rate 0 is an error.
- [x] **Implement. Commit** `feat(audio): resample to the device's rate`.

### Task 4: speed at unchanged pitch
**Files:** Create `src/tempo.rs`, `src/num.rs`.

**Produces:** `Speed` (thousandths; `Speed::new(u16) -> Option<Speed>` for 250 to 2000, `Speed::NORMAL`, `thousandths()`); `Tempo::new(rate: u32, channels:
usize)`; `set_speed`, `push`, `finish`, `reset` as above; `position() -> u64`, the input frame that the next output frame continues.

- [x] **Tests:** normal speed is bit-exact and without delay; a 440 Hz sine keeps its pitch within 0.1 % at 250, 500, 750, 1250, 1500 and 2000; the length is
  right within one hop; pieces of any size give the same output; normal to fast and back is seamless (no step larger than the sine's
  own); channels stay in step; `position` follows the input; silence stays silent; the search picks the best match on a known signal.
- [x] **Implement. Commit** `feat(audio): change speed at unchanged pitch`.
- [x] README, progress, glossary, architecture; gate; review; pull request 4a-1.

## Pull request 4a-2: output

### Task 5: the limiter
**Files:** Create `src/limiter.rs`.

**Produces:** `Limiter::new(rate: u32, channels: usize)`; `process(&mut self, samples: &mut [f32])` in place, delayed by `delay() -> usize` frames.
Look-ahead 5 ms, release 100 ms. Gains are integers (`1.0` = 2^24), so running sums never drift.

- [x] **Tests:** quiet sound passes bit-exact after the delay; no output above 1.0 (property test, gains up to 4); the gain is down before
  the peak; it returns to exactly 1.0; all channels share one gain; samples that are not finite or very large give finite output. **Commit** `feat(audio): add a look-ahead limiter`.

### Task 6: the renderer
**Files:** Create `src/render.rs`, `src/shared.rs`.

**Produces:** `Controls` (clone: `set_paused`, `set_gain(f32)`, `underruns()`, `has_failed()`, `set_delay(MediaTime)`); `Renderer::render(&mut self, out: &mut [f32],
heard_at: i64)`, where `heard_at` is the instant, in nanoseconds of the player's clock, at which `out` starts to sound.

- [x] **Tests:** samples come out in order; pause fades in 5 ms, takes nothing afterwards and resumes at the next sample; flush discards exactly the
  frames written before it, also while paused; a panic gives silence and sets `has_failed()`; an empty ring gives silence, one underrun and a faded edge; none after the end; gain changes ramp; rendering does not allocate
  (counting allocator in an integration test). **Commit** `feat(audio): render the ring to the device`.

### Task 7: the clock
**Files:** Create `src/clock.rs`.

**Produces:** `Marker { epoch: u32, frame: u64, media: MediaTime, speed: Speed }`; `ClockReader` (one for each reader): `position(&mut self, at: i64) ->
Option<Position>` with `Position { epoch, media }`; `is_finished(at)`. The run, the marker table and their rules are in the design.

- [x] **Tests:** the position follows frames, speed and markers; it stands still while paused and stops at the last frame written; it follows a display time
  beyond the output delay; of two markers at one frame the later counts; small changes of
  `heard_at` are smoothed, changes above 20 ms taken at once; delay shifts it; no position before the first marker; pausing and resuming never moves it
  back; a paused flush reports the new epoch; a reader racing a writer never sees a torn value. **Commit** `feat(audio): tell which media time is heard`.

### Task 8: the writer
**Files:** Create `src/writer.rs`.

**Produces:** `Writer`: `set_source(rate, channels, positions)` (`koma-ffmpeg` names at most 64 positions: the rest count as `Unknown`), `set_speed`, `write(samples, media: Option<MediaTime>)`, `drain() -> bool` (true when nothing waits), `flush(epoch, media)`,
`finish(until: Option<MediaTime>)`; `pipe(format: &DeviceFormat) -> (Writer, Renderer, ClockReader, Controls)`.

- [x] **Tests:** end to end without a device: the heard sample's media time matches the clock within one frame at 1× and within 30 ms at other speeds, also after a
  flush, a gap in the timestamps and a speed change; each rule of the design for timestamps that
  disagree, including one wrong timestamp (also on the first block), a lasting jump back
  that leaves the clock alone, a long gap that lets no sound through early, timestamps that stand still or are right again after a wrong spell, a jump at the very end, and a full marker table that stops nothing; a late start and an
  early end are silent; 65 channels keep their frames whole. **Commit** `feat(audio): write decoded samples to the ring`.

### Task 9: the device
**Files:** Create `src/device.rs`, `src/cpal_output.rs` (coverage exclusion), `examples/tone.rs`. Modify `ci.yml`, `scheduled.yml`, CONTRIBUTING.

**Produces:** `CpalOutput`, `OutputStream`, `OutputError`; `device::plan(DeviceInfo) -> StreamPlan`. The `Backend` trait comes with its test fake in step 4b, where
the engine needs it.

- [x] **Tests:** the plan per host, rate and channel count; the error mapping.
- [x] ALSA development files in CI (ADR-0037, V-76). The `.deb` dependency and the Flatpak's `--socket=pulseaudio` wait until `koma-app` links
  `koma-audio`; before that the installed program has no use for them.
- [x] By hand: the tone example on virtual sinks (mono, 2.0, 5.1, 7.1) as in S4. **Commit** `feat(audio): play through cpal`.
- [x] By hand: the tone example on real speakers (2026-12-12, laptop speakers: no underruns, the clock at most 1.7 ms off).
- [x] README, progress, verify register; gate; review; pull request 4a-4.
