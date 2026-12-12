//! Number conversions that `From` does not offer, each with the reason it is safe here.

/// A sample computed in `f64`, as a sample.
#[allow(
    clippy::cast_possible_truncation,
    reason = "samples and gains are near 1.0, far inside f32's range; only precision is lost"
)]
pub fn sample(value: f64) -> f32 {
    value as f32
}

/// A count of frames in a buffer, as a number to compute with.
#[allow(
    clippy::cast_precision_loss,
    reason = "buffers hold far fewer than 2^52 frames"
)]
pub fn real(count: usize) -> f64 {
    count as f64
}

/// The loudest sample the pipeline lets in: 36 dB above full scale. Real sound stays far below, and the filters' sums
/// stay far from infinity.
pub const LOUDEST: f32 = 64.0;

/// `value` as a sample that is safe to compute with: a file can hold any float. What is not a finite number becomes
/// silence, and the rest is cut at [`LOUDEST`].
pub fn tame(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-LOUDEST, LOUDEST)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wild_samples_are_tamed() {
        let wild = [0.5, -64.0, 1e37, f32::MIN, f32::NAN, f32::INFINITY];
        let tamed = wild.map(tame).to_vec();
        assert_eq!(tamed, [0.5, -64.0, 64.0, -64.0, 0.0, 0.0]);
    }

    #[test]
    fn values_survive_the_conversion() {
        assert_eq!(sample(0.5).to_bits(), 0.5_f32.to_bits());
        assert_eq!(real(1 << 40).to_bits(), 1_099_511_627_776.0_f64.to_bits());
    }
}
