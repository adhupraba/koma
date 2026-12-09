//! The calls into FFmpeg's C API.

#[cfg(test)]
use std::ffi::CStr;

use ffmpeg_sys_next as sys;

use crate::version::Versions;

/// The major versions of the headers Koma was compiled against.
#[must_use]
pub fn compiled_versions() -> Versions {
    Versions {
        avutil: sys::LIBAVUTIL_VERSION_MAJOR.unsigned_abs(),
        avcodec: sys::LIBAVCODEC_VERSION_MAJOR.unsigned_abs(),
        avformat: sys::LIBAVFORMAT_VERSION_MAJOR.unsigned_abs(),
    }
}

/// The major versions of the libraries loaded at run time.
#[must_use]
pub fn runtime_versions() -> Versions {
    // SAFETY: these functions take no arguments and return a packed version number (major in the top bits).
    let (avutil, avcodec, avformat) = unsafe {
        (
            sys::avutil_version(),
            sys::avcodec_version(),
            sys::avformat_version(),
        )
    };
    Versions {
        avutil: avutil >> 16,
        avcodec: avcodec >> 16,
        avformat: avformat >> 16,
    }
}

/// The licence string of the loaded libavcodec (checked by the tests, so the build is known to be LGPL).
#[cfg(test)]
pub(crate) fn licence() -> String {
    // SAFETY: the function takes no arguments and returns a static NUL-terminated string.
    let text = unsafe { CStr::from_ptr(sys::avcodec_license()) };
    text.to_string_lossy().into_owned()
}
