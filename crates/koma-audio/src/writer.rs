//! The writer, on the audio decode thread: turns decoded blocks into device frames, fills the ring, and marks which media
//! time each frame carries.
//!
//! Timestamps from files round, drift, jump and lie. The writer keeps the sound whole and moves the clock when the difference
//! is small, and fills or cuts when it is not (step 4 design, "Sound that does not cover the picture").

use std::iter::repeat;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use koma_core::{ChannelPosition, MediaTime};
use rtrb::{Producer, RingBuffer};

use crate::clock::{ClockReader, Marker, SLOTS};
use crate::num::{frames, nanos, ratio};
use crate::resample::workable_rate;
use crate::shared::{Controls, Run, Shared};
use crate::{AudioError, Mixer, Renderer, Resampler, Speed, Tempo};

/// Timestamps this close to the expected time are rounding: 5 ms.
const ROUNDING: u64 = 5_000_000;

/// Up to here the sound plays on and the clock moves: 20 ms.
const DRIFT: u64 = 20_000_000;

/// Up to here a difference is believed at once: 2 s.
const GAP: u64 = 2_000_000_000;

/// For how long later timestamps must agree with a larger one: 200 ms.
const PROOF: i64 = 200_000_000;

/// How many frames of silence are made at a time.
const SILENCE: u64 = 1_024;

/// What the output device takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceFormat {
    /// Frames per second.
    pub rate: u32,
    /// The speaker of each channel.
    pub layout: Vec<ChannelPosition>,
}

/// The parts of one output: the writer fills what the renderer plays, and the others watch and control it.
#[must_use]
pub fn pipe(format: &DeviceFormat) -> (Writer, Renderer, ClockReader, Controls) {
    // A rate of zero would divide by zero.
    let format = DeviceFormat {
        rate: format.rate.max(1),
        layout: format.layout.clone(),
    };
    let channels = format.layout.len().max(1);
    let shared = Arc::new(Shared::default());
    // 200 ms.
    let room = (format.rate as usize / 5).max(1) * channels;
    let rate = format.rate;
    let (ring, samples) = RingBuffer::new(room);
    (
        Writer::new(format, ring, shared.clone()),
        Renderer::new(rate, channels, samples, shared.clone()),
        ClockReader::new(rate, shared.clone()),
        Controls::new(shared),
    )
}

/// The sound as the decoder gives it.
struct Source {
    mixer: Mixer,
    resampler: Resampler,
    /// The rate the resampler computes with.
    rate: u32,
    channels: usize,
    /// The media time of its first frame, and the frames fed since.
    start: i64,
    fed: u64,
    /// How many frames are left of the fade after a break.
    joining: usize,
}

impl Source {
    /// The media time up to which sound was fed.
    fn end(&self) -> i64 {
        self.start.saturating_add(nanos(self.fed, self.rate))
    }

    /// The length of a fade: 5 ms.
    fn fade(&self) -> usize {
        (self.rate as usize / 200).max(1)
    }
}

/// How far the end of the sound has come.
enum End {
    /// More sound may follow.
    Open,
    /// The sound ended. Silence follows up to the media time, if one is given.
    Until(Option<i64>),
    /// The silence is fed, and the stages still hold some sound.
    Closing,
    /// Everything is made.
    Closed,
}

/// Fills the ring. Use it from one thread.
pub struct Writer {
    format: DeviceFormat,
    ring: Producer<f32>,
    shared: Arc<Shared>,
    source: Option<Source>,
    tempo: Tempo,
    speed: Speed,
    mixed: Vec<f32>,
    /// The last frame mixed, and the one the sound fades over from after a break, also from one source to the next.
    last: Vec<f32>,
    before: Vec<f32>,
    resampled: Vec<f32>,
    /// Device samples that wait for room in the ring.
    ready: Vec<f32>,
    written: u64,
    epoch: u32,
    /// The media time of the first frame that went into the tempo stage since the flush.
    base: i64,
    /// The number of the next marker.
    number: u64,
    /// Frames of silence to feed before `held`.
    silence: Option<NonZeroU64>,
    quiet: Vec<f32>,
    /// Source samples that wait behind the silence or for proof.
    held: Vec<f32>,
    /// The timestamp of the first block in `held`, when it jumped so far that later ones must agree with it.
    doubt: Option<i64>,
    /// Whether no block came since the flush.
    first: bool,
    /// How much was cut since the last sound, in nanoseconds. An overlap can span several blocks.
    cut: i64,
    /// Added to the source's timestamps.
    shift: i64,
    end: End,
}

impl Writer {
    fn new(format: DeviceFormat, ring: Producer<f32>, shared: Arc<Shared>) -> Self {
        Self {
            tempo: Tempo::new(format.rate, format.layout.len()),
            last: vec![0.0; format.layout.len()],
            before: vec![0.0; format.layout.len()],
            format,
            ring,
            shared,
            source: None,
            speed: Speed::NORMAL,
            mixed: Vec::new(),
            resampled: Vec::new(),
            ready: Vec::new(),
            written: 0,
            epoch: 0,
            base: 0,
            number: 1,
            silence: None,
            quiet: Vec::new(),
            held: Vec::new(),
            doubt: None,
            first: true,
            cut: 0,
            shift: 0,
            end: End::Open,
        }
    }

    /// Says what the next blocks look like: their rate, their channel count, and the speakers the decoder names, which may be fewer.
    /// Call it when [`Self::drain`] returned `true`.
    ///
    /// # Errors
    /// [`AudioError::UnsupportedRate`] when the rate cannot be converted to the device's. The source before stays in use.
    pub fn set_source(
        &mut self,
        rate: u32,
        channels: usize,
        positions: &[ChannelPosition],
    ) -> Result<(), AudioError> {
        let resampler = Resampler::new(rate, self.format.rate, self.format.layout.len())?;
        let named = positions.iter().copied();
        let positions: Vec<_> = named
            .chain(repeat(ChannelPosition::Unknown))
            .take(channels)
            .collect();
        // Held sound cannot wait for proof any longer: it is in the old source's format. At the start it is dropped,
        // because it may belong seconds later.
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.end() == self.base)
        {
            self.doubt = None;
            self.held.clear();
        }
        self.play_held();
        let rate = workable_rate(rate, self.format.rate);
        let mut start = self.base;
        let mut joining = 0;
        if let Some(old) = &mut self.source {
            start = old.end();
            joining = frames(nanos(old.joining as u64, old.rate), rate);
            self.resampled.clear();
            old.resampler.finish(&mut self.resampled);
            self.tempo.push(&self.resampled, &mut self.ready);
        }
        self.source = Some(Source {
            mixer: Mixer::new(&positions, &self.format.layout),
            resampler,
            rate,
            channels: channels.max(1),
            start,
            fed: 0,
            joining: usize::try_from(joining).unwrap_or(0),
        });
        Ok(())
    }

    /// Changes the speed of what is written from now on.
    pub fn set_speed(&mut self, speed: Speed) {
        let changed = speed != self.speed;
        self.speed = speed;
        self.tempo.set_speed(speed);
        // Before the first flush there is nothing to mark, and after the end nothing follows.
        if changed && self.number > 1 && !matches!(self.end, End::Closed) {
            self.mark();
            self.drain();
        }
    }

    /// Drops everything not yet heard. The sound written next is of `epoch` and starts at `media`.
    pub fn flush(&mut self, epoch: u32, media: MediaTime) {
        self.shared.ended.store(false, Ordering::Release);
        self.tempo.reset();
        self.ready.clear();
        self.held.clear();
        self.silence = None;
        self.doubt = None;
        self.first = true;
        self.cut = 0;
        self.shift = 0;
        self.end = End::Open;
        self.epoch = epoch;
        self.base = media.as_nanos();
        if let Some(source) = &mut self.source {
            source.resampler.reset();
            source.start = self.base;
            source.fed = 0;
            source.joining = 0;
        }
        self.last.fill(0.0);
        // The marker first: once the callback knows of the flush, the clock must find the new place.
        let (number, marker) = self.mark();
        self.shared.markers.keep(number, marker);
        self.shared.flushed.store(self.written, Ordering::Release);
        self.drain();
    }

    /// Takes a decoded block of whole frames with its timestamp, if it has one. Call it when [`Self::drain`] returned `true`;
    /// without a source the block is dropped.
    pub fn write(&mut self, samples: &[f32], media: Option<MediaTime>) {
        let Some(source) = &self.source else {
            return;
        };
        let block = samples.len() / source.channels;
        let samples = &samples[..block * source.channels];
        let media = media.map(MediaTime::as_nanos);
        let length = nanos(block as u64, source.rate);
        if let Some(start) = self.doubt {
            let next = start.saturating_add(self.held_length());
            let stamp = media.map_or(next, |media| media.saturating_add(self.shift));
            if stamp.abs_diff(next) <= DRIFT {
                self.held.extend_from_slice(samples);
                self.weigh();
                return;
            }
            // The jump was wrong. What was held plays on, and this block is looked at afresh.
            self.play_held();
        }
        self.place(samples, media, length);
        self.drain();
    }

    /// Says that the sound is over. Silence follows up to the media time `until`, if one is given.
    pub fn finish(&mut self, until: Option<MediaTime>) {
        let until = until.map(MediaTime::as_nanos);
        // Nothing can prove a jump any more, so it only counts when the sound then still starts in time.
        if self.doubt > until {
            self.play_held();
        }
        self.believe();
        self.end = End::Until(until);
        self.drain();
    }

    /// Moves what is ready into the ring. Returns whether everything written so far has gone there. If not, call it again
    /// once the callback has made room.
    pub fn drain(&mut self) -> bool {
        while self.publish() {
            if let Some(silence) = self.silence.take() {
                self.feed_silence(silence.get());
            } else {
                match self.end {
                    End::Open => return true,
                    End::Until(until) => {
                        self.end = End::Closing;
                        let until = until.unwrap_or(i64::MIN);
                        self.wait_until(until);
                    }
                    End::Closing => {
                        self.end = End::Closed;
                        self.resampled.clear();
                        if let Some(source) = &mut self.source {
                            source.resampler.finish(&mut self.resampled);
                        }
                        self.tempo.push(&self.resampled, &mut self.ready);
                        self.tempo.finish(&mut self.ready);
                    }
                    End::Closed => {
                        self.shared.ended.store(true, Ordering::Release);
                        return true;
                    }
                }
            }
        }
        false
    }

    /// How long the sound that is made but not yet taken by the callback plays. Sound dropped by a flush does not count.
    #[must_use]
    pub fn buffered(&self) -> Duration {
        let channels = self.ring_channels();
        let in_ring = (self.ring.buffer().capacity() - self.ring.slots()) / channels;
        let since_flush = self.written - self.shared.flushed.load(Ordering::Relaxed);
        let frames = since_flush.min(in_ring as u64) + (self.ready.len() / channels) as u64;
        Duration::from_nanos(nanos(frames, self.format.rate).unsigned_abs())
    }

    /// Puts a block where its timestamp says.
    fn place(&mut self, samples: &[f32], media: Option<i64>, length: i64) {
        let end = self.source.as_ref().map_or(self.base, Source::end);
        let fits = |stamp: i64| stamp.abs_diff(end) <= GAP;
        // After a spell of wrong timestamps the track's own ones are right again.
        if media.is_some_and(|media| fits(media) && !fits(media.saturating_add(self.shift))) {
            self.shift = 0;
        }
        let stamp = media.map_or(end, |media| media.saturating_add(self.shift));
        let late = stamp.saturating_sub(end);
        let first = std::mem::replace(&mut self.first, false);
        let cut = std::mem::take(&mut self.cut);
        match late.unsigned_abs() {
            size if late.is_negative() && size <= GAP && (size > DRIFT || cut > 0) => {
                self.cut_overlap(late.saturating_neg(), samples, cut, length);
            }
            size if size <= ROUNDING => self.feed(samples),
            size if size <= DRIFT => {
                // Without a marker a later block tries again.
                if self.has_room(SLOTS / 2) {
                    self.base = self.base.saturating_add(late);
                    self.source
                        .iter_mut()
                        .for_each(|source| source.start = source.start.saturating_add(late));
                    self.mark();
                }
                self.feed(samples);
            }
            size if size > GAP || first => {
                self.held.extend_from_slice(samples);
                self.doubt = Some(stamp);
                self.weigh();
            }
            _ => {
                self.held.extend_from_slice(samples);
                self.wait_until(stamp);
            }
        }
    }

    /// Feeds a block without its first `early` nanoseconds, which overlap the sound before; `cut` of them are cut already.
    /// No overlap is longer than [`GAP`]: beyond it the timestamps are wrong, and the sound plays on.
    fn cut_overlap(&mut self, early: i64, samples: &[f32], cut: i64, length: i64) {
        if cut.unsigned_abs() >= GAP {
            self.cut = cut;
            self.feed(samples);
            return;
        }
        self.break_off();
        let old = self.source.as_ref().map_or(0, |source| {
            let early = usize::try_from(frames(early, source.rate)).unwrap_or(usize::MAX);
            early.saturating_mul(source.channels).min(samples.len())
        });
        if old == samples.len() {
            self.cut = cut.saturating_add(length);
        }
        self.feed(&samples[old..]);
    }

    /// Feeds silence up to the media time `until`, and then what is held.
    fn wait_until(&mut self, until: i64) {
        if let Some(source) = &self.source {
            let silence = frames(until.saturating_sub(source.end()), source.rate);
            self.silence = NonZeroU64::new(silence);
        }
        self.break_off();
        if self.silence.is_none() {
            self.feed_held();
        }
    }

    /// How long the held sound lasts.
    fn held_length(&self) -> i64 {
        let length =
            |source: &Source| nanos((self.held.len() / source.channels) as u64, source.rate);
        self.source.as_ref().map_or(0, length)
    }

    /// Believes the held blocks' timestamps once they agree for long enough.
    fn weigh(&mut self) {
        if self.held_length() >= PROOF {
            self.believe();
        }
        self.drain();
    }

    /// Follows the held blocks' timestamps: forwards with silence, backwards by shifting them.
    fn believe(&mut self) {
        if let (Some(start), Some(source)) = (self.doubt.take(), &self.source) {
            let early = source.end().saturating_sub(start);
            self.shift = self.shift.saturating_add(early.max(0));
            self.wait_until(start);
        }
    }

    /// Plays what is held without a break, whatever its timestamps say.
    fn play_held(&mut self) {
        self.doubt = None;
        self.feed_held();
    }

    fn feed_held(&mut self) {
        let mut held = std::mem::take(&mut self.held);
        self.feed(&held);
        held.clear();
        self.held = held;
    }

    /// Feeds some of `silence` frames, and what is held after the last of them.
    fn feed_silence(&mut self, silence: u64) {
        let count = silence.min(SILENCE);
        self.silence = NonZeroU64::new(silence - count);
        let channels = self.source.as_ref().map_or(1, |source| source.channels);
        let mut quiet = std::mem::take(&mut self.quiet);
        quiet.resize(usize::try_from(count).unwrap_or(0) * channels, 0.0);
        self.feed(&quiet);
        self.quiet = quiet;
        if self.silence.is_none() {
            self.break_off();
            self.feed_held();
        }
    }

    /// Lets the next frames fade over from the last one, because they do not continue it.
    fn break_off(&mut self) {
        self.before.copy_from_slice(&self.last);
        self.source
            .iter_mut()
            .for_each(|source| source.joining = source.fade());
    }

    /// Sends source frames through the stages.
    fn feed(&mut self, samples: &[f32]) {
        if let Some(source) = &mut self.source {
            source.fed += (samples.len() / source.channels) as u64;
            self.mixed.clear();
            source.mixer.mix(samples, &mut self.mixed);
            let channels = self.last.len().max(1);
            let fade = source.fade() as u64;
            let joined = self.mixed.chunks_exact_mut(channels).take(source.joining);
            for frame in joined {
                source.joining -= 1;
                let share = ratio(source.joining as u64, fade);
                for (sample, before) in frame.iter_mut().zip(&self.before) {
                    *sample += (before - *sample) * share;
                }
            }
            if let Some(last) = self.mixed.chunks_exact(channels).next_back() {
                self.last.copy_from_slice(last);
            }
            self.resampled.clear();
            source.resampler.push(&self.mixed, &mut self.resampled);
            self.tempo.push(&self.resampled, &mut self.ready);
        }
    }

    /// Marks the media time of the next frame to be made.
    ///
    /// In a full table the newest marker gives way, because waiting for a place could take for ever: without sound, no
    /// marker grows old. The clock can then be off until it reaches the new one.
    fn mark(&mut self) -> (u64, Marker) {
        let waiting = self.ready.len() / self.ring_channels();
        let marker = Marker {
            epoch: self.epoch,
            frame: self.written + waiting as u64,
            media: self
                .base
                .saturating_add(nanos(self.tempo.position(), self.format.rate)),
            speed: self.speed.thousandths(),
        };
        if !self.has_room(SLOTS) {
            self.number -= 1;
        }
        let number = self.number;
        self.shared.markers.add(number, marker);
        self.number += 1;
        (number, marker)
    }

    /// Whether a marker can be added while at most `places` are in use.
    fn has_room(&self, places: u64) -> bool {
        // Without a run to go by, only unused places count.
        let run = self.shared.run.load().map(Run::from_words);
        let markers = &self.shared.markers;
        markers.has_room(
            self.number,
            places,
            run.unwrap_or_default(),
            self.format.rate,
        )
    }

    /// Moves samples to the ring. Returns whether none are left.
    fn publish(&mut self) -> bool {
        let channels = self.ring_channels();
        let count = self.ready.len().min(self.ring.slots()) / channels * channels;
        let moved = self
            .ring
            .write_chunk_uninit(count)
            .map_or(0, |chunk| chunk.fill_from_iter(self.ready.drain(..count)));
        self.written += (moved / channels) as u64;
        self.shared.written.store(self.written, Ordering::Release);
        self.ready.is_empty()
    }

    fn ring_channels(&self) -> usize {
        self.format.layout.len().max(1)
    }
}

#[cfg(test)]
mod tests {
    use std::iter::repeat_n;

    use ChannelPosition::{FrontCentre, FrontLeft, FrontRight};

    use super::*;

    const RATE: u32 = 8_000;
    const FRAME: i64 = 125_000;
    /// The device's delay, in frames.
    const LATENCY: i64 = 100;

    /// One output with a simulated device. Samples carry their media time: frame `n` has the value `n / 2^20`.
    struct Rig {
        writer: Writer,
        renderer: Renderer,
        clock: ClockReader,
        controls: Controls,
        now: i64,
        /// Each frame heard: its value as a media frame, and what the clock said, in frames.
        heard: Vec<(f32, Option<(u32, i64)>)>,
    }

    fn time(frames: i64) -> MediaTime {
        MediaTime::from_nanos(frames * FRAME)
    }

    /// A mono device and a mono source at the same rate.
    fn rig() -> Rig {
        let format = DeviceFormat {
            rate: RATE,
            layout: vec![FrontCentre],
        };
        let (mut writer, renderer, clock, controls) = pipe(&format);
        // Everything below takes far too long with a smaller ring.
        assert_eq!(writer.ring.slots(), 1_600);
        writer.set_source(RATE, 1, &[FrontCentre]).unwrap();
        Rig {
            writer,
            renderer,
            clock,
            controls,
            now: 0,
            heard: Vec::new(),
        }
    }

    fn sound(first: i64, count: i64) -> Vec<f32> {
        (first..first + count)
            .map(|n| i32::try_from(n).map_or(0.0, |n| ratio(n.unsigned_abs().into(), 1 << 20)))
            .collect()
    }

    impl Rig {
        fn tick(&mut self) {
            let mut out = [0.0; 80];
            let at = self.now + LATENCY;
            self.renderer.render(&mut out, at * FRAME);
            for (value, at) in out.into_iter().zip(at..) {
                let position = self.clock.position(at * FRAME);
                let position = position.map(|p| (p.epoch, p.media.as_nanos() / FRAME));
                self.heard.push((value * 1_048_576.0, position));
            }
            self.now += 80;
        }

        fn settle(&mut self) {
            let mut turns = 0;
            while !self.writer.drain() {
                self.tick();
                turns += 1;
                assert!(turns < 2_000, "the writer is stuck");
            }
        }

        /// Writes the sound of media frames `first..first + count`, stamped `stamp`, in blocks of 100.
        fn send(&mut self, first: i64, count: i64, stamp: i64) {
            for at in (0..count).step_by(100) {
                self.settle();
                self.writer
                    .write(&sound(first + at, 100), Some(time(stamp + at)));
            }
        }

        /// Plays to the end and returns the media frames that sounded at their full level, in order.
        fn finish(&mut self, until: Option<i64>) -> Vec<i64> {
            self.settle();
            self.writer.finish(until.map(time));
            self.settle();
            for _ in 0..40 {
                self.tick();
            }
            assert!(self.clock.is_finished((self.now + LATENCY) * FRAME));
            self.steady().iter().map(|(media, _)| *media).collect()
        }

        /// The frames whose neighbour before is the media frame before, which no fade gives, with the clock's view of them.
        fn steady(&self) -> Vec<(i64, (u32, i64))> {
            let frames = self
                .heard
                .windows(2)
                .filter(|pair| pair[0].0 > 0.0 && (pair[1].0 - pair[0].0 - 1.0).abs() < 1e-3);
            frames
                .map(|pair| (media_of(pair[1].0), pair[1].1.unwrap()))
                .collect()
        }

        /// Checks that the clock names the media frame that is heard, give or take `slack`.
        fn check_clock(&self, slack: i64) {
            let steady = self.steady();
            assert!(steady.len() > 100);
            for (media, (_, clock)) in steady {
                assert!((media - clock).abs() <= slack, "{media} {clock}");
            }
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        reason = "the values are small whole numbers"
    )]
    fn media_of(value: f32) -> i64 {
        value.round() as i64
    }

    /// Checks that `frames` holds every frame of each range, without those lost in the fades at its ends.
    fn check_whole(frames: &[i64], ranges: &[(i64, i64)]) {
        let mut expected = Vec::new();
        for (from, to) in ranges {
            expected.extend(from + 45..to - 45);
        }
        let inside = |n: &&i64| {
            ranges
                .iter()
                .any(|(from, to)| (from + 45..to - 45).contains(*n))
        };
        let found: Vec<i64> = frames.iter().filter(inside).copied().collect();
        assert_eq!(found, expected);
        let outside = frames
            .iter()
            .find(|n| !ranges.iter().any(|(from, to)| (*from..*to).contains(*n)));
        assert_eq!(outside, None);
    }

    #[test]
    fn the_clock_names_the_sound_that_is_heard() {
        let mut rig = rig();
        rig.writer.flush(3, time(5_000));
        rig.send(5_000, 4_000, 5_000);
        check_whole(&rig.finish(None), &[(5_000, 9_000)]);
        rig.check_clock(1);
        let epochs = rig.heard.iter().filter_map(|(_, position)| *position);
        assert!(epochs.map(|(epoch, _)| epoch).all(|epoch| epoch == 3));
        assert_eq!(rig.controls.underruns(), 0);
    }

    #[test]
    fn the_writer_knows_how_much_sound_is_left() {
        let mut rig = rig();
        assert_eq!(rig.writer.buffered(), Duration::ZERO);
        rig.writer.flush(1, time(0));
        rig.writer.write(&sound(0, 800), Some(time(0)));
        assert_eq!(rig.writer.buffered(), Duration::from_millis(100));
        // More than the ring holds counts too.
        rig.writer.write(&sound(800, 1_600), Some(time(800)));
        assert_eq!(rig.writer.buffered(), Duration::from_millis(300));
        rig.tick();
        rig.tick();
        assert_eq!(rig.writer.buffered(), Duration::from_millis(280));
        // After a flush the ring still holds the old sound, which nobody will hear.
        rig.writer.flush(2, time(0));
        assert_eq!(rig.writer.buffered(), Duration::ZERO);
        rig.writer.write(&sound(0, 80), Some(time(0)));
        assert_eq!(rig.writer.buffered(), Duration::from_millis(10));
        rig.tick();
        rig.tick();
        assert_eq!(rig.writer.buffered(), Duration::ZERO);
    }

    #[test]
    fn the_sound_left_is_counted_in_frames() {
        let (mut writer, mut renderer, _, _) = pipe(&DeviceFormat {
            rate: RATE,
            layout: vec![FrontLeft, FrontRight],
        });
        writer
            .set_source(RATE, 2, &[FrontLeft, FrontRight])
            .unwrap();
        writer.flush(1, time(0));
        writer.write(&[0.5; 2 * 800], Some(time(0)));
        assert_eq!(writer.buffered(), Duration::from_millis(100));
        writer.write(&[0.5; 2 * 1_600], Some(time(800)));
        assert_eq!(writer.buffered(), Duration::from_millis(300));
        // The callback takes 80 frames, 10 ms.
        renderer.render(&mut [0.0; 2 * 80], 0);
        assert_eq!(writer.buffered(), Duration::from_millis(290));
    }

    #[test]
    fn faster_sound_lasts_shorter() {
        let mut rig = rig();
        rig.writer.flush(1, time(0));
        rig.writer.set_speed(Speed::new(2_000).unwrap());
        rig.writer.write(&sound(0, 8_000), Some(time(0)));
        let left = rig.writer.buffered().as_millis();
        assert!((440..=500).contains(&left), "{left} ms");
    }

    #[test]
    fn the_clock_follows_the_speed() {
        for thousandths in [500, 1_500, 2_000] {
            let mut rig = rig();
            rig.writer.flush(1, time(1_000));
            rig.send(1_000, 2_000, 1_000);
            rig.writer.set_speed(Speed::new(thousandths).unwrap());
            rig.send(3_000, 6_000, 3_000);
            rig.writer.set_speed(Speed::NORMAL);
            rig.send(9_000, 2_000, 9_000);
            let frames = rig.finish(None);
            assert!(frames.iter().any(|n| *n > 10_900));
            // 30 ms.
            let loud = rig.heard.iter().filter(|(value, _)| *value > 1_100.0);
            for (value, position) in loud.clone().take(loud.count() - 60) {
                let (_, clock) = position.unwrap();
                assert!((media_of(*value) - clock).abs() < 240, "{value} {clock}");
            }
        }
    }

    #[test]
    fn a_flush_replaces_the_sound_and_the_clock() {
        let mut rig = rig();
        rig.writer.flush(1, time(5_000));
        rig.send(5_000, 3_000, 5_000);
        rig.writer.flush(2, time(50_000));
        rig.send(50_000, 2_000, 50_000);
        let frames = rig.finish(None);
        // What was waiting in the ring is not heard.
        assert!(frames.iter().all(|n| *n < 7_000 || *n >= 50_000));
        let new = frames.iter().filter(|n| **n >= 50_000);
        assert!(new.count() > 1_900);
        for (media, (epoch, clock)) in rig.steady() {
            // The clock shows the new place at once, while the device still gives out some old sound.
            let leaving = media < 50_000 && epoch == 2;
            assert!(leaving || (media - clock).abs() <= 1, "{media} {clock}");
            assert!(media < 50_000 || epoch == 2);
        }
        let leaving = rig
            .steady()
            .into_iter()
            .filter(|(n, (epoch, _))| *n < 50_000 && *epoch == 2);
        assert!(leaving.count() <= 140);
    }

    /// Sends 2,000 frames from 10,000 on, then 4,000 more of which `stamps` gives the first frame and the timestamp.
    fn jump(first: i64, stamp: i64) -> (Rig, Vec<i64>) {
        let mut rig = rig();
        rig.writer.flush(1, time(10_000));
        rig.send(10_000, 2_000, 10_000);
        rig.send(first, 4_000, stamp);
        let frames = rig.finish(None);
        (rig, frames)
    }

    #[test]
    fn rounded_timestamps_change_nothing() {
        // 40 frames are 5 ms.
        for stamp in [12_040, 11_960] {
            let (rig, frames) = jump(12_000, stamp);
            check_whole(&frames, &[(10_000, 16_000)]);
            rig.check_clock(1);
            assert_eq!(rig.writer.number, 2);
        }
    }

    #[test]
    fn drift_moves_the_clock_and_not_the_sound() {
        for drift in [41, 160, -41, -160] {
            let (rig, frames) = jump(12_000, 12_000 + drift);
            check_whole(&frames, &[(10_000, 16_000)]);
            assert_eq!(rig.writer.number, 3);
            let late = rig
                .steady()
                .into_iter()
                .filter(|(media, _)| *media >= 12_000);
            assert!(late.clone().count() > 3_900);
            for (media, (_, clock)) in late {
                assert!((clock - media - drift).abs() <= 1, "{media} {clock}");
            }
        }
    }

    #[test]
    fn a_gap_becomes_silence_and_an_overlap_is_cut() {
        // 2 s are believed at once, longer gaps once 200 ms agree.
        for gap in [161, 16_000, 16_001] {
            let (rig, frames) = jump(12_000 + gap, 12_000 + gap);
            check_whole(&frames, &[(10_000, 12_000), (12_000 + gap, 16_000 + gap)]);
            rig.check_clock(1);
        }
        for overlap in [161, 1_950] {
            let (rig, frames) = jump(12_000 - overlap, 12_000 - overlap);
            check_whole(&frames, &[(10_000, 12_000), (12_000, 16_000 - overlap)]);
            rig.check_clock(1);
        }
    }

    #[test]
    fn only_a_jump_beyond_two_seconds_needs_proof() {
        for (gap, doubted) in [(16_000, false), (16_001, true)] {
            let mut rig = rig();
            rig.writer.flush(1, time(0));
            rig.send(0, 100, 0);
            rig.settle();
            rig.writer.write(&sound(100, 100), Some(time(100 + gap)));
            assert_eq!(rig.writer.doubt.is_some(), doubted, "{gap}");
            rig.send(200, 1_500, 200 + gap);
            // 1,600 frames are 200 ms.
            assert!(rig.writer.doubt.is_none());
        }
    }

    #[test]
    fn a_lasting_jump_back_leaves_the_clock_alone() {
        let mut rig = rig();
        rig.writer.flush(1, time(90_000));
        rig.send(90_000, 2_000, 90_000);
        rig.send(92_000, 4_000, 1_000);
        // The shift also holds for what follows.
        rig.send(96_000, 1_000, 5_000);
        check_whole(&rig.finish(None), &[(90_000, 92_000), (92_000, 97_000)]);
        rig.check_clock(1);
    }

    #[test]
    fn one_wrong_timestamp_does_nothing() {
        for (wrong, at) in [(900_000, 11_000), (-900_000, 11_000), (12_000, 10_000)] {
            let mut rig = rig();
            rig.writer.flush(1, time(10_000));
            rig.send(10_000, at - 10_000, 10_000);
            rig.settle();
            rig.writer.write(&sound(at, 100), Some(time(wrong)));
            rig.send(at + 100, 2_000, at + 100);
            check_whole(&rig.finish(None), &[(10_000, at + 2_100)]);
            rig.check_clock(1);
        }
    }

    #[test]
    fn a_late_start_and_an_early_end_are_silent() {
        let mut rig = rig();
        rig.writer.flush(1, time(0));
        rig.send(20_000, 3_000, 20_000);
        check_whole(&rig.finish(Some(30_000)), &[(20_000, 23_000)]);
        rig.check_clock(1);
        assert_eq!(rig.writer.written, 30_000);
        // A short sound is believed at its end, and blocks without timestamps follow the ones before.
        let mut rig = self::rig();
        rig.writer.flush(1, time(0));
        rig.writer.write(&sound(4_000, 500), Some(time(4_000)));
        rig.writer.write(&sound(4_500, 500), None);
        check_whole(&rig.finish(Some(4_500)), &[(4_000, 5_000)]);
        rig.check_clock(1);
        assert_eq!(rig.writer.written, 5_000);
    }

    #[test]
    fn a_first_block_that_starts_early_is_cut() {
        let mut rig = rig();
        rig.writer.flush(1, time(10_000));
        rig.send(9_750, 3_000, 9_750);
        check_whole(&rig.finish(None), &[(10_000, 12_750)]);
        rig.check_clock(1);
    }

    #[test]
    fn breaks_do_not_click() {
        for (stamp, new_source) in [(4_000, false), (1_000, false), (4_000, true)] {
            let mut rig = rig();
            rig.writer.flush(1, time(0));
            rig.writer.write(&[0.5; 2_000], Some(time(0)));
            rig.settle();
            if new_source {
                rig.writer.set_source(RATE, 1, &[FrontCentre]).unwrap();
            }
            rig.writer.write(&[-0.5; 2_000], Some(time(stamp)));
            rig.finish(None);
            let steepest = rig
                .heard
                .windows(2)
                .map(|pair| (pair[1].0 - pair[0].0).abs());
            // From 0.5 to -0.5 in 40 steps.
            let limit = 1_048_576.0 / 40.0 * 1.01;
            assert!(steepest.fold(0.0, f32::max) < limit);
        }
    }

    #[test]
    fn a_new_source_goes_on_where_the_old_one_ended() {
        let mut rig = rig();
        rig.writer.flush(1, time(5_000));
        rig.send(5_000, 3_000, 5_000);
        rig.settle();
        let unknown = [ChannelPosition::Unknown; 1];
        // A rate that cannot be converted leaves the old source in use.
        assert!(rig.writer.set_source(10, 1, &unknown).is_err());
        rig.send(8_000, 1_000, 8_000);
        rig.settle();
        // 65 channels, of which the decoder names two.
        let wide: Vec<f32> = sound(9_000, 2_000)
            .iter()
            .flat_map(|x| repeat_n(x / 2.0_f32.sqrt(), 2).chain(repeat_n(0.9, 63)))
            .collect();
        rig.writer
            .set_source(RATE, 65, &[FrontLeft, FrontRight])
            .unwrap();
        for block in wide.chunks(65 * 100) {
            rig.settle();
            rig.writer.write(block, None);
        }
        check_whole(&rig.finish(None), &[(5_000, 11_000)]);
        rig.check_clock(1);
    }

    #[test]
    fn another_rate_keeps_the_clock_right() {
        let mut rig = rig();
        rig.writer.set_source(16_000, 1, &[FrontCentre]).unwrap();
        rig.writer.flush(1, time(0));
        // Two source frames for each media frame, so that the device hears the usual values.
        let input: Vec<f32> = sound(0, 12_000).iter().map(|x| x / 2.0).collect();
        for block in input.chunks(200) {
            rig.settle();
            rig.writer.write(block, None);
        }
        rig.finish(None);
        rig.check_clock(1);
        assert_eq!(rig.writer.written, 6_000);
    }

    #[test]
    fn a_rounded_rate_is_followed_by_the_clock() {
        // 1,004 Hz is computed as 1,000 Hz, so the sound takes 0.4 % longer: 32 ms in 8 s.
        let mut rig = rig();
        rig.writer.set_source(1_004, 1, &[FrontCentre]).unwrap();
        rig.writer.flush(1, time(0));
        for second in 0..8 {
            rig.settle();
            rig.writer
                .write(&vec![0.1; 1_004], Some(time(second * 8_000)));
        }
        rig.settle();
        let drift = rig.writer.base;
        assert!((-32_000_000..-20_000_000).contains(&drift), "{drift}");
    }

    #[test]
    fn a_full_marker_table_stops_nothing() {
        let mut rig = rig();
        rig.writer.flush(1, time(0));
        // Restless timestamps: every block is 10 ms off the one before. The device does not play yet.
        for n in 0..200 {
            let stamp = n * 5 + if n % 2 == 0 { 0 } else { 80 };
            rig.writer.write(&sound(n * 5, 5), Some(time(stamp)));
        }
        assert_eq!(rig.writer.number, 129);
        assert!(rig.writer.drain());
        // Once the table is full, speed changes and flushes take the place of the newest marker.
        for n in 0..200 {
            rig.writer.set_speed(Speed::new(2_000 - n).unwrap());
            assert!(rig.writer.drain());
        }
        assert_eq!(rig.writer.number, 257);
        rig.writer.set_speed(Speed::NORMAL);
        rig.controls.set_paused(true);
        rig.writer.flush(2, time(40_000));
        rig.send(40_000, 500, 40_000);
        // This takes the flush's place, but the clock stays where the flush put it.
        rig.writer.set_speed(Speed::new(2_000).unwrap());
        rig.writer.set_speed(Speed::NORMAL);
        assert_eq!(rig.writer.number, 257);
        rig.tick();
        assert_eq!(rig.heard.last().unwrap().1, Some((2, 40_000)));
        rig.controls.set_paused(false);
        rig.send(40_500, 2_500, 40_500);
        assert!(rig.finish(None).len() > 2_900);
        rig.check_clock(1);
        assert!(rig.steady().iter().all(|(_, (epoch, _))| *epoch == 2));
    }

    #[test]
    fn an_unchanged_speed_needs_no_marker() {
        let mut rig = rig();
        // Before the first flush there is no position to mark.
        rig.writer.set_speed(Speed::new(2_000).unwrap());
        assert_eq!(rig.clock.position(0), None);
        rig.writer.flush(1, time(0));
        rig.writer.set_speed(Speed::new(2_000).unwrap());
        assert_eq!(rig.writer.number, 2);
        rig.writer.set_speed(Speed::NORMAL);
        assert_eq!(rig.writer.number, 3);
    }

    #[test]
    fn timestamps_that_stand_still_lose_at_most_two_seconds() {
        // Blocks of 12.5 ms and 50 ms, stamped 10 s or 250 ms too early for ever. 16,000 frames are 2 s.
        for (block, stuck, lost) in [
            (100, 0, 0),
            (400, 0, 0),
            (100, 79_000, 16_000),
            (400, 79_000, 16_000),
        ] {
            let mut rig = rig();
            rig.writer.flush(1, time(80_000));
            rig.send(80_000, 1_000, 80_000);
            for n in 0..20_000 / block {
                rig.settle();
                let samples = sound(81_000 + n * block, block);
                rig.writer.write(&samples, Some(time(stuck)));
                assert!(rig.writer.held.len() < 2_000);
            }
            rig.finish(None);
            assert_eq!(rig.writer.written, 21_000 - lost, "{block} {stuck}");
        }
    }

    #[test]
    fn an_overlap_that_ended_does_not_cut_again() {
        let mut rig = rig();
        rig.writer.flush(1, time(90_000));
        rig.send(90_000, 2_000, 90_000);
        // One block comes twice, and later the timestamps jump back for good.
        rig.send(91_800, 200, 91_800);
        rig.send(92_000, 2_000, 92_000);
        rig.send(94_000, 4_000, 1_000);
        check_whole(
            &rig.finish(None),
            &[(90_000, 92_000), (92_000, 94_000), (94_000, 98_000)],
        );
        rig.check_clock(1);
    }

    #[test]
    fn a_wrong_timestamp_at_the_end_does_nothing() {
        // The sound ends at 12,100 and the title at 13,000.
        for (stamp, until, start) in [
            (900_000, Some(13_000), 12_000),
            (900_000, None, 12_000),
            (40_000, Some(40_000), 40_000),
            (40_001, Some(40_000), 12_000),
        ] {
            let mut rig = rig();
            rig.writer.flush(1, time(10_000));
            rig.send(10_000, 2_000, 10_000);
            rig.settle();
            rig.writer.write(&sound(start, 100), Some(time(stamp)));
            rig.finish(until);
            rig.check_clock(1);
            let end = until.unwrap_or(0).max(start + 100) - 10_000;
            assert_eq!(rig.writer.written, u64::try_from(end).unwrap(), "{stamp}");
        }
    }

    #[test]
    fn a_new_source_does_not_take_over_held_sound() {
        // Held sound plays on, but at the start it is dropped: it may belong seconds later.
        for (before, played) in [(0, 0), (500, 600)] {
            let mut rig = rig();
            rig.writer.flush(1, time(1_000));
            rig.send(1_000, before, 1_000);
            rig.settle();
            rig.writer
                .write(&sound(1_000 + before, 100), Some(time(90_000)));
            assert!(rig.writer.doubt.is_some());
            rig.writer
                .set_source(RATE, 2, &[FrontLeft, FrontRight])
                .unwrap();
            assert!(rig.writer.held.is_empty() && rig.writer.doubt.is_none());
            rig.writer.write(&[0.0; 200], None);
            check_whole(&rig.finish(None), &[(1_000, 1_000 + played.max(90))]);
            assert_eq!(rig.writer.written, u64::try_from(played).unwrap() + 100);
        }
    }

    #[test]
    fn a_break_during_a_fade_goes_on_from_there() {
        let mut rig = rig();
        rig.writer.flush(1, time(0));
        rig.writer.write(&[0.5; 1_000], Some(time(0)));
        // Blocks of 10 frames, each 400 later than the one before ended.
        for n in 1..6 {
            rig.settle();
            let loud = if n % 2 == 0 { 0.5 } else { -0.5 };
            rig.writer.write(&[loud; 10], Some(time(990 + n * 410)));
        }
        rig.finish(None);
        let steepest = rig
            .heard
            .windows(2)
            .map(|pair| (pair[1].0 - pair[0].0).abs());
        let limit = 1_048_576.0 / 40.0 * 1.01;
        assert!(steepest.fold(0.0, f32::max) < limit);
    }

    #[test]
    fn held_sound_plays_on_after_the_second_change_of_source() {
        let mut rig = rig();
        rig.writer.flush(1, time(1_000));
        rig.send(1_000, 500, 1_000);
        rig.settle();
        rig.writer.set_source(RATE, 1, &[FrontCentre]).unwrap();
        rig.writer.write(&sound(1_500, 100), Some(time(90_000)));
        rig.writer.set_source(RATE, 1, &[FrontCentre]).unwrap();
        check_whole(&rig.finish(None), &[(1_000, 1_600)]);
        assert_eq!(rig.writer.written, 600);
    }

    #[test]
    fn a_fade_goes_on_in_a_new_source() {
        for (rate, left) in [(RATE, 30), (2 * RATE, 60), (RATE / 2, 15)] {
            let mut rig = rig();
            rig.writer.flush(1, time(0));
            rig.writer.write(&[0.5; 1_000], Some(time(0)));
            rig.settle();
            rig.writer.write(&[-0.5; 10], Some(time(2_000)));
            rig.settle();
            rig.writer.set_source(rate, 1, &[FrontCentre]).unwrap();
            assert_eq!(rig.writer.source.as_ref().unwrap().joining, left);
        }
    }

    #[test]
    fn a_jump_is_proven_by_time_and_not_by_samples() {
        let mut rig = rig();
        rig.writer
            .set_source(RATE, 2, &[FrontLeft, FrontRight])
            .unwrap();
        rig.writer.flush(1, time(0));
        // 100 ms of two channels each.
        for (n, doubted) in [(0, true), (1, false)] {
            let stamp = Some(time(90_000 + n * 800));
            rig.writer.write(&[0.0; 1_600], stamp);
            assert_eq!(rig.writer.doubt.is_some(), doubted);
        }
    }

    #[test]
    fn correct_timestamps_count_again_after_wrong_ones() {
        // 300 ms with wrong timestamps, and then a gap of exactly 2 s.
        let mut rig = rig();
        rig.writer.flush(1, time(90_000));
        rig.send(90_000, 2_000, 90_000);
        rig.send(92_000, 2_400, 10_000);
        rig.send(110_400, 4_000, 110_400);
        check_whole(
            &rig.finish(None),
            &[(90_000, 92_000), (92_000, 94_400), (110_400, 114_400)],
        );
        rig.check_clock(1);
        // After a lasting jump back, a longer gap still becomes silence.
        let mut rig = self::rig();
        rig.writer.flush(1, time(90_000));
        rig.send(90_000, 2_000, 90_000);
        rig.send(92_000, 2_000, 10_000);
        rig.send(124_000, 4_000, 42_000);
        check_whole(
            &rig.finish(None),
            &[(90_000, 92_000), (92_000, 94_000), (124_000, 128_000)],
        );
        rig.check_clock(1);
    }

    #[test]
    fn hostile_numbers_do_not_panic() {
        let format = DeviceFormat {
            rate: 0,
            layout: vec![FrontCentre],
        };
        let (mut writer, ..) = pipe(&format);
        writer.flush(1, time(0));
        assert!(writer.drain());
        let mut rig = rig();
        for at in [i64::MIN, i64::MAX] {
            rig.writer.flush(1, MediaTime::from_nanos(at));
            let stamp = at.saturating_add(10_000_000).min(i64::MAX - 10_000_000);
            for _ in 0..3 {
                rig.writer
                    .write(&sound(0, 100), Some(MediaTime::from_nanos(stamp)));
                rig.writer
                    .write(&sound(0, 100), Some(MediaTime::from_nanos(at)));
                rig.settle();
            }
            assert!(rig.writer.held.len() < 2_000);
        }
    }

    #[test]
    fn stereo_frames_stay_whole_through_gaps_and_speeds() {
        let format = DeviceFormat {
            rate: RATE,
            layout: vec![FrontLeft, FrontRight],
        };
        let stereo = |first, count| -> Vec<f32> {
            let left = sound(first, count);
            left.iter().flat_map(|x| [*x, -x]).collect()
        };
        let (mut writer, mut renderer, mut clock, _) = pipe(&format);
        writer.set_source(RATE, 2, &format.layout).unwrap();
        writer.flush(1, time(1_000));
        // More than the ring holds, so some of it still waits when the speed changes.
        writer.write(&stereo(1_000, 2_000), Some(time(1_000)));
        assert!(!writer.drain());
        writer.set_speed(Speed::new(2_000).unwrap());
        let mut heard = Vec::new();
        let mut play = |writer: &mut Writer| {
            for _ in 0..60 {
                writer.drain();
                let mut out = [0.0; 160];
                renderer.render(&mut out, 0);
                heard.extend(out);
            }
            assert!(writer.drain());
        };
        play(&mut writer);
        // 1,200 frames of silence, longer than one piece of it.
        writer.write(&stereo(4_200, 2_000), Some(time(4_200)));
        play(&mut writer);
        writer.finish(None);
        play(&mut writer);
        assert_eq!(writer.written, 2_000 + 3_200 / 2);
        let end = clock.position(i64::MAX).unwrap();
        assert!((end.media.as_nanos() / FRAME - 6_200).abs() <= 1);
        assert!(heard.iter().any(|x| *x > 0.0));
        for frame in heard.chunks_exact(2) {
            assert!((frame[0] + frame[1]).abs() < 1e-6, "{frame:?}");
        }
        // Nothing steps: fades are as long in frames as with one channel.
        let left: Vec<f32> = heard.iter().step_by(2).copied().collect();
        let steepest = left.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        assert!(steepest.fold(0.0, f32::max) < 6_200.0 / 1_048_576.0 / 40.0 * 1.1);
    }

    #[test]
    fn the_ring_holds_a_fifth_of_a_second() {
        let format = DeviceFormat {
            rate: RATE,
            layout: vec![FrontLeft, FrontRight],
        };
        assert_eq!(pipe(&format).0.ring.slots(), 2 * 1_600);
    }

    #[test]
    fn without_a_source_nothing_sounds() {
        let format = DeviceFormat {
            rate: RATE,
            layout: Vec::new(),
        };
        let (mut writer, mut renderer, mut clock, _) = pipe(&format);
        writer.flush(1, time(7));
        writer.write(&[0.5; 100], None);
        writer.finish(Some(time(500)));
        assert!(writer.drain());
        assert_eq!(writer.written, 0);
        // After the end a change of speed only counts for the next sound.
        writer.set_speed(Speed::new(2_000).unwrap());
        assert_eq!(writer.number, 2);
        renderer.render(&mut [0.0; 10], 0);
        assert!(clock.is_finished(0));
        assert_eq!(clock.position(0).unwrap().media, time(7));
    }

    #[test]
    fn writing_does_not_allocate_once_it_runs() {
        let mut rig = rig();
        rig.writer.flush(1, time(0));
        rig.writer.set_speed(Speed::new(1_500).unwrap());
        let block = sound(0, 100);
        let mut out = [0.0; 80];
        let mut play = |blocks: i64, from: i64| {
            for n in from..from + blocks {
                for _ in 0..4 {
                    if !rig.writer.drain() {
                        rig.renderer.render(&mut out, 0);
                    }
                }
                rig.writer.write(&block, Some(time(n * 100)));
            }
        };
        play(100, 0);
        let counted = allocation_counter::measure(|| play(100, 100));
        assert_eq!(counted.count_total, 0);
    }
}
