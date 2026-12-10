//! Guards at the FFI boundary: panics never unwind into C, and null pointers become errors.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;

use crate::FfmpegError;

/// Runs `body` and returns its result, or `fallback` if it panics, so no panic unwinds into FFmpeg (ADR-0031).
/// Callbacks FFmpeg calls hold only this around a call into safe code.
pub(crate) fn guarded<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// The pointer, or `error` if it is null.
///
/// # Errors
/// `error` when `ptr` is null.
pub(crate) fn present<T>(ptr: *const T, error: FfmpegError) -> Result<NonNull<T>, FfmpegError> {
    NonNull::new(ptr.cast_mut()).ok_or(error)
}

/// The pointer an allocation returned, or [`FfmpegError::OutOfMemory`] if it is null.
///
/// # Errors
/// [`FfmpegError::OutOfMemory`] when `ptr` is null.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 7"))]
pub(crate) fn non_null<T>(ptr: *mut T) -> Result<NonNull<T>, FfmpegError> {
    present(ptr, FfmpegError::OutOfMemory)
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;

    #[test]
    fn guarded_returns_the_fallback_on_panic() {
        assert_eq!(guarded(-1, || 5), 5);
        assert_eq!(guarded(-1, || panic!("a panicking body")), -1);
    }

    #[test]
    fn null_pointers_become_errors() {
        assert_eq!(
            non_null(ptr::null_mut::<u8>()),
            Err(FfmpegError::OutOfMemory)
        );
        assert_eq!(
            present(ptr::null::<u8>(), FfmpegError::InvalidData),
            Err(FfmpegError::InvalidData)
        );
        let mut value = 7_u8;
        let pointer = ptr::from_mut(&mut value);
        assert_eq!(non_null(pointer).map(NonNull::as_ptr), Ok(pointer));
        assert_eq!(
            present(pointer.cast_const(), FfmpegError::InvalidData).map(NonNull::as_ptr),
            Ok(pointer)
        );
    }
}
