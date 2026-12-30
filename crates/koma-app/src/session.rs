//! The session marker: the file `session` in the data folder says that Koma runs, or that the last run did not end in an
//! orderly way.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The marker's file name.
const MARKER: &str = "session";
/// The marker's content once Koma has started.
const RUNNING: &str = "running";
/// The marker's content while Koma starts, before the number of failed starts.
const STARTING: &str = "starting ";

/// The file `session` in the data folder: there while Koma runs. Use it only while the instance lock is held. A dropped
/// one stands for a crash: only [`Session::end`] removes the marker.
///
/// Shared between threads: end it only after the last thread that may call [`Session::started`] has ended, or that call
/// brings the marker back.
pub struct Session {
    marker: PathBuf,
}

/// How the last run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Previous {
    /// Runs in a row that ended before they had started.
    pub failed_starts: u32,
    /// The last run left its marker: a crash, a kill or a power cut.
    pub cut_short: bool,
}

impl Previous {
    /// True from two failed starts on (ADR-0028).
    #[must_use]
    pub fn offer_safe_mode(self) -> bool {
        self.failed_starts >= 2
    }
}

impl Session {
    /// Reads how the last run ended and marks that this one is starting. An error of the disk is logged and does not
    /// stop Koma.
    #[must_use]
    pub fn begin(folder: &Path) -> (Session, Previous) {
        let session = Session {
            marker: folder.join(MARKER),
        };
        let left = |failed_starts| Previous {
            failed_starts,
            cut_short: true,
        };
        let previous = match fs::read_to_string(&session.marker) {
            Ok(content) => left(
                content
                    .strip_prefix(STARTING)
                    .and_then(|before| before.parse::<u32>().ok())
                    .map_or(0, |before| before.saturating_add(1)),
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Previous {
                failed_starts: 0,
                cut_short: false,
            },
            Err(error) => {
                // Bound first, so that it is read also when warnings are off.
                let kind = error.kind();
                tracing::warn!(?kind, "could not read the session marker");
                left(0)
            }
        };
        session.mark(&format!("{STARTING}{}", previous.failed_starts));
        (session, previous)
    }

    /// Koma has started: the next crash is not one of the start.
    pub fn started(&self) {
        self.mark(RUNNING);
    }

    /// The run ends in an orderly way.
    pub fn end(&self) {
        if let Err(error) = fs::remove_file(&self.marker) {
            let kind = error.kind();
            tracing::warn!(?kind, "could not remove the session marker");
        }
    }

    fn mark(&self, content: &str) {
        if let Err(error) = fs::write(&self.marker, content) {
            let kind = error.kind();
            tracing::warn!(?kind, "could not write the session marker");
        }
    }
}

#[cfg(test)]
mod tests;
