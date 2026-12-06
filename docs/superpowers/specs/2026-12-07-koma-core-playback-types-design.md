# Phase 1 step 2: `koma-core` playback types — design

- **Status:** Approved by the owner (2026-12-07)
- **Roadmap:** [phase 1 step 2](../../roadmap.md#phase-1--core-player-and-library-local--smb)
- **Related:** [ADR-0012](../../adr/0012-segment-based-playable-model.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0026](../../adr/0026-security-model.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), [design doc §7.2 and §9](2026-12-01-koma-design.md#72-segment-model-keeps-blu-ray-frictionless--adr-0012)

## Intent
Steps 3 to 6 (`koma-ffmpeg`, `koma-player` with `koma-audio`, `koma-render`, `koma-subs`) need a shared vocabulary
that depends on nothing else in Koma: media time, the Playable of ADR-0012, and the byte-stream contract FFmpeg reads
through (design doc §9, ADR-0031). `koma-core` holds it, with no IO and no Koma dependency (ADR-0019).

## Goals, non-goals, anti-goals
- **Goals:** the types and the trait that steps 3 and 4 consume first, fully tested and documented, with the gates
  green; the Playable-time mapping proven by unit and property tests ([strategy](../../testing/strategy.md#3-test-layers)).
- **Non-goals:** library, metadata, settings, directory listing (`MediaSource`), commands and events, and the
  player's state. Each arrives in `koma-core` with the step that first uses it (steps 4, 8, 9 and 10), test-first.
  No `RandomAccess` implementation except an in-memory test fake.
- **Anti-goals:** types or traits without a consumer (AGENTS.md §1.6); IO, threads or an async runtime in `koma-core`.

## Approaches
1. **Grow `koma-core` step by step (chosen).** Step 2 delivers the playback-path vocabulary; every later step adds
   the types it needs, driven by its own tests. Nothing is guessed before a consumer exists, which is what AGENTS.md
   §1.6 and ADR-0019's two-implementations rule ask for.
2. **The whole domain now** (items, sources, metadata, settings, every port, commands and events). Rejected: most
   shapes would be guesses made months before their consumers, and wrong guesses become churn across crates.
3. **No core crate yet;** each adapter defines its own types and they are extracted later. Rejected: it breaks
   ADR-0019 (adapters and `koma-library` meet only through core traits) and turns the extraction into a refactor.

## Design
### Crate
`crates/koma-core`: `#![forbid(unsafe_code)]`, `#![deny(missing_docs)]`, workspace lints. One dependency,
`thiserror` (MIT or Apache-2.0); `proptest` (MIT or Apache-2.0) as a development dependency. A `fakes` feature
exposes the test fake to other crates' tests; the fake is also compiled for `koma-core`'s own tests, so the gates
cover it.

### Media time
- `MediaTime`: signed nanoseconds in an `i64` (about ±292 years). Negative values are allowed for offsets such as
  audio and subtitle delay. `Copy`, ordered, hashable; checked addition and subtraction; conversions from and to
  nanoseconds and milliseconds.
- `TimeBase` (a rational `num/den`, as containers and FFmpeg give it) and `MediaTime::from_ticks` /
  `to_ticks`: computed in `i128`, rounded to the nearest value with halves away from zero, as FFmpeg's `av_rescale_q`
  does (`AV_ROUND_NEAR_INF`, `libavutil/mathematics.h` in FFmpeg 8.0.1, checked 2026-12-07);
  `None` on overflow. `TimeBase::new` accepts only a positive numerator and denominator, so a
  conversion never divides by zero.

### Locations
- `SourceId` (the source's database id) and `VPath { source, path }`: `path` is relative to the source's root,
  separated by `/`, with no empty, `.` or `..` component, no leading `/`, no backslash and no NUL. `VPath::new`
  checks this and returns an error otherwise, which removes traversal by `..` and by `\\` as a Windows separator
  (ADR-0026). Each source still joins the components safely for its own system (for example, a Windows local source
  rejects a component with a drive prefix such as `C:`); that is built with the sources in steps 3 and 10.
  Phase-2 media-server items are served by a source too, so a `VPath` covers them.

### Playable (ADR-0012)
- `Segment { location: VPath, start, end }`: the in and out points in the file's own time, `0 ≤ start < end`.
- `Chapter { start, title }`: `start` in Playable time; `title` optional.
- `Track { id, kind, language, title, default, forced, streams }`: `kind` is video, audio or subtitle; `language`
  is the container's tag as found (normalised in step 6); `streams` holds, per segment, the container's stream
  index, or none when that part lacks the track.
- `Playable::new(segments, chapters, tracks)` checks: at least one segment; every segment valid; chapter starts
  strictly increasing and inside `[0, duration)`; track ids unique; every track has one `streams` entry per
  segment. It stores each segment's offset in Playable time.
- Mapping: `duration()`; `locate(t)` returns the segment index and the file time, with `t` clamped to
  `[0, duration]` (a time on a boundary belongs to the next segment; `duration` maps to the end of the last one),
  found by binary search; `playable_time(segment, file_time)` is the inverse and returns none outside the segment;
  `chapter_at(t)` gives the current chapter.

### Byte streams (design doc §9, ADR-0031)
- `trait RandomAccess: Send { fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError>;
  fn size(&self) -> Option<u64>; }`. Contract, written on the trait: blocking; `Ok(0)` only at the end of the
  stream; returns within a bounded time (5 s, ADR-0031 **[Call]**) or with `Interrupted` soon after its stream's
  interrupt is triggered. `size` replaces the design doc's `len`: Clippy 1.95's `len_without_is_empty` lint (in
  `clippy::all`, denied in the workspace) rejects a trait with `len` and no `is_empty` (checked 2026-12-07).
- `Interrupt`: a cloneable flag (an atomic boolean shared through `Arc`) with `trigger`, `clear` and
  `is_triggered`. A stream gets one when it is opened; FFmpeg's interrupt callback reads the same flag (step 3).
- `SourceError` (`thiserror`, non-exhaustive): not found, permission denied, unavailable (source offline), timed
  out, interrupted, and other IO errors by `std::io::ErrorKind`, with a mapping from `std::io::Error`. Messages
  carry no paths or other user data (ADR-0028).

### Test fake (`fakes` feature)
`MemoryRandomAccess`: serves bytes from memory, can cap the bytes per read (to exercise short reads), can fail at a
given offset with a given `SourceError`, and returns `Interrupted` while its `Interrupt` is triggered. A fake that
stalls until interrupted is added in step 4, where ADR-0031's stop-and-seek tests need it.

### Documentation
A crate `README.md` (purpose, public API, invariants, how to test); the architecture overview, roadmap step 2
status, progress file and glossary (`MediaTime`, `Interrupt`) updated in the same pull request.

## Consequences for later steps
- Step 3 needs a local-file `RandomAccess` for FFmpeg's integration tests. It is built then as the first module of
  `koma-sources`, which gains SMB and the other protocols in step 10. **[Call]**
- Commands, events and the player's state are added to `koma-core` in step 4, with the player.

## Left to the plan
Module layout, exact method names and signatures, property-test strategies, and the order of tasks.
