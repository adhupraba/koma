//! FFmpeg's log: silenced, except that the stream-limit message is noticed (ADR-0026). Forwarding FFmpeg's log
//! to `tracing` is deferred (see docs/progress.md).

use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int, c_void};

use ffmpeg_sys_next as sys;

use crate::guard::guarded;
use crate::log::is_stream_limit;

/// The type of the callback's `va_list` parameter, as the bindings' `av_log_set_callback` declares it: on x86-64
/// Unix `va_list` is a one-element array, which a parameter receives as a pointer to its element; elsewhere
/// (Windows x64 and arm64, Apple arm64 and Linux on ARM64) it is passed as `va_list` itself.
/// V-137 (confirmed 2026-12-31 on `gate / linux-arm64` and `gate / windows-arm64`, run 52979423655):
/// the Windows arm64 and Linux arm64 declarations.
#[cfg(all(target_arch = "x86_64", not(windows)))]
type VaList = *mut sys::__va_list_tag;
#[cfg(not(all(target_arch = "x86_64", not(windows))))]
type VaList = sys::va_list;

thread_local! {
    /// Whether the stream-limit message was logged on this thread since the last [`watch_stream_limit`].
    static STREAM_LIMIT_HIT: Cell<bool> = const { Cell::new(false) };
}

/// Starts watching for the stream-limit message on this thread (clears the flag).
pub(crate) fn watch_stream_limit() {
    STREAM_LIMIT_HIT.with(|hit| hit.set(false));
}

/// Whether the stream-limit message was logged on this thread since [`watch_stream_limit`]. FFmpeg logs it on the
/// thread that opens the file.
pub(crate) fn stream_limit_hit() -> bool {
    STREAM_LIMIT_HIT.with(Cell::get)
}

/// Sets FFmpeg's log level to quiet and installs [`callback`]. Repeating it is harmless: FFmpeg stores both in
/// atomics.
pub(crate) fn install() {
    // SAFETY: both functions only store a value in an atomic global; `callback` has the signature FFmpeg declares
    // and never unwinds.
    unsafe {
        sys::av_log_set_level(sys::AV_LOG_QUIET);
        sys::av_log_set_callback(Some(callback));
    }
}

/// Notes the stream-limit message; every message is dropped.
fn notice(level: c_int, fmt: &[u8]) {
    if is_stream_limit(level, fmt) {
        STREAM_LIMIT_HIT.with(|hit| hit.set(true));
    }
}

/// FFmpeg's log callback. It runs on the thread that logs.
unsafe extern "C" fn callback(_avcl: *mut c_void, level: c_int, fmt: *const c_char, _args: VaList) {
    guarded((), || {
        // SAFETY: `fmt` is null (checked first) or a NUL-terminated string valid for the duration of the call.
        let text = (!fmt.is_null()).then(|| unsafe { CStr::from_ptr(fmt) });
        notice(level, text.map_or(b"".as_slice(), CStr::to_bytes));
    });
}

/// FFmpeg's current log level.
#[cfg(test)]
pub(crate) fn level() -> c_int {
    // SAFETY: the function takes no arguments and reads an atomic.
    unsafe { sys::av_log_get_level() }
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;

    /// Logs `fmt` through FFmpeg's `av_log` with one integer argument.
    fn log(level: c_int, fmt: &CStr) {
        let max_streams: c_int = 256;
        // SAFETY: `fmt` is NUL-terminated and has at most one `%d`, matched by the one `c_int` argument; a null
        // context is allowed.
        unsafe { sys::av_log(ptr::null_mut(), level, fmt.as_ptr(), max_streams) };
    }

    #[test]
    fn the_log_callback_notices_the_stream_limit() {
        crate::init().unwrap();
        watch_stream_limit();
        log(
            sys::AV_LOG_ERROR,
            c"Number of streams exceeds max_streams parameter (%d), see the documentation if you wish to increase it\n",
        );
        assert!(stream_limit_hit());
        watch_stream_limit();
        log(sys::AV_LOG_ERROR, c"Invalid data found (%d)\n");
        assert!(!stream_limit_hit());
        std::thread::spawn(|| {
            log(
                sys::AV_LOG_ERROR,
                c"Number of streams exceeds max_streams parameter (%d)\n",
            );
        })
        .join()
        .unwrap();
        assert!(!stream_limit_hit());
    }
}
