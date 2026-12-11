//! The error type of this crate and the mapping of FFmpeg's error codes to it.

use std::ffi::c_int;

use ffmpeg_sys_next as sys;
use koma_core::SourceError;

/// Why FFmpeg cannot be used, or why it failed on a file. Messages carry no paths, titles or other user data
/// (ADR-0028).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FfmpegError {
    /// A library's major version at run time differs from the one Koma was compiled against.
    #[error("FFmpeg's {library} has major version {runtime}, but Koma was built for {compiled}")]
    VersionMismatch {
        /// The library's name, for example `libavcodec`.
        library: &'static str,
        /// The major version Koma was compiled against.
        compiled: u32,
        /// The major version that is loaded.
        runtime: u32,
    },
    /// The byte source failed; the source's own error is kept.
    #[error("the source failed: {0}")]
    Source(SourceError),
    /// The stream's `Interrupt` was triggered.
    #[error("interrupted")]
    Interrupted,
    /// The data is not media FFmpeg understands, or it is damaged.
    #[error("the data is invalid or damaged")]
    InvalidData,
    /// The build has no decoder for the stream's codec.
    #[error("no decoder for this codec")]
    UnsupportedCodec,
    /// The file has more streams than Koma accepts (ADR-0026).
    #[error("the file has more than 256 streams")]
    TooManyStreams,
    /// The file has more chapters than Koma accepts (ADR-0026).
    #[error("the file has more than 1000 chapters")]
    TooManyChapters,
    /// An allocation failed.
    #[error("out of memory")]
    OutOfMemory,
    /// Any other FFmpeg error code; the message adds FFmpeg's text for it.
    #[error("FFmpeg error {code}: {}", crate::ffi::error_text(*.code))]
    Ffmpeg {
        /// FFmpeg's (negative) error code.
        code: i32,
    },
}

/// Maps a negative FFmpeg return code to an error.
pub(crate) fn from_code(code: c_int) -> FfmpegError {
    const OUT_OF_MEMORY: c_int = sys::AVERROR(sys::ENOMEM);
    match code {
        sys::AVERROR_EXIT => FfmpegError::Interrupted,
        sys::AVERROR_INVALIDDATA => FfmpegError::InvalidData,
        sys::AVERROR_DECODER_NOT_FOUND => FfmpegError::UnsupportedCodec,
        OUT_OF_MEMORY => FfmpegError::OutOfMemory,
        code => FfmpegError::Ffmpeg { code },
    }
}

/// Maps a failed call to an error, preferring the error the byte source stored: demuxers can turn a source
/// failure into an unrelated code, such as end of file or invalid data.
pub(crate) fn failure(code: c_int, stored: Option<SourceError>) -> FfmpegError {
    match stored {
        Some(SourceError::Interrupted) => FfmpegError::Interrupted,
        Some(error) => FfmpegError::Source(error),
        None => from_code(code),
    }
}

/// What opening a file gives, from FFmpeg's last return code, whether FFmpeg refused a stream over the limit and
/// the error the byte source stored: [`FfmpegError::TooManyStreams`] whenever a stream was refused (demuxers turn
/// the refusal into an unrelated code or drop the stream), else [`failure`] when the code is negative or the source
/// stored an error (FFmpeg's probing reads past a failed read as if the file ended there and can still succeed),
/// else `Ok`.
pub(crate) fn open_result(
    code: c_int,
    stream_limit_hit: bool,
    stored: Option<SourceError>,
) -> Result<(), FfmpegError> {
    if stream_limit_hit {
        Err(FfmpegError::TooManyStreams)
    } else if code < 0 || stored.is_some() {
        Err(failure(code, stored))
    } else {
        Ok(())
    }
}

/// Passes a non-negative return code through and maps a negative one to an error.
pub(crate) fn check(code: c_int) -> Result<c_int, FfmpegError> {
    if code < 0 {
        Err(from_code(code))
    } else {
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_map_to_errors() {
        assert_eq!(from_code(sys::AVERROR_EXIT), FfmpegError::Interrupted);
        assert_eq!(
            from_code(sys::AVERROR_INVALIDDATA),
            FfmpegError::InvalidData
        );
        assert_eq!(
            from_code(sys::AVERROR_DECODER_NOT_FOUND),
            FfmpegError::UnsupportedCodec
        );
        assert_eq!(
            from_code(sys::AVERROR(sys::ENOMEM)),
            FfmpegError::OutOfMemory
        );
        assert_eq!(
            from_code(sys::AVERROR(sys::EIO)),
            FfmpegError::Ffmpeg { code: -5 }
        );
    }

    #[test]
    fn stored_source_errors_win() {
        assert_eq!(
            failure(sys::AVERROR_INVALIDDATA, Some(SourceError::TimedOut)),
            FfmpegError::Source(SourceError::TimedOut)
        );
        assert_eq!(
            failure(sys::AVERROR_INVALIDDATA, Some(SourceError::Interrupted)),
            FfmpegError::Interrupted
        );
        assert_eq!(
            failure(sys::AVERROR_INVALIDDATA, None),
            FfmpegError::InvalidData
        );
    }

    #[test]
    fn opening_prefers_the_stream_limit_then_the_source() {
        use SourceError::TimedOut;
        const INVALID: c_int = sys::AVERROR_INVALIDDATA;
        assert_eq!(open_result(0, false, None), Ok(()));
        assert_eq!(open_result(3, false, None), Ok(()));
        assert_eq!(
            open_result(INVALID, false, None),
            Err(FfmpegError::InvalidData)
        );
        assert_eq!(
            open_result(INVALID, false, Some(TimedOut)),
            Err(FfmpegError::Source(TimedOut))
        );
        // FFmpeg's probing reads past a failed read as if the file ended there.
        assert_eq!(
            open_result(0, false, Some(TimedOut)),
            Err(FfmpegError::Source(TimedOut))
        );
        assert_eq!(
            open_result(0, false, Some(SourceError::Interrupted)),
            Err(FfmpegError::Interrupted)
        );
        assert_eq!(
            open_result(sys::AVERROR(sys::ENOMEM), true, None),
            Err(FfmpegError::TooManyStreams)
        );
        assert_eq!(
            open_result(0, true, Some(TimedOut)),
            Err(FfmpegError::TooManyStreams)
        );
    }

    #[test]
    fn check_passes_non_negative_codes() {
        assert_eq!(check(0), Ok(0));
        assert_eq!(check(5), Ok(5));
        assert_eq!(check(-1), Err(FfmpegError::Ffmpeg { code: -1 }));
    }

    #[test]
    fn messages_carry_no_user_data() {
        let messages = [
            (
                FfmpegError::Ffmpeg {
                    code: sys::AVERROR_EXTERNAL,
                },
                "FFmpeg error -542398533: Generic error in an external library",
            ),
            (
                FfmpegError::Source(SourceError::TimedOut),
                "the source failed: timed out",
            ),
            (FfmpegError::Interrupted, "interrupted"),
            (FfmpegError::InvalidData, "the data is invalid or damaged"),
            (FfmpegError::UnsupportedCodec, "no decoder for this codec"),
            (
                FfmpegError::TooManyStreams,
                "the file has more than 256 streams",
            ),
            (
                FfmpegError::TooManyChapters,
                "the file has more than 1000 chapters",
            ),
            (FfmpegError::OutOfMemory, "out of memory"),
        ];
        for (error, message) in messages {
            assert_eq!(error.to_string(), message);
        }
    }
}
