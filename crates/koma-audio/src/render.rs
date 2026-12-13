//! The audio callback: takes samples from the ring, applies fades and volume, limits, and tells the clock.
//!
//! It never waits, locks or allocates. Every start and stop of the sound fades over 5 ms, so nothing clicks.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::Consumer;
use rtrb::chunks::ReadChunk;

use crate::Limiter;
use crate::num::ratio;
use crate::shared::{Run, Shared};

/// Fills the device's buffers.
pub struct Renderer {
    samples: Consumer<f32>,
    shared: Arc<Shared>,
    limiter: Limiter,
    channels: usize,
    rate: u32,
    /// How far the sound has faded in: 0 is silent, `fade` is full.
    level: usize,
    /// The length of a fade, in frames.
    fade: usize,
    volume: Volume,
    run: Run,
    /// How many frames this callback may still take.
    ready: usize,
}

impl Renderer {
    pub(crate) fn new(
        rate: u32,
        channels: usize,
        samples: Consumer<f32>,
        shared: Arc<Shared>,
    ) -> Self {
        let fade = (rate as usize / 200).max(1);
        Self {
            samples,
            shared,
            limiter: Limiter::new(rate, channels),
            channels: channels.max(1),
            rate: rate.max(1),
            level: 0,
            fade,
            volume: Volume::new(fade),
            run: Run::default(),
            ready: 0,
        }
    }

    /// Fills `out` with whole interleaved frames. `heard_at` is the instant at which its first frame leaves the
    /// device, in nanoseconds of the player's clock.
    ///
    /// A panic must not reach the system's audio thread: it becomes silence for good, and the controls report it.
    pub fn render(&mut self, out: &mut [f32], heard_at: i64) {
        let failed = self.shared.failed.load(Ordering::Relaxed)
            || catch_unwind(AssertUnwindSafe(|| self.fill(out, heard_at))).is_err();
        if failed {
            self.shared.failed.store(true, Ordering::Relaxed);
            out.fill(0.0);
        }
    }

    /// Fails as after a panic.
    #[cfg(any(test, feature = "fakes"))]
    pub fn fail(&self) {
        self.shared.failed.store(true, Ordering::Relaxed);
    }

    fn fill(&mut self, out: &mut [f32], heard_at: i64) {
        let before = self.run;
        let gain = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        self.volume.aim(gain);
        if self.level == 0 {
            // Nothing sounds, so a jump cannot click, and a ramp would let a muted film begin with a tick.
            self.volume.left = 0;
        }
        let frames = out.len() / self.channels;
        // The ring first: what it holds now is not newer than the flush read next. The other way round, new sound could
        // pass for old and join it without a fade.
        self.ready = self.samples.slots() / self.channels;
        let flushed = self.shared.flushed.load(Ordering::Acquire);
        let mut at = 0;
        let mut fading = false;
        if flushed > before.taken {
            let old = usize::try_from(flushed - before.taken).unwrap_or(usize::MAX);
            at = self.take(out, old.min(self.level), false);
            // A buffer shorter than the fade leaves the rest of the old sound to the next one.
            fading = at == frames && flushed > self.run.taken;
            if !fading {
                self.skip_to(flushed);
            }
        }
        if !fading {
            at += self.play(&mut out[at * self.channels..]);
        }
        out[at * self.channels..].fill(0.0);
        self.limiter.process(out);
        if self.run.taken > before.taken {
            let ahead = (at + self.limiter.delay()) as u64 * 1_000_000_000;
            self.run.heard = heard_at.saturating_add_unsigned(ahead / u64::from(self.rate));
        }
        if self.run != before {
            self.shared.run.store(self.run.to_words());
        }
    }

    /// Plays from the ring, or fades out when paused. Returns the number of frames taken.
    fn play(&mut self, out: &mut [f32]) -> usize {
        let wanted = out.len() / self.channels;
        if wanted == 0 {
            return 0;
        }
        let paused = self.shared.paused.load(Ordering::Relaxed);
        let start = self.run.taken;
        let taken = self.take(out, if paused { self.level } else { wanted }, !paused);
        if taken > 0 && !self.run.going {
            self.run.start = start;
        }
        let sounding = self.run.going || taken > 0;
        self.run.going = taken == wanted;
        if sounding && !paused && taken < wanted && !self.shared.ended.load(Ordering::Acquire) {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        taken
    }

    /// Plays up to `limit` frames, fading in and staying loud when `rising`, else fading out. Returns their number.
    fn take(&mut self, out: &mut [f32], limit: usize, rising: bool) -> usize {
        let channels = self.channels;
        let ready = self.ready;
        let frames = limit.min(ready).min(out.len() / channels);
        let taken = self
            .samples
            .read_chunk(frames * channels)
            .map_or(0, |chunk| {
                // Only whole frames enter and leave the ring, and it holds a whole number of them, so none is split.
                let (first, second) = chunk.as_slices();
                let sound = first
                    .chunks_exact(channels)
                    .chain(second.chunks_exact(channels));
                for (n, (to, from)) in out.chunks_exact_mut(channels).zip(sound).enumerate() {
                    self.level = if rising {
                        // The sound also fades out ahead of an empty ring.
                        (self.level + 1).min(self.fade).min(ready - 1 - n)
                    } else {
                        self.level - 1
                    };
                    let gain = self.volume.next() * ratio(self.level as u64, self.fade as u64);
                    for (to, from) in to.iter_mut().zip(from) {
                        *to = from * gain;
                    }
                }
                chunk.commit_all();
                frames
            });
        self.ready -= taken;
        self.run.taken += taken as u64;
        taken
    }

    /// Discards the sound before frame `flushed`. What follows is a new run.
    fn skip_to(&mut self, flushed: u64) {
        let old = usize::try_from(flushed - self.run.taken).unwrap_or(usize::MAX);
        self.ready = self.ready.saturating_sub(old);
        // All of it is in the ring, even if the look before came too early to see it.
        let old = old.saturating_mul(self.channels).min(self.samples.slots());
        let _ = self.samples.read_chunk(old).map(ReadChunk::commit_all);
        self.level = 0;
        self.run.start = flushed;
        self.run.taken = flushed;
        self.run.going = false;
    }
}

/// The volume, which moves to a new value over the length of a fade.
struct Volume {
    from: f32,
    goal: f32,
    /// How many of `steps` are left until the goal.
    left: usize,
    steps: usize,
}

impl Volume {
    fn new(steps: usize) -> Self {
        Self {
            from: 1.0,
            goal: 1.0,
            left: 0,
            steps,
        }
    }

    fn aim(&mut self, goal: f32) {
        if goal.to_bits() != self.goal.to_bits() {
            self.from = self.now();
            self.goal = goal;
            self.left = self.steps;
        }
    }

    fn now(&self) -> f32 {
        // Exactly the goal once no steps are left.
        self.goal + (self.from - self.goal) * ratio(self.left as u64, self.steps as u64)
    }

    fn next(&mut self) -> f32 {
        self.left = self.left.saturating_sub(1);
        self.now()
    }
}

#[cfg(test)]
mod tests {
    use rtrb::{Producer, RingBuffer};

    use super::*;
    use crate::Controls;

    /// 40 frames for a fade, and 40 of delay in the limiter. A frame lasts 125,000 ns.
    const RATE: u32 = 8_000;
    const FADE: usize = 40;
    const FRAME: i64 = 125_000;

    struct Rig {
        ring: Producer<f32>,
        renderer: Renderer,
        shared: Arc<Shared>,
        controls: Controls,
    }

    fn rig(channels: usize) -> Rig {
        let (ring, samples) = RingBuffer::new(1_000 * channels);
        let shared = Arc::new(Shared::default());
        Rig {
            ring,
            renderer: Renderer::new(RATE, channels, samples, shared.clone()),
            controls: Controls::new(shared.clone()),
            shared,
        }
    }

    impl Rig {
        fn write(&mut self, samples: &[f32]) {
            for sample in samples {
                self.ring.push(*sample).unwrap();
            }
        }

        fn render(&mut self, samples: usize, heard_at: i64) -> Vec<f32> {
            let mut out = vec![9.0; samples];
            self.renderer.render(&mut out, heard_at);
            out
        }

        fn run(&self) -> Run {
            self.shared.run.load().map(Run::from_words).unwrap()
        }
    }

    /// `count` different quiet samples from number `first` on.
    fn ramp(first: u16, count: u16) -> Vec<f32> {
        (first..first + count)
            .map(|n| f32::from(n) / 2_000.0)
            .collect()
    }

    #[test]
    fn samples_come_out_in_order_with_faded_ends() {
        let mut rig = rig(2);
        // Twice round the ring, so that frames also lie across its end.
        let input = ramp(0, 1_600);
        let mut out = Vec::new();
        rig.write(&input[..800]);
        out.extend(rig.render(400, 0));
        rig.write(&input[800..]);
        for _ in 0..13 {
            out.extend(rig.render(100, 0));
        }
        let sound = &out[2 * FADE..];
        for (n, (heard, sent)) in sound.chunks_exact(2).zip(input.chunks_exact(2)).enumerate() {
            let level = ratio((n + 1).min(FADE).min(799 - n) as u64, FADE as u64);
            assert_eq!(heard, [sent[0] * level, sent[1] * level], "{n}");
        }
        assert!(out[..2 * FADE].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_pause_fades_out_and_resumes_at_the_next_sample() {
        for piece in [16, 100] {
            let mut rig = rig(1);
            rig.write(&ramp(0, 900));
            rig.render(100, 0);
            assert_eq!(rig.run().taken, 100);
            assert!(rig.run().going);
            rig.controls.set_paused(true);
            let out: Vec<f32> = (0..20).flat_map(|_| rig.render(piece, 0)).collect();
            let run = rig.run();
            assert_eq!((run.start, run.taken, run.going), (0, 140, false));
            // The limiter still holds 40 loud frames, and then the fade comes out.
            assert_eq!(out[FADE - 1].to_bits(), ramp(99, 1)[0].to_bits());
            assert!(out[2 * FADE - 1..].iter().all(|x| *x == 0.0));
            rig.controls.set_paused(false);
            let out = rig.render(200, 0);
            let run = rig.run();
            assert_eq!((run.start, run.taken, run.going), (140, 340, true));
            assert_eq!(out[2 * FADE..], ramp(180, 120));
            assert_eq!(rig.controls.underruns(), 0);
        }
    }

    #[test]
    fn a_run_tells_when_its_last_frame_is_heard() {
        let mut rig = rig(1);
        rig.write(&ramp(0, 900));
        rig.render(100, 5);
        assert_eq!(rig.run().heard, 5 + 140 * FRAME);
        rig.controls.set_paused(true);
        rig.render(100, 1_000);
        assert_eq!(rig.run().heard, 1_000 + 80 * FRAME);
        // Nothing is taken any more, so nothing is published.
        rig.render(100, 2_000);
        assert_eq!(rig.run().heard, 1_000 + 80 * FRAME);
    }

    #[test]
    fn a_flush_fades_the_old_sound_and_plays_the_new() {
        // With old sound for the whole fade, and with less.
        for (old, piece) in [(500, 10), (500, 200), (120, 10), (120, 200)] {
            let mut rig = rig(2);
            rig.write(&vec![0.5; 2 * old]);
            rig.write(&[-0.25; 2 * 400]);
            rig.render(2 * 100, 0);
            rig.shared.flushed.store(old as u64, Ordering::Release);
            let out: Vec<f32> = (0..200 / piece)
                .flat_map(|_| rig.render(2 * piece, 0))
                .collect();
            let run = rig.run();
            let faded = FADE.min(old - 100);
            assert_eq!((run.start, run.going), (old as u64, true));
            assert_eq!(run.taken, (old + 200 - faded) as u64);
            let new = 2 * (FADE + faded);
            assert!(out[..new].iter().all(|x| *x >= 0.0), "{old} {piece}");
            assert!(out[new..].iter().all(|x| *x < 0.0), "{old} {piece}");
            assert_eq!(out[399].to_bits(), (-0.25_f32).to_bits());
            assert_eq!(rig.controls.underruns(), 0);
        }
    }

    #[test]
    fn a_flush_before_little_new_sound_plays_all_of_it() {
        let mut rig = rig(2);
        rig.write(&[0.5; 2 * 300]);
        rig.write(&[-0.25; 2 * 60]);
        rig.render(2 * 100, 0);
        rig.shared.flushed.store(300, Ordering::Release);
        rig.render(2 * 200, 0);
        assert_eq!((rig.run().start, rig.run().taken), (300, 360));
        assert_eq!(rig.ring.slots(), 2 * 1_000);
    }

    #[test]
    fn a_flush_with_nothing_left_to_drop_changes_nothing() {
        let mut rig = rig(1);
        rig.write(&[0.5; 400]);
        rig.render(100, 0);
        rig.shared.flushed.store(100, Ordering::Release);
        let out = rig.render(100, 0);
        assert!(out.iter().all(|x| x.to_bits() == 0.5_f32.to_bits()));
        assert_eq!((rig.run().start, rig.run().taken), (0, 200));
    }

    #[test]
    fn a_flush_while_paused_discards_and_stays_silent() {
        let mut rig = rig(1);
        rig.write(&[0.5; 500]);
        rig.controls.set_paused(true);
        rig.render(100, 0);
        assert_eq!(rig.run(), Run::default());
        rig.shared.flushed.store(500, Ordering::Release);
        rig.write(&[0.25; 400]);
        let out = rig.render(100, 7);
        assert!(out.iter().all(|x| *x == 0.0));
        let expected = Run {
            start: 500,
            taken: 500,
            heard: 7 + 40 * FRAME,
            going: false,
        };
        assert_eq!(rig.run(), expected);
        assert_eq!(rig.ring.slots(), 600);
    }

    #[test]
    fn an_empty_ring_fades_to_silence_and_counts_once() {
        for (ended, underruns) in [(false, 1), (true, 0)] {
            let mut rig = rig(1);
            // Waiting for the first sound is no underrun.
            rig.render(100, 0);
            assert_eq!(rig.controls.underruns(), 0);
            rig.write(&[0.5; 100]);
            rig.shared.ended.store(ended, Ordering::Release);
            let out = rig.render(200, 0);
            assert_eq!(out[FADE + 59].to_bits(), 0.5_f32.to_bits());
            assert!((out[FADE + 79] - 0.25).abs() < 0.01);
            assert!(out[FADE + 99..].iter().all(|x| *x == 0.0));
            rig.render(100, 0);
            assert_eq!(rig.controls.underruns(), underruns);
            let run = rig.run();
            assert_eq!((run.start, run.taken, run.going), (0, 100, false));
            rig.write(&[0.5; 100]);
            rig.render(50, 0);
            assert_eq!(rig.run().start, 100);
        }
    }

    #[test]
    fn the_volume_moves_over_a_fade() {
        let mut rig = rig(1);
        rig.write(&[0.5; 900]);
        rig.render(100, 0);
        rig.controls.set_gain(0.5);
        rig.render(20, 0);
        // A change on the way starts from where the volume is: 0.75.
        rig.controls.set_gain(0.25);
        let out = rig.render(200, 0);
        // The limiter's 40 frames come first: 20 at full volume and the 20 of the first change.
        for (n, volume) in [(19, 1.0), (39, 0.75), (40, 0.7375), (59, 0.5)] {
            let heard = out[n];
            assert!((heard - 0.5 * volume).abs() < 1e-4, "{n}: {heard}");
        }
        assert_eq!(out[79].to_bits(), 0.125_f32.to_bits());
        rig.controls.set_gain(4.0);
        let out = rig.render(400, 0);
        assert!(out.iter().all(|x| *x <= 1.0));
        assert!(out[399] > 0.99);
    }

    #[test]
    fn a_buffer_that_splits_a_frame_ends_in_silence() {
        let mut rig = rig(2);
        rig.write(&[0.5; 400]);
        assert_eq!(rig.render(5, 0)[4].to_bits(), 0);
        assert_eq!(rig.run().taken, 2);
        assert_eq!(rig.render(1, 0), [0.0]);
        assert_eq!(rig.run().taken, 2);
        assert!(rig.run().going);
    }

    #[test]
    fn a_volume_set_in_silence_counts_from_the_first_frame() {
        let mut rig = rig(1);
        rig.controls.set_gain(0.0);
        rig.write(&[0.5; 900]);
        assert!(rig.render(200, 0).iter().all(|x| *x == 0.0));
        // Also when it changes during a pause.
        rig.controls.set_gain(1.0);
        rig.render(200, 0);
        rig.controls.set_paused(true);
        rig.render(200, 0);
        rig.controls.set_gain(0.0);
        rig.controls.set_paused(false);
        assert!(rig.render(200, 0).iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_panic_becomes_silence_for_good() {
        let mut rig = rig(1);
        rig.write(&[0.5; 900]);
        rig.render(100, 0);
        rig.renderer.channels = 0;
        assert!(rig.render(100, 0).iter().all(|x| *x == 0.0));
        assert!(rig.controls.has_failed());
        rig.renderer.channels = 1;
        assert!(rig.render(100, 0).iter().all(|x| *x == 0.0));
        assert_eq!(rig.run().taken, 100);
        let rig = self::rig(1);
        rig.renderer.fail();
        assert!(rig.controls.has_failed());
    }

    #[test]
    fn rendering_does_not_allocate() {
        let mut rig = rig(2);
        rig.write(&[2.0; 1_600]);
        let mut out = vec![0.0; 100];
        let counted = allocation_counter::measure(|| {
            for step in 0..20 {
                rig.controls.set_paused(step == 5);
                rig.controls.set_gain(if step > 10 { 3.0 } else { 1.0 });
                rig.renderer.render(&mut out, 0);
            }
        });
        assert_eq!(counted.count_total, 0);
    }
}
