//! The state behind FFmpeg's AVIO callbacks: reads and seeks over a [`RandomAccess`]. Pure, so the callbacks in
//! `ffi::io` stay thin.

use std::ffi::c_int;
use std::mem::MaybeUninit;
use std::num::NonZero;

use ffmpeg_sys_next as sys;
use koma_core::{Interrupt, RandomAccess, SourceError};

/// The AVIO buffer's size, 64 KiB (a call of the step 3b plan), and the most one read callback copies.
pub(crate) const BUFFER_BYTES: usize = 65_536;

/// `AVERROR_EOF`, what [`IoState::read_buffered`] returns at the end of the stream.
const END_OF_STREAM: NonZero<c_int> =
    NonZero::new(sys::AVERROR_EOF).expect("invariant: AVERROR_EOF is a negative constant");

/// A byte source as FFmpeg reads it: the source with its interrupt, read position and last error ([`Reader`]), and
/// a zeroed scratch buffer that sources read into, because FFmpeg's memory may be uninitialised. The two are
/// separate fields so a read can borrow both: a source that panics mid-read leaves the buffer in place.
pub(crate) struct IoState {
    reader: Reader,
    scratch: Box<[u8]>,
}

/// The source, its interrupt, the read position and the error the source last reported, kept for the caller
/// because FFmpeg can turn it into an unrelated code.
struct Reader {
    source: Box<dyn RandomAccess>,
    interrupt: Interrupt,
    position: u64,
    error: Option<SourceError>,
}

impl Reader {
    /// Reads at the position into `buf` and returns the count, `AVERROR_EOF` at the end, `AVERROR_EXIT` when
    /// interrupted or `AVERROR(EIO)` when the source fails (both stored). A source that claims more bytes than
    /// `buf` holds is cut to `buf`'s length, so FFmpeg never reads past its buffer. `buf` holds at most `c_int::MAX`
    /// bytes (FFmpeg passes its size as a `c_int`).
    fn read(&mut self, buf: &mut [u8]) -> c_int {
        let result = if self.interrupt.is_triggered() {
            Err(SourceError::Interrupted)
        } else {
            self.source.read_at(self.position, buf)
        };
        match result {
            Ok(0) => sys::AVERROR_EOF,
            Ok(count) => {
                let count = count.min(buf.len());
                self.position += count as u64;
                c_int::try_from(count).unwrap_or(c_int::MAX)
            }
            Err(SourceError::Interrupted) => {
                self.error = Some(SourceError::Interrupted);
                sys::AVERROR_EXIT
            }
            Err(error) => {
                self.error = Some(error);
                sys::AVERROR(sys::EIO)
            }
        }
    }
}

impl IoState {
    /// The state of a source read from its start; `interrupt` stops its reads.
    pub(crate) fn new(source: Box<dyn RandomAccess>, interrupt: Interrupt) -> IoState {
        IoState {
            reader: Reader {
                source,
                interrupt,
                position: 0,
                error: None,
            },
            scratch: vec![0; BUFFER_BYTES].into_boxed_slice(),
        }
    }

    /// [`Reader::read`] into initialised memory, for the tests; FFmpeg's read callback goes through
    /// [`IoState::read_buffered`].
    #[cfg(test)]
    pub(crate) fn read(&mut self, buf: &mut [u8]) -> c_int {
        self.reader.read(buf)
    }

    /// FFmpeg's read callback: [`Reader::read`] into FFmpeg's memory `out`, which may be uninitialised: the source reads into the scratch
    /// buffer (at most [`BUFFER_BYTES`]) and only the bytes read are copied, so a failed read or the end of the
    /// stream leaves `out` untouched. FFmpeg relies on that: after `AVERROR_EOF` or an error it keeps using what its
    /// buffer held, for example to seek back without reading again (`libavformat/aviobuf.c`, `fill_buffer`, FFmpeg 9.1).
    /// The result is never 0 (`AVERROR_EOF` stands for the end), because FFmpeg's `avio_read` loops forever on a
    /// read callback that returns 0.
    pub(crate) fn read_buffered(&mut self, out: &mut [MaybeUninit<u8>]) -> NonZero<c_int> {
        let len = out.len().min(self.scratch.len());
        let scratch = &mut self.scratch[..len];
        let result = self.reader.read(scratch);
        let count = usize::try_from(result).unwrap_or(0);
        for (to, from) in out.iter_mut().zip(&scratch[..count]) {
            to.write(*from);
        }
        // `read` gives `AVERROR_EOF` for `Ok(0)`, so the fallback is never taken.
        NonZero::new(result).unwrap_or(END_OF_STREAM)
    }

    /// FFmpeg's seek callback: `AVSEEK_SIZE` answers the size (`AVERROR(ENOSYS)` if unknown) and keeps the
    /// position; any other `whence` moves to [`new_position`] and returns it, or returns `AVERROR(EINVAL)`.
    pub(crate) fn seek(&mut self, offset: i64, whence: c_int) -> i64 {
        let size = self.reader.source.size();
        if whence == sys::AVSEEK_SIZE {
            return size
                .and_then(|size| i64::try_from(size).ok())
                .unwrap_or(i64::from(sys::AVERROR(sys::ENOSYS)));
        }
        new_position(whence, offset, self.reader.position, size).map_or(
            i64::from(sys::AVERROR(sys::EINVAL)),
            |position| {
                self.reader.position = position;
                position.cast_signed()
            },
        )
    }

    /// The error the source last reported, once.
    pub(crate) fn take_error(&mut self) -> Option<SourceError> {
        self.reader.error.take()
    }
}

/// The position a seek moves to: `offset` from the start (`SEEK_SET`), from `position` (`SEEK_CUR`) or from
/// `size` (`SEEK_END`), with `AVSEEK_FORCE` ignored. `None` for a target below 0 or above `i64::MAX`, for
/// `SEEK_END` without a size and for any other `whence`.
pub(crate) fn new_position(
    whence: c_int,
    offset: i64,
    position: u64,
    size: Option<u64>,
) -> Option<u64> {
    let base = match whence & !sys::AVSEEK_FORCE {
        sys::SEEK_SET => 0,
        sys::SEEK_CUR => position,
        sys::SEEK_END => size?,
        _ => return None,
    };
    base.checked_add_signed(offset)
        .filter(|target| i64::try_from(*target).is_ok())
}

#[cfg(test)]
mod tests {
    use koma_core::fakes::MemoryRandomAccess;

    use super::*;
    use crate::test_media::{Unsized, memory};

    const TEN: [u8; 10] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];

    fn ten() -> IoState {
        let (source, interrupt) = memory(&TEN);
        IoState::new(source, interrupt)
    }

    fn failing_at(error: SourceError) -> IoState {
        let interrupt = Interrupt::new();
        let source = MemoryRandomAccess::new(TEN.to_vec(), interrupt.clone()).failing_at(4, error);
        IoState::new(Box::new(source), interrupt)
    }

    #[test]
    fn reads_advance_and_end_with_eof() {
        let mut state = ten();
        let mut buf = [0_u8; 4];
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(buf, [0, 1, 2, 3]);
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(buf, [4, 5, 6, 7]);
        assert_eq!(state.read(&mut buf), 2);
        assert_eq!(buf[..2], [8, 9]);
        assert_eq!(state.read(&mut buf), sys::AVERROR_EOF);
        assert_eq!(state.take_error(), None);
    }

    #[test]
    fn a_triggered_interrupt_exits() {
        // The source does not share this interrupt, so only the state's own check stops the read.
        let (source, _) = memory(&TEN);
        let interrupt = Interrupt::new();
        let mut state = IoState::new(source, interrupt.clone());
        interrupt.trigger();
        assert_eq!(state.read(&mut [0_u8; 4]), sys::AVERROR_EXIT);
        assert_eq!(state.take_error(), Some(SourceError::Interrupted));
    }

    #[test]
    fn source_errors_are_kept() {
        let mut state = failing_at(SourceError::TimedOut);
        let mut buf = [0_u8; 8];
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(state.read(&mut buf), sys::AVERROR(sys::EIO));
        assert_eq!(state.take_error(), Some(SourceError::TimedOut));
        assert_eq!(state.take_error(), None);
        let mut state = failing_at(SourceError::Interrupted);
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(state.read(&mut buf), sys::AVERROR_EXIT);
        assert_eq!(state.take_error(), Some(SourceError::Interrupted));
    }

    #[test]
    fn a_source_cannot_claim_more_than_the_buffer() {
        struct Boastful;
        impl RandomAccess for Boastful {
            fn read_at(&mut self, _offset: u64, _buf: &mut [u8]) -> Result<usize, SourceError> {
                Ok(100)
            }
            fn size(&self) -> Option<u64> {
                None
            }
        }
        let mut state = IoState::new(Box::new(Boastful), Interrupt::new());
        assert_eq!(state.read(&mut [0_u8; 4]), 4);
        assert_eq!(state.seek(0, sys::SEEK_CUR), 4);
    }

    #[test]
    fn seek_answers_size_and_moves() {
        let mut state = ten();
        let mut buf = [0_u8; 4];
        assert_eq!(state.seek(0, sys::AVSEEK_SIZE), 10);
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(buf, [0, 1, 2, 3]);
        assert_eq!(state.seek(6, sys::SEEK_SET), 6);
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(buf, [6, 7, 8, 9]);
        assert_eq!(state.seek(-2, sys::SEEK_CUR), 8);
        assert_eq!(state.seek(-3, sys::SEEK_END), 7);
        assert_eq!(state.seek(1, sys::SEEK_SET | sys::AVSEEK_FORCE), 1);
        assert_eq!(state.read(&mut buf), 4);
        assert_eq!(buf, [1, 2, 3, 4]);
    }

    #[test]
    fn an_unknown_size_is_an_error() {
        let mut state = IoState::new(Box::new(Unsized::new(&TEN)), Interrupt::new());
        assert_eq!(
            state.seek(0, sys::AVSEEK_SIZE),
            i64::from(sys::AVERROR(sys::ENOSYS))
        );
        assert_eq!(
            state.seek(-1, sys::SEEK_END),
            i64::from(sys::AVERROR(sys::EINVAL))
        );
        assert_eq!(state.seek(0, sys::SEEK_CUR), 0);
    }

    #[test]
    fn new_position_rejects_bad_targets() {
        let max = u64::try_from(i64::MAX).unwrap();
        for (whence, offset, position, size) in [
            (sys::SEEK_SET, -1, 0, None),
            (sys::SEEK_CUR, 1, max, None),
            (sys::SEEK_CUR, i64::MIN, 0, None),
            (sys::SEEK_END, 0, 0, None),
            (3, 0, 0, None),
        ] {
            assert_eq!(
                new_position(whence, offset, position, size),
                None,
                "{whence} {offset}"
            );
        }
        assert_eq!(new_position(sys::SEEK_END, 5, 0, Some(10)), Some(15));
        assert_eq!(new_position(sys::SEEK_CUR, 0, max, None), Some(max));
    }
}
