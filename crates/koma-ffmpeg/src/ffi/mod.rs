//! The calls into FFmpeg's C API.

#[cfg(test)]
use std::ffi::CStr;
use std::ffi::c_int;

use ffmpeg_sys_next as sys;

pub(crate) mod decode;
pub(crate) mod demux;
pub(crate) mod frame;
pub(crate) mod hw_shim;
pub(crate) mod io;
pub(crate) mod log;
pub(crate) mod packet;
pub(crate) mod subtitle;

use crate::version::Versions;

/// A C enum field as the plain 32-bit number it holds. File data can put any value in such a field, and reading
/// one as its `ffmpeg-sys-next` enum would be undefined behaviour for a value outside the variants.
///
/// # Safety
/// `field` points to a readable 32-bit C enum.
pub(crate) unsafe fn read_u32<T>(field: *const T) -> u32 {
    // SAFETY: the caller's contract; any 32 bits are a valid `u32`.
    unsafe { field.cast::<u32>().read() }
}

/// The major versions of the headers Koma was compiled against.
#[must_use]
pub fn compiled_versions() -> Versions {
    Versions {
        avutil: header_major(sys::LIBAVUTIL_VERSION_MAJOR),
        avcodec: header_major(sys::LIBAVCODEC_VERSION_MAJOR),
        avformat: header_major(sys::LIBAVFORMAT_VERSION_MAJOR),
    }
}

/// Converts a `LIB*_VERSION_MAJOR` constant, which bindgen types as `i32`, to `u32`.
#[allow(clippy::expect_used)] // invariant: FFmpeg's major versions are small positive numbers
fn header_major(major: i32) -> u32 {
    u32::try_from(major).expect("invariant: FFmpeg's major version constants are not negative")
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

/// FFmpeg's text for an error code (`av_strerror`), for example "Invalid data found when processing input". It
/// holds no user data.
pub(crate) fn error_text(code: c_int) -> String {
    let mut text = [0_u8; sys::AV_ERROR_MAX_STRING_SIZE];
    // SAFETY: `text` is writable for the length passed; `av_strerror` writes a NUL-terminated string that fits
    // (a generic text for an unknown code).
    unsafe { sys::av_strerror(code, text.as_mut_ptr().cast(), text.len()) };
    std::ffi::CStr::from_bytes_until_nul(&text)
        .map(|text| text.to_string_lossy().into_owned())
        .unwrap_or_default()
}
