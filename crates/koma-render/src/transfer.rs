//! Transfer curves: signal values to linear light and back (ITU-R BT.1886, IEC 61966-2-1 sRGB, SMPTE ST 2084 PQ and
//! ITU-R BT.2100 HLG). Pure functions in `f64`; the reference the convert and output shaders are tested against
//! (ADR-0045).

use crate::colour::Transfer;

/// The luminance PQ encodes as 1.0, in cd/m².
const PQ_PEAK_NITS: f64 = 10_000.0;
/// PQ `m1` = 2610 / 16384 (SMPTE ST 2084; ITU-R BT.2100, table 4).
const M1: f64 = 0.159_301_757_812_5;
/// PQ `m2` = 2523 / 4096 × 128.
const M2: f64 = 78.843_75;
/// PQ `c1` = 3424 / 4096.
const C1: f64 = 0.835_937_5;
/// PQ `c2` = 2413 / 4096 × 32.
const C2: f64 = 18.851_562_5;
/// PQ `c3` = 2392 / 4096 × 32.
const C3: f64 = 18.687_5;
/// HLG `a` (ITU-R BT.2100, table 5).
const HLG_A: f64 = 0.178_832_77;
/// HLG `b` = 1 − 4a.
const HLG_B: f64 = 0.284_668_92;
/// HLG `c` = 0.5 − a·ln(4a).
const HLG_C: f64 = 0.559_910_73;
/// The peak of the display HLG is shown for, in cd/m².
const HLG_PEAK_NITS: f64 = 1000.0;
/// The HLG system gamma for a 1000 cd/m² display (ITU-R BT.2100, table 5).
const HLG_GAMMA: f64 = 1.2;
/// The BT.2020 luminance weights of R, G and B (ITU-R BT.2100, table 5); HLG content is BT.2020.
const BT2020_LUMINANCE: [f64; 3] = [0.2627, 0.6780, 0.0593];

/// Turns a signal value in 0 to 1 into linear light.
///
/// The SDR curves give 1.0 for white: BT.1886 as display gamma 2.4 (white 1, black 0) and sRGB by its piecewise curve.
/// PQ gives absolute light in cd/m² (the ST 2084 EOTF). HLG gives scene light in 0 to 1 (the BT.2100 inverse OETF);
/// [`hlg_to_display`] adds the system gamma, which needs all three channels.
///
/// Negative inputs are clamped to 0 so limited-range footroom never produces `NaN` or flips sign in HLG; PQ inputs
/// above 1 are clamped to 1 so the ST 2084 denominator stays positive.
#[must_use]
pub fn to_linear(transfer: Transfer, v: f64) -> f64 {
    let v = v.max(0.0);
    match transfer {
        Transfer::Bt1886 => v.powf(2.4),
        Transfer::Srgb if v <= 0.040_45 => v / 12.92,
        Transfer::Srgb => ((v + 0.055) / 1.055).powf(2.4),
        Transfer::Linear => v,
        Transfer::Pq => {
            let p = v.min(1.0).powf(1.0 / M2);
            PQ_PEAK_NITS * ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
        }
        Transfer::Hlg if v <= 0.5 => v * v / 3.0,
        Transfer::Hlg => (((v - HLG_C) / HLG_A).exp() + HLG_B) / 12.0,
    }
}

/// Turns an HLG `R'G'B'` signal into display light in cd/m² for a 1000 cd/m² display: the inverse OETF, then the
/// BT.2100 OOTF with system gamma 1.2 on the BT.2020 luminance, so a highlight keeps its hue.
#[must_use]
pub fn hlg_to_display(rgb: [f64; 3]) -> [f64; 3] {
    let scene = rgb.map(|v| to_linear(Transfer::Hlg, v));
    let luminance: f64 = scene.iter().zip(BT2020_LUMINANCE).map(|(c, w)| c * w).sum();
    let gain = HLG_PEAK_NITS * luminance.powf(HLG_GAMMA - 1.0);
    scene.map(|c| c * gain)
}

/// Encodes linear light in 0 to 1 with the sRGB curve (IEC 61966-2-1). Inputs outside 0 to 1 are clamped to that range.
#[must_use]
pub fn srgb_encode(light: f64) -> f64 {
    let light = light.clamp(0.0, 1.0);
    if light <= 0.003_130_8 {
        12.92 * light
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

/// Encodes light in cd/m² as a PQ signal in 0 to 1 (the SMPTE ST 2084 inverse EOTF). Negative inputs are clamped to 0.
#[must_use]
pub fn pq_inverse(nits: f64) -> f64 {
    let nits = nits.max(0.0);
    let y = (nits / PQ_PEAK_NITS).powf(M1);
    ((C1 + C2 * y) / (1.0 + C3 * y)).powf(M2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_near(actual: f64, expected: f64, tolerance: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{what}: {actual} is not {expected} within {tolerance}"
        );
    }

    #[test]
    fn pq_encodes_the_peak_and_reference_white() {
        // BT.2408: 203 cd/m² is 58 % of the PQ signal.
        assert_near(pq_inverse(10_000.0), 1.0, 1e-12, "10 000 cd/m²");
        assert_near(pq_inverse(203.0), 0.5806, 1e-4, "203 cd/m²");
    }

    #[test]
    fn pq_decodes_to_cd_per_square_metre() {
        assert_near(to_linear(Transfer::Pq, 0.5806), 203.0, 0.5, "0.5806");
        assert_near(to_linear(Transfer::Pq, 1.0), 10_000.0, 1e-9, "1.0");
        assert_near(to_linear(Transfer::Pq, 0.0), 0.0, 1e-12, "0.0");
        for nits in [0.01, 1.0, 100.0, 1000.0, 4000.0] {
            let back = to_linear(Transfer::Pq, pq_inverse(nits));
            assert_near(back, nits, nits * 1e-9, "round trip");
        }
    }

    #[test]
    fn srgb_meets_at_the_joint_and_inverts() {
        assert_near(srgb_encode(0.003_130_8), 0.040_45, 1e-6, "joint");
        assert_near(
            to_linear(Transfer::Srgb, 0.040_45),
            0.040_45 / 12.92,
            0.0,
            "decode joint",
        );
        assert_near(srgb_encode(1.0), 1.0, 1e-12, "white");
        assert_near(srgb_encode(0.5), 0.735_356_983_052_449_5, 1e-12, "half");
        for light in [0.0, 0.001, 0.003_130_8, 0.2, 0.5, 1.0] {
            let back = to_linear(Transfer::Srgb, srgb_encode(light));
            assert_near(back, light, 1e-12, "round trip");
        }
    }

    #[test]
    fn bt1886_is_gamma_2_4_and_linear_is_unchanged() {
        assert_near(
            to_linear(Transfer::Bt1886, 0.5),
            0.189_464_570_813_799_78,
            1e-15,
            "BT.1886",
        );
        assert_near(
            to_linear(Transfer::Bt1886, 1.0),
            1.0,
            1e-15,
            "BT.1886 white",
        );
        assert_near(to_linear(Transfer::Linear, 0.3), 0.3, 0.0, "linear");
    }

    #[test]
    fn hlg_puts_reference_white_at_203_on_a_1000_display() {
        // BT.2408: HLG reference white is a 75 % signal, 203 cd/m² on a 1000 cd/m² display.
        assert_near(hlg_to_display([0.75; 3])[1], 203.0, 1.0, "75 %");
        let peak = hlg_to_display([1.0; 3]);
        for channel in peak {
            assert_near(channel, 1000.0, 1e-3, "peak");
        }
        // The lower branch: E = E'² / 3.
        let half = hlg_to_display([0.5; 3]);
        assert_near(half[2], 1000.0 * (1.0_f64 / 12.0).powf(1.2), 1e-9, "50 %");
    }

    #[test]
    fn hlg_system_gamma_acts_on_bt2020_luminance() {
        for (channel, weight) in [0.2627_f64, 0.6780, 0.0593].into_iter().enumerate() {
            let mut signal = [0.0; 3];
            signal[channel] = 1.0;
            let light = hlg_to_display(signal);
            assert_near(light[channel], 1000.0 * weight.powf(0.2), 1e-3, "primary");
            let others: f64 = light.iter().sum::<f64>() - light[channel];
            assert_near(others, 0.0, 0.0, "other channels");
        }
    }

    #[test]
    fn out_of_range_inputs_are_clamped() {
        for transfer in [
            Transfer::Bt1886,
            Transfer::Srgb,
            Transfer::Linear,
            Transfer::Pq,
            Transfer::Hlg,
        ] {
            assert_near(to_linear(transfer, -0.1), 0.0, 0.0, "negative signal");
        }
        for input in [[-0.1; 3], [0.0; 3]] {
            for channel in hlg_to_display(input) {
                assert_near(channel, 0.0, 0.0, "HLG black or footroom");
            }
        }
        assert_near(to_linear(Transfer::Pq, 2.0), 10_000.0, 0.0, "PQ above 1");
        assert_near(
            pq_inverse(-10.0),
            pq_inverse(0.0),
            0.0,
            "negative PQ luminance",
        );
        assert_near(
            to_linear(Transfer::Pq, pq_inverse(-10.0)),
            0.0,
            1e-12,
            "negative PQ round trip",
        );
        assert_near(srgb_encode(-0.1), 0.0, 0.0, "negative sRGB light");
        assert_near(srgb_encode(1.5), 1.0, 1e-12, "sRGB light above 1");
    }
}
