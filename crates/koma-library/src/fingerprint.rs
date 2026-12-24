//! Content fingerprinting (ADR-0062): SHA-256 over the first 64 KiB and last 64 KiB of a file.

use koma_core::{RandomAccess, SourceError};
use sha2::{Digest, Sha256};

/// Bytes read from the start and from the end of a file (64 KiB each, ADR-0062).
pub const WINDOW: u64 = 64 * 1024;

/// Stack read buffer size in bytes (8 KiB; no heap allocation per chunk).
const BUF_SIZE: usize = 8192;

/// Computes the SHA-256 content fingerprint for a file whose expected length is `expected_size`.
///
/// Files of at most `2 * WINDOW` (128 KiB) are hashed whole. Empty files (`expected_size == 0`), streams whose
/// reported size differs from `expected_size`, truncated streams, and streams that grew past `expected_size`
/// return `Ok(None)`.
///
/// # Errors
/// Propagates any [`SourceError`] returned by `stream`.
pub fn compute(
    stream: &mut dyn RandomAccess,
    expected_size: u64,
) -> Result<Option<[u8; 32]>, SourceError> {
    if expected_size == 0 {
        return Ok(None);
    }
    if stream.size().is_some_and(|actual| actual != expected_size) {
        return Ok(None);
    }
    let first = expected_size.min(WINDOW);
    let tail_start = expected_size.saturating_sub(WINDOW).max(first);
    let tail_len = expected_size - tail_start;
    let mut hasher = Sha256::new();
    if !hash_range(stream, 0, first, &mut hasher)?
        || !hash_range(stream, tail_start, tail_len, &mut hasher)?
    {
        return Ok(None);
    }
    // Guard against a stream whose size was unknown (`size() == None`) growing past `expected_size`.
    let mut extra = [0u8; 1];
    if stream.read_at(expected_size, &mut extra)? > 0 {
        return Ok(None);
    }
    Ok(Some(hasher.finalize().into()))
}

fn hash_range(
    stream: &mut dyn RandomAccess,
    mut offset: u64,
    mut remaining: u64,
    hasher: &mut Sha256,
) -> Result<bool, SourceError> {
    let mut buf = [0u8; BUF_SIZE];
    while remaining > 0 {
        let want = usize::try_from(remaining.min(BUF_SIZE as u64)).unwrap_or(BUF_SIZE);
        let read = stream.read_at(offset, &mut buf[..want])?;
        if read == 0 {
            return Ok(false);
        }
        hasher.update(&buf[..read]);
        let count = read as u64;
        offset += count;
        remaining -= count;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use koma_core::Interrupt;
    use koma_core::fakes::MemoryRandomAccess;

    use super::*;

    struct UnknownSizeStream(MemoryRandomAccess);

    impl RandomAccess for UnknownSizeStream {
        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
            self.0.read_at(offset, buf)
        }

        fn size(&self) -> Option<u64> {
            None
        }
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| u8::try_from((i.wrapping_mul(37) ^ (i >> 8)) & 0xff).unwrap())
            .collect()
    }

    fn digest_whole(data: &[u8]) -> [u8; 32] {
        Sha256::digest(data).into()
    }

    #[test]
    fn empty_file_has_no_fingerprint() {
        let mut stream = MemoryRandomAccess::new(Vec::new(), Interrupt::new());
        assert_eq!(compute(&mut stream, 0), Ok(None));
    }

    #[test]
    fn small_and_boundary_files_hash_whole_without_overlap() {
        let w = usize::try_from(WINDOW).unwrap();
        for len in [1, 100, w - 1, w, w + 1, w + 36 * 1024, 2 * w - 1, 2 * w] {
            let data = pattern(len);
            let mut stream = MemoryRandomAccess::new(data.clone(), Interrupt::new());
            assert_eq!(
                compute(&mut stream, len as u64),
                Ok(Some(digest_whole(&data))),
                "len={len}"
            );
        }
    }

    #[test]
    fn large_files_hash_only_first_and_last_windows() {
        let w = usize::try_from(WINDOW).unwrap();
        for len in [2 * w + 1, 200 * 1024] {
            let mut data = pattern(len);
            let mut expected_bytes = Vec::with_capacity(2 * w);
            expected_bytes.extend_from_slice(&data[..w]);
            expected_bytes.extend_from_slice(&data[len - w..]);
            let expected = digest_whole(&expected_bytes);

            let mut stream = MemoryRandomAccess::new(data.clone(), Interrupt::new());
            assert_eq!(compute(&mut stream, len as u64), Ok(Some(expected)));

            // Changing middle bytes does not change the fingerprint.
            data[w] ^= 0xff;
            let mut middle_changed = MemoryRandomAccess::new(data.clone(), Interrupt::new());
            assert_eq!(compute(&mut middle_changed, len as u64), Ok(Some(expected)));

            // Changing the last byte of the head window changes the fingerprint.
            let mut head_edge = data.clone();
            head_edge[w - 1] ^= 0x01;
            let mut head_stream = MemoryRandomAccess::new(head_edge, Interrupt::new());
            assert_ne!(compute(&mut head_stream, len as u64), Ok(Some(expected)));

            // Changing the first byte of the tail window changes the fingerprint.
            let mut tail_edge = data;
            tail_edge[len - w] ^= 0x01;
            let mut tail_stream = MemoryRandomAccess::new(tail_edge, Interrupt::new());
            assert_ne!(compute(&mut tail_stream, len as u64), Ok(Some(expected)));
        }
    }

    #[test]
    fn short_reads_produce_the_same_fingerprint() {
        let data = pattern(150 * 1024);
        let mut normal = MemoryRandomAccess::new(data.clone(), Interrupt::new());
        let mut short = MemoryRandomAccess::new(data.clone(), Interrupt::new())
            .with_max_read(NonZeroUsize::new(7).unwrap());
        let expected = compute(&mut normal, data.len() as u64).unwrap();
        assert_eq!(compute(&mut short, data.len() as u64), Ok(expected));
    }

    #[test]
    fn size_mismatch_truncation_and_growth_return_none() {
        let data = pattern(1024);
        let mut stream = MemoryRandomAccess::new(data.clone(), Interrupt::new());
        assert_eq!(compute(&mut stream, 1023), Ok(None));
        assert_eq!(compute(&mut stream, 1025), Ok(None));
        assert_eq!(compute(&mut stream, u64::MAX), Ok(None));

        let mut truncated =
            UnknownSizeStream(MemoryRandomAccess::new(data.clone(), Interrupt::new()));
        assert_eq!(compute(&mut truncated, 2048), Ok(None));

        let mut truncated_tail = UnknownSizeStream(MemoryRandomAccess::new(
            pattern(150 * 1024),
            Interrupt::new(),
        ));
        assert_eq!(compute(&mut truncated_tail, 160 * 1024), Ok(None));

        let mut grown = UnknownSizeStream(MemoryRandomAccess::new(data, Interrupt::new()));
        assert_eq!(compute(&mut grown, 512), Ok(None));

        let mut exact_unknown =
            UnknownSizeStream(MemoryRandomAccess::new(pattern(512), Interrupt::new()));
        assert_eq!(
            compute(&mut exact_unknown, 512),
            Ok(Some(digest_whole(&pattern(512))))
        );
    }

    #[test]
    fn interrupt_and_io_errors_propagate() {
        let interrupt = Interrupt::new();
        interrupt.trigger();
        let mut interrupted = MemoryRandomAccess::new(pattern(100), interrupt);
        assert_eq!(
            compute(&mut interrupted, 100),
            Err(SourceError::Interrupted)
        );

        let mut failed = MemoryRandomAccess::new(pattern(100), Interrupt::new())
            .failing_at(10, SourceError::TimedOut);
        assert_eq!(compute(&mut failed, 100), Err(SourceError::TimedOut));

        let mut failed_tail = MemoryRandomAccess::new(pattern(150 * 1024), Interrupt::new())
            .failing_at(140 * 1024, SourceError::Unavailable);
        assert_eq!(
            compute(&mut failed_tail, 150 * 1024),
            Err(SourceError::Unavailable)
        );

        let mut failed_extra = MemoryRandomAccess::new(pattern(100), Interrupt::new())
            .failing_at(100, SourceError::Unavailable);
        assert_eq!(
            compute(&mut failed_extra, 100),
            Err(SourceError::Unavailable)
        );
    }
}
