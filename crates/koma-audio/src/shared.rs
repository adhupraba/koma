//! What the writer, the audio callback, the clock's readers and the controls share: atomics only, so nobody waits.

use std::hint::spin_loop;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering, fence};

use koma_core::MediaTime;

use crate::clock::Markers;
use crate::num::tame;

/// The loudest boost: +300 %.
const MAX_GAIN: f32 = 4.0;

/// How often a reader tries again when it meets a writer at work.
const TRIES: usize = 8;

/// A few numbers that one thread publishes together and any thread reads. The writer never waits. A reader that meets
/// the writer tries again a few times.
pub struct Published<const N: usize> {
    /// Odd while the writer is at work.
    version: AtomicU64,
    words: [AtomicU64; N],
}

impl<const N: usize> Published<N> {
    pub fn new(words: [u64; N]) -> Self {
        Self {
            version: AtomicU64::new(0),
            words: words.map(AtomicU64::new),
        }
    }

    /// Publishes `words`. Only one thread may ever call this.
    pub fn store(&self, words: [u64; N]) {
        let version = self.version.load(Ordering::Relaxed);
        self.version.store(version + 1, Ordering::Relaxed);
        // A reader that sees one of the new words also sees the odd version.
        fence(Ordering::Release);
        for (word, new) in self.words.iter().zip(words) {
            word.store(new, Ordering::Relaxed);
        }
        self.version.store(version + 2, Ordering::Release);
    }

    /// The numbers last published, or `None` when the writer was at work at every try.
    pub fn load(&self) -> Option<[u64; N]> {
        for _ in 0..TRIES {
            let version = self.version.load(Ordering::Acquire);
            let words = self
                .words
                .each_ref()
                .map(|word| word.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            if version.is_multiple_of(2) && version == self.version.load(Ordering::Relaxed) {
                return Some(words);
            }
            spin_loop();
        }
        None
    }
}

/// How far the callback has come since the sound last started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    /// The first frame of the run.
    pub start: u64,
    /// The frames taken from the ring so far, discarded ones included.
    pub taken: u64,
    /// The instant at which the last frame taken has been heard, in nanoseconds of the player's clock.
    pub heard: i64,
    /// Whether sound is still being taken.
    pub going: bool,
}

impl Run {
    pub fn to_words(self) -> [u64; 4] {
        [
            self.start,
            self.taken,
            self.heard.cast_unsigned(),
            u64::from(self.going),
        ]
    }

    pub fn from_words([start, taken, heard, going]: [u64; 4]) -> Self {
        Self {
            start,
            taken,
            heard: heard.cast_signed(),
            going: going != 0,
        }
    }
}

/// The state shared by the parts of one output.
pub struct Shared {
    pub paused: AtomicBool,
    /// The bits of the volume, an `f32`.
    pub gain: AtomicU32,
    /// The audio delay in nanoseconds.
    pub delay: AtomicI64,
    /// The frames written to the ring so far.
    pub written: AtomicU64,
    /// Every frame before this one is to be discarded.
    pub flushed: AtomicU64,
    /// No more frames follow the ones in the ring.
    pub ended: AtomicBool,
    pub underruns: AtomicU64,
    pub failed: AtomicBool,
    pub run: Published<4>,
    pub markers: Markers,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            paused: AtomicBool::new(false),
            gain: AtomicU32::new(1.0_f32.to_bits()),
            delay: AtomicI64::new(0),
            written: AtomicU64::new(0),
            flushed: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            failed: AtomicBool::new(false),
            run: Published::new(Run::default().to_words()),
            markers: Markers::default(),
        }
    }
}

/// Controls an output from any thread. Every change is heard within one callback.
#[derive(Clone)]
pub struct Controls {
    shared: Arc<Shared>,
}

impl Controls {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// Pauses or resumes, with a 5 ms fade.
    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }

    /// Sets the volume: 0.0 is silent, 1.0 normal, and 4.0 the highest boost.
    pub fn set_gain(&self, gain: f32) {
        let gain = tame(gain).clamp(0.0, MAX_GAIN);
        self.shared.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    /// Moves the sound later against the picture, or earlier when negative.
    pub fn set_delay(&self, delay: MediaTime) {
        self.shared.delay.store(delay.as_nanos(), Ordering::Relaxed);
    }

    /// How often the sound broke off because the next frames came too late.
    #[must_use]
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Whether the callback failed. It only gives silence from then on.
    #[must_use]
    pub fn has_failed(&self) -> bool {
        self.shared.failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_run_survives_publishing() {
        let run = Run {
            start: 3,
            taken: 5,
            heard: -7,
            going: true,
        };
        let published = Published::new(Run::default().to_words());
        assert_eq!(published.load().map(Run::from_words), Some(Run::default()));
        published.store(run.to_words());
        assert_eq!(published.load().map(Run::from_words), Some(run));
        // Readers tell one value from the next by the version, so it must keep rising.
        published.store(run.to_words());
        assert_eq!(published.version.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn a_reader_gives_up_on_a_writer_that_stopped_half_way() {
        // Coverage counts each `N` on its own, so this is the one of `Run`: the race below only retries by chance.
        let published = Published::new([1; 4]);
        published.version.store(1, Ordering::Relaxed);
        assert_eq!(published.load(), None);
    }

    #[test]
    fn a_racing_reader_never_sees_a_torn_value() {
        const STORES: u64 = 200_000;
        let published = Published::new([0; 4]);
        let start = Barrier::new(2);
        let last = thread::scope(|scope| {
            // Both start together, or the writer may be done before the reader has begun.
            scope.spawn(|| {
                start.wait();
                (1..=STORES).for_each(|n| published.store([n; 4]));
            });
            start.wait();
            let mut last = 0;
            let started = Instant::now();
            while last < STORES {
                assert!(started.elapsed() < Duration::from_secs(1), "{last}");
                last = published.load().map_or(last, |words| {
                    assert_eq!(words, [words[0]; 4]);
                    assert!(words[0] >= last);
                    words[0]
                });
            }
            last
        });
        assert_eq!(last, STORES);
    }

    #[test]
    fn controls_reach_the_shared_state() {
        let shared = Arc::new(Shared::default());
        let controls = Controls::new(shared.clone());
        let gain = |wanted| {
            controls.clone().set_gain(wanted);
            f32::from_bits(shared.gain.load(Ordering::Relaxed))
        };
        assert_eq!(gain(0.5).to_bits(), 0.5_f32.to_bits());
        assert_eq!(gain(9.0).to_bits(), 4.0_f32.to_bits());
        assert_eq!(gain(-1.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(gain(f32::NAN).to_bits(), 0.0_f32.to_bits());
        controls.set_paused(true);
        assert!(shared.paused.load(Ordering::Relaxed));
        controls.set_delay(MediaTime::from_nanos(-5));
        assert_eq!(shared.delay.load(Ordering::Relaxed), -5);
        assert_eq!((controls.underruns(), controls.has_failed()), (0, false));
        shared.underruns.store(2, Ordering::Relaxed);
        shared.failed.store(true, Ordering::Relaxed);
        assert_eq!((controls.underruns(), controls.has_failed()), (2, true));
    }
}
