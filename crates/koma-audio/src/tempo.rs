//! Changes the playback speed and keeps the pitch (ADR-0040).
//!
//! WSOLA, waveform-similarity overlap-add: sound is laid down in blocks of one hop. Each block fades from the natural
//! continuation of the last block into the piece of source, near the place the speed asks for, that resembles that
//! continuation most. The waveform itself is never stretched, so the pitch stays.

use crate::num::{real, sample};

/// Samples that the similarity search adds up side by side, so that the compiler can use vector instructions.
const LANES: usize = 16;

/// A playback speed in thousandths of the normal speed, from a quarter to twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Speed(u16);

impl Speed {
    /// The normal speed.
    pub const NORMAL: Self = Self(1_000);

    /// A speed of `thousandths`, from 250 to 2,000; `None` outside.
    #[must_use]
    pub const fn new(thousandths: u16) -> Option<Self> {
        match thousandths {
            250..=2_000 => Some(Self(thousandths)),
            _ => None,
        }
    }

    /// The speed in thousandths of the normal speed.
    #[must_use]
    pub const fn thousandths(self) -> u16 {
        self.0
    }
}

/// A streaming speed changer over interleaved frames. At the normal speed the samples pass through unchanged and
/// without delay.
pub struct Tempo {
    channels: usize,
    /// Frames per block, and the length of each crossfade.
    hop: usize,
    /// How far from the wanted place the search looks, in frames.
    search: usize,
    /// The gain of the new piece at each frame of a crossfade.
    rise: Vec<f32>,
    speed: Speed,
    /// Source frames still needed, and the sum of each frame's channels, which the search compares.
    input: Vec<f32>,
    mono: Vec<f32>,
    /// The source frame at the start of `input`.
    origin: u64,
    /// The frame of `input` that continues the sound given out so far.
    next: usize,
    /// The place in `input` that the speed asks for, in thousandths of a frame.
    wanted: usize,
}

impl Tempo {
    /// A speed changer for `channels` channels at `rate` hertz, at the normal speed.
    #[must_use]
    pub fn new(rate: u32, channels: usize) -> Self {
        let rate = rate as usize;
        // 15 ms, in whole lanes, and 12 ms.
        let hop = (rate * 15 / 1_000 / LANES).max(1) * LANES;
        let search = rate * 12 / 1_000;
        let rise = (0..hop)
            .map(|n| sample(0.5 - 0.5 * (std::f64::consts::PI * real(n) / real(hop)).cos()))
            .collect();
        Self {
            channels: channels.max(1),
            hop,
            search,
            rise,
            speed: Speed::NORMAL,
            input: Vec::new(),
            mono: Vec::new(),
            origin: 0,
            next: 0,
            wanted: 0,
        }
    }

    /// Changes the speed from the next output frame on.
    pub fn set_speed(&mut self, speed: Speed) {
        if speed == Speed::NORMAL {
            // The normal speed goes on where the sound is, not where the old speed wanted to be.
            self.wanted = self.next * 1_000;
        }
        self.speed = speed;
    }

    /// The source frame that the speed asks the next output frame to play, counted from the start or the last reset. The
    /// sound itself can be up to one block and the search range away.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.origin + (self.wanted / 1_000) as u64
    }

    /// Takes `input` (whole frames) and appends what is ready to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.input.extend_from_slice(input);
        self.mono.extend(
            input
                .chunks_exact(self.channels)
                .map(|frame| frame.iter().sum::<f32>()),
        );
        self.play(out);
        self.forget();
    }

    /// Appends the rest of the sound, as after the source's last frame, and starts anew. At one speed the output is
    /// as long as the speed asks for, within one block.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        // A fast speed may already ask for a place past the end.
        let left = (self.mono.len() * 1_000).saturating_sub(self.wanted)
            / usize::from(self.speed.thousandths());
        let end = out.len() + left * self.channels;
        // Silence after the end gives the last blocks a full search range and a continuation.
        let frames = [self.mono.len(), self.search, self.hop, self.hop]
            .iter()
            .sum();
        self.mono.resize(frames, 0.0);
        self.input.resize(frames * self.channels, 0.0);
        self.play(out);
        out.truncate(end);
        self.reset();
    }

    /// Forgets the sound taken so far, as after a seek. The speed stays.
    pub fn reset(&mut self) {
        self.input.clear();
        self.mono.clear();
        self.origin = 0;
        self.next = 0;
        self.wanted = 0;
    }

    /// Gives out every block that can be made. A block waits until its whole search range is there, so the size of the
    /// pieces pushed does not change the result.
    fn play(&mut self, out: &mut Vec<f32>) {
        let frames = self.mono.len();
        if self.speed == Speed::NORMAL {
            out.extend_from_slice(&self.input[self.next * self.channels..]);
            self.next = frames;
            self.wanted = frames * 1_000;
            return;
        }
        let step = self.hop * usize::from(self.speed.thousandths());
        // A block moves `wanted` on by a quarter of its length or more, so there are never more blocks than this.
        for _ in 0..(4 * frames).div_ceil(self.hop) {
            let centre = (self.wanted + 500) / 1_000;
            let high = centre + self.search;
            if high.max(self.next) + self.hop > frames {
                return;
            }
            let best = self.most_similar(centre.saturating_sub(self.search), high, centre);
            self.crossfade(best, out);
            self.next = best + self.hop;
            self.wanted += step;
        }
    }

    /// The place from `low` to `high` whose next hop resembles the natural continuation most; `otherwise` when
    /// nothing resembles it, as in silence.
    fn most_similar(&self, low: usize, high: usize, otherwise: usize) -> usize {
        let natural = &self.mono[self.next..self.next + self.hop];
        let mut best = otherwise;
        let mut best_score = 0.0;
        for place in low..=high {
            let piece = &self.mono[place..place + self.hop];
            // A silent piece scores NaN, which is never greater.
            let score = dot(natural, piece) / dot(piece, piece).sqrt();
            if score > best_score {
                best_score = score;
                best = place;
            }
        }
        best
    }

    /// Appends one block: the natural continuation fades into the source from `place` on.
    fn crossfade(&self, place: usize, out: &mut Vec<f32>) {
        let hop = self.hop * self.channels;
        let old = &self.input[self.next * self.channels..][..hop];
        let new = &self.input[place * self.channels..][..hop];
        let frames = old
            .chunks_exact(self.channels)
            .zip(new.chunks_exact(self.channels));
        for ((old, new), rise) in frames.zip(&self.rise) {
            // `old + rise × (new − old)` gives exactly `old` where both are equal.
            out.extend(
                old.iter()
                    .zip(new)
                    .map(|(old, new)| old + rise * (new - old)),
            );
        }
    }

    /// Drops the source that no later block can use.
    fn forget(&mut self) {
        let keep = (self.wanted / 1_000)
            .saturating_sub(self.search)
            .min(self.next);
        self.input.drain(..keep * self.channels);
        self.mono.drain(..keep);
        self.origin += keep as u64;
        self.next -= keep;
        self.wanted -= keep * 1_000;
    }
}

/// The sum of the products of two pieces whose length is a multiple of [`LANES`].
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0_f32; LANES];
    for (a, b) in a.chunks_exact(LANES).zip(b.chunks_exact(LANES)) {
        for (sum, (a, b)) in sums.iter_mut().zip(a.iter().zip(b)) {
            *sum += a * b;
        }
    }
    sums.iter().sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A low rate, because the search is slow without optimisation.
    const RATE: u32 = 8_000;
    /// One hop and the search range at this rate.
    const HOP: usize = 112;
    const SEARCH: usize = 96;

    fn speed(thousandths: u16) -> Speed {
        Speed::new(thousandths).unwrap()
    }

    fn sine(hertz: f64, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|n| {
                let phase = std::f64::consts::TAU * hertz * real(n) / f64::from(RATE);
                sample(0.5 * phase.sin())
            })
            .collect()
    }

    /// Plays `input` (mono) at `speed`, pushed `piece` frames at a time.
    fn play(input: &[f32], speed: Speed, piece: usize) -> Vec<f32> {
        let mut tempo = Tempo::new(RATE, 1);
        tempo.set_speed(speed);
        let mut out = Vec::new();
        for part in input.chunks(piece) {
            tempo.push(part, &mut out);
        }
        tempo.finish(&mut out);
        out
    }

    /// The pitch in hertz, from the upward zero crossings of the middle of a tone.
    fn pitch(tone: &[f32]) -> f64 {
        let tone = &tone[400..tone.len() - 400];
        let crossings: Vec<f64> = (1..tone.len())
            .filter(|n| tone[n - 1] < 0.0 && tone[*n] >= 0.0)
            .map(|n| {
                let (before, after) = (f64::from(tone[n - 1]), f64::from(tone[n]));
                real(n) - after / (after - before)
            })
            .collect();
        let cycles = real(crossings.len() - 1);
        f64::from(RATE) * cycles / (crossings[crossings.len() - 1] - crossings[0])
    }

    /// The largest step between two neighbouring samples.
    fn steepest(tone: &[f32]) -> f32 {
        tone.windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn speeds_run_from_a_quarter_to_twice() {
        assert_eq!(Speed::new(249), None);
        assert_eq!(speed(250).thousandths(), 250);
        assert_eq!(speed(2_000).thousandths(), 2_000);
        assert_eq!(Speed::new(2_001), None);
        assert_eq!(Speed::new(1_000), Some(Speed::NORMAL));
    }

    #[test]
    fn the_normal_speed_copies_samples_without_delay() {
        let input = sine(440.0, 3_000);
        let mut tempo = Tempo::new(RATE, 2);
        let mut out = vec![0.75];
        for (count, part) in input.chunks(500).enumerate() {
            tempo.push(part, &mut out);
            assert_eq!(out.len(), 1 + (count + 1) * 500);
            assert_eq!(tempo.position(), (count as u64 + 1) * 250);
        }
        tempo.finish(&mut out);
        assert_eq!(out[1..], input);
    }

    #[test]
    fn the_pitch_stays_and_the_length_follows_the_speed() {
        // 20 samples per cycle: at this low rate a join between samples would shift other pitches.
        let input = sine(400.0, 8_000);
        for thousandths in [250, 500, 750, 1_001, 1_250, 1_500, 1_750, 2_000] {
            let out = play(&input, speed(thousandths), 300);
            let hertz = pitch(&out);
            assert!((hertz - 400.0).abs() < 0.4, "{thousandths}: {hertz} Hz");
            let expected = 8_000 * 1_000 / usize::from(thousandths);
            let off = out.len().abs_diff(expected);
            assert!(off < HOP / 4, "{thousandths}: {off} frames off");
        }
    }

    #[test]
    fn the_sound_goes_on_to_its_end() {
        let input = sine(400.0, 4_000);
        for (thousandths, quiet) in [(250, 3 * HOP), (500, HOP), (2_000, HOP)] {
            let out = play(&input, speed(thousandths), 300);
            let last = &out[out.len() - quiet - HOP..out.len() - quiet];
            assert!(last.iter().any(|x| x.abs() > 0.4), "{thousandths}");
        }
    }

    #[test]
    fn joins_do_not_click() {
        let input = sine(440.0, 8_000);
        let limit = steepest(&input) * 1.05;
        for thousandths in [250, 750, 1_250, 2_000] {
            let out = play(&input, speed(thousandths), 1_000);
            let step = steepest(&out);
            assert!(step < limit, "{thousandths}: {step}");
        }
    }

    #[test]
    fn the_size_of_the_pieces_does_not_matter() {
        // Short, and no single frames: a mutant that stops the progress repeats the search for every piece.
        let input: Vec<f32> = sine(330.0, 1_500)
            .iter()
            .zip(sine(95.0, 1_500))
            .map(|(a, b)| a * b)
            .collect();
        for thousandths in [400, 1_700] {
            let whole = play(&input, speed(thousandths), input.len());
            for piece in [13, 333, 1_000] {
                assert_eq!(play(&input, speed(thousandths), piece), whole);
            }
        }
    }

    #[test]
    fn the_speed_changes_without_a_break() {
        let input = sine(400.0, 12_000);
        let mut tempo = Tempo::new(RATE, 1);
        let mut out = Vec::new();
        for (part, thousandths) in input
            .chunks(2_000)
            .zip([1_000, 2_000, 1_000, 500, 1_500, 1_000])
        {
            let before = tempo.position();
            tempo.set_speed(speed(thousandths));
            let jump = usize::try_from(tempo.position().abs_diff(before)).unwrap();
            assert!(jump <= HOP + SEARCH, "{thousandths}: {jump} frames");
            tempo.push(part, &mut out);
        }
        assert_eq!(tempo.position(), 12_000);
        tempo.finish(&mut out);
        assert!(steepest(&out) < steepest(&input) * 1.05);
    }

    #[test]
    fn going_back_to_the_normal_speed_continues_the_waveform() {
        let input = sine(440.0, 5_000);
        let mut tempo = Tempo::new(RATE, 1);
        let mut out = Vec::new();
        tempo.set_speed(speed(1_500));
        tempo.push(&input[..4_000], &mut out);
        let before = out.len();
        tempo.set_speed(Speed::NORMAL);
        let at = usize::try_from(tempo.position()).unwrap();
        tempo.push(&input[4_000..], &mut out);
        assert_eq!(out[before..], input[at..]);
        assert_eq!(tempo.position(), 5_000);
    }

    #[test]
    fn the_position_follows_the_source() {
        let input = sine(440.0, 8_000);
        for thousandths in [250, 1_250, 2_000] {
            let mut tempo = Tempo::new(RATE, 1);
            tempo.set_speed(speed(thousandths));
            let mut out = Vec::new();
            for part in input.chunks(500) {
                tempo.push(part, &mut out);
                let expected = (out.len() * usize::from(thousandths) / 1_000) as u64;
                assert_eq!(tempo.position(), expected, "{thousandths}");
            }
            // No more than the search and one block wait inside.
            let inside = 8_000 - usize::try_from(tempo.position()).unwrap();
            assert!(inside < 2 * (HOP + SEARCH), "{thousandths}: {inside}");
        }
    }

    #[test]
    fn channels_stay_together() {
        let left = sine(440.0, 6_000);
        for thousandths in [500, 1_500] {
            let alone = play(&left, speed(thousandths), 6_000);
            let both: Vec<f32> = left.iter().flat_map(|x| [*x, 0.0]).collect();
            let mut tempo = Tempo::new(RATE, 2);
            tempo.set_speed(speed(thousandths));
            let mut out = Vec::new();
            for part in both.chunks(1_000) {
                tempo.push(part, &mut out);
            }
            tempo.finish(&mut out);
            let expected: Vec<f32> = alone.iter().flat_map(|x| [*x, 0.0]).collect();
            assert_eq!(out, expected, "{thousandths}");
        }
    }

    #[test]
    fn a_block_comes_out_once_its_search_range_is_there() {
        let input = sine(440.0, 1_000);
        let mut tempo = Tempo::new(RATE, 1);
        tempo.set_speed(speed(2_000));
        let mut out = Vec::new();
        tempo.push(&input[..SEARCH + HOP - 1], &mut out);
        assert_eq!(out.len(), 0);
        tempo.push(&input[SEARCH + HOP - 1..SEARCH + HOP], &mut out);
        assert_eq!(out.len(), HOP);
    }

    #[test]
    fn sound_already_played_is_forgotten() {
        let input = sine(440.0, 4_000);
        for (thousandths, kept) in [(1_000, SEARCH), (250, 3 * HOP), (2_000, 3 * HOP)] {
            let mut tempo = Tempo::new(RATE, 2);
            tempo.set_speed(speed(thousandths));
            let mut out = Vec::new();
            for part in input.chunks(100) {
                tempo.push(part, &mut out);
                assert!(tempo.mono.len() <= kept + 100, "{thousandths}");
                assert_eq!(tempo.input.len(), 2 * tempo.mono.len());
            }
        }
    }

    #[test]
    fn silence_stays_silent_and_keeps_its_length() {
        let out = play(&vec![0.0; 8_000], speed(2_000), 480);
        assert!(out.iter().all(|x| *x == 0.0));
        assert_eq!(out.len(), 4_000);
    }

    #[test]
    fn the_search_finds_the_most_similar_piece() {
        let mut tempo = Tempo::new(RATE, 1);
        let hop = sine(200.0, HOP);
        let mut input = vec![0.0; 5_000];
        input[..HOP].copy_from_slice(&hop);
        // A quieter copy at 2,000 is a better match than its louder, shifted or inverted versions.
        for (n, x) in hop.iter().enumerate() {
            input[2_000 + n] = 0.5 * x;
            input[3_000 + n] = -x;
        }
        tempo.mono = input;
        assert_eq!(tempo.most_similar(1_500, 3_500, 1_700), 2_000);
        assert_eq!(tempo.most_similar(2_000, 2_000, 9), 2_000);
        // Nothing but silence, or only the opposite wave: the wanted place.
        assert_eq!(tempo.most_similar(4_000, 4_100, 4_050), 4_050);
        assert_eq!(tempo.most_similar(3_000, 3_000, 2_990), 2_990);
    }

    #[test]
    fn short_sounds_are_played() {
        let input = sine(440.0, 300);
        assert_eq!(play(&input, Speed::NORMAL, 300), input);
        assert_eq!(play(&input, speed(2_000), 300).len(), 150);
        assert_eq!(play(&input, speed(500), 300).len(), 600);
        assert_eq!(play(&[], speed(500), 1), []);
    }

    #[test]
    fn reset_forgets_the_sound_and_keeps_the_speed() {
        let input = sine(440.0, 3_000);
        let fresh = play(&input, speed(1_250), 3_000);
        let mut tempo = Tempo::new(RATE, 1);
        tempo.set_speed(speed(1_250));
        let mut out = Vec::new();
        tempo.push(&sine(700.0, 2_000), &mut out);
        tempo.reset();
        assert_eq!(tempo.position(), 0);
        for _ in 0..2 {
            out.clear();
            tempo.push(&input, &mut out);
            tempo.finish(&mut out);
            assert_eq!(out, fresh);
        }
    }

    #[test]
    fn sizes_follow_the_sample_rate() {
        for (rate, hop, search) in [(48_000, 720, 576), (44_100, 656, 529), (0, 16, 0)] {
            let tempo = Tempo::new(rate, 1);
            assert_eq!((tempo.hop, tempo.search), (hop, search));
            assert_eq!(tempo.rise.len(), hop);
        }
    }

    #[test]
    fn the_product_sum_covers_every_lane() {
        let a: Vec<f32> = (1..=32u8).map(f32::from).collect();
        let b: Vec<f32> = (1..=32u8).map(|n| f32::from(n % 3)).collect();
        let expected: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
        assert_eq!(dot(&a, &b).to_bits(), expected.to_bits());
    }
}
