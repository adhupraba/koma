//! Converts the source's sample rate to the device's.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler as _};

use crate::AudioError;
use crate::num::tame;

/// The sample rates Koma converts. The rate comes from the file, and the cost of a conversion depends on it (ADR-0026).
/// DSD512 decodes to 2,822,400 Hz.
pub const RATES: std::ops::RangeInclusive<u32> = 1_000..=3_000_000;

/// The least number of source frames, and of device frames, converted at a time. Fewer source frames cost more time;
/// fewer device frames make the filter too short and cut the treble.
const LEAST_IN: u32 = 1_024;
const LEAST_OUT: u32 = 256;

/// A streaming sample rate converter over interleaved frames. Equal rates pass the samples through unchanged. The
/// output has no start-up delay: its first frame is the source's first.
pub struct Resampler {
    from: u64,
    to: u64,
    channels: usize,
    /// `None` when the rates are equal.
    filter: Option<Fft<f32>>,
    /// Source samples that do not fill a chunk yet.
    waiting: Vec<f32>,
    /// One converted chunk.
    chunk: Vec<f32>,
    /// Filter output still to drop: its start-up delay.
    skip: usize,
    /// Frames taken in and given out since the start or the last reset.
    taken: u64,
    given: u64,
}

impl Resampler {
    /// A converter from the rate `from` to the rate `to`, both in hertz.
    ///
    /// # Errors
    /// [`AudioError::UnsupportedRate`] when a rate is outside [`RATES`], or without channels.
    pub fn new(from: u32, to: u32, channels: usize) -> Result<Self, AudioError> {
        let unsupported = AudioError::UnsupportedRate { from, to };
        if !RATES.contains(&from) || !RATES.contains(&to) || channels == 0 {
            return Err(unsupported);
        }
        let rate = workable_rate(from, to);
        let resampler = Self {
            from: u64::from(rate),
            to: u64::from(to),
            channels,
            filter: None,
            waiting: Vec::new(),
            chunk: Vec::new(),
            skip: 0,
            taken: 0,
            given: 0,
        };
        if from == to {
            return Ok(resampler);
        }
        let chunk = chunk_frames(rate, to) as usize;
        let (from, to) = (rate as usize, to as usize);
        Fft::new(from, to, chunk, channels, FixedSync::Both)
            .ok()
            .map(|filter| Self {
                chunk: vec![0.0; filter.output_frames_max() * channels],
                skip: filter.output_delay(),
                filter: Some(filter),
                ..resampler
            })
            .ok_or(unsupported)
    }

    /// Converts `input` (whole frames) and appends what is ready to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let Some(filter) = &self.filter else {
            out.extend_from_slice(input);
            return;
        };
        let size = filter.input_frames_next() * self.channels;
        self.waiting.extend(input.iter().copied().map(tame));
        self.taken += (input.len() / self.channels) as u64;
        let waiting = std::mem::take(&mut self.waiting);
        let chunks = waiting.chunks_exact(size);
        let rest = chunks.remainder().len();
        for chunk in chunks {
            self.convert(chunk, u64::MAX, out);
        }
        self.waiting = waiting;
        self.waiting.drain(..self.waiting.len() - rest);
    }

    /// Appends the rest of the sound, as after the source's last frame, and starts anew.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if let Some(filter) = &self.filter {
            let size = filter.input_frames_next() * self.channels;
            // Rounded to the nearest frame. The frames of 24 hours at 3 MHz times a rate still fit.
            let total = (self.taken * self.to + self.from / 2) / self.from;
            let mut last = std::mem::take(&mut self.waiting);
            // Less than a chunk waits, and the filter holds half a chunk back, so two chunks bring everything out.
            for _ in 0..2 {
                last.resize(size, 0.0);
                self.convert(&last, total, out);
                last.clear();
            }
            self.waiting = last;
        }
        self.reset();
    }

    /// Forgets the sound taken so far, as after a seek.
    pub fn reset(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.reset();
            self.skip = filter.output_delay();
        }
        self.waiting.clear();
        self.taken = 0;
        self.given = 0;
    }

    /// Converts one chunk and appends it without the start-up delay, up to `total` frames since the start.
    fn convert(&mut self, input: &[f32], total: u64, out: &mut Vec<f32>) {
        let channels = self.channels;
        let room = self.chunk.len() / channels;
        // The sizes are the filter's own, so none of these can fail; a failure would give silence, not a panic.
        let made = self
            .filter
            .as_mut()
            .zip(InterleavedSlice::new(input, channels, input.len() / channels).ok())
            .zip(InterleavedSlice::new_mut(&mut self.chunk, channels, room).ok())
            .and_then(|((filter, from), mut to)| {
                filter.process_into_buffer(&from, &mut to, None).ok()
            })
            .map_or(0, |(_, made)| made);
        let first = self.skip.min(made);
        self.skip -= first;
        let wanted = usize::try_from(total - self.given).unwrap_or(usize::MAX);
        let frames = (made - first).min(wanted);
        self.given += frames as u64;
        out.extend_from_slice(&self.chunk[first * channels..(first + frames) * channels]);
    }
}

/// The longest block of source frames. At 3 MHz and eight channels it converts within a few milliseconds.
const LONGEST_BLOCK: u32 = 65_536;

/// The source rate to compute with. Two rates with a small common divisor only convert in long blocks, which take time to
/// fill and memory. When a block would last more than a quarter of a second or pass [`LONGEST_BLOCK`], the source rate is rounded
/// to 10 Hz, or to 100 Hz where 10 Hz could still need longer blocks: 44,101 Hz plays as 44,100 Hz. The writer's timestamps
/// correct the tiny drift.
pub(crate) fn workable_rate(from: u32, to: u32) -> u32 {
    if block_frames(from, to) <= LONGEST_BLOCK.min(from / 4) {
        return from;
    }
    let step = if from <= 5 * LONGEST_BLOCK { 10 } else { 100 };
    (from + step / 2) / step * step
}

/// The smallest even number of source frames that converts to whole device frames. The filter's centre lies on a frame
/// only for an even block; with an odd one `rubato` 5.1.1's `output_delay` is half a source frame too long (measured
/// 2026-12-12 at 44.1 to 48 kHz).
fn block_frames(from: u32, to: u32) -> u32 {
    // The divisor divides `from`, so nothing is rounded here.
    2 * from.div_ceil(common_divisor(from, to))
}

/// The number of source frames to convert at a time: whole blocks, and no fewer frames than the filter needs.
fn chunk_frames(from: u32, to: u32) -> u32 {
    let blocks = LEAST_IN
        .div_ceil(block_frames(from, to))
        .max(LEAST_OUT.div_ceil(block_frames(to, from)));
    blocks * block_frames(from, to)
}

/// The greatest number that divides both.
fn common_divisor(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { common_divisor(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sine at `hertz` with amplitude 0.5 on channel 0 and its negative on channel 1.
    fn sine(hertz: f64, rate: u32, frames: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|n| {
                #[expect(clippy::cast_precision_loss, reason = "frame numbers of a short test")]
                let phase = std::f64::consts::TAU * hertz * n as f64 / f64::from(rate);
                #[expect(clippy::cast_possible_truncation, reason = "a sample is an f32")]
                let sample = (phase.sin() * 0.5) as f32;
                [sample, -sample]
            })
            .collect()
    }

    fn resampler(from: u32, to: u32, channels: usize) -> Resampler {
        // No filter is larger than DSD needs. Checked first, because a huge one takes the tests many seconds.
        let rate = workable_rate(from, to);
        assert!(RATES.contains(&rate), "{from} to {to}: {rate} Hz");
        let chunk = chunk_frames(rate, to);
        assert!(chunk < 20_000, "{from} to {to}: {chunk} frames");
        Resampler::new(from, to, channels).unwrap()
    }

    fn convert(from: u32, to: u32, input: &[f32], piece: usize) -> Vec<f32> {
        let mut resampler = resampler(from, to, 2);
        let mut out = Vec::new();
        for part in input.chunks(piece * 2) {
            resampler.push(part, &mut out);
        }
        resampler.finish(&mut out);
        out
    }

    #[test]
    fn equal_rates_copy_the_samples() {
        let input = sine(1_000.0, 48_000, 500);
        let mut resampler = resampler(48_000, 48_000, 2);
        let mut out = vec![7.0];
        resampler.push(&input, &mut out);
        assert_eq!(out[1..], input);
        resampler.finish(&mut out);
        resampler.reset();
        assert_eq!(out.len(), 1 + input.len());
    }

    #[test]
    fn a_sine_keeps_its_pitch_phase_and_length() {
        for (from, to) in [
            (44_100, 48_000),
            (96_000, 48_000),
            (32_000, 44_100),
            (48_000, 192_000),
        ] {
            let out = convert(from, to, &sine(1_000.0, from, from as usize / 5), 700);
            let expected = sine(1_000.0, to, to as usize / 5);
            assert_eq!(out.len(), expected.len(), "{from} to {to}");
            // The filter smears the cut at both ends of the clip, so those are left out.
            let edge = to as usize / 10;
            let worst = out[edge..out.len() - edge]
                .iter()
                .zip(&expected[edge..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.0005, "{from} to {to}: {worst}");
        }
    }

    #[test]
    fn chunks_hold_whole_even_blocks_and_enough_frames() {
        assert_eq!(chunk_frames(44_100, 48_000), 1_176); // 4 × 2 × 147
        assert_eq!(chunk_frames(48_000, 44_100), 1_280); // 4 × 2 × 160
        assert_eq!(chunk_frames(96_000, 48_000), 1_024); // 256 × 2 × 2
        assert_eq!(chunk_frames(2_822_400, 48_000), 15_288); // 26 × 2 × 294, which give 260
    }

    #[test]
    fn rates_with_long_blocks_are_rounded() {
        for (from, to, rate) in [
            (44_100, 48_000, 44_100),
            (44_056, 48_000, 44_056), // a block of exactly a quarter of a second
            (44_101, 48_000, 44_100),
            (22_055, 48_000, 22_060),
            (327_679, 48_000, 327_680),
            (327_681, 48_000, 327_700),
            (2_999_992, 48_000, 3_000_000), // a block of 749,998 frames is shorter than a quarter of a second
            (1_001, 192_000, 1_000),
        ] {
            assert_eq!(workable_rate(from, to), rate, "{from} to {to}");
        }
        // Sound comes out after less than half a second, and the length follows the rounded rate.
        let mut resampler = resampler(44_101, 48_000, 1);
        let mut out = Vec::new();
        resampler.push(&vec![0.25; 20_000], &mut out);
        assert!(out.len() > 10_000);
        resampler.finish(&mut out);
        assert_eq!(out.len(), 21_769);
    }

    #[test]
    fn high_rates_keep_the_treble() {
        for from in [352_800, 705_600, 2_822_400] {
            let out = convert(
                from,
                48_000,
                &sine(20_000.0, from, from as usize / 10),
                9_000,
            );
            let middle = &out[1_200..3_600];
            let power: f32 = middle.iter().map(|x| x * x).sum::<f32>() / 2_400.0;
            // A sine of amplitude 0.5 has a power of 0.125; 1 % less is 0.04 dB.
            assert!((power - 0.125).abs() < 0.00125, "{from}: {power}");
        }
    }

    #[test]
    fn wild_samples_do_not_break_the_filter() {
        for wild in [1e37, f32::MAX, f32::NAN, f32::NEG_INFINITY] {
            let out = convert(44_100, 48_000, &vec![wild; 6_000], 3_000);
            assert!(out.iter().all(|x| x.is_finite()), "{wild}");
        }
    }

    #[test]
    fn the_length_is_rounded_to_the_nearest_frame() {
        for (from, to, frames, expected) in [
            (44_100, 48_000, 1, 1),
            (48_000, 44_100, 1, 1),
            (96_000, 48_000, 3, 2),
            (192_000, 48_000, 1, 0),
            (44_100, 48_000, 5_000, 5_442),
            (44_100, 48_000, 0, 0),
        ] {
            let out = convert(from, to, &vec![0.25; frames * 2], 300);
            assert_eq!(out.len(), expected * 2, "{frames} frames, {from} to {to}");
        }
    }

    #[test]
    fn the_size_of_the_pieces_does_not_matter() {
        let input = sine(440.0, 44_100, 6_000);
        let whole = convert(44_100, 48_000, &input, 6_000);
        for piece in [1, 333, 1_029, 4_000] {
            assert_eq!(convert(44_100, 48_000, &input, piece), whole);
        }
    }

    #[test]
    fn sound_comes_out_while_it_goes_in() {
        let mut resampler = resampler(44_100, 48_000, 2);
        let mut out = Vec::new();
        resampler.push(&sine(440.0, 44_100, 4_410), &mut out);
        // 100 ms went in; at most one chunk and the filter's delay may still be inside.
        let frames = out.len() / 2;
        assert!(frames > 4_800 - 2 * 1_280, "{frames}");
    }

    #[test]
    fn reset_and_finish_start_anew() {
        let input = sine(440.0, 44_100, 3_000);
        let fresh = convert(44_100, 48_000, &input, 3_000);
        let mut resampler = resampler(44_100, 48_000, 2);
        let mut out = Vec::new();
        resampler.push(&sine(900.0, 44_100, 2_500), &mut out);
        resampler.reset();
        for _ in 0..2 {
            out.clear();
            resampler.push(&input, &mut out);
            resampler.finish(&mut out);
            assert_eq!(out, fresh);
        }
    }

    #[test]
    fn impossible_rates_are_refused() {
        for (from, to, channels) in [
            (999, 48_000, 2),
            (48_000, 999, 2),
            (3_000_001, 48_000, 2),
            (48_000, 3_000_001, 2),
            (48_000, 48_000, 0),
        ] {
            let error = Resampler::new(from, to, channels).err();
            assert_eq!(error, Some(AudioError::UnsupportedRate { from, to }));
        }
        for rate in [1_000, 3_000_000] {
            assert!(Resampler::new(rate, rate, 1).is_ok());
        }
    }
}
