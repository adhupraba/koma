# Phase 1 step 4: `koma-audio` and `koma-player` — design

- **Status:** Approach and outline approved by the owner (2026-12-12: engine core with thin threads, normal pitch at
  every speed); details marked **[Call]** are Claude's
- **Roadmap:** [phase 1 step 4](../../roadmap.md#phase-1--core-player-and-library-local--smb)
- **Related:** [ADR-0005](../../adr/0005-zero-copy-hw-decode-into-wgpu.md), [ADR-0012](../../adr/0012-segment-based-playable-model.md),
  [ADR-0014](../../adr/0014-audio-output-and-passthrough.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md),
  [ADR-0037](../../adr/0037-linux-audio-output-and-iec61937-packer.md), [ADR-0040](../../adr/0040-pcm-audio-pipeline.md),
  [design doc §7](2026-12-01-koma-design.md#7-playback-engine)

## Intent
After step 4 Koma plays a local file without a window: its sound comes out of the speakers, and for any display time
the player names the video frame to show. Play, pause, seek, scrub, speed, volume, delay, track change and stop
work and stay responsive on a source that stalls. Step 5 (`koma-render`) only has to draw the named frame.

## Goals, non-goals, anti-goals
- **Goals:** `koma-audio` (PCM pipeline and output) and `koma-player` (engine core, threads, clock, frame scheduler),
  both under the normal gates; stop and seek complete within 100 ms on a source that blocks (ADR-0031 **[Call]**);
  a developer example that plays a file and prints measured timing.
- **Non-goals:** drawing, hardware decode and `GpuFrame` (step 5); subtitles (step 6); thumbnails; saving the resume
  position (steps 8 and 11; the player only reports its position); choosing a device in the interface; passthrough (phase 3); night mode
  (the UI spec lists it in the audio settings without a definition; recorded in
  [progress.md](../../progress.md)); multichannel output on Windows and macOS until their S4 parts run.
- **Anti-goals:** media data passing through the engine core; the audio callback or the frame scheduler waiting for
  another thread; a lock or an allocation in Koma's audio callback; allocation per packet, frame or audio buffer once
  playback is running; tests that depend on sleeps or on a sound device.

## Approaches
1. **One pure engine core with thin threads (chosen by the owner, 2026-12-12).** All decisions are made in
   `Engine::handle(event) -> actions`, a state machine without threads, clocks or IO. The threads demux, decode and
   output, and report events. Costs one thread hop per control event.
2. **Each thread owns its state and messages the others.** Saves that hop, but the order of a seek, a pause and a
   track change depends on thread timing, which is hard to test and to reproduce.
3. **Tokio tasks.** FFmpeg's reads block, so threads are needed anyway (ADR-0031 rejected async demuxing).

The heavy work and the data paths are the same in 1 and 2, so the choice does not decide playback performance. The
developer example measures seek time and late frames.

## `koma-audio`
It depends on `koma-core`, `cpal`, `rubato` and `rtrb` ([ADR-0040](../../adr/0040-pcm-audio-pipeline.md)), and contains no
`unsafe` until passthrough.

```
audio decode thread                                          │ output callback (real time)
f32 interleaved ─► mix ─► resample ─► tempo ─► sample ring ──┼─► gain ramp ─► limiter ─► device
                                    └────────► markers ──────┼─► clock readers (frame scheduler, engine)
```

### Processing on the decode thread
- **Mix.** A matrix from the source's `ChannelPosition`s to the output's. A position the output has is copied. Centre
  goes to front left and right at −3 dB. A side or rear pair the output lacks moves to the output's other pair: at full level when the
  source has nothing there, else added at −3 dB. Without either pair it goes to the front at −3 dB, following
  ITU-R BS.775's stereo downmix; LFE is dropped when the output has none. Mono plays on both front speakers at
  −3 dB. The matrix is not normalised: the limiter catches peaks, and dialogue keeps its level **[Call]**. Unknown positions are
  read by channel count (1, 2, 6 and 8 as mono, stereo, 5.1 and 7.1; any other count uses its first two channels). Samples
  that are not finite become silence, and samples beyond ±64 are cut, because a file can hold any float.
- **Resample** from the stream's rate to the device's with `rubato`'s FFT resampler; skipped when they are equal. Its
  start-up delay is removed, so time stays exact. Rates from 1 kHz to 3 MHz are accepted; a rate that only converts in blocks longer than
  a quarter of a second or 65,536 frames is rounded to 10 or 100 Hz **[Call]**, so a file's rate cannot cost much memory or time.
- **Tempo** from 0.25× to 2× at unchanged pitch: Koma's own WSOLA (waveform-similarity overlap-add) with a 15 ms hop
  and a ±12 ms search on a mono mix. At 1× samples pass through untouched.

### Ring and callback
- The ring holds 200 ms **[Call]** of device frames. The callback takes what is there and outputs silence for the rest, counting
  an underrun only while playing and before the end of the stream.
- **Volume and boost** (off, +50 % to +300 %) are applied in the callback, so they act at once. Gain changes, pause, resume and flush ramp over
  5 ms, so they never click. A limiter with 5 ms of look-ahead and 100 ms of release keeps peaks at or below 1.0 **[Call]**.
- **Pause** stops taking samples after the ramp; the engine suspends the device stream after 5 s of pause **[Call]**.
- **Flush** (seek, track change): the writer publishes the count of frames written so far; the callback fades out and
  discards up to that count, **also while paused**. The callback never waits for the writer. A seek resumes a suspended stream first, which then
  plays silence and discards; the 5 s start again.
- The callback signals nobody. A writer without room waits on its command channel for at most 10 ms at a time, so a command still reaches it
  at once.
- **Panic backstop** (ADR-0031): the callback runs inside `catch_unwind`. After a panic it outputs silence and sets a flag, and the engine
  treats the output as failed.

### Clock
- After taking or discarding frames, the callback publishes together: the first frame of the current **run**, the frames
  taken so far, the instant at which the last of them has been heard (from `cpal`'s playback minus callback timestamp and
  the limiter's delay), and whether the run goes on. A run starts after a pause, an underrun and a flush. A callback that takes
  nothing publishes only the end of the run, once.
- The position at any instant is the frames taken minus the time left until that instant, and never before the run's first frame. While the
  run goes on it may pass the frames taken, up to the frames written, because the scheduler asks for a display time that can lie beyond the output's delay.
  After the run's end it stops at the frames taken. Within an epoch a reader never lets it step back, except where a marker below moves the clock. So it stands still in a pause or an underrun.
- The numbers are atomics behind a sequence counter. Only a reader ever retries, a few times at most; then it uses the numbers it read before.
- Timestamps jitter, so a reader smooths the instant within a run: changes below 20 ms slowly, larger ones and a new run at once.
- Markers map device frames to Playable time: `Marker { epoch, frame, media, speed }` after each flush, speed change and correction
  below. Of two markers at the same frame the later one
  counts, and a flush writes its marker before it publishes its frame count. They sit in a table of 256 slots **[Call]** with a sequence counter each. The writer replaces an old marker once a later one is being
  heard. While none is, a new marker takes the place of the newest one, so a paused or empty output never stops a speed change or a seek. That takes more
  than about 200 speed changes a second, or as many during one pause, and until the new marker is reached the clock can then be off by a few hundred
  milliseconds. The last flush also has a slot of its own, so its epoch is never lost; with a full
  table a position can carry an older epoch for a callback or two, until the callback has handled the flush, and readers ignore it. A device delay of more than a second, far above
  what Koma asks for, would break these rules **[Call]**. Any number of readers can look, and a reader that stops looking blocks nobody.
- Two readers: the frame scheduler, and the engine, which reports the position four times a second **[Call]**, also while the window is minimised.
- A position carries its marker's **epoch**, so a position from before a seek is never mistaken for one after it.
- **Audio delay** shifts the clock, not the samples, so it acts at once and needs no refill. It is one value for all readers, added after the
  limits above.
- Without an audio track, or after the output failed, the same interface runs on the system clock. After a failure the engine also switches the
  audio track off: its packets are dropped and nothing waits for the ring. A device that comes back counts as a track change.
- **Finished** means that the position has reached the last frame written, so the limiter's and the device's delay have played out.

### Sound that does not cover the picture
The audio decode thread compares each block's timestamp with the time it has written up to (every limit is a **[Call]**):
- **up to 5 ms apart:** nothing happens, because containers round timestamps;
- **up to 20 ms:** the sound plays on, and a marker moves the clock, so the picture follows the sound. This absorbs drift without a break;
- **up to 2 s later:** it writes silence up to the timestamp;
- **up to 2 s earlier:** it drops what overlaps, also when that spans several blocks, but never more than 2 s in all: timestamps that then
  still lie behind are wrong, and the sound plays on;
- **further apart, and for a late first block after an open or a flush:** it holds the sound back until the timestamps of the next 200 ms agree,
  so one wrong timestamp does nothing. Decoding runs ahead of playback, so the wait is not heard. When they agree, a later time becomes silence of any length,
  which also covers a track that starts after the picture. An earlier time is a fault of the audio track alone: the clock runs on, and
  the writer shifts this track's later timestamps by the jump. When they do not agree, the sound plays on.
  Agreeing means advancing by the sound held, so timestamps that stand still prove nothing;
- **right again:** when a track's own timestamps fit within 2 s and the shifted ones do not, the shift ends;
- **at the end of the sound, or when the source's format changes:** nothing can prove a jump any more. At the end it still counts if the
  sound would start by the segment's end; otherwise the sound plays on. When the format changes, held sound plays on too, but at the start of a track it
  is dropped, because it may belong seconds later.

A drift marker is skipped while half of the marker table is in use, so restless timestamps leave room for changes of speed.

Silence and cuts begin and end with a 5 ms ramp.

When the audio track ends before the segment, it writes silence up to the segment's end. A jump that all streams share is closed
where the demux thread maps timestamps to Playable time, and never becomes silence.

### Output
- Trait `Backend` (the `cpal` adapter and a test fake) gives the default device's rate and channel count and opens a stream that
  calls a renderer. The adapter is one file without decisions, listed in the coverage exclusions.
- **Linux:** ADR-0037: PulseAudio host, 480 frames at 48 kHz (10 ms at other rates), channel positions from the
  host's table; else the ALSA host with ALSA's order.
- **Windows and macOS:** `cpal`'s default host and the device's own rate and channel count; Koma writes front left and right to the first two
  channels and silence to the others.
- `DeviceChanged` needs no action. A lost device is reopened on the default device at the same position; if none
  opens, playback goes on with the system clock and the engine reports it.

## `koma-player`
It depends on `koma-core`, `koma-ffmpeg` and `koma-audio`. `#![forbid(unsafe_code)]`.

### Threads

| Thread | Work |
|---|---|
| engine | receives commands and events, runs the core, performs its actions |
| demux | opens the segments, reads packets into the bounded queues, seeks |
| video decode | packets to `VideoFrame`s; drops frames before an accurate seek's target |
| audio decode | packets to samples; drops samples before an accurate seek's target; the processing above; writes the ring |
| audio callback | `cpal`'s thread |
| caller (UI) | sends commands; asks the frame scheduler for a frame |

Packets and frames come from fixed pools and travel through bounded queues directly between the threads that use
them. The packet queues are bounded by bytes and duration (16 MiB or 10 s per stream **[Call]**); the frame queue holds 6 frames
**[Call]**, in the 3 to 8 of the design doc.

A full queue stops the demux thread only while no other stream is starved. Otherwise the full one may grow to 128 MiB **[Call]**. If the
starved stream has still not delivered, playback goes on without it: silence for audio, the last picture for video.

### Engine core
- States: Idle, Opening, Buffering, Playing, Paused, Seeking, Ended, Error (design doc §7.1).
- Every open, seek and track change raises an **epoch**. Packets, frames and events carry it, and anything from an
  older epoch is dropped where it arrives. A newer seek replaces one in progress.
- **Seek:** scrubbing seeks to the keyframe and shows it; release seeks accurately: decode from the keyframe and
  drop the video and audio that lie before the target. Scrubbing is silent. A track change is an accurate seek to the current
  position. After an MPEG-TS seek, video is dropped until a keyframe. After a failed seek the
  core seeks again before it reads.
- **Stall and stop:** the engine sends the command first and triggers the stream's `Interrupt` second. The demux thread clears it, then looks
  for the newest command, so a trigger is never lost. This needs the stronger `Interrupt::clear` listed below. A thread that does not answer within
  100 ms (a call hung inside the operating system) is abandoned with everything it owns, and a new one is started. Shutdown does not join an
  abandoned thread; it ends with the process.
- **Buffering:** playback starts with 2 video frames and 100 ms of audio **[Call]**; a stream that has ended, or that playback goes on
  without, counts as ready. A cover picture is not a video stream. An empty queue before the end of the file returns to Buffering.
- **Segments:** at the end of one segment the demux thread opens the next; timestamps map to Playable time, so the
  clock and the queues do not stop.
- **Panics** on a playback thread are caught at its entry and become an Error event (ADR-0031).

### Frame scheduler
Pure: given the queued frames' times, the clock and the time at which the next picture is displayed, it returns "show this one" or "keep the current
one", and the number of frames to drop. It takes the last frame whose time is at or before the display time. The
first frame of a new epoch is shown as soon as it is there, also while paused, and stays until the clock reports that epoch; no frame
is dropped before then. It runs on the presenting thread and touches only lock-free queues.

### Public interface (names final in the plan)
`Player::new(opener, backend)`, `command(Command)` (open, play, pause, seek, scrub, speed, volume, boost, delay, select
track, stop), `events()` (state, position, tracks, errors) and `frame_at(display_time)`. `opener` turns a `VPath` and an
`Interrupt` into a `RandomAccess`. `Command`, `PlayerState` and `PlayerEvent` live in `koma-core`, as step 2 planned.

## Fixes in earlier crates
- `VideoFrame::plane` for an HEVC picture with a left crop: length = stride × (rows − 1) + the visible bytes of a row.
- A source that panics during a read must surface as an error, not as the end of the file.

## Changes made with plan 4b
Writing the [plan](../plans/2026-12-12-phase1-step4b-koma-player.md) settled these points (2026-12-12). Where they differ from the text above, they count.
- **Command and interrupt together:** a worker's mailbox is a mutex. The sender adds the command and triggers the `Interrupt` under the lock, and the thread takes the commands and clears it under the same
  lock. Sending first and triggering second could interrupt the new work instead of the old. `Interrupt::clear` can then stay a plain store.
- **New queues for each epoch:** every open, seek and track change gives the decoders new packet queues, so a packet needs no epoch. Pictures and clock positions still carry it.
- **Picture queue:** a short mutex instead of a lock-free ring. The presenting thread only uses `try_lock` and otherwise keeps the current picture, so it still never waits. In return the video thread can
  drop pictures that are over when nobody asks for any, because the window is minimised. With a ring the video queue would fill, the demux thread would stop, and the sound with it.
- **A third clock reader,** the video thread, for the same reason.
- **Scrubbing:** a new place waits until the last one has shown its picture, and only the newest waits. Otherwise fast dragging would never show one.
- **Going on without sound:** when the demux thread has read 128 MiB without finding sound, it sends silence up to the time it has read. The sound stays the clock, and sound that comes later is at its place.
- **The real end counts:** the last segment plays until the file's data end, also when the file claims a shorter or longer duration. A part that ends more than 2 s early goes on with the next part.
- **Damaged files** (review of pull request 4b-3, 2026-12-13): a track counts as broken only after 50 failures without a frame that span at least 30 s of the file **[Call]**, because nothing brings it
  back before the next seek. Where FFmpeg cannot seek, the file is read up to the place. When the demux thread finds no picture for long it says so with a level of its own, `Absent`, and the sound goes on
  although the pictures have run out.
- **A sound device that does not answer within 2 s** counts as failed. After a failure, each play, seek and track change tries again.

## Testing
- Core, scheduler, mix, tempo, limiter, ring, clock and markers: unit and property tests on plain values; time is a parameter.
- Audio quality: pitch within 0.1 % and length within one hop at every speed; unity paths bit-exact.
- Threads: fake sources (one that blocks until interrupted, one that never returns), the fake backend and the clips of step 3.
- By hand on the owner's machine: the developer example (sound, speeds, A/V timing), V-80 to V-82.

## Delivery
Two pull requests, each with its own plan: 4a `koma-audio`
([plan](../plans/2026-12-12-phase1-step4a-koma-audio.md)), then 4b `koma-player`
([plan](../plans/2026-12-12-phase1-step4b-koma-player.md)). They are split further only if the macOS mutation
budget needs it.

## Left to the builder
Module layout, exact signatures, the event and action lists of the core, and test clip choices.
