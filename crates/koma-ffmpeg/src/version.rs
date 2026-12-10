//! The comparison of compiled and run-time major versions.

use crate::error::FfmpegError;

/// The major versions of the FFmpeg libraries Koma uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Versions {
    /// Major version of libavutil.
    pub avutil: u32,
    /// Major version of libavcodec.
    pub avcodec: u32,
    /// Major version of libavformat.
    pub avformat: u32,
}

/// Compares the major versions Koma was compiled against with those loaded at run time.
///
/// # Errors
/// [`FfmpegError::VersionMismatch`] names the first library (libavutil, libavcodec, libavformat) that differs.
pub fn check_versions(compiled: Versions, runtime: Versions) -> Result<(), FfmpegError> {
    let pairs = [
        ("libavutil", compiled.avutil, runtime.avutil),
        ("libavcodec", compiled.avcodec, runtime.avcodec),
        ("libavformat", compiled.avformat, runtime.avformat),
    ];
    for (library, compiled, runtime) in pairs {
        if compiled != runtime {
            return Err(FfmpegError::VersionMismatch {
                library,
                compiled,
                runtime,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(avutil: u32, avcodec: u32, avformat: u32) -> Versions {
        Versions {
            avutil,
            avcodec,
            avformat,
        }
    }

    #[test]
    fn equal_majors_pass() {
        assert!(check_versions(v(60, 62, 62), v(60, 62, 62)).is_ok());
    }

    #[test]
    fn a_different_major_names_the_library() {
        let error = check_versions(v(60, 62, 62), v(60, 61, 62)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "FFmpeg's libavcodec has major version 61, but Koma was built for 62"
        );
        assert!(
            check_versions(v(60, 62, 62), v(59, 62, 62))
                .unwrap_err()
                .to_string()
                .contains("libavutil")
        );
        assert!(
            check_versions(v(60, 62, 62), v(60, 62, 63))
                .unwrap_err()
                .to_string()
                .contains("libavformat")
        );
    }
}
