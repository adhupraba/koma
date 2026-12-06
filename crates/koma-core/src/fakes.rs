//! In-memory fakes of `koma-core`'s traits, for tests in this crate and, behind the `fakes` feature, in others.

use std::num::NonZeroUsize;

use crate::{Interrupt, RandomAccess, SourceError};

/// A [`RandomAccess`] over bytes in memory, with optional short reads and an injected failure.
#[derive(Debug)]
pub struct MemoryRandomAccess {
    data: Vec<u8>,
    interrupt: Interrupt,
    max_read: Option<NonZeroUsize>,
    failure: Option<(u64, SourceError)>,
}

impl MemoryRandomAccess {
    /// A stream over `data` that stops while `interrupt` is triggered.
    #[must_use]
    pub fn new(data: Vec<u8>, interrupt: Interrupt) -> MemoryRandomAccess {
        MemoryRandomAccess {
            data,
            interrupt,
            max_read: None,
            failure: None,
        }
    }

    /// Returns at most `max` bytes per read, to exercise short reads.
    #[must_use]
    pub fn with_max_read(self, max: NonZeroUsize) -> MemoryRandomAccess {
        MemoryRandomAccess {
            max_read: Some(max),
            ..self
        }
    }

    /// Fails a read that starts at `offset` with `error`; a read that would cross `offset` stops just before it.
    #[must_use]
    pub fn failing_at(self, offset: u64, error: SourceError) -> MemoryRandomAccess {
        MemoryRandomAccess {
            failure: Some((offset, error)),
            ..self
        }
    }
}

impl RandomAccess for MemoryRandomAccess {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        if self.interrupt.is_triggered() {
            return Err(SourceError::Interrupted);
        }
        let Some(rest) = usize::try_from(offset)
            .ok()
            .and_then(|start| self.data.get(start..))
        else {
            return Ok(0);
        };
        let mut count = buf.len().min(rest.len());
        if let Some(max) = self.max_read {
            count = count.min(max.get());
        }
        if let Some((at, error)) = self.failure {
            match at.checked_sub(offset) {
                Some(0) => return Err(error),
                Some(distance) => {
                    count = count.min(usize::try_from(distance).unwrap_or(usize::MAX));
                }
                None => {}
            }
        }
        for (target, byte) in buf.iter_mut().zip(rest).take(count) {
            *target = *byte;
        }
        Ok(count)
    }

    fn size(&self) -> Option<u64> {
        u64::try_from(self.data.len()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ten() -> Vec<u8> {
        (0..10).collect()
    }

    #[test]
    fn reads_copy_bytes_and_stop_at_the_end() {
        let mut fake = MemoryRandomAccess::new(ten(), Interrupt::new());
        let mut buf = [0u8; 4];
        assert_eq!(fake.size(), Some(10));
        assert_eq!(fake.read_at(2, &mut buf), Ok(4));
        assert_eq!(buf, [2, 3, 4, 5]);
        assert_eq!(fake.read_at(8, &mut buf), Ok(2));
        assert_eq!(&buf[..2], &[8, 9]);
        assert_eq!(fake.read_at(10, &mut buf), Ok(0));
        assert_eq!(fake.read_at(u64::MAX, &mut buf), Ok(0));
        assert_eq!(fake.read_at(0, &mut []), Ok(0));
    }

    #[test]
    fn reads_are_capped() {
        let mut fake = MemoryRandomAccess::new(ten(), Interrupt::new())
            .with_max_read(NonZeroUsize::new(3).unwrap());
        assert_eq!(fake.read_at(0, &mut [0u8; 8]), Ok(3));
    }

    #[test]
    fn interrupt_fails_reads_until_cleared() {
        let interrupt = Interrupt::new();
        let mut fake = MemoryRandomAccess::new(ten(), interrupt.clone());
        interrupt.trigger();
        assert_eq!(
            fake.read_at(0, &mut [0u8; 4]),
            Err(SourceError::Interrupted)
        );
        interrupt.clear();
        assert_eq!(fake.read_at(0, &mut [0u8; 4]), Ok(4));
    }

    #[test]
    fn reads_stop_before_and_fail_at_the_failure_offset() {
        let mut fake =
            MemoryRandomAccess::new(ten(), Interrupt::new()).failing_at(5, SourceError::TimedOut);
        assert_eq!(fake.read_at(2, &mut [0u8; 8]), Ok(3));
        assert_eq!(fake.read_at(5, &mut [0u8; 8]), Err(SourceError::TimedOut));
        assert_eq!(fake.read_at(6, &mut [0u8; 8]), Ok(4));
    }
}
