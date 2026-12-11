//! The decisions of reading packets and seeking, kept out of `ffi::demux` so its unsafe shims stay thin and the
//! tests reach every branch directly.

use std::ffi::c_int;

use ffmpeg_sys_next as sys;
use koma_core::{MediaTime, SourceError};

use crate::FfmpegError;
use crate::error::failure;

/// What a failed `av_read_frame` (a negative `code`) gives, with the error the byte source stored: the end of the
/// file (`Ok(false)`) for `AVERROR_EOF` when the source stored nothing, else the error, the source's own first
/// ([`failure`]), because demuxers report a failed read as the end of the file.
pub(crate) fn end_or_error(code: c_int, stored: Option<SourceError>) -> Result<bool, FfmpegError> {
    if code == sys::AVERROR_EOF && stored.is_none() {
        Ok(false)
    } else {
        Err(failure(code, stored))
    }
}

/// `target` in FFmpeg's `AV_TIME_BASE` (microseconds), rounded down, so a seek never aims past the target.
pub(crate) fn seek_micros(target: MediaTime) -> i64 {
    target.as_nanos().div_euclid(1000)
}

/// Whether FFmpeg reads a stream whose `AVStream.discard` is `discard`: every value but `AVDISCARD_ALL`, which
/// `Demuxer::set_active_streams` gives inactive streams.
pub(crate) fn is_active(discard: c_int) -> bool {
    discard != sys::AVDiscard::AVDISCARD_ALL as c_int
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_or_error_keeps_source_errors() {
        assert_eq!(end_or_error(sys::AVERROR_EOF, None), Ok(false));
        assert_eq!(
            end_or_error(sys::AVERROR_EOF, Some(SourceError::TimedOut)),
            Err(FfmpegError::Source(SourceError::TimedOut))
        );
        assert_eq!(
            end_or_error(sys::AVERROR_EOF, Some(SourceError::Interrupted)),
            Err(FfmpegError::Interrupted)
        );
        assert_eq!(
            end_or_error(sys::AVERROR(sys::EIO), None),
            Err(FfmpegError::Ffmpeg { code: -5 })
        );
    }

    #[test]
    fn only_streams_discarded_entirely_are_inactive() {
        assert!(is_active(sys::AVDiscard::AVDISCARD_DEFAULT as c_int));
        assert!(is_active(sys::AVDiscard::AVDISCARD_NONKEY as c_int));
        assert!(!is_active(sys::AVDiscard::AVDISCARD_ALL as c_int));
    }

    #[test]
    fn seek_micros_rounds_down() {
        assert_eq!(seek_micros(MediaTime::from_nanos(1_500_000_999)), 1_500_000);
        assert_eq!(seek_micros(MediaTime::from_nanos(-1)), -1);
        assert_eq!(seek_micros(MediaTime::from_nanos(-1_000)), -1);
        assert_eq!(seek_micros(MediaTime::ZERO), 0);
    }
}
