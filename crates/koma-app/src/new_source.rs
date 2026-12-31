//! Validation of a chosen folder before it is saved as a library source (step 11, Task 22).
#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use koma_core::{Source, SourceId};

/// Why a chosen folder cannot be added as a library source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The path (or its canonical target) is not valid UTF-8.
    NotUnicode,
    /// The path is the whole filesystem root.
    WholeSystem,
    /// The folder lies inside an existing source.
    InsideSource(SourceId),
    /// The folder contains an existing source.
    ContainsSource(SourceId),
    /// The path does not exist, is not a directory, or cannot be read.
    NotReadable,
}

/// Returns the canonical stored form of `chosen`, or why it cannot be added as a source.
///
/// Compares canonical paths by components, so `/data/Films 2` is not inside `/data/Films`. Choosing
/// the same root as an existing source is allowed (renaming that source). Runs blocking filesystem
/// calls, so call it on the picker's thread rather than the interface thread.
///
/// # Errors
/// Returns a [`Refused`] reason when `chosen` cannot be used as a source root.
pub fn check_root(chosen: &Path, sources: &[Source]) -> Result<String, Refused> {
    check_root_with(chosen, sources, &|path| fs::canonicalize(path))
}

fn check_root_with(
    chosen: &Path,
    sources: &[Source],
    canonicalize: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> Result<String, Refused> {
    if chosen.to_str().is_none() {
        return Err(Refused::NotUnicode);
    }
    let canon = canonicalize(chosen).map_err(|_| Refused::NotReadable)?;
    let stored = canon.to_str().ok_or(Refused::NotUnicode)?;
    if fs::read_dir(&canon).is_err() {
        return Err(Refused::NotReadable);
    }
    if canon.parent().is_none() {
        return Err(Refused::WholeSystem);
    }
    for source in sources {
        let existing =
            fs::canonicalize(&source.root).unwrap_or_else(|_| PathBuf::from(&source.root));
        if canon == existing {
            continue;
        }
        if canon.starts_with(&existing) {
            return Err(Refused::InsideSource(source.id));
        }
        if existing.starts_with(&canon) {
            return Err(Refused::ContainsSource(source.id));
        }
    }
    Ok(stored.to_owned())
}

/// Derives the default display name for a source from the last path component of `stored`.
#[must_use]
pub fn default_source_name(stored: &str) -> String {
    Path::new(stored)
        .file_name()
        .and_then(OsStr::to_str)
        .map_or_else(|| stored.to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests;
