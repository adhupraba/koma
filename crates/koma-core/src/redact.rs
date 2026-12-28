//! Personal data as a log may show it (ADR-0028): a kind, a short hash and, for files, a known extension.

use std::fmt;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::VPath;

/// Extensions that may stand in a log, in lower case: video, subtitle, picture and metadata files. Any other could be
/// part of a name.
pub const LOGGED_EXTENSIONS: &[&str] = &[
    // Video, as the scanner of `koma-library` knows it.
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "mpg", "mpeg", "vob", "wmv",
    "asf", "flv", "f4v", "ogv", "3gp", "3g2", "mxf", "rmvb", "divx", "wtv",
    // Subtitles.
    "srt", "ass", "ssa", "vtt", "ttml", "dfxp", "sub", "idx", "sup",
    // Metadata and pictures.
    "nfo", "jpg", "jpeg", "png", "webp",
];

/// The first 8 lowercase hexadecimal characters of the SHA-256 hash of `input`.
#[must_use]
pub fn short_hash(input: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(input.as_ref());
    let start = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    format!("{start:08x}")
}

/// Personal data as a log may show it: `<kind>#<short hash>[.<extension>]`. `Display` and `Debug` print the same.
#[derive(Clone, Copy)]
pub struct Redacted<'a> {
    kind: &'static str,
    value: &'a [u8],
    extension: Option<&'static str>,
}

impl<'a> Redacted<'a> {
    /// A path of this computer.
    #[must_use]
    pub fn path(path: &'a Path) -> Redacted<'a> {
        Redacted {
            kind: "path",
            value: path.as_os_str().as_encoded_bytes(),
            extension: logged_extension(path),
        }
    }

    /// A file of a source, by its path inside that source.
    #[must_use]
    pub fn file(path: &'a VPath) -> Redacted<'a> {
        Redacted {
            kind: "file",
            value: path.path().as_bytes(),
            extension: logged_extension(Path::new(path.path())),
        }
    }

    /// The title of a film, show or episode.
    #[must_use]
    pub fn title(title: &'a str) -> Redacted<'a> {
        Redacted::text("title", title)
    }

    /// Other personal text, such as a server name. No part of it is shown, so it has no extension.
    #[must_use]
    pub fn text(kind: &'static str, value: &'a str) -> Redacted<'a> {
        Redacted {
            kind,
            value: value.as_bytes(),
            extension: None,
        }
    }
}

/// The entry of [`LOGGED_EXTENSIONS`] that the path ends with, ignoring ASCII case.
fn logged_extension(path: &Path) -> Option<&'static str> {
    path.extension().and_then(|extension| {
        LOGGED_EXTENSIONS
            .iter()
            .copied()
            .find(|known| extension.eq_ignore_ascii_case(known))
    })
}

impl fmt::Display for Redacted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.kind, short_hash(self.value)).and_then(|()| match self.extension {
            Some(extension) => write!(f, ".{extension}"),
            None => Ok(()),
        })
    }
}

impl fmt::Debug for Redacted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests;
