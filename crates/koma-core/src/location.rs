//! Where bytes live: a source and a path inside it.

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
}

/// A place where Koma looks for videos, as the user added it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Its id, which no later source gets.
    pub id: SourceId,
    /// What it is called.
    pub name: String,
    /// The folder all its paths start from, in the form of the system it is on.
    pub root: String,
}

/// What the user chose for a folder of a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFolder {
    /// The folder.
    pub path: VPath,
    /// Whether the library takes it in. A folder inside one that is left out is left out too, whatever this says.
    pub included: bool,
    /// Whether it is a favourite.
    pub favourite: bool,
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
