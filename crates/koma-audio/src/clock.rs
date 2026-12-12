//! The audio clock: which media time is heard at an instant.
//!
//! The writer marks which media time a device frame carries, and the callback publishes which frame is heard when. A
//! reader combines the two. Device frames only ever go up, so the clock never steps back unless a marker says so.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use koma_core::MediaTime;

use crate::num::{frames, nanos};
use crate::shared::{Published, Run, Shared};

/// Timestamps closer together than this are jitter, and the clock follows them slowly: 20 ms.
const JITTER: u64 = 20_000_000;

/// The share of a small change that the clock follows at each callback: an eighth.
const SMOOTHING: i64 = 8;

/// How many markers the table holds. Those of the last 1.2 s are in use: what the ring holds, and a second of heard sound.
pub const SLOTS: u64 = TABLE as u64;
const TABLE: usize = 256;

/// Says that device frame `frame` carries the media time `media`, and that the sound goes on from there at `speed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    pub epoch: u32,
    pub frame: u64,
    /// In nanoseconds.
    pub media: i64,
    /// In thousandths.
    pub speed: u16,
}

impl Marker {
    fn to_words(self, number: u64) -> [u64; 5] {
        [
            number,
            self.frame,
            self.media.cast_unsigned(),
            u64::from(self.epoch),
            u64::from(self.speed),
        ]
    }
}

/// The latest markers. One thread adds them and any number of threads read.
pub struct Markers {
    /// Each marker with its number, counted from 1. Number `n` sits in slot `n % SLOTS`.
    slots: [Published<5>; TABLE],
    /// The number added last.
    newest: AtomicU64,
    /// The last flush's marker once more, because in a full table another one can take its place.
    flush: Published<5>,
}

impl Default for Markers {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| Published::new([0; 5])),
            newest: AtomicU64::new(0),
            flush: Published::new([0; 5]),
        }
    }
}

impl Markers {
    /// Adds marker `number`. The numbers go up by one, starting at 1.
    pub fn add(&self, number: u64, marker: Marker) {
        self.slot(number).store(marker.to_words(number));
        self.newest.store(number, Ordering::Release);
    }

    /// Keeps marker `number`, a flush's, until the next flush, even when the table loses it.
    pub fn keep(&self, number: u64, marker: Marker) {
        self.flush.store(marker.to_words(number));
    }

    /// Whether at most `places` markers, with `number`, are in use. One is until the one after it has been heard.
    pub fn has_room(&self, number: u64, places: u64, run: Run, rate: u32) -> bool {
        // What a device delays by more than a second is taken as heard. Koma asks for far less (ADR-0037), and beyond it the
        // clock could miss an old marker.
        let heard = run.start.max(run.taken.saturating_sub(u64::from(rate)));
        number <= places
            || self
                .slot(number + 1 - places)
                .load()
                .is_some_and(|[_, frame, ..]| frame <= heard)
    }

    /// The last marker at or before `frame`.
    fn at(&self, frame: u64) -> Option<Marker> {
        let reached = |words: &[u64; 5]| words[0] > 0 && words[1] <= frame;
        // Back from the newest, because only the last few lie ahead of what is heard.
        let in_table = (1..=self.newest.load(Ordering::Acquire))
            .rev()
            .take(TABLE)
            // A slot being replaced holds nothing that is still needed.
            .find_map(|number| self.slot(number).load().filter(reached));
        // Of two with one number the later counts: it is the one in the table.
        self.flush
            .load()
            .filter(reached)
            .into_iter()
            .chain(in_table)
            .max_by_key(|[number, ..]| *number)
            .map(|[_, frame, media, epoch, speed]| Marker {
                // Both fit, because `to_words` widened them.
                epoch: u32::try_from(epoch).unwrap_or(0),
                frame,
                media: media.cast_signed(),
                speed: u16::try_from(speed).unwrap_or(0),
            })
    }

    fn slot(&self, number: u64) -> &Published<5> {
        &self.slots[usize::try_from(number % SLOTS).unwrap_or(0)]
    }
}

/// What is heard at an instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    /// The epoch given to the last flush before this sound.
    pub epoch: u32,
    /// The media time, with the audio delay added.
    pub media: MediaTime,
}

/// Reads the audio clock. Each thread that needs the clock clones its own reader.
#[derive(Clone)]
pub struct ClockReader {
    shared: Arc<Shared>,
    rate: u32,
    run: Run,
    /// The instant at which frame 0 would have been heard, smoothed.
    zero: i64,
    /// The latest frame found so far.
    frame: u64,
}

impl ClockReader {
    pub(crate) fn new(rate: u32, shared: Arc<Shared>) -> Self {
        Self {
            shared,
            rate: rate.max(1),
            run: Run::default(),
            zero: 0,
            frame: 0,
        }
    }

    /// What is heard at the instant `at`, in nanoseconds of the player's clock. It may lie a little in the future.
    /// `None` before the first flush.
    pub fn position(&mut self, at: i64) -> Option<Position> {
        let frame = self.frame_at(at);
        let marker = self.shared.markers.at(frame)?;
        let played = i128::from(nanos(frame - marker.frame, self.rate));
        let media = i128::from(marker.media)
            + played * i128::from(marker.speed) / 1_000
            + i128::from(self.shared.delay.load(Ordering::Relaxed));
        let media = media.clamp(i64::MIN.into(), i64::MAX.into());
        Some(Position {
            epoch: marker.epoch,
            media: MediaTime::from_nanos(i64::try_from(media).unwrap_or(i64::MAX)),
        })
    }

    /// Whether everything written has been heard at the instant `at`, and nothing follows.
    pub fn is_finished(&mut self, at: i64) -> bool {
        self.shared.ended.load(Ordering::Acquire)
            && self.frame_at(at) >= self.shared.written.load(Ordering::Acquire)
    }

    fn frame_at(&mut self, at: i64) -> u64 {
        // When the callback is publishing at every try, the last run known is still good.
        let run = self.shared.run.load().map_or(self.run, Run::from_words);
        let zero = run.heard.saturating_sub(nanos(run.taken, self.rate));
        let same_run = self.run.going && run.start == self.run.start;
        if !same_run || zero.abs_diff(self.zero) >= JITTER {
            self.zero = zero;
        } else if run.taken != self.run.taken {
            self.zero += (zero - self.zero) / SMOOTHING;
        }
        self.run = run;
        let last = if run.going {
            // A display time can lie beyond the device's delay, so the clock may pass the frames taken.
            self.shared.written.load(Ordering::Acquire)
        } else {
            run.taken
        };
        let frame = frames(at.saturating_sub(self.zero), self.rate);
        self.frame = self.frame.max(frame.min(last)).max(run.start);
        self.frame
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    /// A frame lasts 125,000 ns, and 160 of them 20 ms.
    const RATE: u32 = 8_000;
    const FRAME: i64 = 125_000;

    fn rig() -> (Arc<Shared>, ClockReader) {
        let shared = Arc::new(Shared::default());
        (shared.clone(), ClockReader::new(RATE, shared))
    }

    fn mark(shared: &Shared, number: u64, epoch: u32, frame: u64, media: i64, speed: u16) {
        let marker = Marker {
            epoch,
            frame,
            media,
            speed,
        };
        shared.markers.add(number, marker);
    }

    /// The callback took frames up to `taken`, the last of which is heard at `heard` frames' time.
    fn run(shared: &Shared, start: u64, taken: u64, heard: i64, going: bool) {
        let run = Run {
            start,
            taken,
            heard: heard * FRAME,
            going,
        };
        shared.run.store(run.to_words());
    }

    /// The position at `at` frames' time, its media time in frames.
    fn at(clock: &mut ClockReader, at: i64) -> Option<(u32, i64)> {
        clock
            .position(at * FRAME)
            .map(|position| (position.epoch, position.media.as_nanos() / FRAME))
    }

    #[test]
    fn the_position_follows_frames_markers_and_speed() {
        let (shared, mut clock) = rig();
        assert_eq!(at(&mut clock, 0), None);
        mark(&shared, 1, 7, 0, 1_000 * FRAME, 1_000);
        assert_eq!(at(&mut clock, 0), Some((7, 1_000)));
        mark(&shared, 2, 7, 400, 2_000 * FRAME, 1_500);
        shared.written.store(900, Ordering::Release);
        // Frame 300 is heard at 500, so frame 0 at 200.
        run(&shared, 0, 300, 500, true);
        assert_eq!(at(&mut clock, 100), Some((7, 1_000)));
        assert_eq!(at(&mut clock, 450), Some((7, 1_250)));
        // Beyond the frames taken, up to those written.
        assert_eq!(at(&mut clock, 599), Some((7, 1_399)));
        assert_eq!(at(&mut clock, 600), Some((7, 2_000)));
        assert_eq!(at(&mut clock, 700), Some((7, 2_150)));
        assert_eq!(at(&mut clock, 5_000), Some((7, 2_750)));
        // It never steps back.
        assert_eq!(at(&mut clock, 700), Some((7, 2_750)));
    }

    #[test]
    fn of_two_markers_at_one_frame_the_later_counts() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 1, 0, 0, 1_000);
        mark(&shared, 2, 2, 0, 50 * FRAME, 1_000);
        assert_eq!(at(&mut clock, 0), Some((2, 50)));
    }

    #[test]
    fn a_pause_holds_the_position_and_resuming_goes_on_from_there() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 0, 0, 0, 1_000);
        shared.written.store(900, Ordering::Release);
        run(&shared, 0, 300, 400, true);
        assert_eq!(at(&mut clock, 350), Some((0, 250)));
        run(&shared, 0, 340, 440, false);
        assert_eq!(at(&mut clock, 420), Some((0, 320)));
        assert_eq!(at(&mut clock, 440), Some((0, 340)));
        assert_eq!(at(&mut clock, 9_000), Some((0, 340)));
        // Resumed: the next sound is heard from 10,100 on.
        run(&shared, 340, 440, 10_200, true);
        assert_eq!(at(&mut clock, 10_000), Some((0, 340)));
        assert_eq!(at(&mut clock, 10_150), Some((0, 390)));
    }

    #[test]
    fn a_flush_shows_at_once_also_in_a_pause() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 1, 0, 0, 1_000);
        run(&shared, 0, 300, 400, false);
        assert_eq!(at(&mut clock, 500), Some((1, 300)));
        mark(&shared, 2, 2, 800, 70 * FRAME, 1_000);
        assert_eq!(at(&mut clock, 500), Some((1, 300)));
        run(&shared, 800, 800, 640, false);
        assert_eq!(at(&mut clock, 500), Some((2, 70)));
    }

    #[test]
    fn jitter_is_smoothed_and_a_jump_is_not() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 0, 0, 0, 1_000);
        shared.written.store(90_000, Ordering::Release);
        run(&shared, 0, 100, 200, true);
        assert_eq!(at(&mut clock, 200), Some((0, 100)));
        // 80 frames late: an eighth of that shows, and only once for each callback.
        run(&shared, 0, 200, 380, true);
        assert_eq!(at(&mut clock, 400), Some((0, 290)));
        assert_eq!(at(&mut clock, 400), Some((0, 290)));
        // Now 160 frames, which is 20 ms, away from the smoothed 110.
        run(&shared, 0, 300, 570, true);
        assert_eq!(at(&mut clock, 1_000), Some((0, 730)));
        // A new run starts afresh, however small the change.
        run(&shared, 300, 1_000, 1_271, true);
        assert_eq!(at(&mut clock, 1_200), Some((0, 929)));
    }

    #[test]
    fn the_delay_moves_the_media_time() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 0, 0, 100 * FRAME, 1_000);
        shared.delay.store(-30 * FRAME, Ordering::Relaxed);
        assert_eq!(at(&mut clock, 0), Some((0, 70)));
        shared.delay.store(30 * FRAME, Ordering::Relaxed);
        assert_eq!(at(&mut clock.clone(), 0), Some((0, 130)));
        mark(&shared, 2, 0, 0, i64::MAX, 1_000);
        let position = clock.position(0).unwrap();
        assert_eq!(position.media.as_nanos(), i64::MAX);
    }

    #[test]
    fn the_end_is_reached_when_the_last_frame_is_heard() {
        let (shared, mut clock) = rig();
        shared.written.store(300, Ordering::Release);
        run(&shared, 0, 300, 400, false);
        assert!(!clock.is_finished(500 * FRAME));
        shared.ended.store(true, Ordering::Release);
        let mut other = clock.clone();
        assert!(clock.is_finished(400 * FRAME));
        // A reader that asks for the first time does not know the run's smoothed start, but the same end.
        assert!(!other.is_finished(0));
        assert!(other.is_finished(400 * FRAME));
    }

    #[test]
    fn a_marker_still_needed_is_not_replaced() {
        let (shared, _) = rig();
        let markers = &shared.markers;
        let run = |start, taken| Run {
            start,
            taken,
            ..Run::default()
        };
        for number in 1..=256 {
            assert!(markers.has_room(number, 256, run(0, 0), RATE), "{number}");
            mark(&shared, number, 0, number * 10, 0, 1_000);
        }
        // Number 257 replaces number 1, which is needed until number 2, at frame 20, is heard.
        assert!(!markers.has_room(257, 256, run(0, 8_019), RATE));
        assert!(markers.has_room(257, 256, run(0, 8_020), RATE));
        assert!(!markers.has_room(257, 256, run(19, 30), RATE));
        assert!(markers.has_room(257, 256, run(20, 30), RATE));
        // With 100 places, number 101 waits for number 2 as well.
        assert!(markers.has_room(100, 100, run(0, 0), RATE));
        assert!(!markers.has_room(101, 100, run(19, 30), RATE));
        assert!(markers.has_room(101, 100, run(20, 30), RATE));
    }

    #[test]
    fn a_flush_outlives_its_place_in_the_table() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 1, 0, 0, 1_000);
        let flush = Marker {
            epoch: 2,
            frame: 100,
            media: 900 * FRAME,
            speed: 1_000,
        };
        shared.markers.add(2, flush);
        shared.markers.keep(2, flush);
        shared.written.store(1_000, Ordering::Release);
        // A marker further on takes its place.
        mark(&shared, 2, 2, 300, 5_000 * FRAME, 1_000);
        run(&shared, 0, 1_000, 1_000, true);
        assert_eq!(at(&mut clock, 99), Some((1, 99)));
        assert_eq!(at(&mut clock, 100), Some((2, 900)));
        assert_eq!(at(&mut clock, 299), Some((2, 1_099)));
        assert_eq!(at(&mut clock, 300), Some((2, 5_000)));
    }

    #[test]
    fn a_reader_racing_the_writer_only_sees_whole_markers() {
        let (shared, mut clock) = rig();
        mark(&shared, 1, 1, 0, FRAME, 1_000);
        thread::scope(|scope| {
            scope.spawn(|| {
                for n in 2..=5_000_u32 {
                    mark(&shared, n.into(), n, 0, i64::from(n) * FRAME, 1_000);
                }
            });
            let mut last = 0;
            let started = Instant::now();
            while last < 5_000 {
                assert!(started.elapsed() < Duration::from_secs(1), "{last}");
                // While the writer laps the table, a reader can miss the newest marker, never half of one.
                last = at(&mut clock, 0).map_or(last, |(epoch, media)| {
                    assert_eq!(i64::from(epoch), media);
                    last.max(epoch)
                });
            }
        });
    }
}
