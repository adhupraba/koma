//! Media time: nanoseconds on a timeline, and conversion from and to container time bases.

/// Nanoseconds in one second.
const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// Nanoseconds in one millisecond.
const NANOS_PER_MILLI: i64 = 1_000_000;

/// A point or a span on a media timeline, in nanoseconds.
///
/// Signed, so offsets such as audio or subtitle delay can be negative. An `i64` covers about ±292 years.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaTime(i64);

impl MediaTime {
    /// The start of a timeline.
    pub const ZERO: MediaTime = MediaTime(0);

    /// A time of `nanos` nanoseconds.
    #[must_use]
    pub const fn from_nanos(nanos: i64) -> MediaTime {
        MediaTime(nanos)
    }

    /// This time in nanoseconds.
    #[must_use]
    pub const fn as_nanos(self) -> i64 {
        self.0
    }

    /// A time of `millis` milliseconds, or `None` if it does not fit.
    #[must_use]
    pub const fn from_millis(millis: i64) -> Option<MediaTime> {
        match millis.checked_mul(NANOS_PER_MILLI) {
            Some(nanos) => Some(MediaTime(nanos)),
            None => None,
        }
    }

    /// This time in whole milliseconds, truncated toward zero.
    #[must_use]
    pub const fn as_millis(self) -> i64 {
        self.0 / NANOS_PER_MILLI
    }

    /// `self + rhs`, or `None` on overflow.
    #[must_use]
    pub const fn checked_add(self, rhs: MediaTime) -> Option<MediaTime> {
        match self.0.checked_add(rhs.0) {
            Some(nanos) => Some(MediaTime(nanos)),
            None => None,
        }
    }

    /// `self - rhs`, or `None` on overflow.
    #[must_use]
    pub const fn checked_sub(self, rhs: MediaTime) -> Option<MediaTime> {
        match self.0.checked_sub(rhs.0) {
            Some(nanos) => Some(MediaTime(nanos)),
            None => None,
        }
    }

    /// The time of `ticks` units of `base`, rounded to the nearest nanosecond with halves away from zero (as
    /// FFmpeg's `av_rescale_q`), or `None` if it does not fit.
    #[must_use]
    pub fn from_ticks(ticks: i64, base: TimeBase) -> Option<MediaTime> {
        let numerator = i128::from(ticks) * i128::from(base.num) * NANOS_PER_SECOND;
        i64::try_from(div_round(numerator, i128::from(base.den)))
            .ok()
            .map(MediaTime)
    }

    /// This time in units of `base`, rounded to the nearest unit with halves away from zero, or `None` if it
    /// does not fit.
    #[must_use]
    pub fn to_ticks(self, base: TimeBase) -> Option<i64> {
        let numerator = i128::from(self.0) * i128::from(base.den);
        i64::try_from(div_round(
            numerator,
            i128::from(base.num) * NANOS_PER_SECOND,
        ))
        .ok()
    }
}

/// A container's time unit: `num / den` seconds, both positive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeBase {
    num: i32,
    den: i32,
}

impl TimeBase {
    /// The time base `num / den` seconds, or `None` unless both parts are positive.
    #[must_use]
    pub const fn new(num: i32, den: i32) -> Option<TimeBase> {
        if num > 0 && den > 0 {
            Some(TimeBase { num, den })
        } else {
            None
        }
    }

    /// The numerator.
    #[must_use]
    pub const fn num(self) -> i32 {
        self.num
    }

    /// The denominator.
    #[must_use]
    pub const fn den(self) -> i32 {
        self.den
    }
}

/// `numerator / divisor` rounded to the nearest integer, halves away from zero; `divisor` is positive.
fn div_round(numerator: i128, divisor: i128) -> i128 {
    let quotient = numerator / divisor;
    let remainder = numerator % divisor;
    if 2 * remainder.abs() >= divisor {
        quotient + numerator.signum()
    } else {
        quotient
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(num: i32, den: i32) -> TimeBase {
        TimeBase::new(num, den).unwrap()
    }

    #[test]
    fn time_base_needs_positive_parts() {
        assert_eq!(TimeBase::new(0, 1), None);
        assert_eq!(TimeBase::new(1, 0), None);
        assert_eq!(TimeBase::new(-1, 1), None);
        assert_eq!(TimeBase::new(1, -1), None);
        let b = base(1001, 24000);
        assert_eq!((b.num(), b.den()), (1001, 24000));
    }

    #[test]
    fn ticks_convert_to_nanoseconds() {
        assert_eq!(
            MediaTime::from_ticks(90_000, base(1, 90_000)),
            Some(MediaTime::from_nanos(1_000_000_000))
        );
        assert_eq!(
            MediaTime::from_ticks(1, base(1001, 24000)),
            Some(MediaTime::from_nanos(41_708_333))
        );
        assert_eq!(
            MediaTime::from_ticks(2, base(1, 3)),
            Some(MediaTime::from_nanos(666_666_667))
        );
        assert_eq!(
            MediaTime::from_ticks(-2, base(1, 3)),
            Some(MediaTime::from_nanos(-666_666_667))
        );
    }

    #[test]
    fn ticks_round_half_away_from_zero() {
        let half_ns = base(1, 2_000_000_000);
        assert_eq!(
            MediaTime::from_ticks(1, half_ns),
            Some(MediaTime::from_nanos(1))
        );
        assert_eq!(
            MediaTime::from_ticks(-1, half_ns),
            Some(MediaTime::from_nanos(-1))
        );
        assert_eq!(
            MediaTime::from_ticks(3, half_ns),
            Some(MediaTime::from_nanos(2))
        );
        assert_eq!(
            MediaTime::from_ticks(-3, half_ns),
            Some(MediaTime::from_nanos(-2))
        );
    }

    #[test]
    fn nanoseconds_convert_to_ticks_rounding_half_away_from_zero() {
        let half_second = base(1, 2);
        assert_eq!(
            MediaTime::from_nanos(250_000_000).to_ticks(half_second),
            Some(1)
        );
        assert_eq!(
            MediaTime::from_nanos(-250_000_000).to_ticks(half_second),
            Some(-1)
        );
        assert_eq!(
            MediaTime::from_nanos(249_999_999).to_ticks(half_second),
            Some(0)
        );
        assert_eq!(
            MediaTime::from_nanos(750_000_000).to_ticks(half_second),
            Some(2)
        );
        assert_eq!(
            MediaTime::from_nanos(41_708_333).to_ticks(base(1001, 24000)),
            Some(1)
        );
    }

    #[test]
    fn conversions_that_overflow_give_none() {
        assert_eq!(MediaTime::from_ticks(i64::MAX, base(1, 1)), None);
        assert_eq!(
            MediaTime::from_nanos(i64::MAX).to_ticks(base(1, 2_000_000_000)),
            None
        );
    }

    #[test]
    fn milliseconds_and_arithmetic() {
        assert_eq!(
            MediaTime::from_millis(1_500),
            Some(MediaTime::from_nanos(1_500_000_000))
        );
        assert_eq!(MediaTime::from_millis(i64::MAX), None);
        assert_eq!(MediaTime::from_nanos(1_999_999).as_millis(), 1);
        assert_eq!(MediaTime::from_nanos(-1_500_000).as_millis(), -1);
        let a = MediaTime::from_nanos(5);
        assert_eq!(
            a.checked_add(MediaTime::from_nanos(2)),
            Some(MediaTime::from_nanos(7))
        );
        assert_eq!(
            a.checked_sub(MediaTime::from_nanos(7)),
            Some(MediaTime::from_nanos(-2))
        );
        assert_eq!(
            MediaTime::from_nanos(i64::MAX).checked_add(MediaTime::from_nanos(1)),
            None
        );
        assert_eq!(
            MediaTime::from_nanos(i64::MIN).checked_sub(MediaTime::from_nanos(1)),
            None
        );
        assert_eq!(MediaTime::ZERO.as_nanos(), 0);
        assert_eq!(MediaTime::from_nanos(-7).as_nanos(), -7);
    }
}
