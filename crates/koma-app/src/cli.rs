//! What the command line asks for.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::PathBuf;

use koma_core::Redacted;
use tracing::Level;

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Start Koma.
    Run(Launch),
    /// Print the name and version.
    Version,
    /// Check that the native libraries load.
    CheckRuntime,
    /// Print the usage.
    Help,
}

/// How to start. `file` is personal data: log it with `Redacted::path` only.
#[derive(Default, PartialEq, Eq)]
pub struct Launch {
    /// The file to play.
    pub file: Option<PathBuf>,
    /// Start in safe mode.
    pub safe_mode: bool,
    /// How much is logged, if not the usual amount.
    pub log_level: Option<Level>,
}

/// Written by hand, so that the file name cannot reach a log through it.
impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launch")
            .field("file", &self.file.as_deref().map(Redacted::path))
            .field("safe_mode", &self.safe_mode)
            .field("log_level", &self.log_level)
            .finish()
    }
}

/// Why the command line cannot be followed. The messages name no argument, which may be a file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UsageError {
    /// An option that Koma does not have, or one that must stand alone.
    #[error("unknown option")]
    UnknownOption,
    /// `--log-level` without a level.
    #[error("--log-level needs error, warn, info, debug or trace")]
    LogLevel,
    /// More than one file.
    #[error("only one file can be opened")]
    TwoFiles,
    /// An address such as `https://`.
    #[error("addresses cannot be opened yet")]
    Address,
}

/// Reads the arguments after the program name.
///
/// # Errors
/// See [`UsageError`].
pub fn parse(args: &[OsString]) -> Result<Action, UsageError> {
    if let [only] = args {
        match only.to_str() {
            Some("--version") => return Ok(Action::Version),
            Some("--check-runtime") => return Ok(Action::CheckRuntime),
            Some("--help") => return Ok(Action::Help),
            _ => {}
        }
    }
    let mut launch = Launch::default();
    let mut options = true;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if options {
            match arg.to_str() {
                Some("--") => {
                    options = false;
                    continue;
                }
                Some("--safe-mode") => {
                    launch.safe_mode = true;
                    continue;
                }
                Some("--log-level") => {
                    launch.log_level = Some(level(args.next())?);
                    continue;
                }
                _ if arg.as_encoded_bytes().starts_with(b"-") => {
                    return Err(UsageError::UnknownOption);
                }
                _ if is_address(arg) => return Err(UsageError::Address),
                _ => {}
            }
        }
        if launch.file.replace(PathBuf::from(arg)).is_some() {
            return Err(UsageError::TwoFiles);
        }
    }
    Ok(Action::Run(launch))
}

/// The level with this name. `Level`'s own parser also takes numbers and any case.
fn level(name: Option<&OsString>) -> Result<Level, UsageError> {
    match name.and_then(|name| name.to_str()) {
        Some("error") => Ok(Level::ERROR),
        Some("warn") => Ok(Level::WARN),
        Some("info") => Ok(Level::INFO),
        Some("debug") => Ok(Level::DEBUG),
        Some("trace") => Ok(Level::TRACE),
        _ => Err(UsageError::LogLevel),
    }
}

/// Whether the text before the first `://` is a scheme.
fn is_address(arg: &OsStr) -> bool {
    arg.to_string_lossy()
        .split_once("://")
        .is_some_and(|(scheme, _)| {
            !scheme.is_empty()
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
        })
}

#[cfg(test)]
mod tests;
