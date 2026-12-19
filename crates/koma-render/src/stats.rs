//! The GPU half of the dynamic peak (step 5 design, section 7.4): the histogram the convert pass counts into, the ring
//! of mappable buffers it is read back through without waiting, and the glue that feeds the read-back counts to the
//! [`PeakTracker`] with the resets of section 7.4. Every decision here is plain Rust over the pure [`Ring`] and
//! [`PeakTracker`]; nothing waits on the GPU and nothing is allocated per draw.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use crate::colour::Transfer;
use crate::peak::{FrameStats, HISTOGRAM_BINS, PeakTracker};
use crate::readback::{Outcome, RING_SLOTS, Ring};
use crate::renderer::{FrameTiming, Tone};
use crate::tonemap::SDR_PEAK_NITS;

/// Byte size of the histogram: one `u32` count per bin.
pub(crate) const HISTOGRAM_BYTES: u64 = HISTOGRAM_BINS as u64 * 4;

/// The map outcome of each readback slot, written by the map callbacks on whichever thread polls the device.
type Outcomes = Arc<[AtomicU8; RING_SLOTS]>;

/// Encodes an [`Outcome`] for its atomic: `Pending = 0`, `Mapped = 1`, `Failed = 2`, `Abandoned = 3`.
const fn encode(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Pending => 0,
        Outcome::Mapped => 1,
        Outcome::Failed => 2,
        Outcome::Abandoned => 3,
    }
}

/// Decodes an [`Outcome`] stored by [`encode`].
const fn decode(value: u8) -> Outcome {
    match value {
        0 => Outcome::Pending,
        1 => Outcome::Mapped,
        2 => Outcome::Failed,
        _ => Outcome::Abandoned,
    }
}

/// The outcome a map callback reports.
fn map_outcome(result: &Result<(), wgpu::BufferAsyncError>) -> Outcome {
    match result {
        Ok(()) => Outcome::Mapped,
        Err(_) => Outcome::Failed,
    }
}

/// Held by a map callback: stores the slot's outcome, or [`Outcome::Abandoned`] when the callback is dropped without
/// running (its encoder was dropped unsubmitted), so the slot is freed instead of filling the ring for good.
struct MapGuard {
    outcomes: Outcomes,
    slot: usize,
    stored: bool,
}

impl MapGuard {
    fn new(outcomes: Outcomes, slot: usize) -> Self {
        Self {
            outcomes,
            slot,
            stored: false,
        }
    }

    fn finish(mut self, outcome: Outcome) {
        self.store(outcome);
        self.stored = true;
    }

    fn store(&self, outcome: Outcome) {
        self.outcomes[self.slot].store(encode(outcome), Ordering::Release);
    }
}

impl Drop for MapGuard {
    fn drop(&mut self) {
        if !self.stored {
            self.store(Outcome::Abandoned);
        }
    }
}

/// What makes frames one stream for the tracker: a change of any of these resets it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stream {
    tone: Tone,
    size: (u32, u32),
}

/// The histogram, its readback ring and the scene peak tracker of a [`crate::Renderer`].
pub(crate) struct Stats {
    histogram: wgpu::Buffer,
    readback: [wgpu::Buffer; RING_SLOTS],
    outcomes: Outcomes,
    ring: Ring,
    /// The media time from the previous counted frame to the frame counted into each slot.
    elapsed: [Duration; RING_SLOTS],
    /// The tracker generation each slot was claimed for.
    generations: [u32; RING_SLOTS],
    /// The slots whose counts were requested and are neither applied nor dropped yet.
    awaited: [bool; RING_SLOTS],
    tracker: PeakTracker,
    stream: Option<Stream>,
    /// Whether the previous draw had dynamic peak on.
    dynamic_peak: bool,
    /// Whether the next draw counts even if it repeats its frame: set by a reset, cleared when a slot is claimed.
    count_next: bool,
    /// The media time drawn since the last counted frame.
    since_count: Duration,
}

impl Stats {
    /// Creates the histogram and the readback ring once for `device`.
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let histogram = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("koma histogram"),
            size: HISTOGRAM_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let readback = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("koma histogram readback"),
                size: HISTOGRAM_BYTES,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        Self {
            histogram,
            readback,
            outcomes: Arc::new(std::array::from_fn(|_| {
                AtomicU8::new(encode(Outcome::Pending))
            })),
            ring: Ring::new(),
            elapsed: [Duration::ZERO; RING_SLOTS],
            generations: [0; RING_SLOTS],
            awaited: [false; RING_SLOTS],
            tracker: PeakTracker::new(SDR_PEAK_NITS),
            stream: None,
            dynamic_peak: true,
            count_next: false,
            since_count: Duration::ZERO,
        }
    }

    /// The storage buffer the convert pass counts into.
    pub(crate) fn histogram(&self) -> &wgpu::Buffer {
        &self.histogram
    }

    /// Notes the stream of an uploaded frame: a transfer, static peak or size other than the last frame's resets the
    /// tracker.
    pub(crate) fn stream(&mut self, tone: Tone, size: (u32, u32)) {
        let stream = Some(Stream { tone, size });
        if self.stream != stream {
            self.stream = stream;
            self.reset(tone.static_peak);
        }
    }

    /// Returns the tracker to `static_peak`; a new generation drops every readback still in flight.
    fn reset(&mut self, static_peak: f64) {
        self.tracker.reset(static_peak);
        self.count_next = true;
        self.since_count = Duration::ZERO;
    }

    /// Starts a draw of a frame of `tone`: resets the tracker on a discontinuity or when dynamic peak is switched on,
    /// polls the device without waiting, applies every read-back histogram, and returns whether this draw counts
    /// (PQ with dynamic peak on, on a new frame or the first draw after a reset).
    pub(crate) fn begin_draw(
        &mut self,
        device: &wgpu::Device,
        tone: Tone,
        frame: FrameTiming,
        dynamic_peak: bool,
    ) -> bool {
        if frame.discontinuity || (dynamic_peak && !self.dynamic_peak) {
            self.reset(tone.static_peak);
        }
        self.dynamic_peak = dynamic_peak;
        self.since_count += frame.elapsed;
        // The poll only checks once and fires the map callbacks; its error (a lost device) shows in the next submit.
        let _ = device.poll(wgpu::PollType::Poll);
        self.collect();
        tone.transfer == Transfer::Pq && dynamic_peak && (frame.new || self.count_next)
    }

    /// Claims a readback slot for this draw's counts, or `None` when every slot is busy (the frame is not counted).
    pub(crate) fn acquire(&mut self) -> Option<usize> {
        let generation = self.tracker.generation();
        let slot = self.ring.acquire(generation)?;
        self.outcomes[slot].store(encode(Outcome::Pending), Ordering::Release);
        self.elapsed[slot] = self.since_count;
        self.generations[slot] = generation;
        self.awaited[slot] = true;
        self.since_count = Duration::ZERO;
        self.count_next = false;
        Some(slot)
    }

    /// Records the copy of the histogram into `slot`'s buffer and its mapping once `encoder` is submitted.
    pub(crate) fn read_back(&self, encoder: &mut wgpu::CommandEncoder, slot: usize) {
        let buffer = &self.readback[slot];
        encoder.copy_buffer_to_buffer(&self.histogram, 0, buffer, 0, HISTOGRAM_BYTES);
        let guard = MapGuard::new(Arc::clone(&self.outcomes), slot);
        encoder.map_buffer_on_submit(buffer, wgpu::MapMode::Read, .., move |result| {
            guard.finish(map_outcome(&result));
        });
    }

    /// The source peak the tone curve uses under dynamic peak, in cd/m².
    pub(crate) fn peak(&self) -> f64 {
        self.tracker.peak()
    }

    /// Whether a counted readback is neither applied nor dropped yet.
    ///
    /// This also covers a counting draw refused a slot (a reset while the GPU is behind): a slot is awaited exactly while
    /// it is not free, so a full ring means every slot is awaited, and the next draw both frees the slots whose
    /// readbacks landed and claims one for the counting the reset still owes.
    pub(crate) fn wants_redraw(&self) -> bool {
        self.awaited.contains(&true)
    }

    /// Moves the map outcomes into the ring, then applies every mapped histogram oldest first and frees its slot.
    /// Histograms of an older tracker generation are dropped. A counted frame of the current generation whose readback
    /// failed or was abandoned gives its media time back, so the next applied statistics still cover it.
    fn collect(&mut self) {
        for (slot, outcome) in self.outcomes.iter().enumerate() {
            let outcome = decode(outcome.load(Ordering::Acquire));
            if matches!(outcome, Outcome::Failed | Outcome::Abandoned) && self.awaited[slot] {
                self.awaited[slot] = false;
                if self.generations[slot] == self.tracker.generation() {
                    self.since_count += self.elapsed[slot];
                }
            }
            self.ring.observe(slot, outcome);
        }
        while let Some((slot, generation)) = self.ring.take_ready() {
            if generation == self.tracker.generation() {
                self.apply(slot);
            }
            self.readback[slot].unmap();
            self.ring.release(slot);
            self.awaited[slot] = false;
        }
    }

    /// Feeds the histogram mapped in `slot` to the tracker.
    fn apply(&mut self, slot: usize) {
        let mut counts = [0_u32; HISTOGRAM_BINS];
        {
            #[allow(clippy::expect_used)]
            // invariant: a ready slot's buffer is mapped until `collect` unmaps it
            let view = self.readback[slot]
                .get_mapped_range(..)
                .expect("invariant: a ready readback buffer is mapped");
            for (count, bytes) in counts.iter_mut().zip(view.chunks_exact(4)) {
                *count = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            }
        }
        if let Some(stats) = FrameStats::from_histogram(&counts) {
            self.tracker.update(stats, self.elapsed[slot]);
        }
    }

    /// Moves the tracker as a read-back histogram would.
    #[cfg(test)]
    pub(crate) fn feed_for_test(&mut self, stats: FrameStats, elapsed: Duration) {
        self.tracker.update(stats, elapsed);
    }

    /// The number of slots whose counts are awaited.
    #[cfg(test)]
    pub(crate) fn awaited_for_test(&self) -> usize {
        self.awaited.iter().filter(|&&awaited| awaited).count()
    }

    /// Reads the storage histogram back, waiting for the GPU.
    #[cfg(test)]
    pub(crate) fn histogram_for_test(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> [u32; HISTOGRAM_BINS] {
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("test histogram readback"),
            size: HISTOGRAM_BYTES,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&self.histogram, 0, &staging, 0, HISTOGRAM_BYTES);
        encoder.map_buffer_on_submit(&staging, wgpu::MapMode::Read, .., |result| {
            result.expect("histogram map failed");
        });
        queue.submit([encoder.finish()]);
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("device poll failed");
        let view = staging.get_mapped_range(..).expect("mapped histogram");
        std::array::from_fn(|bin| {
            u32::from_le_bytes(view[bin * 4..bin * 4 + 4].try_into().expect("4 bytes"))
        })
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // the renderer's tracker is compared with an f64 model fed the same statistics
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::time::Duration;

    use koma_core::hw::SemiPlanarFormat;
    use koma_core::{
        ChromaLocation, ColourDescription, ColourMatrix, ColourPrimaries, ColourRange,
        ColourTransfer, ContentLight, HdrMetadata, PixelFormat,
    };

    use super::{MapGuard, Outcomes, Stats, decode, encode, map_outcome};
    use crate::peak::{FrameStats, PeakTracker};
    use crate::readback::Outcome;
    use crate::renderer::{Encoding, FrameTiming, Output, Renderer, Scaler};
    use crate::testing::{
        OwnedFrame, OwnedSemiPlanarFrame, assert_image_near, device, make_rgba8_target, read_rgba8,
        reference_at_peak, reference_histogram, reference_signal,
    };
    use crate::tonemap;

    /// The media time of one frame at 23.976 frames per second.
    const FRAME_TIME: Duration = Duration::from_micros(41_708);
    /// A draw that shows the next frame of the same film.
    const NEW: FrameTiming = FrameTiming {
        new: true,
        discontinuity: false,
        elapsed: FRAME_TIME,
    };
    /// The least distance, in bins, of every test signal from an inner bin edge, so `f32` and `f64` agree.
    const MARGIN_BINS: f64 = 0.25;
    const SIZE: (u32, u32) = (64, 8);

    fn colour(transfer: ColourTransfer) -> ColourDescription {
        ColourDescription {
            matrix: ColourMatrix::Bt2020Ncl,
            range: ColourRange::Limited,
            primaries: ColourPrimaries::Bt2020,
            transfer,
            chroma: ChromaLocation::Left,
        }
    }

    fn hdr(max_cll: u16) -> HdrMetadata {
        HdrMetadata {
            content_light: Some(ContentLight {
                max_cll,
                max_fall: 100,
            }),
            mastering: None,
        }
    }

    fn output(frame: FrameTiming) -> Output<'static> {
        Output {
            frame,
            ..Output::new(Scaler::Bilinear, Encoding::Srgb8)
        }
    }

    /// Whether the histogram signal at `(x, y)` is far enough from an inner bin edge (signals that clamp are exact).
    fn safe_at(frame: &OwnedFrame, x: u32, y: u32) -> bool {
        let position = reference_signal(&frame.as_source(), x, y) * 1024.0;
        !(0.5..1023.5).contains(&position) || (position - position.round()).abs() >= MARGIN_BINS
    }

    /// Moves the luma code at `(x, y)` up from `code` (or down near the top of the range) until its signal is safe.
    /// One limited range 10-bit luma step moves the signal by 1.169 bins, so a few steps always suffice.
    fn set_safe_luma(frame: &mut OwnedFrame, x: u32, y: u32, code: u16) {
        let step: i32 = if code > 900 { -1 } else { 1 };
        let mut current = i32::from(code);
        loop {
            frame.set_sample(0, x, y, u16::try_from(current).unwrap());
            if safe_at(frame, x, y) {
                return;
            }
            current += step;
        }
    }

    /// A 10-bit PQ frame whose luma follows `luma(x, y)` and whose chroma follows `chroma(cx, cy)`, every signal
    /// moved to a safe distance from the bin edges.
    fn pq_frame(
        size: (u32, u32),
        max_cll: u16,
        luma: impl Fn(u32, u32) -> u16,
        chroma: impl Fn(u32, u32) -> [u16; 2],
    ) -> OwnedFrame {
        let mut frame = OwnedFrame::new(
            PixelFormat::Yuv420p10,
            size.0,
            size.1,
            colour(ColourTransfer::Pq),
            0,
        );
        frame.hdr = hdr(max_cll);
        for cy in 0..size.1.div_ceil(2) {
            for cx in 0..size.0.div_ceil(2) {
                let [cb, cr] = chroma(cx, cy);
                frame.set_sample(1, cx, cy, cb);
                frame.set_sample(2, cx, cy, cr);
            }
        }
        for y in 0..size.1 {
            for x in 0..size.0 {
                set_safe_luma(&mut frame, x, y, luma(x, y));
            }
        }
        frame
    }

    /// A grey PQ frame of luma code about `code`, with `MaxCLL` 1000.
    fn grey(code: u16) -> OwnedFrame {
        pq_frame(SIZE, 1000, |_, _| code, |_, _| [512, 512])
    }

    /// Ramps, coloured chroma and bright impulses over several partial tiles.
    fn busy_frame() -> OwnedFrame {
        pq_frame(
            (200, 130),
            1000,
            |x, y| {
                if (x * 7 + y * 13) % 23 == 0 {
                    920
                } else if y < 65 {
                    u16::try_from(64 + x * 4).unwrap()
                } else {
                    u16::try_from(100 + (x * 31 + y * 17) % 700).unwrap()
                }
            },
            |cx, cy| {
                [
                    u16::try_from(400 + (cx * 37 + cy * 11) % 240).unwrap(),
                    u16::try_from(380 + (cx * 13 + cy * 29) % 260).unwrap(),
                ]
            },
        )
    }

    /// Draws into a small target, submits and waits for the GPU, so every map callback of the draw has run.
    fn draw(renderer: &mut Renderer, output: Output<'_>) -> Vec<[u8; 4]> {
        let (device, queue) = device();
        let target = make_rgba8_target(device, SIZE.0, SIZE.1);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer
            .draw(device, &mut encoder, &target, output)
            .unwrap();
        queue.submit([encoder.finish()]);
        read_rgba8(device, queue, &target)
    }

    fn upload(renderer: &mut Renderer, frame: &OwnedFrame) {
        let (device, queue) = device();
        renderer.upload(device, queue, &frame.as_source()).unwrap();
    }

    fn stats_of(frame: &OwnedFrame) -> FrameStats {
        FrameStats::from_histogram(&reference_histogram(&frame.as_source())).unwrap()
    }

    /// A tracker as the renderer's is after the reset of a new stream of `frame`'s static peak.
    fn model(frame: &OwnedFrame) -> PeakTracker {
        PeakTracker::new(tonemap::source_peak(&frame.hdr))
    }

    #[test]
    fn outcomes_round_trip_and_the_guard_stores_once() {
        for outcome in [
            Outcome::Pending,
            Outcome::Mapped,
            Outcome::Failed,
            Outcome::Abandoned,
        ] {
            assert_eq!(decode(encode(outcome)), outcome);
        }
        assert_eq!(map_outcome(&Ok(())), Outcome::Mapped);
        assert_eq!(map_outcome(&Err(wgpu::BufferAsyncError)), Outcome::Failed);

        let outcomes: Outcomes = Arc::new(std::array::from_fn(|_| AtomicU8::new(0)));
        MapGuard::new(Arc::clone(&outcomes), 0).finish(Outcome::Mapped);
        MapGuard::new(Arc::clone(&outcomes), 1).finish(Outcome::Failed);
        drop(MapGuard::new(Arc::clone(&outcomes), 2));
        let stored = outcomes
            .each_ref()
            .map(|outcome| decode(outcome.load(Ordering::Acquire)));
        assert_eq!(
            stored,
            [Outcome::Mapped, Outcome::Failed, Outcome::Abandoned]
        );
    }

    #[test]
    fn an_empty_histogram_leaves_the_tracker() {
        let (device, _) = device();
        let mut stats = Stats::new(device);
        stats.feed_for_test(stats_of(&grey(600)), FRAME_TIME);
        let before = stats.peak();
        stats.readback[0].map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        stats.apply(0);
        assert_eq!(stats.peak(), before);
    }

    #[test]
    fn histogram_counts_match_reference_planar_and_semi_planar() {
        let (device, queue) = device();
        let mut renderer = Renderer::new(device);
        let planar = busy_frame();
        let expected = reference_histogram(&planar.as_source());
        assert!(expected.iter().filter(|&&count| count > 0).count() > 100);

        upload(&mut renderer, &planar);
        draw(&mut renderer, output(NEW));
        assert_eq!(renderer.histogram_for_test(), expected);

        // Bright coded padding around an offset crop must not be counted.
        let semi = OwnedSemiPlanarFrame::from_planar_with_padding(
            SemiPlanarFormat::P010,
            &planar,
            (208, 136),
            (4, 2),
            [940, 512, 512],
            0,
        );
        renderer
            .upload_semi_planar(device, queue, &semi.as_semi_planar())
            .unwrap();
        draw(&mut renderer, output(NEW));
        assert_eq!(renderer.histogram_for_test(), expected);
    }

    #[test]
    fn no_counting_for_sdr_hlg_or_when_off() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        for transfer in [ColourTransfer::Bt709, ColourTransfer::Hlg] {
            let mut frame = grey(500);
            frame.colour = colour(transfer);
            upload(&mut renderer, &frame);
            draw(&mut renderer, output(NEW));
            assert!(!renderer.wants_redraw());
        }
        upload(&mut renderer, &grey(500));
        let off = Output {
            dynamic_peak: false,
            ..output(NEW)
        };
        draw(&mut renderer, off);
        assert!(!renderer.wants_redraw());
        draw(&mut renderer, output(NEW));
        assert!(renderer.wants_redraw());
    }

    #[test]
    fn repeated_draw_does_not_count() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let frame = grey(600);
        upload(&mut renderer, &frame);
        draw(&mut renderer, output(NEW));
        let first = renderer.histogram_for_test();
        assert_eq!(first, reference_histogram(&frame.as_source()));
        assert!(renderer.wants_redraw());
        draw(&mut renderer, output(FrameTiming::REPEAT));
        assert_eq!(renderer.histogram_for_test(), first);
        assert!(!renderer.wants_redraw());
    }

    #[test]
    fn dark_bright_and_flash_sequence_follows_the_tracker() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        // Dark scene, a one-frame flash, back to dark, then a real cut to a bright scene that eases within itself.
        let frames = [300, 330, 800, 310, 800, 840, 790, 820].map(grey);
        let mut model = model(&frames[0]);
        for frame in &frames {
            upload(&mut renderer, frame);
            draw(&mut renderer, output(NEW));
            assert_eq!(renderer.tone_peak_for_test(), model.peak());
            model.update(stats_of(frame), FRAME_TIME);
        }
        draw(&mut renderer, output(FrameTiming::REPEAT));
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
        assert!(!renderer.wants_redraw());
    }

    #[test]
    fn stale_readback_after_discontinuity_is_dropped() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let (bright, dark) = (grey(850), grey(350));
        upload(&mut renderer, &bright);
        // The bright frame's counts are mapped and waiting when the discontinuity is drawn.
        draw(&mut renderer, output(NEW));
        upload(&mut renderer, &dark);
        let seek = FrameTiming {
            discontinuity: true,
            elapsed: Duration::ZERO,
            ..NEW
        };
        draw(&mut renderer, output(seek));
        let mut model = model(&dark);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
        draw(&mut renderer, output(FrameTiming::REPEAT));
        model.update(stats_of(&dark), Duration::ZERO);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
        assert!(model.peak() < stats_of(&bright).peak_nits);
    }

    #[test]
    fn stream_change_resets_to_static_peak() {
        let (device, queue) = device();
        let mut renderer = Renderer::new(device);
        let first = grey(850);
        upload(&mut renderer, &first);
        // Leave the first stream's counts in flight across the SDR stream and the next PQ stream.
        let target = make_rgba8_target(device, SIZE.0, SIZE.1);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer
            .draw(device, &mut encoder, &target, output(NEW))
            .unwrap();
        queue.submit([encoder.finish()]);
        let mut sdr = grey(500);
        sdr.colour = colour(ColourTransfer::Bt709);
        upload(&mut renderer, &sdr);
        draw(&mut renderer, output(NEW));
        let mut third = grey(850);
        third.hdr = hdr(4000);
        upload(&mut renderer, &third);
        draw(&mut renderer, output(NEW));
        let mut model = model(&third);
        assert_eq!(renderer.tone_peak_for_test(), 4000.0);
        draw(&mut renderer, output(FrameTiming::REPEAT));
        model.update(stats_of(&third), FRAME_TIME);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
    }

    #[test]
    fn paused_frame_converges_after_dynamic_peak_on() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let frame = grey(700);
        upload(&mut renderer, &frame);
        let off = Output {
            dynamic_peak: false,
            ..output(NEW)
        };
        draw(&mut renderer, off);
        assert!(!renderer.wants_redraw());
        let paused = output(FrameTiming::REPEAT);
        draw(&mut renderer, paused);
        assert!(renderer.wants_redraw());
        let mut model = model(&frame);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
        let converged = draw(&mut renderer, paused);
        assert!(!renderer.wants_redraw());
        model.update(stats_of(&frame), Duration::ZERO);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
        assert!(model.peak() < 1000.0);
        assert_image_near(
            &converged,
            &reference_at_peak(&frame.as_source(), SIZE, paused, model.peak()),
            "converged paused frame",
        );
    }

    #[test]
    fn full_ring_skips_and_dropped_encoder_frees_its_slot() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let (first, later) = (grey(700), grey(740));
        upload(&mut renderer, &first);
        draw(&mut renderer, output(NEW));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        let mut model = model(&first);
        model.update(stats_of(&first), FRAME_TIME);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());

        let target = make_rgba8_target(device, SIZE.0, SIZE.1);
        let mut pending = Vec::new();
        for expected in [1, 2, 3, 3] {
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            renderer
                .draw(device, &mut encoder, &target, output(NEW))
                .unwrap();
            pending.push(encoder);
            assert_eq!(renderer.awaited_for_test(), expected);
        }
        drop(pending);
        draw(&mut renderer, output(FrameTiming::REPEAT));
        assert!(!renderer.wants_redraw());

        // The three abandoned frames' and the uncounted fourth frame's times are carried into the next counted one.
        upload(&mut renderer, &later);
        draw(&mut renderer, output(NEW));
        assert_eq!(renderer.awaited_for_test(), 1);
        draw(&mut renderer, output(FrameTiming::REPEAT));
        model.update(stats_of(&later), FRAME_TIME * 5);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
    }

    /// Draws `frame` as a counted new frame on an encoder the caller drops unsubmitted.
    fn draw_unsubmitted(renderer: &mut Renderer, timing: FrameTiming) -> wgpu::CommandEncoder {
        let (device, _) = device();
        let target = make_rgba8_target(device, SIZE.0, SIZE.1);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        renderer
            .draw(device, &mut encoder, &target, output(timing))
            .unwrap();
        encoder
    }

    #[test]
    fn abandoned_readback_keeps_its_media_time() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let (first, later) = (grey(700), grey(740));
        upload(&mut renderer, &first);
        draw(&mut renderer, output(NEW));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        let mut model = model(&first);
        model.update(stats_of(&first), FRAME_TIME);

        drop(draw_unsubmitted(&mut renderer, NEW));
        // The abandoned frame's time is carried once, however many draws see the outcome.
        draw(&mut renderer, output(FrameTiming::REPEAT));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        assert!(!renderer.wants_redraw());
        upload(&mut renderer, &later);
        draw(&mut renderer, output(NEW));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        let mut one_frame = model;
        one_frame.update(stats_of(&later), FRAME_TIME);
        model.update(stats_of(&later), FRAME_TIME * 2);
        assert_ne!(one_frame.peak(), model.peak());
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
    }

    #[test]
    fn abandoned_readback_from_before_a_reset_adds_no_time() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let (first, later) = (grey(700), grey(740));
        upload(&mut renderer, &first);
        let stale = draw_unsubmitted(&mut renderer, NEW);
        let seek = FrameTiming {
            discontinuity: true,
            elapsed: Duration::ZERO,
            ..NEW
        };
        draw(&mut renderer, output(seek));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        let mut model = model(&first);
        model.update(stats_of(&first), Duration::ZERO);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());

        drop(stale);
        upload(&mut renderer, &later);
        draw(&mut renderer, output(NEW));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        model.update(stats_of(&later), FRAME_TIME);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
    }

    #[test]
    fn refused_count_after_reset_still_asks_for_a_draw() {
        let (device, _) = device();
        let mut renderer = Renderer::new(device);
        let frame = grey(700);
        upload(&mut renderer, &frame);
        draw(&mut renderer, output(NEW));
        draw(&mut renderer, output(FrameTiming::REPEAT));
        // The GPU is behind: every slot is in flight when the seek is drawn, so its counting draw gets no slot.
        let pending: Vec<_> = (0..3)
            .map(|_| draw_unsubmitted(&mut renderer, NEW))
            .collect();
        let seek = FrameTiming {
            discontinuity: true,
            elapsed: Duration::ZERO,
            ..FrameTiming::REPEAT
        };
        draw(&mut renderer, output(seek));
        assert_eq!(renderer.awaited_for_test(), 3);
        assert!(renderer.wants_redraw());
        // The stale readbacks land (here: abandoned); until the next draw collects them a redraw is still wanted.
        drop(pending);
        assert!(renderer.wants_redraw());
        // That draw frees the stale slots and claims one for the counting the reset still owes.
        draw(&mut renderer, output(FrameTiming::REPEAT));
        assert_eq!(renderer.awaited_for_test(), 1);
        assert!(renderer.wants_redraw());
        draw(&mut renderer, output(FrameTiming::REPEAT));
        assert!(!renderer.wants_redraw());
        let mut model = model(&frame);
        model.update(stats_of(&frame), Duration::ZERO);
        assert_eq!(renderer.tone_peak_for_test(), model.peak());
    }
}
