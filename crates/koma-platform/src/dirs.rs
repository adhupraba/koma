//! Where Koma keeps its files on each system.

use std::env;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::credentials::SERVICE_ID;

/// Where Koma keeps its files. Nothing is created here.
#[derive(Clone, PartialEq, Eq)]
pub struct AppDirs {
    /// The databases and the lock: what must stay.
    pub data: PathBuf,
    /// What can be fetched or made again.
    pub cache: PathBuf,
    /// The log files.
    pub logs: PathBuf,
    /// The crash reports.
    pub crashes: PathBuf,
}

/// The paths hold the user's name, so none is shown.
impl fmt::Debug for AppDirs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppDirs").finish_non_exhaustive()
    }
}

/// Creates `folder` and the parents that are missing. On Unix only their user can open those that it makes; a folder
/// that exists stays as it is.
///
/// # Errors
/// When a folder cannot be made.
pub fn create_private(folder: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder)
}

/// Why there are no folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DirsError {
    /// The system does not tell where the user's home folder is.
    #[error("the user's home folder is not known")]
    NoHome,
}

impl AppDirs {
    /// The folders on this computer: `std::env::consts::OS`, `std::env::var_os` and `std::env::home_dir`.
    ///
    /// # Errors
    /// [`DirsError::NoHome`] when the home folder is needed and not known.
    pub fn locate() -> Result<AppDirs, DirsError> {
        AppDirs::resolve(env::consts::OS, &|name| env::var_os(name), env::home_dir())
    }

    /// The folders for `system` (`"linux"`, `"windows"` or `"macos"`), so that each rule is tested on each host. Every
    /// other system follows the rules of Linux.
    ///
    /// # Errors
    /// [`DirsError::NoHome`] when a folder needs the home folder, and it is `None` or has no root.
    pub fn resolve(
        system: &str,
        var: &dyn Fn(&str) -> Option<OsString>,
        home: Option<PathBuf>,
    ) -> Result<AppDirs, DirsError> {
        let home = home
            // Koma's folders never depend on the folder that it is started from.
            .filter(|home| home.has_root())
            .ok_or(DirsError::NoHome);
        match system {
            "windows" => windows(var, home),
            "macos" => home.map(|home| macos(&home.join("Library"))),
            _ => xdg(var, &home),
        }
    }
}

fn windows(
    var: &dyn Fn(&str) -> Option<OsString>,
    home: Result<PathBuf, DirsError>,
) -> Result<AppDirs, DirsError> {
    let local = match var("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|local| local.has_root())
    {
        Some(local) => local,
        None => home?.join("AppData").join("Local"),
    };
    let base = local.join(SERVICE_ID);
    Ok(AppDirs {
        data: base.join("data"),
        cache: base.join("cache"),
        logs: base.join("logs"),
        crashes: base.join("crashes"),
    })
}

fn macos(library: &Path) -> AppDirs {
    let logs = library.join("Logs").join(SERVICE_ID);
    AppDirs {
        data: library.join("Application Support").join(SERVICE_ID),
        cache: library.join("Caches").join(SERVICE_ID),
        crashes: logs.join("crashes"),
        logs,
    }
}

/// The XDG Base Directory Specification: a variable that is empty or relative is ignored.
fn xdg(
    var: &dyn Fn(&str) -> Option<OsString>,
    home: &Result<PathBuf, DirsError>,
) -> Result<AppDirs, DirsError> {
    let folder = |name: &str, fallback: &str| match var(name)
        .map(PathBuf::from)
        // Not `is_absolute`: on a Windows host `/x` is not.
        .filter(|path| path.has_root())
    {
        Some(path) => Ok(path.join(SERVICE_ID)),
        None => home
            .clone()
            .map(|home| home.join(fallback).join(SERVICE_ID)),
    };
    let state = folder("XDG_STATE_HOME", ".local/state")?;
    Ok(AppDirs {
        data: folder("XDG_DATA_HOME", ".local/share")?,
        cache: folder("XDG_CACHE_HOME", ".cache")?,
        logs: state.join("logs"),
        crashes: state.join("crashes"),
    })
}

#[cfg(test)]
mod tests;
