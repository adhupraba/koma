//! The decisions of decoding, kept out of `ffi::decode` so its unsafe calls stay thin and the tests reach every
//! branch directly.

use std::ffi::c_int;
use std::num::NonZeroU32;

use ffmpeg_sys_next as sys;

use crate::FfmpegError;
use crate::error::from_code;

/// FFmpeg's "try again" code, `AVERROR(EAGAIN)`.
const AGAIN: c_int = sys::AVERROR(sys::EAGAIN);

/// What sending a packet to a decoder gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// The decoder took the packet.
    Accepted,
    /// The decoder did not take the packet: it holds frames that must be received first. Receive frames until
    /// [`ReceiveOutcome::NeedsInput`], then send the same packet again.
    Full,
}

/// What asking a decoder for a frame gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveOutcome {
    /// The frame now holds a decoded frame.
    Frame,
    /// The decoder needs more packets before it can give another frame.
    NeedsInput,
    /// The decoder has given every frame since the end of the stream was sent; flush it to decode again.
    EndOfStream,
}

/// What `avcodec_send_packet`'s `code` means: 0 [`SendOutcome::Accepted`], `AVERROR(EAGAIN)` [`SendOutcome::Full`],
/// anything else an error.
pub(crate) fn send_outcome(code: c_int) -> Result<SendOutcome, FfmpegError> {
    match code {
        0 => Ok(SendOutcome::Accepted),
        AGAIN => Ok(SendOutcome::Full),
        code => Err(from_code(code)),
    }
}

/// What `avcodec_receive_frame`'s `code` means: 0 [`ReceiveOutcome::Frame`], `AVERROR(EAGAIN)`
/// [`ReceiveOutcome::NeedsInput`], `AVERROR_EOF` [`ReceiveOutcome::EndOfStream`], anything else an error.
pub(crate) fn receive_outcome(code: c_int) -> Result<ReceiveOutcome, FfmpegError> {
    match code {
        0 => Ok(ReceiveOutcome::Frame),
        AGAIN => Ok(ReceiveOutcome::NeedsInput),
        sys::AVERROR_EOF => Ok(ReceiveOutcome::EndOfStream),
        code => Err(from_code(code)),
    }
}

/// The `AVCodecContext.thread_count` for `threads`: 0 (FFmpeg picks a count from the processors) for `None`, else the
/// count, capped at `c_int::MAX`.
pub(crate) fn thread_count(threads: Option<NonZeroU32>) -> c_int {
    threads.map_or(0, |threads| {
        c_int::try_from(threads.get()).unwrap_or(c_int::MAX)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_outcomes_map() {
        assert_eq!(send_outcome(0), Ok(SendOutcome::Accepted));
        assert_eq!(send_outcome(AGAIN), Ok(SendOutcome::Full));
        assert_eq!(
            send_outcome(sys::AVERROR_INVALIDDATA),
            Err(FfmpegError::InvalidData)
        );
    }

    #[test]
    fn receive_outcomes_map() {
        assert_eq!(receive_outcome(0), Ok(ReceiveOutcome::Frame));
        assert_eq!(receive_outcome(AGAIN), Ok(ReceiveOutcome::NeedsInput));
        assert_eq!(
            receive_outcome(sys::AVERROR_EOF),
            Ok(ReceiveOutcome::EndOfStream)
        );
        assert_eq!(
            receive_outcome(sys::AVERROR(sys::ENOMEM)),
            Err(FfmpegError::OutOfMemory)
        );
    }

    #[test]
    fn thread_counts_map() {
        assert_eq!(thread_count(None), 0);
        assert_eq!(thread_count(NonZeroU32::new(2)), 2);
        assert_eq!(thread_count(NonZeroU32::new(u32::MAX)), c_int::MAX);
    }
}
