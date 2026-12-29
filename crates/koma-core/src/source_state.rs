//! Which sources can be used and which is scanned, as the threads tell the pages.

use crate::SourceId;

/// Whether a source can be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceState {
    /// It has not been looked at yet.
    Checking,
    /// Its folder can be listed. Only such a source is scanned or used by jobs.
    Connected,
    /// Its folder is empty although the library knows files of it, as the folder of a drive that is not mounted is.
    Empty,
    /// Its folder cannot be listed, or a look at it does not come back.
    Away,
}

/// Whether a source is scanned at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanNow {
    /// It is not.
    No,
    /// It is, and the scan goes on.
    Runs,
    /// Stuck: the source that is scanned is Away, or one listing takes longer than 30 s. The scan thread may hang, and
    /// all other scans wait.
    Stuck,
}

/// One source at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceNow {
    /// The source.
    pub id: SourceId,
    /// Whether it can be used.
    pub state: SourceState,
    /// Whether it is scanned.
    pub scan: ScanNow,
    /// Whether it cannot be watched completely and is scanned every hour.
    pub hourly: bool,
}

/// All sources at one moment. The one with the higher revision is newer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourcesNow {
    /// Counts up with each snapshot.
    pub revision: u64,
    /// The sources.
    pub sources: Vec<SourceNow>,
}
