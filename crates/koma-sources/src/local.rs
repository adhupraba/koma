//! The local-disk source: safe joining of a `VPath` onto a root directory.

use std::path::{Path, PathBuf};

use koma_core::{SourceError, VPath};

/// Names Windows reserves for devices, compared in upper case with the text after the first `.` removed.
const RESERVED: [&str; 28] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

/// Checks that one path component is a valid Windows file name.
///
/// # Errors
/// `SourceError::InvalidPath` for a colon, one of `< > " | ? *`, a control character (U+0000 to U+001F), a
/// trailing dot or space, or a reserved device name (`CON`, `NUL`, `COM1`, `LPT¹`, ...) with any extension.
pub fn check_windows_component(component: &str) -> Result<(), SourceError> {
    let bad_char = |c: char| c == ':' || "<>\"|?*".contains(c) || c <= '\u{1f}';
    if component.chars().any(bad_char) || component.ends_with(['.', ' ']) {
        return Err(SourceError::InvalidPath);
    }
    let stem = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    if RESERVED.iter().any(|name| name.eq_ignore_ascii_case(stem)) {
        return Err(SourceError::InvalidPath);
    }
    Ok(())
}

/// Appends each component of `path` to `root`; when `windows` is set every component is checked first.
#[cfg_attr(not(test), expect(dead_code, reason = "used by LocalSource in Task 3"))]
pub(crate) fn join(root: &Path, path: &VPath, windows: bool) -> Result<PathBuf, SourceError> {
    let mut joined = root.to_path_buf();
    for component in path.path().split('/') {
        if windows {
            check_windows_component(component)?;
        }
        joined.push(component);
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::SourceId;

    #[test]
    fn ordinary_windows_names_are_accepted() {
        for name in [
            "movie.mkv",
            ".hidden",
            "CONSOLE.mkv",
            "COM10.mkv",
            "NULL",
            "a.b.c",
            "名前.mp4",
        ] {
            assert_eq!(check_windows_component(name), Ok(()), "{name}");
        }
    }

    #[test]
    fn unsafe_windows_names_are_rejected() {
        for name in [
            "C:",
            "a.mkv:s",
            "CON",
            "con.txt",
            "Nul.tar.gz",
            "AUX",
            "PRN",
            "COM1",
            "lpt9.mkv",
            "COM\u{b9}",
            "lpt\u{b3}.txt",
            "CON .txt",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a?b",
            "a*b",
            "a\u{1}b",
            "a\u{1f}b",
            "name.",
            "name ",
        ] {
            assert_eq!(
                check_windows_component(name),
                Err(SourceError::InvalidPath),
                "{name:?}"
            );
        }
    }

    fn vpath(path: &str) -> VPath {
        VPath::new(SourceId(1), path).expect("valid test path")
    }

    #[test]
    fn join_appends_components() {
        let expected = Path::new("/media").join("a").join("b.mkv");
        for windows in [false, true] {
            assert_eq!(
                join(Path::new("/media"), &vpath("a/b.mkv"), windows),
                Ok(expected.clone())
            );
        }
    }

    #[test]
    fn join_checks_components_only_for_windows() {
        let root = Path::new("/media");
        assert_eq!(
            join(root, &vpath("Shows/CON/x.mkv"), true),
            Err(SourceError::InvalidPath)
        );
        assert_eq!(
            join(root, &vpath("Title: 2/x.mkv"), true),
            Err(SourceError::InvalidPath)
        );
        assert!(join(root, &vpath("Shows/CON/x.mkv"), false).is_ok());
        assert!(join(root, &vpath("Title: 2/x.mkv"), false).is_ok());
    }
}
