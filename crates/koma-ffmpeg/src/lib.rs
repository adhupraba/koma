//! Koma's only FFmpeg binding: a thin safe wrapper (ADR-0004). Step 3a offers the version check; step 3b adds
//! [`init`], demuxing and decoding.
#![deny(unsafe_code)]
#![deny(missing_docs)]

mod decode;
mod demux;
mod error;
mod formats;
// FFmpeg's C API needs `unsafe`; this is the one module that holds it (ADR-0019).
#[allow(unsafe_code)]
mod ffi;
mod guard;
mod hw;
mod info;
mod io;
mod live;
mod log;
mod media_probe;
mod probe;
mod samples;
mod subtitle;
#[cfg(test)]
mod test_media;
mod text;
mod time;
mod version;

/// The probe mapping and its input, public only for the fuzz targets in `fuzz/` (ADR-0026): built with the `fuzz`
/// feature, never part of Koma's API. The items are `pub` inside private modules, so without the feature nothing
/// outside the crate reaches them.
#[cfg(feature = "fuzz")]
pub mod fuzz {
    pub use crate::formats::RawColour;
    pub use crate::probe::{ChapterData, ProbeData, StreamData, map_probe};
}

pub use decode::{ReceiveOutcome, SendOutcome};
pub use error::FfmpegError;
pub use ffi::decode::{AudioDecoder, VideoDecoder};
pub use ffi::demux::Demuxer;
pub use ffi::frame::{AudioFrame, Plane, VideoFrame};
pub use ffi::hw_shim::HardwareDevice;
pub use ffi::packet::Packet;
pub use ffi::subtitle::{BitmapRect, Subtitle, SubtitleDecoder, SubtitleRect};
pub use ffi::{compiled_versions, runtime_versions};
pub use formats::{SampleFormat, SampleKind};
pub use info::{
    Attachment, AudioInfo, ChapterInfo, Disposition, MediaInfo, Rational, StreamInfo, StreamKind,
    VideoInfo,
};
pub use media_probe::FfmpegProbe;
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

/// Prepares FFmpeg for Koma: checks the run-time versions ([`check_runtime`]), sets FFmpeg's log level to quiet and
/// installs Koma's log callback, which drops every message but notices the stream-limit one. Call it once at
/// start-up, before opening media: a demuxer reports [`FfmpegError::TooManyStreams`] only once the callback is
/// installed. Calling it again is harmless.
///
/// # Errors
/// [`FfmpegError::VersionMismatch`] names the first library whose major version differs; FFmpeg is then left
/// unchanged.
pub fn init() -> Result<Versions, FfmpegError> {
    check_runtime().inspect(|_| ffi::log::install())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loaded_ffmpeg_is_the_one_koma_was_built_for() {
        assert_eq!(check_runtime().unwrap(), compiled_versions());
    }

    #[test]
    fn init_checks_versions_and_silences_ffmpeg() {
        assert_eq!(init(), Ok(compiled_versions()));
        assert_eq!(init(), Ok(compiled_versions()));
        assert_eq!(ffi::log::level(), ffmpeg_sys_next::AV_LOG_QUIET);
    }

    #[test]
    fn the_loaded_ffmpeg_is_lgpl() {
        assert_eq!(ffi::licence(), "LGPL version 2.1 or later");
    }
}
