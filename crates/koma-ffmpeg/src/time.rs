//! Conversions from FFmpeg timestamps to Koma's [`MediaTime`].

use ffmpeg_sys_next as sys;
use koma_core::{MediaTime, TimeBase};

/// The time base of FFmpeg's `AV_TIME_BASE`, microseconds (container durations).
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 10"))]
pub(crate) const MICROSECONDS: Option<TimeBase> = TimeBase::new(1, 1_000_000);

/// The time of `ticks` in `base`, or `None` for `AV_NOPTS_VALUE`, a missing time base or an overflow.
pub(crate) fn media_time(ticks: i64, base: Option<TimeBase>) -> Option<MediaTime> {
    base.filter(|_| ticks != sys::AV_NOPTS_VALUE)
        .and_then(|base| MediaTime::from_ticks(ticks, base))
}

/// Like [`media_time`], but also `None` unless `ticks` is positive.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 10"))]
pub(crate) fn media_duration(ticks: i64, base: Option<TimeBase>) -> Option<MediaTime> {
    Some(ticks)
        .filter(|ticks| *ticks > 0)
        .and_then(|ticks| media_time(ticks, base))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(num: i32, den: i32) -> Option<TimeBase> {
        TimeBase::new(num, den)
    }

    #[test]
    fn media_time_converts_ticks() {
        assert_eq!(
            media_time(90_000, base(1, 90_000)),
            Some(MediaTime::from_nanos(1_000_000_000))
        );
        assert_eq!(media_time(-21, base(1, 1000)), MediaTime::from_millis(-21));
        assert_eq!(
            media_time(1_458_667, MICROSECONDS),
            Some(MediaTime::from_nanos(1_458_667_000))
        );
    }

    #[test]
    fn media_time_treats_nopts_as_none() {
        assert_eq!(media_time(sys::AV_NOPTS_VALUE, base(1, 1000)), None);
        assert_eq!(media_time(5, None), None);
        assert_eq!(media_time(i64::MAX, base(1, 1)), None);
    }

    #[test]
    fn durations_must_be_positive() {
        assert_eq!(
            media_duration(40, base(1, 1000)),
            MediaTime::from_millis(40)
        );
        assert_eq!(media_duration(0, base(1, 1000)), None);
        assert_eq!(media_duration(-5, base(1, 1000)), None);
        assert_eq!(media_duration(sys::AV_NOPTS_VALUE, base(1, 1000)), None);
    }
}
