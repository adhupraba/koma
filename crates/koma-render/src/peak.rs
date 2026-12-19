//! The dynamic tone-map peak (step 5 design, section 7.4): per frame luminance statistics are reduced from a
//! histogram, and a tracker turns them into the source peak the tone curve uses. A scene cut jumps to the new peak;
//! within a scene the peak eases, quickly upward and slowly downward, so brightness changes never flicker. Pure
//! functions in `f64`; no allocation per frame.

use std::time::Duration;

use crate::colour::Transfer;
use crate::tonemap::SDR_PEAK_NITS;
use crate::transfer::to_linear;

/// The number of histogram bins, uniform in the PQ signal.
pub const HISTOGRAM_BINS: usize = 1024;
/// The share of pixels at or below the measured peak: the brightest hundredth of a percent is ignored.
pub const PEAK_PERCENTILE: f64 = 0.9999;
/// The mean PQ signal difference below which a frame is part of the same scene. Between this and [`CUT_HIGH`] a frame
/// is averaged in like any other and cannot start a cut; only a difference above [`CUT_HIGH`] can.
pub const CUT_LOW: f64 = 0.03;
/// The mean PQ signal difference above which a frame is a scene cut candidate.
pub const CUT_HIGH: f64 = 0.08;
/// The time constant of an upward peak change within a scene, in seconds.
pub const RISE_PERIOD: f64 = 0.2;
/// The time constant of a downward peak change within a scene, in seconds.
pub const FALL_PERIOD: f64 = 1.0;
/// The time constant of the running scene mean, in seconds.
pub const MEAN_PERIOD: f64 = 0.5;
/// The highest peak the tracker reports, in cd/m² (SMPTE ST 2084 peak).
const MAX_PEAK_NITS: f64 = 10_000.0;

/// What one frame says about its light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStats {
    /// The light below which [`PEAK_PERCENTILE`] of the pixels lie, in cd/m².
    pub peak_nits: f64,
    /// The mean PQ signal of the frame, from 0 to 1.
    pub mean_pq: f64,
}

impl FrameStats {
    /// Reduces a histogram of PQ signal values (bin `i` covers `i / BINS` to `(i + 1) / BINS`).
    ///
    /// The peak is the upper edge of the first bin that reaches [`PEAK_PERCENTILE`] of the pixels; the mean uses the
    /// bin centres. Returns `None` for an empty histogram.
    #[must_use]
    pub fn from_histogram(counts: &[u32; HISTOGRAM_BINS]) -> Option<Self> {
        let total: u64 = counts.iter().map(|&count| u64::from(count)).sum();
        if total == 0 {
            return None;
        }
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        // The product is a small positive count (below 2^32 pixels), so it neither loses precision nor truncates.
        let target = (total as f64 * PEAK_PERCENTILE).ceil() as u64;
        #[allow(clippy::cast_precision_loss)] // 1024 is exact in f64.
        let bins = HISTOGRAM_BINS as f64;
        let mut cumulative = 0_u64;
        // The cumulative count never falls again, so the bins below the target are exactly those before the peak bin.
        let mut peak_bin = 0_u16;
        let mut weighted = 0.0;
        for (bin, &count) in counts.iter().enumerate() {
            cumulative += u64::from(count);
            #[allow(clippy::cast_precision_loss)] // A bin index below 1024 is exact in f64.
            {
                weighted += f64::from(count) * (bin as f64 + 0.5);
            }
            if cumulative < target {
                peak_bin += 1;
            }
        }
        #[allow(clippy::cast_precision_loss)] // As above, and the total is far below 2^53.
        let mean_pq = weighted / bins / total as f64;
        let peak_pq = f64::from(peak_bin + 1) / bins;
        Some(Self {
            peak_nits: to_linear(Transfer::Pq, peak_pq),
            mean_pq,
        })
    }
}

fn clamp_peak(nits: f64) -> f64 {
    nits.clamp(SDR_PEAK_NITS, MAX_PEAK_NITS)
}

/// The smoothed peak of a stream, with scene cut detection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeakTracker {
    peak: f64,
    mean: Option<f64>,
    pending_up: bool,
    generation: u32,
}

impl PeakTracker {
    /// A tracker that reports `static_peak` (clamped) until the first frame statistics arrive.
    #[must_use]
    pub fn new(static_peak: f64) -> Self {
        Self {
            peak: clamp_peak(static_peak),
            mean: None,
            pending_up: false,
            generation: 0,
        }
    }

    /// Starts over at `static_peak` (clamped), for a new stream or seek; the next frame statistics jump to
    /// themselves. Raises [`PeakTracker::generation`] by one.
    pub fn reset(&mut self, static_peak: f64) {
        self.peak = clamp_peak(static_peak);
        self.mean = None;
        self.pending_up = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Takes one frame's statistics, `elapsed` after the previous ones.
    ///
    /// The first frame after a reset, a frame whose mean is more than [`CUT_HIGH`] below the scene mean, and a second
    /// consecutive frame more than [`CUT_HIGH`] above it all jump to the frame's peak. A single brighter frame is a
    /// flash and changes nothing. Every other frame eases the peak ([`RISE_PERIOD`] up, [`FALL_PERIOD`] down) and the
    /// scene mean ([`MEAN_PERIOD`]) toward the frame's values.
    pub fn update(&mut self, stats: FrameStats, elapsed: Duration) {
        let target = clamp_peak(stats.peak_nits);
        let Some(mean) = self.mean else {
            self.jump(target, stats.mean_pq);
            return;
        };
        let difference = stats.mean_pq - mean;
        if difference < -CUT_HIGH {
            self.jump(target, stats.mean_pq);
        } else if difference > CUT_HIGH {
            if self.pending_up {
                self.jump(target, stats.mean_pq);
            } else {
                self.pending_up = true;
            }
        } else {
            self.pending_up = false;
            let seconds = elapsed.as_secs_f64();
            let distance = target - self.peak;
            self.peak = clamp_peak(
                self.peak
                    + distance.max(0.0) * ease(seconds, RISE_PERIOD)
                    + distance.min(0.0) * ease(seconds, FALL_PERIOD),
            );
            self.mean = Some(mean + difference * ease(seconds, MEAN_PERIOD));
        }
    }

    /// The peak the tone curve should use now, in cd/m².
    #[must_use]
    pub fn peak(&self) -> f64 {
        self.peak
    }

    /// Counts the resets, so a consumer can tell that statistics from before one are stale.
    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    fn jump(&mut self, peak: f64, mean: f64) {
        self.peak = peak;
        self.mean = Some(mean);
        self.pending_up = false;
    }
}

/// The share of the remaining distance covered after `seconds` by a first order filter with time constant `period`.
fn ease(seconds: f64, period: f64) -> f64 {
    1.0 - (-seconds / period).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-9;

    fn pq(v: f64) -> f64 {
        to_linear(Transfer::Pq, v)
    }

    fn stats(peak_nits: f64, mean_pq: f64) -> FrameStats {
        FrameStats { peak_nits, mean_pq }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn secs(s: f64) -> Duration {
        Duration::from_secs_f64(s)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < EPS, "{a} != {b}");
    }

    /// A tracker inside a scene with the given mean and peak.
    fn scene(peak: f64, mean: f64) -> PeakTracker {
        let mut t = PeakTracker::new(1000.0);
        t.update(stats(peak, mean), ms(41));
        t
    }

    fn histogram(entries: &[(usize, u32)]) -> [u32; HISTOGRAM_BINS] {
        let mut counts = [0_u32; HISTOGRAM_BINS];
        for &(bin, count) in entries {
            counts[bin] = count;
        }
        counts
    }

    #[test]
    fn percentile_ignores_the_brightest_hundredth_of_a_percent() {
        let low = FrameStats::from_histogram(&histogram(&[(300, 1_000_000), (900, 99)])).unwrap();
        near(low.peak_nits, pq(301.0 / 1024.0));
        let high = FrameStats::from_histogram(&histogram(&[(300, 1_000_000), (900, 101)])).unwrap();
        near(high.peak_nits, pq(901.0 / 1024.0));
    }

    #[test]
    fn peak_of_a_single_bin_is_its_upper_edge() {
        let top = FrameStats::from_histogram(&histogram(&[(1023, 5)])).unwrap();
        near(top.peak_nits, pq(1.0));
        let first = FrameStats::from_histogram(&histogram(&[(0, 5)])).unwrap();
        near(first.peak_nits, pq(1.0 / 1024.0));
    }

    #[test]
    fn mean_is_the_count_weighted_bin_centre() {
        let s = FrameStats::from_histogram(&histogram(&[(0, 3), (1023, 1)])).unwrap();
        near(s.mean_pq, (3.0 * 0.5 + 1023.5) / 4.0 / 1024.0);
    }

    #[test]
    fn empty_histogram_gives_none() {
        assert_eq!(FrameStats::from_histogram(&[0; HISTOGRAM_BINS]), None);
    }

    #[test]
    fn starts_and_resets_at_the_clamped_static_peak() {
        near(PeakTracker::new(1000.0).peak(), 1000.0);
        near(PeakTracker::new(100.0).peak(), SDR_PEAK_NITS);
        near(PeakTracker::new(20_000.0).peak(), 10_000.0);
        let mut t = scene(400.0, 0.4);
        assert_eq!(t.generation(), 0);
        t.reset(1000.0);
        near(t.peak(), 1000.0);
        assert_eq!(t.generation(), 1);
        t.reset(20_000.0);
        near(t.peak(), 10_000.0);
        assert_eq!(t.generation(), 2);
        t.reset(100.0);
        near(t.peak(), SDR_PEAK_NITS);
    }

    #[test]
    fn generation_wraps() {
        let mut t = PeakTracker::new(1000.0);
        t.generation = u32::MAX;
        t.reset(1000.0);
        assert_eq!(t.generation(), 0);
    }

    #[test]
    fn first_stats_after_reset_jump() {
        let mut t = PeakTracker::new(1000.0);
        t.update(stats(400.0, 0.4), ms(41));
        near(t.peak(), 400.0);
        let mut t = scene(400.0, 0.4);
        t.reset(1000.0);
        t.update(stats(500.0, 0.4), ms(41));
        near(t.peak(), 500.0);
    }

    #[test]
    fn reset_forgets_a_pending_cut() {
        let mut t = scene(300.0, 0.3);
        t.update(stats(2000.0, 0.5), ms(41));
        t.reset(300.0);
        t.update(stats(300.0, 0.3), ms(41));
        // Had the pending flag survived, this frame would jump.
        t.update(stats(2000.0, 0.5), ms(41));
        near(t.peak(), 300.0);
    }

    #[test]
    fn downward_cut_is_immediate() {
        let mut t = scene(1000.0, 0.6);
        t.update(stats(300.0, 0.5), ms(41));
        near(t.peak(), 300.0);
    }

    #[test]
    fn downward_cut_boundary_is_exclusive() {
        let mut t = scene(1000.0, CUT_HIGH);
        t.update(stats(300.0, 0.0), ms(41));
        assert!(t.peak() > 900.0, "{}", t.peak());
        let mut t = scene(1000.0, CUT_HIGH + 0.001);
        t.update(stats(300.0, 0.0), ms(41));
        near(t.peak(), 300.0);
    }

    #[test]
    fn upward_cut_needs_a_second_frame() {
        let mut t = scene(300.0, 0.3);
        t.update(stats(2000.0, 0.5), ms(41));
        near(t.peak(), 300.0);
        t.update(stats(1800.0, 0.5), ms(41));
        near(t.peak(), 1800.0);
    }

    #[test]
    fn upward_cut_boundary_is_exclusive() {
        let mut t = scene(300.0, 0.0);
        t.update(stats(2000.0, CUT_HIGH), ms(41));
        t.update(stats(2000.0, CUT_HIGH), ms(41));
        assert!(t.peak() < 2000.0 - 1.0, "{}", t.peak());
        let mut t = scene(300.0, 0.0);
        t.update(stats(2000.0, CUT_HIGH + 0.001), ms(41));
        t.update(stats(1900.0, CUT_HIGH + 0.001), ms(41));
        near(t.peak(), 1900.0);
    }

    #[test]
    fn single_flash_moves_nothing() {
        let mut t = scene(300.0, 0.3);
        t.update(stats(2000.0, 0.5), ms(41));
        t.update(stats(300.0, 0.3), ms(41));
        near(t.peak(), 300.0);
        // The mean is still 0.3 and the flash is forgotten: 0.35 is no cut candidate and 0.39 is.
        t.update(stats(2000.0, 0.35), ms(41));
        t.update(stats(2000.0, 0.35), ms(41));
        assert!(t.peak() < 2000.0 - 1.0);
        let mut t = scene(300.0, 0.3);
        t.update(stats(2000.0, 0.5), ms(41));
        t.update(stats(300.0, 0.3), ms(41));
        t.update(stats(2000.0, 0.5), ms(41));
        near(t.peak(), 300.0);
    }

    #[test]
    fn strobe_does_not_flicker() {
        let mut t = scene(300.0, 0.3);
        for i in 0..10 {
            if i % 2 == 0 {
                t.update(stats(2000.0, 0.5), ms(41));
            } else {
                t.update(stats(300.0, 0.3), ms(41));
            }
            near(t.peak(), 300.0);
        }
    }

    #[test]
    fn in_scene_easing_uses_seconds() {
        let k = 1.0 - (-1.0_f64).exp();
        let mut rise = scene(300.0, 0.3);
        rise.update(stats(600.0, 0.3), secs(0.2));
        near(rise.peak(), 300.0 + 300.0 * k);
        let mut fall = scene(600.0, 0.3);
        fall.update(stats(300.0, 0.3), secs(1.0));
        near(fall.peak(), 600.0 - 300.0 * k);

        let mut fine = scene(300.0, 0.3);
        for _ in 0..24 {
            fine.update(stats(600.0, 0.3), secs(1.0 / 120.0));
        }
        let mut coarse = scene(300.0, 0.3);
        for _ in 0..5 {
            coarse.update(stats(600.0, 0.3), secs(0.04));
        }
        // Durations are whole nanoseconds, so the two sums differ by rounding only (about 5e-6).
        assert!((fine.peak() - coarse.peak()).abs() < 1e-4);
        assert!((fine.peak() - (300.0 + 300.0 * k)).abs() < 1e-4);
    }

    #[test]
    fn between_thresholds_eases_and_cannot_cut() {
        let mut t = scene(300.0, 0.3);
        t.update(stats(2000.0, 0.35), ms(41));
        t.update(stats(2000.0, 0.35), ms(41));
        let after_two = t.peak();
        near(
            after_two,
            300.0
                + 1700.0 * (1.0 - (-0.041_f64 / RISE_PERIOD).exp())
                + (2000.0 - (300.0 + 1700.0 * (1.0 - (-0.041_f64 / RISE_PERIOD).exp())))
                    * (1.0 - (-0.041_f64 / RISE_PERIOD).exp()),
        );
        let mut down = scene(1000.0, 0.3);
        down.update(stats(300.0, 0.25), ms(41));
        assert!(
            down.peak() < 1000.0 && down.peak() > 900.0,
            "{}",
            down.peak()
        );
    }

    #[test]
    fn the_scene_mean_eases_over_half_a_second() {
        let mut t = scene(300.0, 0.3);
        t.update(stats(300.0, 0.35), secs(0.5));
        // The mean is now 0.3 + 0.05 * (1 - 1/e); 0.41 lies within the cut distance of it, but not of 0.3.
        t.update(stats(2000.0, 0.41), ms(1));
        let eased = 300.0 + 1700.0 * (1.0 - (-0.001_f64 / RISE_PERIOD).exp());
        near(t.peak(), eased);
    }

    #[test]
    fn peak_is_clamped() {
        let mut t = PeakTracker::new(1000.0);
        t.update(stats(50.0, 0.4), ms(41));
        near(t.peak(), SDR_PEAK_NITS);
        let mut t = PeakTracker::new(1000.0);
        t.update(stats(50_000.0, 0.4), ms(41));
        near(t.peak(), 10_000.0);
        t.update(stats(50_000.0, 0.4), secs(10.0));
        assert!(t.peak() <= 10_000.0);
        t.update(stats(50.0, 0.4), secs(100.0));
        assert!(t.peak() >= SDR_PEAK_NITS);
    }
}
