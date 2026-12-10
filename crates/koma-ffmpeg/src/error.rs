//! The error type of this crate.

/// Why the FFmpeg that is loaded cannot be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FfmpegError {
    /// A library's major version at run time differs from the one Koma was compiled against.
    #[error("FFmpeg's {library} has major version {runtime}, but Koma was built for {compiled}")]
    VersionMismatch {
        /// The library's name, for example `libavcodec`.
        library: &'static str,
        /// The major version Koma was compiled against.
        compiled: u32,
        /// The major version that is loaded.
        runtime: u32,
    },
}
