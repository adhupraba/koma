//! Byte streams that FFmpeg reads through (design doc §9, ADR-0031).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Seekable bytes for the demux thread.
///
/// Blocking by design, because FFmpeg's `AVIOContext` read and seek callbacks are synchronous. Contract:
/// - `read_at` copies up to `buf.len()` bytes starting at `offset` and returns how many it copied; it returns
///   `Ok(0)` only at or past the end of the stream, or when `buf` is empty.
/// - It returns within a bounded time (5 s, ADR-0031), or with [`SourceError::Interrupted`] soon after the
///   stream's [`Interrupt`] is triggered.
/// - Network implementations serve reads from a read-ahead buffer filled by asynchronous tasks.
pub trait RandomAccess: Send {
    /// Reads bytes at `offset` into `buf` and returns how many were read.
    ///
    /// # Errors
    /// Fails when the bytes cannot be read, the source is unavailable, the read times out, or the stream is
    /// interrupted.
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError>;

    /// The stream's size in bytes, if known.
    fn size(&self) -> Option<u64>;
}

/// A flag that stops a stream's blocking reads: the player triggers it on stop, seek and close, and FFmpeg's
/// interrupt callback reads the same flag. Clones share one flag.
#[derive(Clone, Debug, Default)]
pub struct Interrupt(Arc<AtomicBool>);

impl Interrupt {
    /// A flag that is not triggered.
    #[must_use]
    pub fn new() -> Interrupt {
        Interrupt::default()
    }

    /// Asks every read on the stream to stop.
    pub fn trigger(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Lets reads run again, for example after a seek.
    pub fn clear(&self) {
        self.0.store(false, Ordering::Release);
    }

    /// Whether reads should stop.
    #[must_use]
    pub fn is_triggered(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Why a source could not deliver bytes. Messages carry no paths or other user data (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SourceError {
    /// The file does not exist.
    #[error("not found")]
    NotFound,
    /// The source refused access.
    #[error("permission denied")]
    PermissionDenied,
    /// The source cannot be reached, for example a share that is offline.
    #[error("the source is unavailable")]
    Unavailable,
    /// The read did not finish in time.
    #[error("timed out")]
    TimedOut,
    /// The stream's [`Interrupt`] was triggered.
    #[error("interrupted")]
    Interrupted,
    /// The path cannot be turned into something the system accepts, for example a name Windows reserves.
    #[error("the path cannot be used on this system")]
    InvalidPath,
    /// The source's own code failed.
    #[error("the source crashed")]
    Panicked,
    /// Any other input or output error.
    #[error("input or output error: {0}")]
    Io(std::io::ErrorKind),
}

impl From<std::io::Error> for SourceError {
    /// Maps an IO error by its kind. The system's own `Interrupted` kind is a retry signal, not Koma's
    /// [`Interrupt`], so it maps to [`SourceError::Io`].
    fn from(error: std::io::Error) -> SourceError {
        use std::io::ErrorKind as K;
        match error.kind() {
            K::NotFound => SourceError::NotFound,
            K::PermissionDenied => SourceError::PermissionDenied,
            K::TimedOut => SourceError::TimedOut,
            K::ConnectionRefused
            | K::ConnectionReset
            | K::ConnectionAborted
            | K::NotConnected
            | K::HostUnreachable
            | K::NetworkUnreachable
            | K::NetworkDown => SourceError::Unavailable,
            kind => SourceError::Io(kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupt_is_shared_by_clones_and_can_be_cleared() {
        let interrupt = Interrupt::new();
        let clone = interrupt.clone();
        assert!(!clone.is_triggered());
        std::thread::scope(|scope| {
            scope.spawn(|| interrupt.trigger());
        });
        assert!(clone.is_triggered());
        clone.clear();
        assert!(!interrupt.is_triggered());
    }

    #[test]
    fn io_errors_map_to_source_errors() {
        use std::io::{Error, ErrorKind as K};
        let map = |kind| SourceError::from(Error::from(kind));
        assert_eq!(map(K::NotFound), SourceError::NotFound);
        assert_eq!(map(K::PermissionDenied), SourceError::PermissionDenied);
        assert_eq!(map(K::TimedOut), SourceError::TimedOut);
        for kind in [
            K::ConnectionRefused,
            K::ConnectionReset,
            K::ConnectionAborted,
            K::NotConnected,
            K::HostUnreachable,
            K::NetworkUnreachable,
            K::NetworkDown,
        ] {
            assert_eq!(map(kind), SourceError::Unavailable, "{kind:?}");
        }
        assert_eq!(map(K::Interrupted), SourceError::Io(K::Interrupted));
        assert_eq!(map(K::UnexpectedEof), SourceError::Io(K::UnexpectedEof));
    }

    #[test]
    fn every_error_has_a_message() {
        use std::io::ErrorKind as K;
        let all = [
            SourceError::NotFound,
            SourceError::PermissionDenied,
            SourceError::Unavailable,
            SourceError::TimedOut,
            SourceError::Interrupted,
            SourceError::InvalidPath,
            SourceError::Panicked,
            SourceError::Io(K::UnexpectedEof),
        ];
        assert!(all.iter().all(|error| !error.to_string().is_empty()));
        assert!(
            SourceError::Io(K::UnexpectedEof)
                .to_string()
                .contains(&K::UnexpectedEof.to_string())
        );
    }
}
