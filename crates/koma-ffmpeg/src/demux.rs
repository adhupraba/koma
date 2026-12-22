//! The decisions of reading packets and seeking, kept out of `ffi::demux` so its unsafe shims stay thin and the
//! tests reach every branch directly.

use std::ffi::c_int;

use ffmpeg_sys_next as sys;
use koma_core::{MediaTime, SourceError};

use crate::FfmpegError;
use crate::error::{failure, from_code};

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

/// FFmpeg's "try again" code, `AVERROR(EAGAIN)`.
const AGAIN: c_int = sys::AVERROR(sys::EAGAIN);

/// How often FFmpeg may ask for another call without giving a packet. Each call goes 64 KiB further, so a file would
/// need a hole of 4 GiB to get here; the limit is there so that FFmpeg cannot hold the thread for good.
pub(crate) const TRIES: u32 = 1 << 16;

/// Whether `av_read_frame` asks with `code` to be called again. The MPEG-TS demuxer does so when it finds no packet in
/// 64 KiB, as in a damaged stretch (`mpegts_resync` in `libavformat/mpegts.c`, FFmpeg 9.1, read 2026-12-13).
pub(crate) fn asks_again(code: c_int) -> bool {
    code == AGAIN
}

/// The size of a packet of `len` bytes as FFmpeg counts it.
///
/// # Errors
/// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` when `len` does not fit in a C `int`.
pub(crate) fn packet_size(len: usize) -> Result<c_int, FfmpegError> {
    c_int::try_from(len).map_err(|_| from_code(sys::AVERROR(sys::EINVAL)))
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

/// Whether `Demuxer::read_packet` returns a packet of stream `index` whose `AVStream.discard` is `discard`, when
/// `MediaInfo` lists `known` streams: only for an active stream ([`is_active`]) that `MediaInfo` lists. A stream
/// FFmpeg adds after opening (a new MPEG-TS PID, say) has an index of `known` or more and is never set inactive.
pub(crate) fn is_returned(index: usize, known: usize, discard: c_int) -> bool {
    index < known && is_active(discard)
}

/// Whether a seek FFmpeg refused with `code` is tried again forward (`min_ts` at the target): only when no read failed
/// (`stored` is `None`). Formats that seek through FFmpeg's generic index refuse a target before their first entry;
/// after a failed read, a retry could succeed once the source recovered, land after the target and lose the source's
/// error, and a source that keeps failing would make the seek wait for it twice.
pub(crate) fn retries_forward(code: c_int, stored: Option<SourceError>) -> bool {
    code < 0 && stored.is_none()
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
    fn only_try_again_asks_for_another_call() {
        assert!(asks_again(sys::AVERROR(sys::EAGAIN)));
        for code in [0, sys::AVERROR_EOF, sys::AVERROR(sys::EIO)] {
            assert!(!asks_again(code), "{code}");
        }
    }

    #[test]
    fn only_streams_discarded_entirely_are_inactive() {
        assert!(is_active(sys::AVDiscard::AVDISCARD_DEFAULT as c_int));
        assert!(is_active(sys::AVDiscard::AVDISCARD_NONKEY as c_int));
        assert!(!is_active(sys::AVDiscard::AVDISCARD_ALL as c_int));
    }

    #[test]
    fn only_packets_of_active_known_streams_are_returned() {
        let active = sys::AVDiscard::AVDISCARD_DEFAULT as c_int;
        let inactive = sys::AVDiscard::AVDISCARD_ALL as c_int;
        assert!(is_returned(0, 2, active));
        assert!(is_returned(1, 2, active));
        assert!(!is_returned(1, 2, inactive));
        // A stream FFmpeg added after opening has an index past the streams `MediaInfo` lists.
        assert!(!is_returned(2, 2, active));
        assert!(!is_returned(3, 2, active));
        assert!(!is_returned(0, 0, active));
    }

    #[test]
    fn a_seek_is_retried_only_when_no_read_failed() {
        assert!(retries_forward(-1, None));
        assert!(!retries_forward(0, None));
        assert!(!retries_forward(-1, Some(SourceError::TimedOut)));
        assert!(!retries_forward(
            sys::AVERROR_EXIT,
            Some(SourceError::Interrupted)
        ));
    }

    #[test]
    fn a_packet_size_is_a_c_int() {
        let max = usize::try_from(c_int::MAX).unwrap();
        assert_eq!(packet_size(0), Ok(0));
        assert_eq!(packet_size(max), Ok(c_int::MAX));
        assert_eq!(
            packet_size(max + 1),
            Err(FfmpegError::Ffmpeg {
                code: sys::AVERROR(sys::EINVAL)
            })
        );
    }

    #[test]
    fn seek_micros_rounds_down() {
        assert_eq!(seek_micros(MediaTime::from_nanos(1_500_000_999)), 1_500_000);
        assert_eq!(seek_micros(MediaTime::from_nanos(-1)), -1);
        assert_eq!(seek_micros(MediaTime::from_nanos(-1_000)), -1);
        assert_eq!(seek_micros(MediaTime::ZERO), 0);
    }
}
