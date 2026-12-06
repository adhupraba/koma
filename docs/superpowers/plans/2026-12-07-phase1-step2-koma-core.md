# Phase 1 step 2 — `koma-core` playback types — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new `koma-core` crate with the playback-path vocabulary that steps 3 and 4 consume: `MediaTime` and
`TimeBase`, `SourceId` and `VPath`, the `Playable` model with its time mapping, the `RandomAccess` trait with
`Interrupt` and `SourceError`, and an in-memory test fake.

**Architecture:** One library crate with no IO and no Koma dependency (ADR-0019), one module per concept
(`time`, `location`, `playable`, `source`, `fakes`), main types re-exported at the crate root. All logic is pure
and covered by unit tests in each module plus property tests in `tests/properties.rs`.

**Tech Stack:** Rust 1.95.0 (edition 2024); `thiserror` 2.0.21; `proptest` 1.12.0 (development only). Versions
checked with `cargo` on 2026-12-07.

**Spec:** [koma-core playback types](../specs/2026-12-07-koma-core-playback-types-design.md); ADR-0012, ADR-0019,
ADR-0026, ADR-0028, ADR-0031; design doc §7.2 and §9; AGENTS.md §3.

## Global Constraints
- `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]` in `crates/koma-core/src/lib.rs`; `[lints] workspace = true`.
- No `unwrap`, `expect`, `panic!` or indexing that can panic in non-test code (workspace Clippy lints are denied).
- Dependencies: `thiserror` only; `proptest` as a dev-dependency. No IO, threads, async or other Koma crates.
- Error messages carry no paths, file names or other user data (ADR-0028).
- `cargo xtask ci` must pass: 100 % lines and regions, zero missed mutants on the diff (within 10 minutes).
- The `fakes` module is compiled for `koma-core`'s own tests and behind the `fakes` feature for other crates:
  `#[cfg(any(test, feature = "fakes"))] pub mod fakes;`.
- Every public item is documented in complete English; the crate `README.md` lists the public API.

## Review Focus
1. **Exact halves in time conversion:** a tick worth exactly 0.5 ns, or a time exactly half a tick, must round
   away from zero for both signs (as FFmpeg's `av_rescale_q`), not toward zero or to even. Task 1 pins it.
2. **Times on segment boundaries and outside the title:** a time equal to a segment's Playable start belongs to
   that segment; negative times and times past the end clamp. Task 3 pins boundary, `0`, `duration`, `-1 ns` and
   `duration + 1 ns`.
3. **Paths that escape a source:** `..`, `.`, `a//b`, a trailing `/`, a leading `/`, `a\..\b` and NUL must be
   rejected; ordinary names with spaces, colons and dots (`Title: Part 2 (2026).mkv`, `..hidden`) must be accepted.
   Task 2 pins both lists.
4. **Overflow:** huge tick counts, a sum of segment lengths past `i64::MAX` and `from_millis(i64::MAX)` must give
   `None` or an error, never a panic or a wrapped value. Tasks 1 and 3 pin them.
5. **Interrupt racing a read:** a triggered `Interrupt` must make the next read fail with `Interrupted`, and
   clearing it must let reads resume; clones share one flag across threads. Task 4 pins it.

---

### Task 1: Crate, `MediaTime` and `TimeBase`

**Files:**
- Modify: `Cargo.toml` (workspace `members`), `Cargo.lock`
- Create: `crates/koma-core/Cargo.toml`, `crates/koma-core/README.md`, `crates/koma-core/src/lib.rs`,
  `crates/koma-core/src/time.rs`, `crates/koma-core/tests/properties.rs`

**Interfaces:**
- Produces (`koma_core::time`, re-exported at the root):
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct MediaTime(i64)`
    (private field, nanoseconds); `pub const ZERO: MediaTime`; `pub const fn from_nanos(i64) -> MediaTime`;
    `pub const fn as_nanos(self) -> i64`; `pub const fn from_millis(i64) -> Option<MediaTime>` (`None` on
    overflow); `pub const fn as_millis(self) -> i64` (truncates toward zero);
    `pub const fn checked_add(self, MediaTime) -> Option<MediaTime>`; `pub const fn checked_sub(self, MediaTime) -> Option<MediaTime>`;
    `pub fn from_ticks(ticks: i64, base: TimeBase) -> Option<MediaTime>`; `pub fn to_ticks(self, base: TimeBase) -> Option<i64>`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct TimeBase { num: i32, den: i32 }` (private);
    `pub const fn new(num: i32, den: i32) -> Option<TimeBase>` (`Some` only when both are > 0);
    `pub const fn num(self) -> i32`; `pub const fn den(self) -> i32`.

- [x] **Step 1: Create the crate.** `crates/koma-core/Cargo.toml`: `name = "koma-core"`, `description = "Koma's
  domain types and traits (no IO)"`, workspace `version`, `edition`, `rust-version`, `license`, `repository`,
  `publish`; `[lints] workspace = true`; `[features] fakes = []`; `thiserror = "2.0.21"`;
  `[dev-dependencies] proptest = "1.12.0"`. Add `"crates/koma-core"` to the workspace `members`. `lib.rs` holds the
  crate doc comment ("Koma's domain types and traits; no IO"), the two crate attributes, `pub mod time;` and
  `pub use time::{MediaTime, TimeBase};`. `README.md` with the four AGENTS.md §8 headings (purpose, public API,
  invariants, how to test: `cargo test -p koma-core`), filled for this task.

- [x] **Step 2: Write the failing tests** in `time.rs`'s `#[cfg(test)] mod tests`:

```rust
fn base(num: i32, den: i32) -> TimeBase { TimeBase::new(num, den).unwrap() }

#[test]
fn time_base_needs_positive_parts() {
    assert_eq!(TimeBase::new(0, 1), None);
    assert_eq!(TimeBase::new(1, 0), None);
    assert_eq!(TimeBase::new(-1, 1), None);
    assert_eq!(TimeBase::new(1, -1), None);
    let b = base(1001, 24000);
    assert_eq!((b.num(), b.den()), (1001, 24000));
}

#[test]
fn ticks_convert_to_nanoseconds() {
    assert_eq!(MediaTime::from_ticks(90_000, base(1, 90_000)), Some(MediaTime::from_nanos(1_000_000_000)));
    assert_eq!(MediaTime::from_ticks(1, base(1001, 24000)), Some(MediaTime::from_nanos(41_708_333)));
    assert_eq!(MediaTime::from_ticks(2, base(1, 3)), Some(MediaTime::from_nanos(666_666_667)));
    assert_eq!(MediaTime::from_ticks(-2, base(1, 3)), Some(MediaTime::from_nanos(-666_666_667)));
}

#[test]
fn ticks_round_half_away_from_zero() {
    let half_ns = base(1, 2_000_000_000);
    assert_eq!(MediaTime::from_ticks(1, half_ns), Some(MediaTime::from_nanos(1)));
    assert_eq!(MediaTime::from_ticks(-1, half_ns), Some(MediaTime::from_nanos(-1)));
    assert_eq!(MediaTime::from_ticks(3, half_ns), Some(MediaTime::from_nanos(2)));
    assert_eq!(MediaTime::from_ticks(-3, half_ns), Some(MediaTime::from_nanos(-2)));
}

#[test]
fn nanoseconds_convert_to_ticks_rounding_half_away_from_zero() {
    let half_second = base(1, 2);
    assert_eq!(MediaTime::from_nanos(250_000_000).to_ticks(half_second), Some(1));
    assert_eq!(MediaTime::from_nanos(-250_000_000).to_ticks(half_second), Some(-1));
    assert_eq!(MediaTime::from_nanos(249_999_999).to_ticks(half_second), Some(0));
    assert_eq!(MediaTime::from_nanos(750_000_000).to_ticks(half_second), Some(2));
    assert_eq!(MediaTime::from_nanos(41_708_333).to_ticks(base(1001, 24000)), Some(1));
}

#[test]
fn conversions_that_overflow_give_none() {
    assert_eq!(MediaTime::from_ticks(i64::MAX, base(1, 1)), None);
    assert_eq!(MediaTime::from_nanos(i64::MAX).to_ticks(base(1, 2_000_000_000)), None);
}

#[test]
fn milliseconds_and_arithmetic() {
    assert_eq!(MediaTime::from_millis(1_500), Some(MediaTime::from_nanos(1_500_000_000)));
    assert_eq!(MediaTime::from_millis(i64::MAX), None);
    assert_eq!(MediaTime::from_nanos(1_999_999).as_millis(), 1);
    assert_eq!(MediaTime::from_nanos(-1_500_000).as_millis(), -1);
    let a = MediaTime::from_nanos(5);
    assert_eq!(a.checked_add(MediaTime::from_nanos(2)), Some(MediaTime::from_nanos(7)));
    assert_eq!(a.checked_sub(MediaTime::from_nanos(7)), Some(MediaTime::from_nanos(-2)));
    assert_eq!(MediaTime::from_nanos(i64::MAX).checked_add(MediaTime::from_nanos(1)), None);
    assert_eq!(MediaTime::from_nanos(i64::MIN).checked_sub(MediaTime::from_nanos(1)), None);
    assert_eq!(MediaTime::ZERO.as_nanos(), 0);
}
```

  And in `tests/properties.rs`:

```rust
proptest! {
    #[test]
    fn ticks_survive_a_round_trip(ticks in -(1i64 << 40)..(1i64 << 40), num in 1i32..=1001, den in 1i32..=1_000_000) {
        let base = TimeBase::new(num, den).unwrap();
        let time = MediaTime::from_ticks(ticks, base).unwrap();
        prop_assert_eq!(time.to_ticks(base), Some(ticks));
    }
}
```

- [x] **Step 3: Run** `cargo test -p koma-core`. Expected: compile errors for the missing items.

- [x] **Step 4: Implement `time.rs`.** Conversions compute in `i128`: `from_ticks` = round(ticks × num ×
  1 000 000 000 ÷ den), `to_ticks` = round(nanos × den ÷ (num × 1 000 000 000)), then `i64::try_from(..).ok()`.
  One private helper rounds a division with a positive divisor, halves away from zero:

```rust
fn div_round(numerator: i128, divisor: i128) -> i128 {
    let quotient = numerator / divisor;
    let remainder = numerator % divisor;
    if 2 * remainder.abs() >= divisor { quotient + numerator.signum() } else { quotient }
}
```

- [x] **Step 5: Run** `cargo test -p koma-core` and `cargo clippy -p koma-core --all-targets -- -D warnings`.
  Expected: all pass, no warnings.

- [x] **Step 6: Commit** — `feat(core): add koma-core with media time` (AGENTS.md §6 body and trailer).

### Task 2: `SourceId` and `VPath`

**Files:**
- Create: `crates/koma-core/src/location.rs`
- Modify: `crates/koma-core/src/lib.rs`, `crates/koma-core/README.md`

**Interfaces:**
- Produces (`koma_core::location`, re-exported at the root):
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct SourceId(pub i64)`.
  - `#[derive(Clone, Debug, PartialEq, Eq, Hash)] pub struct VPath { source: SourceId, path: String }` (private);
    `pub fn new(source: SourceId, path: impl Into<String>) -> Result<VPath, VPathError>`;
    `pub fn source(&self) -> SourceId`; `pub fn path(&self) -> &str`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)] #[non_exhaustive] pub enum VPathError` with
    variants and messages: `Empty` "the path is empty"; `Absolute` "the path starts with a separator";
    `BadComponent` "the path has an empty, '.' or '..' component"; `Backslash` "the path contains a backslash";
    `Nul` "the path contains a NUL character".

- [x] **Step 1: Write the failing tests:**

```rust
#[test]
fn ordinary_paths_are_accepted() {
    for path in ["movie.mkv", "Shows/Title: Part 2 (2026)/S01E01.mkv", "..hidden", "a/.b/c..", "名前/ファイル.mp4"] {
        let vpath = VPath::new(SourceId(7), path).unwrap();
        assert_eq!((vpath.source(), vpath.path()), (SourceId(7), path));
    }
}

#[test]
fn unsafe_paths_are_rejected() {
    let cases = [
        ("", VPathError::Empty),
        ("/etc/passwd", VPathError::Absolute),
        ("a//b", VPathError::BadComponent),
        ("a/", VPathError::BadComponent),
        ("./a", VPathError::BadComponent),
        ("a/../../b", VPathError::BadComponent),
        ("..", VPathError::BadComponent),
        ("a\\..\\b", VPathError::Backslash),
        ("a\0b", VPathError::Nul),
    ];
    for (path, error) in cases {
        assert_eq!(VPath::new(SourceId(1), path), Err(error), "{path:?}");
    }
}

#[test]
fn every_error_has_a_message() {
    let all = [VPathError::Empty, VPathError::Absolute, VPathError::BadComponent, VPathError::Backslash, VPathError::Nul];
    assert!(all.iter().all(|error| !error.to_string().is_empty()));
}
```

- [x] **Step 2: Run** `cargo test -p koma-core location`. Expected: compile errors.
- [x] **Step 3: Implement `location.rs`.** Check in this order: empty, NUL, backslash, leading `/`, then each
  `/`-separated component for `""`, `"."` or `".."`. Add the module and re-exports to `lib.rs`; add the API to
  the README.
- [x] **Step 4: Run** `cargo test -p koma-core` and Clippy as in Task 1. Expected: pass.
- [x] **Step 5: Commit** — `feat(core): add source paths`.

### Task 3: `Playable`

**Files:**
- Create: `crates/koma-core/src/playable.rs`
- Modify: `crates/koma-core/src/lib.rs`, `crates/koma-core/README.md`, `crates/koma-core/tests/properties.rs`

**Interfaces:**
- Consumes: `MediaTime` (Task 1), `VPath` (Task 2).
- Produces (`koma_core::playable`, re-exported at the root), all `#[derive(Clone, Debug, PartialEq, Eq)]` unless noted:
  - `pub struct Segment { pub location: VPath, pub start: MediaTime, pub end: MediaTime }` (file time).
  - `pub struct Chapter { pub start: MediaTime, pub title: Option<String> }` (Playable time).
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct TrackId(pub u32)`;
    `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum TrackKind { Video, Audio, Subtitle }`.
  - `pub struct Track { pub id: TrackId, pub kind: TrackKind, pub language: Option<String>, pub title: Option<String>,
    pub default: bool, pub forced: bool, pub streams: Vec<Option<u32>> }`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Located { pub segment: usize, pub file_time: MediaTime }`.
  - `pub struct Playable` (private fields: segments, their Playable-time offsets, duration, chapters, tracks):
    `pub fn new(segments: Vec<Segment>, chapters: Vec<Chapter>, tracks: Vec<Track>) -> Result<Playable, PlayableError>`;
    `pub fn segments(&self) -> &[Segment]`; `pub fn chapters(&self) -> &[Chapter]`; `pub fn tracks(&self) -> &[Track]`;
    `pub fn duration(&self) -> MediaTime`; `pub fn segment_start(&self, segment: usize) -> Option<MediaTime>`;
    `pub fn locate(&self, time: MediaTime) -> Located`;
    `pub fn playable_time(&self, segment: usize, file_time: MediaTime) -> Option<MediaTime>`;
    `pub fn chapter_at(&self, time: MediaTime) -> Option<usize>`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)] #[non_exhaustive] pub enum PlayableError`:
    `NoSegments` "a playable needs at least one segment"; `InvalidSegment { index: usize }` "segment {index} does
    not satisfy 0 <= start < end"; `TooLong` "the playable is longer than the time range allows";
    `ChapterOutOfOrder { index: usize }` "chapter {index} does not start after the previous one";
    `ChapterOutOfRange { index: usize }` "chapter {index} starts outside the playable";
    `DuplicateTrack { id: TrackId }` "track {id.0} appears twice" (format the inner number);
    `StreamCountMismatch { id: TrackId }` "track {id.0} does not list one stream per segment".

- [x] **Step 1: Write the failing tests.** Fixture: `fn s(secs: i64) -> MediaTime` (`from_millis(secs * 1000)`),
  `fn segment(start: i64, end: i64) -> Segment` on `VPath::new(SourceId(1), "a.mkv")`, `fn track(id: u32, streams:
  usize) -> Track` (audio, `streams` entries of `Some(1)`), and `fn two_parts() -> Playable` = segments
  `[10 s, 70 s)` and `[0 s, 30 s)`, chapters at 5 s and 40 s, one track with two streams.

```rust
#[test]
fn duration_and_offsets_follow_the_segments() {
    let p = two_parts();
    assert_eq!(p.duration(), s(90));
    assert_eq!((p.segment_start(0), p.segment_start(1), p.segment_start(2)), (Some(s(0)), Some(s(60)), None));
}

#[test]
fn locate_maps_and_clamps() {
    let p = two_parts();
    let at = |t| { let l = p.locate(t); (l.segment, l.file_time) };
    assert_eq!(at(s(0)), (0, s(10)));
    assert_eq!(at(s(60).checked_sub(MediaTime::from_nanos(1)).unwrap()), (0, s(70).checked_sub(MediaTime::from_nanos(1)).unwrap()));
    assert_eq!(at(s(60)), (1, s(0)));
    assert_eq!(at(s(90)), (1, s(30)));
    assert_eq!(at(MediaTime::from_nanos(-1)), (0, s(10)));
    assert_eq!(at(s(90).checked_add(MediaTime::from_nanos(1)).unwrap()), (1, s(30)));
}

#[test]
fn playable_time_inverts_locate_inside_segments() {
    let p = two_parts();
    assert_eq!(p.playable_time(1, s(15)), Some(s(75)));
    assert_eq!(p.playable_time(0, s(70)), Some(s(60)));
    assert_eq!(p.playable_time(0, s(5)), None);
    assert_eq!(p.playable_time(1, s(31)), None);
    assert_eq!(p.playable_time(2, s(0)), None);
}

#[test]
fn chapter_at_finds_the_current_chapter() {
    let p = two_parts();
    assert_eq!([s(0), s(5), s(39), s(40), s(95)].map(|t| p.chapter_at(t)), [None, Some(0), Some(0), Some(1), Some(1)]);
}

#[test]
fn invalid_playables_are_rejected() {
    use PlayableError as E;
    let ok_track = || vec![track(1, 1)];
    let one = || vec![segment(0, 10)];
    assert_eq!(Playable::new(vec![], vec![], vec![]), Err(E::NoSegments));
    assert_eq!(Playable::new(vec![segment(0, 10), segment(5, 5)], vec![], vec![]), Err(E::InvalidSegment { index: 1 }));
    assert_eq!(Playable::new(vec![segment(-1, 10)], vec![], vec![]), Err(E::InvalidSegment { index: 0 }));
    let huge = Segment { end: MediaTime::from_nanos(i64::MAX), ..segment(0, 1) };
    assert_eq!(Playable::new(vec![huge.clone(), huge], vec![], vec![]), Err(E::TooLong));
    let chapter = |t| Chapter { start: s(t), title: None };
    assert_eq!(Playable::new(one(), vec![chapter(2), chapter(2)], ok_track()), Err(E::ChapterOutOfOrder { index: 1 }));
    assert_eq!(Playable::new(one(), vec![chapter(10)], ok_track()), Err(E::ChapterOutOfRange { index: 0 }));
    assert_eq!(Playable::new(one(), vec![Chapter { start: MediaTime::from_nanos(-1), title: None }], ok_track()), Err(E::ChapterOutOfRange { index: 0 }));
    assert_eq!(Playable::new(one(), vec![], vec![track(1, 1), track(1, 1)]), Err(E::DuplicateTrack { id: TrackId(1) }));
    assert_eq!(Playable::new(one(), vec![], vec![track(2, 2)]), Err(E::StreamCountMismatch { id: TrackId(2) }));
}

#[test]
fn accessors_return_what_was_given() {
    let p = two_parts();
    assert_eq!((p.segments().len(), p.chapters().len(), p.tracks()[0].id), (2, 2, TrackId(1)));
}

#[test]
fn every_error_has_a_message() { /* to_string() of each PlayableError variant is non-empty and names the index or id */ }
```

  (`segment(-1, 10)` builds `start` from `-1 s`.) Property tests in `tests/properties.rs`, with a strategy of
  1 to 5 segments, starts in `0..10^12` ns and lengths in `1..10^12` ns:
  `playable_time_of_locate_is_identity` (for `t` in `[0, duration]`, `playable_time(locate(t)) == Some(t)`) and
  `offsets_add_up` (`segment_start(i + 1) == segment_start(i) + length(i)` and the last start plus its length is
  `duration`).

- [x] **Step 2: Run** `cargo test -p koma-core`. Expected: compile errors.
- [x] **Step 3: Implement `playable.rs`.** `new` validates in this order: segments (none, then each), the running
  total with `checked_add` (`TooLong`), chapters in order, then tracks (duplicate id via a sorted copy of ids or a
  `HashSet`, then stream counts). `locate` clamps to `[ZERO, duration]`, returns the end of the last segment for
  `duration`, and otherwise picks the segment with `offsets.partition_point(|o| *o <= t) - 1` (no panicking index:
  use `get` and fall back to the last segment). `chapter_at` uses `partition_point` the same way.
- [x] **Step 4: Run** tests and Clippy. Expected: pass.
- [x] **Step 5: Commit** — `feat(core): add the playable model`.

### Task 4: `RandomAccess`, `Interrupt`, `SourceError` and the memory fake

**Files:**
- Create: `crates/koma-core/src/source.rs`, `crates/koma-core/src/fakes.rs`
- Modify: `crates/koma-core/src/lib.rs`, `crates/koma-core/README.md`

**Interfaces:**
- Produces (`koma_core::source`, re-exported at the root):
  - `pub trait RandomAccess: Send { fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError>;
    fn size(&self) -> Option<u64>; }` — doc comment states the contract from the spec (blocking; `Ok(0)` only at the
    end; bounded time; `Interrupted` soon after the stream's `Interrupt` is triggered).
  - `#[derive(Clone, Debug, Default)] pub struct Interrupt(Arc<AtomicBool>)`: `pub fn new() -> Interrupt`,
    `pub fn trigger(&self)` (`Release`), `pub fn clear(&self)` (`Release`), `pub fn is_triggered(&self) -> bool` (`Acquire`).
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)] #[non_exhaustive] pub enum SourceError`:
    `NotFound` "not found"; `PermissionDenied` "permission denied"; `Unavailable` "the source is unavailable";
    `TimedOut` "timed out"; `Interrupted` "interrupted"; `Io(std::io::ErrorKind)` "input or output error: {0}".
  - `impl From<std::io::Error> for SourceError`: `NotFound`, `PermissionDenied` and `TimedOut` map to their
    variants; `ConnectionRefused`, `ConnectionReset`, `ConnectionAborted`, `NotConnected`, `HostUnreachable`,
    `NetworkUnreachable` and `NetworkDown` map to `Unavailable`; every other kind (including the OS's own
    `Interrupted`, which is a retry signal, not Koma's interrupt) maps to `Io(kind)`.
- Produces (`koma_core::fakes`): `pub struct MemoryRandomAccess`; `pub fn new(data: Vec<u8>, interrupt: Interrupt) -> Self`;
  `#[must_use] pub fn with_max_read(self, max: NonZeroUsize) -> Self`;
  `#[must_use] pub fn failing_at(self, offset: u64, error: SourceError) -> Self`; `impl RandomAccess`: a read
  fails with `Interrupted` while the interrupt is triggered; returns `Ok(0)` at or past the end; otherwise copies at
  most `buf.len()`, the bytes left and the cap; a read starting at the failure offset fails with that error, and
  a read that would cross it stops just before it.

- [x] **Step 1: Write the failing tests** (`source.rs`):

```rust
#[test]
fn interrupt_is_shared_by_clones_and_can_be_cleared() {
    let interrupt = Interrupt::new();
    let clone = interrupt.clone();
    assert!(!clone.is_triggered());
    std::thread::scope(|scope| { scope.spawn(|| interrupt.trigger()); });
    assert!(clone.is_triggered());
    clone.clear();
    assert!(!interrupt.is_triggered());
}

#[test]
fn io_errors_map_to_source_errors() {
    use std::io::{Error, ErrorKind as K};
    let map = |kind| SourceError::from(Error::from(kind));
    assert_eq!(map(K::NotFound), SourceError::NotFound);
    assert_eq!(map(K::PermissionDenied), SourceError::PermissionDenied);
    assert_eq!(map(K::TimedOut), SourceError::TimedOut);
    for kind in [K::ConnectionRefused, K::ConnectionReset, K::ConnectionAborted, K::NotConnected, K::HostUnreachable, K::NetworkUnreachable, K::NetworkDown] {
        assert_eq!(map(kind), SourceError::Unavailable, "{kind:?}");
    }
    assert_eq!(map(K::Interrupted), SourceError::Io(K::Interrupted));
    assert_eq!(map(K::UnexpectedEof), SourceError::Io(K::UnexpectedEof));
}

#[test]
fn every_error_has_a_message() { /* each variant's to_string() is non-empty; Io's includes the kind's text */ }
```

  And in `fakes.rs`, on the data `0..=9` (`Vec<u8>`):

```rust
#[test]
fn reads_copy_bytes_and_stop_at_the_end() {
    let mut fake = MemoryRandomAccess::new((0..10).collect(), Interrupt::new());
    let mut buf = [0u8; 4];
    assert_eq!(fake.size(), Some(10));
    assert_eq!(fake.read_at(2, &mut buf), Ok(4));
    assert_eq!(buf, [2, 3, 4, 5]);
    assert_eq!(fake.read_at(8, &mut buf), Ok(2));
    assert_eq!(&buf[..2], &[8, 9]);
    assert_eq!(fake.read_at(10, &mut buf), Ok(0));
    assert_eq!(fake.read_at(u64::MAX, &mut buf), Ok(0));
    assert_eq!(fake.read_at(0, &mut []), Ok(0));
}

#[test]
fn reads_are_capped() {
    let mut fake = MemoryRandomAccess::new((0..10).collect(), Interrupt::new()).with_max_read(NonZeroUsize::new(3).unwrap());
    assert_eq!(fake.read_at(0, &mut [0u8; 8]), Ok(3));
}

#[test]
fn interrupt_fails_reads_until_cleared() {
    let interrupt = Interrupt::new();
    let mut fake = MemoryRandomAccess::new((0..10).collect(), interrupt.clone());
    interrupt.trigger();
    assert_eq!(fake.read_at(0, &mut [0u8; 4]), Err(SourceError::Interrupted));
    interrupt.clear();
    assert_eq!(fake.read_at(0, &mut [0u8; 4]), Ok(4));
}

#[test]
fn reads_stop_before_and_fail_at_the_failure_offset() {
    let mut fake = MemoryRandomAccess::new((0..10).collect(), Interrupt::new()).failing_at(5, SourceError::TimedOut);
    assert_eq!(fake.read_at(2, &mut [0u8; 8]), Ok(3));
    assert_eq!(fake.read_at(5, &mut [0u8; 8]), Err(SourceError::TimedOut));
    assert_eq!(fake.read_at(6, &mut [0u8; 8]), Ok(4));
}
```

- [x] **Step 2: Run** `cargo test -p koma-core`. Expected: compile errors.
- [x] **Step 3: Implement `source.rs` and `fakes.rs`.** Offsets past `usize` use `usize::try_from` and count as
  past the end; copying uses `get` ranges and `copy_from_slice`, never a panicking index. Add
  `#[cfg(any(test, feature = "fakes"))] pub mod fakes;`, `pub mod source;` and the re-exports to `lib.rs`; add the
  trait contract and the fake to the README.
- [x] **Step 4: Run** tests and Clippy, also `cargo clippy -p koma-core --features fakes -- -D warnings` (the fake
  in a non-test build). Expected: pass.
- [x] **Step 5: Commit** — `feat(core): add byte streams and a memory fake`.

### Task 5: Documents and the full gate

**Files:**
- Modify: `docs/architecture/overview.md` (koma-core row: "exists since step 2"), `docs/roadmap.md` (step 2 status
  with links to the spec and this plan), `docs/progress.md` (Now, Next action → phase 1 step 3 after the Windows and
  macOS spike sessions in [their plan](2026-12-07-spikes-s1-s4-windows-macos.md)), `docs/glossary.md` (MediaTime,
  Interrupt, VPath), this plan's checkboxes.

- [x] **Step 1: Update the documents** as listed; the crate README is complete (every public item, invariants:
  no IO, no panics, fakes behind a feature).
- [x] **Step 2: Run** `cargo xtask ci`. Expected: every gate `[ok]`, including coverage 100 % and mutants with
  zero missed. A missed mutant means a test is missing: add it to the owning task's test module, never an exclusion.
- [x] **Step 3: Commit** — `docs: record koma-core in progress and roadmap`.
