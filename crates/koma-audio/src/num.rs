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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_the_conversion() {
        assert_eq!(sample(0.5).to_bits(), 0.5_f32.to_bits());
        assert_eq!(real(1 << 40).to_bits(), 1_099_511_627_776.0_f64.to_bits());
    }
}
