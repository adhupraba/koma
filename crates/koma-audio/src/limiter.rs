//! Keeps peaks at or below full scale, so that volume boost and the downmix never clip.
//!
//! The limiter looks 5 ms ahead: it delays the sound and lowers the gain before a peak arrives. The gain is the mean,
//! over the look-ahead, of the lowest gain any frame in that time needs. So when a peak comes out, every value in the mean is low
//! enough for it, and the gain moves in a ramp and not in a step. Gains are integers, so running sums never drift.

use std::collections::VecDeque;

use crate::num::{gain_for, ratio};

/// The gain 1.0.
const UNITY: u32 = 1 << 24;

/// A look-ahead limiter over interleaved frames. It does not allocate after it is made.
pub struct Limiter {
    channels: usize,
    /// The last `frames` frames of sound, as a ring that starts at `at`.
    sound: Vec<f32>,
    /// The eased gain of each of those frames, as a ring that starts at `at`, and their sum.
    gains: Vec<u32>,
    sum: u64,
    at: usize,
    /// Frames seen, which numbers the entries of `lowest`.
    seen: u64,
    /// The frames that can still be the lowest of the look-ahead, with their gains, rising from front to back.
    lowest: VecDeque<(u64, u32)>,
    /// The gain of the last frame before the mean, and how many frames it takes to rise.
    eased: u32,
    release: u32,
}

impl Limiter {
    /// A limiter for `channels` channels at `rate` hertz.
    #[must_use]
    pub fn new(rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        // 5 ms of look-ahead and 100 ms of release.
        let frames = (rate as usize / 200).max(1);
        Self {
            channels,
            sound: vec![0.0; frames * channels],
            gains: vec![UNITY; frames],
            sum: u64::from(UNITY) * frames as u64,
            at: 0,
            seen: 0,
            lowest: VecDeque::with_capacity(frames + 1),
            eased: UNITY,
            release: (rate / 10).max(1),
        }
    }

    /// How many frames later the sound comes out.
    #[must_use]
    pub fn delay(&self) -> usize {
        self.gains.len()
    }

    /// Replaces `samples` (whole frames) by the limited sound of [`Self::delay`] frames ago.
    pub fn process(&mut self, samples: &mut [f32]) {
        for frame in samples.chunks_exact_mut(self.channels) {
            self.step(frame);
        }
    }

    /// Takes one frame in and gives the oldest one out, at the mean of the gains since it came in.
    fn step(&mut self, frame: &mut [f32]) {
        let gain = ratio(self.sum, self.gains.len() as u64 * u64::from(UNITY));
        let needed = needed(frame);
        let held = &mut self.sound[self.at * self.channels..][..self.channels];
        for (new, old) in frame.iter_mut().zip(held) {
            let out = (*old * gain).clamp(-1.0, 1.0);
            // A sample that boost or mixing made infinite becomes silence.
            *old = if new.is_finite() { *new } else { 0.0 };
            *new = out;
        }
        let eased = self.ease(needed);
        let left = std::mem::replace(&mut self.gains[self.at], eased);
        self.sum = self.sum + u64::from(eased) - u64::from(left);
        self.at = (self.at + 1) % self.gains.len();
    }

    /// The lowest gain that the last look-ahead's frames need, rising slowly after a peak.
    fn ease(&mut self, needed: u32) -> u32 {
        // A frame with a higher gain than a later one can never be the lowest again.
        while self
            .lowest
            .pop_back_if(|(_, gain)| *gain >= needed)
            .is_some()
        {}
        self.lowest.push_back((self.seen, needed));
        let first = (self.seen + 1).saturating_sub(self.gains.len() as u64);
        let _ = self.lowest.pop_front_if(|(frame, _)| *frame < first);
        self.seen += 1;
        let floor = self.lowest.front().map_or(UNITY, |(_, gain)| *gain);
        let rise = (UNITY - self.eased).div_ceil(self.release);
        self.eased = (self.eased + rise).min(floor);
        self.eased
    }
}

/// The highest gain, up to 1.0, that keeps every sample of `frame` at or below full scale.
fn needed(frame: &[f32]) -> u32 {
    let peak = frame
        .iter()
        .filter(|sample| sample.is_finite())
        .fold(1.0_f32, |peak, sample| peak.max(sample.abs()));
    gain_for(peak, UNITY)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// 40 frames of look-ahead and 800 of release.
    const RATE: u32 = 8_000;
    const AHEAD: usize = 40;

    fn limit(input: &[f32], channels: usize, piece: usize) -> Vec<f32> {
        let mut limiter = Limiter::new(RATE, channels);
        let mut out = input.to_vec();
        for part in out.chunks_mut(piece * channels) {
            limiter.process(part);
        }
        out
    }

    #[test]
    fn quiet_sound_comes_out_unchanged_after_the_delay() {
        let input: Vec<f32> = (0..200u8)
            .map(|n| f32::from(n) / 199.0 * 2.0 - 1.0)
            .collect();
        assert_eq!(Limiter::new(RATE, 2).delay(), AHEAD);
        let out = limit(&input, 2, 7);
        assert!(out[..2 * AHEAD].iter().all(|x| *x == 0.0));
        assert_eq!(out[2 * AHEAD..], input[..200 - 2 * AHEAD]);
    }

    #[test]
    fn the_gain_is_down_when_the_peak_arrives_and_moves_in_a_ramp() {
        let mut input = vec![0.5; 400];
        input[100] = 4.0;
        let out = limit(&input, 1, 400);
        let peak = 100 + AHEAD;
        let loudest = out[peak];
        assert!((loudest - 1.0).abs() < 1e-5, "{loudest}");
        // Untouched until the peak comes into sight, then falling by a fortieth of the way at each frame.
        assert!(
            out[AHEAD..=100]
                .iter()
                .all(|x| x.to_bits() == 0.5_f32.to_bits())
        );
        for frame in 101..peak {
            let fall = out[frame - 1] - out[frame];
            assert!((fall - 0.375 / 40.0).abs() < 1e-4, "{frame}: {fall}");
        }
    }

    #[test]
    fn the_gain_returns_to_exactly_one() {
        let mut input = vec![0.5; 12_000];
        input[10] = 2.0;
        let out = limit(&input, 1, 12_000);
        // About 63 % of the way back after the release time.
        let back = (out[10 + 2 * AHEAD + 800] - 0.25) / 0.25;
        assert!((0.58..0.68).contains(&back), "{back}");
        let loud = out[10 + AHEAD + 1..]
            .iter()
            .position(|x| x.to_bits() == 0.5_f32.to_bits());
        assert!(loud.is_some_and(|frames| frames < 11_000), "{loud:?}");
        assert!(
            out[11_500..]
                .iter()
                .all(|x| x.to_bits() == 0.5_f32.to_bits())
        );
    }

    #[test]
    fn all_channels_share_one_gain() {
        let mut input = [0.5, -0.25].repeat(200);
        input[2 * 60] = -3.0;
        let out = limit(&input, 2, 200);
        let frames = out.chunks_exact(2).enumerate().skip(AHEAD);
        for (number, frame) in frames.filter(|(number, _)| *number != 60 + AHEAD) {
            assert!((frame[0] + 2.0 * frame[1]).abs() < 1e-6, "{number}");
        }
        assert!(out[2 * 90 + 1] > -0.25);
    }

    #[test]
    fn infinite_samples_become_silence() {
        let mut input = vec![0.5; 100];
        input[20] = f32::INFINITY;
        input[21] = f32::NAN;
        let out = limit(&input, 1, 100);
        let expected = |frame| if (20..22).contains(&frame) { 0.0 } else { 0.5 };
        for (frame, x) in out[AHEAD..].iter().enumerate() {
            assert!((x - expected(frame)).abs() < 1e-6, "{frame}: {x}");
        }
    }

    #[test]
    fn nothing_grows_while_it_runs() {
        let mut limiter = Limiter::new(RATE, 1);
        let room = limiter.lowest.capacity();
        for n in 0..500u16 {
            // Ever higher gains, so that no entry replaces another.
            limiter.process(&mut [4.0 - f32::from(n) / 200.0]);
            assert!(limiter.lowest.len() <= AHEAD);
        }
        assert_eq!(limiter.lowest.capacity(), room);
    }

    #[test]
    fn the_smallest_limiter_still_works() {
        let mut limiter = Limiter::new(0, 0);
        assert_eq!(limiter.delay(), 1);
        let mut sound = vec![2.0, 0.5, 0.0];
        limiter.process(&mut sound);
        assert_eq!(sound, [0.0, 1.0, 0.5]);
    }

    proptest! {
        #[test]
        fn nothing_passes_full_scale(
            input in prop::collection::vec(-4.0_f32..4.0, 1..400),
        ) {
            let out = limit(&input, 1, 400);
            prop_assert!(out.iter().all(|x| x.abs() <= 1.0));
            // The clamp only catches rounding: the gain alone already limits every sample.
            let mut limiter = Limiter::new(RATE, 1);
            for (n, x) in input.iter().enumerate() {
                let gain = f64::from(ratio(limiter.sum, AHEAD as u64 * u64::from(UNITY)));
                if n >= AHEAD {
                    prop_assert!(f64::from(input[n - AHEAD]).abs() * gain <= 1.000_001);
                }
                limiter.process(&mut [*x]);
            }
        }
    }
}
