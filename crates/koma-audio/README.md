# koma-audio

Koma's sound output: it takes decoded samples and prepares them for the device
([ADR-0014](../../docs/adr/0014-audio-output-and-passthrough.md), [ADR-0037](../../docs/adr/0037-linux-audio-output-and-iec61937-packer.md),
[ADR-0040](../../docs/adr/0040-pcm-audio-pipeline.md)). It depends only on `koma-core`. It grows with the
[step 4a plan](../../docs/superpowers/plans/2026-12-12-phase1-step4a-koma-audio.md); so far it holds the processing on the audio
decode thread, the audio callback and the audio clock. The writer that joins them and the device follow.

## Public API
All samples are interleaved `f32`; a frame is one sample per channel, and every buffer holds whole frames. Each stage
appends to a `Vec` the caller keeps, so nothing allocates once the buffers have grown.
- `layout::output_layout(host: HostKind, channels) -> Vec<ChannelPosition>` — which speaker each of the device's channels
  feeds: the `PulseAudio` host's own table, ALSA's order, or only front left and right on other systems. Koma
  leaves `Unknown` channels silent.
- `layout::input_layout(positions)` — the positions to mix a source by: its own, or the usual ones for its channel count
  when one is unknown or repeated.
- `Mixer::new(input, output)` and `mix(input, out)` — every source channel goes to its own speaker, or to the nearest
  ones the device has. A sample that is not a finite number becomes silence.
- `Resampler::new(from, to, channels) -> Result<_, AudioError>`, `push`, `finish`, `reset` — converts the sample rate; rates
  in `resample::RATES` (1 kHz to 3 MHz).
- `Tempo::new(rate, channels)`, `set_speed(Speed)`, `push`, `finish`, `reset`, `position()` — changes the speed at unchanged
  pitch. `Speed::new(thousandths)` takes 250 to 2,000.
- `Renderer::render(out, heard_at)` (audio callback): fades, volume, limiter. `heard_at` is the instant at which `out` leaves the device.
- `ClockReader` (clone one for each thread): `position(at) -> Option<Position { epoch, media }>`, `is_finished(at)`.
- `Controls` (any thread): `set_paused`, `set_gain` (0.0 to 4.0), `set_delay`, `underruns`, `has_failed`.
- `Limiter::new(rate, channels)`, `process`, `delay` — keeps peaks at or below 1.0, looking 5 ms ahead.

## Invariants
- A source whose layout and rate equal the device's, played at normal speed, leaves every stage bit for bit unchanged.
- The mix is not normalised: the centre and the surrounds join the front at −3 dB (ITU-R BS.775), a side or rear pair moves to the other pair
  at full level or, when the source has both, joins it at −3 dB, low frequencies are dropped
  without a subwoofer, and the sum can pass 1.0 until the limiter.
- The size of the pieces pushed never changes the result.
- Samples come from files, so any float may arrive: what is not finite becomes silence, and the rest is cut at ±64 (36 dB above full scale).
  Without this `rubato` 5.1.1 panics at about 1e37 (2026-12-12).
- A rate that only converts in blocks longer than a quarter of a second or 65,536 frames (44,101 Hz) is rounded to 10 Hz, above
  327,680 Hz to 100 Hz. The length then changes by the same share: at most 0.5 % at 1 kHz, and 0.02 % from 22 kHz. The limit assumes a
  device rate that is a multiple of 100 Hz. A block gives at least 256 device
  frames; with fewer the filter cuts the treble of DSD rates.
- The resampler adds no delay: its output starts with the source's first frame and has the source's length, rounded to the nearest frame.
- `rubato` 5.1.1's `output_delay` is half a source frame too long when its block size is odd (44.1 to 48 kHz with 1,029 frames; measured
  2026-12-12). `chunk_frames` therefore picks an even block.
- `Tempo` joins blocks of 15 ms where the waveforms match, within ±12 ms of the place the speed asks for. `position` gives that place, so it
  moves steadily. Going back to normal speed continues the waveform and moves the position by at most one block and the search range.
- The callback never waits, locks or allocates. A panic in it becomes silence for good, and `Controls::has_failed` reports it.
- Every start, stop, flush and change of volume fades over 5 ms.
- Shared numbers that belong together go through `Published`, atomics behind a version. Only one thread may store into each.
- The clock counts device frames, which never go back. It only steps back where a marker says so, and after a flush it shows the new
  place at once, while the device still gives out the last of the old sound.
- Error messages carry no user data (ADR-0028). No `unsafe`, no panics in non-test code.

## How to test
`cargo test -p koma-audio`. No sound device is needed. The tempo tests run at 8 kHz to stay short,
because the mutation gate repeats them for every mutant ([testing strategy](../../docs/testing/strategy.md)).
