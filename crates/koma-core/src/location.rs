//! Where bytes live: a source and a path inside it.

use std::fmt;

/// The id of a configured source (a local folder, a share, a server), as stored in `user.db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(pub i64);

/// A file inside a source: the source's id and a path relative to the source's root.
///
/// The path uses `/` as its separator and has no empty, `.` or `..` component, no leading `/`, no backslash
/// and no NUL, so it cannot climb out of its source by `..` or by `\` as a Windows separator (ADR-0026). Each
/// source still joins the components safely for its own system.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VPath {
    source: SourceId,
    path: String,
}

impl VPath {
    /// The path `path` inside `source`.
    ///
    /// # Errors
    /// Fails when the path is empty, contains NUL or a backslash, starts with `/`, or has an empty, `.` or `..`
    /// component.
    pub fn new(source: SourceId, path: impl Into<String>) -> Result<VPath, VPathError> {
        let path = path.into();
        if path.is_empty() {
            return Err(VPathError::Empty);
        }
        if path.contains('\0') {
            return Err(VPathError::Nul);
        }
        if path.contains('\\') {
            return Err(VPathError::Backslash);
        }
        if path.starts_with('/') {
            return Err(VPathError::Absolute);
        }
        if path
            .split('/')
            .any(|component| matches!(component, "" | "." | ".."))
        {
            return Err(VPathError::BadComponent);
        }
        Ok(VPath { source, path })
    }

    /// The source the file is in.
    #[must_use]
    pub fn source(&self) -> SourceId {
        self.source
    }

    /// The path relative to the source's root, separated by `/`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether this is `folder` or lies inside it. Whole names are compared: `Noir 2/a.mkv` is not in `Noir`.
    #[must_use]
    pub fn is_in(&self, folder: &VPath) -> bool {
        self.source == folder.source
            && self
                .path
                .strip_prefix(&folder.path)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

/// A place where Koma looks for videos, as the user added it. Its `Debug` shows only the id (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct Source {
    /// Its id, which no later source gets.
    pub id: SourceId,
    /// What it is called.
    pub name: String,
    /// The folder all its paths start from, in the form of the system it is on.
    pub root: String,
}

impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Source")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// What the user chose for a folder of a source. Its `Debug` leaves the path out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct SourceFolder {
    /// The folder.
    pub path: VPath,
    /// Whether the library takes it in. A folder inside one that is left out is left out too, whatever this says.
    pub included: bool,
    /// Whether it is a favourite.
    pub favourite: bool,
}

impl SourceFolder {
    /// Whether the library leaves `path` out because of what was chosen for this folder.
    #[must_use]
    pub fn leaves_out(&self, path: &VPath) -> bool {
        !self.included && path.is_in(&self.path)
    }
}

impl fmt::Debug for SourceFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceFolder")
            .field("source", &self.path.source())
            .field("included", &self.included)
            .field("favourite", &self.favourite)
            .finish_non_exhaustive()
    }
}

/// Why a path was rejected by [`VPath::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VPathError {
    /// The path is empty.
    #[error("the path is empty")]
    Empty,
    /// The path starts with `/`.
    #[error("the path starts with a separator")]
    Absolute,
    /// A component is empty, `.` or `..`.
    #[error("the path has an empty, '.' or '..' component")]
    BadComponent,
    /// The path contains `\`, a separator on Windows.
    #[error("the path contains a backslash")]
    Backslash,
    /// The path contains a NUL character.
    #[error("the path contains a NUL character")]
    Nul,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_are_accepted() {
        for path in [
            "movie.mkv",
            "Shows/Title: Part 2 (2026)/S01E01.mkv",
            "..hidden",
            "a/.b/c..",
            "名前/ファイル.mp4",
        ] {
            let vpath = VPath::new(SourceId(7), path).unwrap();
            assert_eq!((vpath.source(), vpath.path()), (SourceId(7), path));
        }
    }

    #[test]
    fn unsafe_paths_are_rejected() {
        let cases = [
            ("", VPathError::Empty),
            ("/etc/passwd", VPathError::Absolute),
            ("a//b", VPathError::BadComponent),
            ("a/", VPathError::BadComponent),
            ("./a", VPathError::BadComponent),
            ("a/../../b", VPathError::BadComponent),
            ("..", VPathError::BadComponent),
            ("a\\..\\b", VPathError::Backslash),
            ("a\0b", VPathError::Nul),
        ];
        for (path, error) in cases {
            assert_eq!(VPath::new(SourceId(1), path), Err(error), "{path:?}");
        }
    }

    #[test]
    fn a_folder_is_compared_by_whole_names() {
        let path = |path: &str| VPath::new(SourceId(1), path).unwrap();
        let folder = |included| SourceFolder {
            path: path("Films/Noir"),
            included,
            favourite: false,
        };
        for (inside, is_in) in [
            ("Films/Noir", true),
            ("Films/Noir/a.mkv", true),
            ("Films/Noir/Old/a.mkv", true),
            ("Films/Noir 2/a.mkv", false),
            ("Films/noir/a.mkv", false),
            ("Films/a.mkv", false),
            ("Noir/a.mkv", false),
            ("Films", false),
        ] {
            assert_eq!(path(inside).is_in(&path("Films/Noir")), is_in, "{inside}");
            assert_eq!(folder(false).leaves_out(&path(inside)), is_in, "{inside}");
            assert!(!folder(true).leaves_out(&path(inside)), "{inside}");
        }
        let elsewhere = VPath::new(SourceId(2), "Films/Noir/a.mkv").unwrap();
        assert!(!elsewhere.is_in(&path("Films/Noir")));
    }

    #[test]
    fn debug_output_of_sources_holds_no_name_or_path() {
        let source = Source {
            id: SourceId(3),
            name: "Films".to_owned(),
            root: "/films".to_owned(),
        };
        assert_eq!(format!("{source:?}"), "Source { id: SourceId(3), .. }");
        let folder = SourceFolder {
            path: VPath::new(SourceId(3), "Noir").unwrap(),
            included: true,
            favourite: false,
        };
        assert_eq!(
            format!("{folder:?}"),
            "SourceFolder { source: SourceId(3), included: true, favourite: false, .. }"
        );
    }

    #[test]
    fn every_error_has_a_message() {
        let all = [
            VPathError::Empty,
            VPathError::Absolute,
            VPathError::BadComponent,
            VPathError::Backslash,
            VPathError::Nul,
        ];
        assert!(all.iter().all(|error| !error.to_string().is_empty()));
    }
}
