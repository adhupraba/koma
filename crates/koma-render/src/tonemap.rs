//! The tone curve that brings HDR light into SDR (step 5 design, section 5.3): values up to a knee pass unchanged,
//! and the range from the knee to the source peak is compressed by a rational shoulder in PQ space onto what is left
//! below the SDR peak. Pure functions in `f64`; the reference the convert shader is tested against (ADR-0045).

use koma_core::HdrMetadata;

use crate::colour::Transfer;
use crate::transfer::{pq_inverse, to_linear};

/// Where HDR reference white (203 cd/m², ITU-R BT.2408) lands, as a fraction of SDR white.
pub const REFERENCE_WHITE: f64 = 0.9;
/// The knee, as a fraction of SDR white: brighter values are compressed, darker ones pass unchanged.
pub const KNEE: f64 = 0.75;
/// The light shown as SDR white (1.0 out), in cd/m², so that 203 cd/m² lands on [`REFERENCE_WHITE`].
pub const SDR_PEAK_NITS: f64 = 203.0 / REFERENCE_WHITE;
/// The source peak when a stream states neither `MaxCLL` nor a mastering display, in cd/m².
const DEFAULT_PEAK_NITS: f64 = 1000.0;
/// The lowest source peak accepted from stream metadata, in cd/m².
const MIN_VALID_PEAK_NITS: f64 = 50.0;
/// The highest source peak accepted from stream metadata, in cd/m² (SMPTE ST 2084 peak).
const MAX_VALID_PEAK_NITS: f64 = 10_000.0;

fn valid_peak(nits: f64) -> Option<f64> {
    (MIN_VALID_PEAK_NITS..=MAX_VALID_PEAK_NITS)
        .contains(&nits)
        .then_some(nits)
}

/// The brightest light a film holds, in cd/m²: `MaxCLL`, else the mastering display's maximum, else 1000 cd/m² (step 5
/// design, section 5.2). Values outside 50 to 10 000 cd/m² (inclusive), or non-finite values, are ignored and fall
/// through to the next source.
#[must_use]
pub fn source_peak(hdr: &HdrMetadata) -> f64 {
    hdr.content_light
        .and_then(|light| valid_peak(f64::from(light.max_cll)))
        .or_else(|| {
            hdr.mastering
                .and_then(|display| valid_peak(f64::from(display.max_nits)))
        })
        .unwrap_or(DEFAULT_PEAK_NITS)
}

/// The tone curve for one source peak.
///
/// With `m` the largest channel, `e = pq(m) / pq(peak)`, the knee `ks = pq(KNEE · SDR_PEAK_NITS) / pq(peak)` and the
/// SDR peak `em = pq(SDR_PEAK_NITS) / pq(peak)`, values up to `ks` pass unchanged. Above it, with
/// `t = (e − ks) / (1 − ks)` and `s = (1 − ks) / (em − ks)`, the rational shoulder
/// `ks + (em − ks) · s·t / (1 + (s − 1)·t)` brings `e` = 1 to `em`. It is monotonic, has slope 1 at the knee, and its
/// result times `pq(peak)` goes back through the PQ EOTF; every channel is scaled by the same factor, so hue is kept.
/// BT.2390's Hermite spline overshoots with a knee this close to the SDR peak. A source peak at or below
/// `SDR_PEAK_NITS` is only scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    pq_peak: f64,
    ks: f64,
    em: f64,
    slope: f64,
}

impl Curve {
    /// The curve for a source whose brightest light is `source_peak_nits` cd/m².
    ///
    /// A source peak at or below [`SDR_PEAK_NITS`], or a non-finite peak, produces a non-compressing curve whose
    /// [`Curve::apply`] only scales by `1 / SDR_PEAK_NITS`.
    #[must_use]
    pub fn new(source_peak_nits: f64) -> Self {
        if source_peak_nits.is_finite() && source_peak_nits > SDR_PEAK_NITS {
            let pq_peak = pq_inverse(source_peak_nits);
            let ks = pq_inverse(KNEE * SDR_PEAK_NITS) / pq_peak;
            let em = pq_inverse(SDR_PEAK_NITS) / pq_peak;
            Self {
                pq_peak,
                ks,
                em,
                slope: (1.0 - ks) / (em - ks),
            }
        } else {
            Self {
                pq_peak: 1.0,
                ks: 1.0,
                em: 1.0,
                slope: 1.0,
            }
        }
    }

    /// Maps light in cd/m² to linear light where 1.0 is the SDR peak.
    #[must_use]
    pub fn apply(&self, rgb_nits: [f64; 3]) -> [f64; 3] {
        let brightest = rgb_nits[0].max(rgb_nits[1]).max(rgb_nits[2]);
        let gain = if self.compresses() {
            let e = pq_inverse(brightest) / self.pq_peak();
            if e > self.ks() {
                let above = e - self.ks();
                let t = above / (1.0 - self.ks());
                // ks + (em − ks)·s·t / (1 + (s − 1)·t), where (em − ks)·s·t = e − ks.
                let shoulder = self.ks() + above / (1.0 + (self.slope() - 1.0) * t);
                to_linear(Transfer::Pq, shoulder * self.pq_peak()) / brightest
            } else {
                1.0
            }
        } else {
            1.0
        };
        rgb_nits.map(|channel| channel * gain / SDR_PEAK_NITS)
    }

    /// The knee as a fraction of the source peak's PQ signal.
    pub(crate) fn ks(&self) -> f64 {
        self.ks
    }

    /// The SDR peak as a fraction of the source peak's PQ signal.
    pub(crate) fn em(&self) -> f64 {
        self.em
    }

    /// The shoulder's slope at the knee in `t`, `s`.
    pub(crate) fn slope(&self) -> f64 {
        self.slope
    }

    /// The PQ signal of the source peak.
    pub(crate) fn pq_peak(&self) -> f64 {
        self.pq_peak
    }

    /// Whether the source peak is above the SDR peak, so the shoulder applies.
    pub(crate) fn compresses(&self) -> bool {
        self.em() < 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use koma_core::{ContentLight, MasteringDisplay};

    fn white(nits: f64, curve: &Curve) -> f64 {
        curve.apply([nits; 3])[0]
    }

    fn assert_near(actual: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{what}: {actual} is not {expected} within {tolerance}"
        );
    }

    fn metadata(max_cll: Option<u16>, mastering_max: Option<f32>) -> HdrMetadata {
        HdrMetadata {
            content_light: max_cll.map(|max_cll| ContentLight {
                max_cll,
                max_fall: 400,
            }),
            mastering: mastering_max.map(|max_nits| MasteringDisplay {
                max_nits,
                ..MasteringDisplay::default()
            }),
        }
    }

    #[test]
    fn source_peak_prefers_max_cll_then_the_mastering_display() {
        assert_near(
            source_peak(&metadata(Some(1000), Some(4000.0))),
            1000.0,
            0.0,
            "both",
        );
        assert_near(
            source_peak(&metadata(None, Some(4000.0))),
            4000.0,
            0.0,
            "mastering",
        );
        assert_near(source_peak(&metadata(None, None)), 1000.0, 0.0, "neither");
    }

    #[test]
    fn source_peak_ignores_values_outside_the_valid_range() {
        for invalid in [0_u16, 49, 10_001, 65_535] {
            assert_near(
                source_peak(&metadata(Some(invalid), Some(4000.0))),
                4000.0,
                0.0,
                "invalid MaxCLL falls back to mastering",
            );
            assert_near(
                source_peak(&metadata(Some(invalid), None)),
                1000.0,
                0.0,
                "invalid MaxCLL falls back to default",
            );
        }
        for invalid in [
            0.0_f32,
            0.5,
            -10.0,
            49.9,
            10_001.0,
            100_000.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            assert_near(
                source_peak(&metadata(None, Some(invalid))),
                1000.0,
                0.0,
                "invalid mastering falls back to default",
            );
        }
        assert_near(
            source_peak(&metadata(Some(50), None)),
            50.0,
            0.0,
            "minimum valid MaxCLL",
        );
        assert_near(
            source_peak(&metadata(Some(10_000), None)),
            10_000.0,
            0.0,
            "maximum valid MaxCLL",
        );
        assert_near(
            source_peak(&metadata(None, Some(50.0))),
            50.0,
            0.0,
            "minimum valid mastering",
        );
        assert_near(
            source_peak(&metadata(None, Some(10_000.0))),
            10_000.0,
            0.0,
            "maximum valid mastering",
        );
    }

    #[test]
    fn reference_white_of_a_1000_nit_film_lands_near_sdr_white() {
        let curve = Curve::new(1000.0);
        assert_near(white(203.0, &curve), 0.845, 0.01, "203 cd/m²");
        assert_near(white(300.0, &curve), 0.930, 0.005, "300 cd/m²");
        assert_near(white(600.0, &curve), 0.983, 0.005, "600 cd/m²");
        assert_near(
            white(203.0, &Curve::new(4000.0)),
            0.842,
            0.005,
            "203 cd/m² at 4000",
        );
    }

    #[test]
    fn values_up_to_the_knee_pass_unchanged() {
        let curve = Curve::new(1000.0);
        for channel in curve.apply([0.5 * KNEE * SDR_PEAK_NITS; 3]) {
            assert_near(channel, 0.5 * KNEE, 1e-12, "half the knee");
        }
        // The knee itself is only scaled, not sent through the PQ round trip.
        let knee = KNEE * SDR_PEAK_NITS;
        assert_near(white(knee, &curve), knee / SDR_PEAK_NITS, 0.0, "the knee");
        assert_near(white(0.0, &curve), 0.0, 0.0, "black");
    }

    #[test]
    fn the_source_peak_reaches_sdr_peak_without_overshoot() {
        for peak in [1000_u32, 4000] {
            let curve = Curve::new(f64::from(peak));
            assert_near(white(f64::from(peak), &curve), 1.0, 1e-6, "peak");
            let mut previous = 0.0;
            for step in 0..=peak {
                let out = white(f64::from(step), &curve);
                assert!(
                    out >= previous,
                    "{peak}: {step} cd/m² gives {out}, below {previous}"
                );
                previous = out;
            }
        }
    }

    #[test]
    fn a_saturated_highlight_keeps_its_hue() {
        let out = Curve::new(1000.0).apply([1000.0, 500.0, 100.0]);
        assert_near(out[0], 1.0, 1e-6, "red");
        assert_near(out[1] / out[0], 0.5, 1e-12, "green ratio");
        assert_near(out[2] / out[0], 0.1, 1e-12, "blue ratio");
    }

    #[test]
    fn a_source_up_to_sdr_peak_is_only_scaled() {
        for peak in [
            100.0,
            SDR_PEAK_NITS,
            0.0,
            -100.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            let curve = Curve::new(peak);
            assert!(!curve.compresses(), "peak {peak} must not compress");
            assert_near(curve.pq_peak(), 1.0, 0.0, "pq_peak");
            assert_near(curve.ks(), 1.0, 0.0, "ks");
            assert_near(curve.em(), 1.0, 0.0, "em");
            assert_near(curve.slope(), 1.0, 0.0, "slope");
            for nits in [0.0, 50.0, 100.0, 200.0, 1000.0] {
                let out = curve.apply([nits, nits / 2.0, nits]);
                assert_near(out[0], nits / SDR_PEAK_NITS, 0.0, "red");
                assert_near(out[1], nits / 2.0 / SDR_PEAK_NITS, 0.0, "green");
            }
        }
    }

    #[test]
    fn curve_parameters_match_a_compressing_source() {
        let curve = Curve::new(1000.0);
        let pq_peak = pq_inverse(1000.0);
        let ks = pq_inverse(KNEE * SDR_PEAK_NITS) / pq_peak;
        let em = pq_inverse(SDR_PEAK_NITS) / pq_peak;
        assert!(curve.compresses());
        assert_near(curve.pq_peak(), pq_peak, 1e-12, "pq_peak");
        assert_near(curve.ks(), ks, 1e-12, "ks");
        assert_near(curve.em(), em, 1e-12, "em");
        assert_near(curve.slope(), (1.0 - ks) / (em - ks), 1e-12, "slope");
    }
}
