//! Koma's only FFmpeg binding: a thin safe wrapper (ADR-0004). Step 3a offers the version check; step 3b adds
//! demuxing and decoding.
#![deny(unsafe_code)]
#![deny(missing_docs)]

mod error;
// FFmpeg's C API needs `unsafe`; this is the one module that holds it (ADR-0019).
#[allow(unsafe_code)]
mod ffi;
mod version;

pub use error::FfmpegError;
pub use ffi::{compiled_versions, runtime_versions};
pub use version::{Versions, check_versions};

/// Checks that the FFmpeg libraries loaded at run time have the major versions Koma was built for, and returns
/// those versions.
///
/// # Errors
/// [`FfmpegError::VersionMismatch`] names the first library whose major version differs.
pub fn check_runtime() -> Result<Versions, FfmpegError> {
    let runtime = runtime_versions();
    check_versions(compiled_versions(), runtime).map(|()| runtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loaded_ffmpeg_is_the_one_koma_was_built_for() {
        assert_eq!(check_runtime().unwrap(), compiled_versions());
    }

    #[test]
    fn the_loaded_ffmpeg_is_lgpl() {
        assert_eq!(ffi::licence(), "LGPL version 2.1 or later");
    }
}
