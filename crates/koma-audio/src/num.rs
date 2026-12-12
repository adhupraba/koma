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

/// How long `frames` frames last at `rate` hertz, in nanoseconds.
pub fn nanos(frames: u64, rate: u32) -> i64 {
    let nanos = u128::from(frames) * 1_000_000_000 / u128::from(rate);
    i64::try_from(nanos).unwrap_or(i64::MAX)
}

/// How many whole frames at `rate` hertz fit into `nanos` nanoseconds; none into a negative time.
pub fn frames(nanos: i64, rate: u32) -> u64 {
    let frames = u128::try_from(nanos).unwrap_or(0) * u128::from(rate) / 1_000_000_000;
    u64::try_from(frames).unwrap_or(u64::MAX)
}

/// `part` of `whole`, as a gain.
#[allow(
    clippy::cast_precision_loss,
    reason = "a limiter's sums stay below 2^52, which f64 holds exactly"
)]
pub fn ratio(part: u64, whole: u64) -> f32 {
    sample(part as f64 / whole as f64)
}

/// The gain, as a share of the whole number `unity`, that brings `peak` (1.0 or more) down to 1.0. Rounded down.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the quotient lies between 0 and unity, and a fraction is cut off on purpose"
)]
pub fn gain_for(peak: f32, unity: u32) -> u32 {
    (f64::from(unity) / f64::from(peak)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_time_convert() {
        assert_eq!(nanos(3, 8_000), 375_000);
        assert_eq!(nanos(u64::MAX, 1), i64::MAX);
        assert_eq!(frames(375_000, 8_000), 3);
        assert_eq!(frames(374_999, 8_000), 2);
        assert_eq!(frames(-1, 8_000), 0);
        assert_eq!(frames(i64::MAX, u32::MAX), u64::MAX);
    }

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
        assert_eq!(ratio(3, 4).to_bits(), 0.75_f32.to_bits());
        assert_eq!(gain_for(1.0, 100), 100);
        assert_eq!(gain_for(3.0, 100), 33);
    }
}
