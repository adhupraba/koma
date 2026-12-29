//! Byte streams that FFmpeg reads through (design doc §9, ADR-0031).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{FileStat, VPath};

/// What a directory entry is. A listing that does not follow links (symbolic links, and junctions on Windows) gives
/// [`EntryKind::Link`]; [`MediaSource::list_with_stat`] gives what they lead to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// A regular file, or a followed link to one.
    File,
    /// A folder.
    Folder,
    /// A link that was not followed.
    Link,
    /// A followed link to a folder. It can be listed like a folder, but following such links while walking a tree
    /// can go in circles. On Windows a drive mounted in a folder is one too.
    LinkedFolder,
    /// Anything else: a followed link whose target cannot be reached, a socket or device, or an entry whose type
    /// cannot be read. The name exists, so this never means that a file was deleted: its target may be offline.
    Other,
}

/// One entry in a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The entry's name, without a parent path.
    pub name: String,
    /// What the entry is.
    pub kind: EntryKind,
}

/// A place where files can be listed and opened. Blocking by design; callers run it off the UI thread (ADR-0031).
pub trait MediaSource: Send + Sync {
    /// Lists the entries in `dir` below the root, or in the source root when `dir` is `None`, following links and
    /// adding the size and modification time of every [`EntryKind::File`].
    ///
    /// # Errors
    /// Fails when the directory cannot be read, does not exist, or is not a directory. Error messages carry no paths.
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError>;

    /// Opens the regular file at `path` below the root.
    ///
    /// # Errors
    /// Fails when the path is invalid, the file is missing or not a regular file, or opening fails. Error messages
    /// carry no paths.
    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError>;
}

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
            | K::NetworkDown
            | K::StaleNetworkFileHandle
            | K::ResourceBusy => SourceError::Unavailable,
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
    fn a_stale_handle_is_no_missing_file() {
        use std::io::{Error, ErrorKind as K};
        for kind in [K::StaleNetworkFileHandle, K::ResourceBusy] {
            let mapped = SourceError::from(Error::from(kind));
            assert_eq!(mapped, SourceError::Unavailable, "{kind:?}");
            assert_ne!(mapped, SourceError::NotFound, "{kind:?}");
        }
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
