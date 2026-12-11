//! Recognising the FFmpeg log messages Koma acts on.

use std::ffi::c_int;

use ffmpeg_sys_next as sys;

/// The start of the message `avformat_new_stream` logs at error level when a file has more streams than
/// `max_streams` (`libavformat/options.c`, lines 253 to 257, FFmpeg 9.1).
const STREAM_LIMIT: &[u8] = b"Number of streams exceeds max_streams parameter";

/// The start of the message the Matroska demuxer logs at error level when a file has more track entries than
/// `max_streams`; it drops the rest before creating streams, so `avformat_new_stream` never refuses one
/// (`libavformat/matroskadec.c`, lines 1342 to 1347, FFmpeg 9.1, checked 2026-12-11).
const TRACK_LIMIT: &[u8] = b"Number of tracks exceeds max_streams";

/// Whether a log message, given by its level and format string, reports that the stream limit was hit. It is the
/// only reliable sign: opening then fails with `AVERROR(ENOMEM)`, which damaged files also cause, or the stream is
/// dropped silently.
pub(crate) fn is_stream_limit(level: c_int, fmt: &[u8]) -> bool {
    level <= sys::AV_LOG_ERROR && (fmt.starts_with(STREAM_LIMIT) || fmt.starts_with(TRACK_LIMIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] =
        b"Number of streams exceeds max_streams parameter (%d), see the documentation if you wish to increase it\n";

    #[test]
    fn stream_limit_messages_are_recognised() {
        assert!(is_stream_limit(sys::AV_LOG_ERROR, TEXT));
        assert!(is_stream_limit(sys::AV_LOG_FATAL, TEXT));
        assert!(!is_stream_limit(sys::AV_LOG_WARNING, TEXT));
        assert!(!is_stream_limit(sys::AV_LOG_ERROR, b"Invalid data found\n"));
        let tracks = b"Number of tracks exceeds max_streams (%d)\n";
        assert!(is_stream_limit(sys::AV_LOG_ERROR, tracks));
        assert!(!is_stream_limit(sys::AV_LOG_WARNING, tracks));
    }
}
