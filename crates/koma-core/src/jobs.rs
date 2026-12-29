//! Background library jobs, media probing and title search contracts (ADR-0019, ADR-0027, ADR-0031).

use std::fmt;
use std::time::{Duration, SystemTime};

/// No job is told to wait longer. A longer time was written with a wrong clock.
pub const LONGEST_WAIT: Duration = Duration::from_hours(1);

use crate::{
    FileId, FileStat, Interrupt, ItemId, ItemKey, ItemMetadata, LibraryFile, MediaSource,
    MediaTime, SourceError, SourceId, StoreError, VPath,
};

/// Dynamic range classification stored on a probed file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HdrKind {
    /// Standard dynamic range.
    #[default]
    Sdr,
    /// HDR10 (SMPTE ST 2084 / PQ).
    Hdr10,
    /// Hybrid log-gamma.
    Hlg,
    /// Dolby Vision.
    DolbyVision,
}

/// Summary extracted by probing a media file. Its `Debug` omits `details_json`, which may contain stream or chapter
/// titles (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct ProbeInfo {
    /// Container or primary stream duration, when known and positive.
    pub duration: Option<MediaTime>,
    /// Coded video width in pixels, when known and positive.
    pub width: Option<u32>,
    /// Coded video height in pixels, when known and positive.
    pub height: Option<u32>,
    /// Primary video codec name, when present.
    pub video_codec: Option<String>,
    /// Dynamic range classification.
    pub hdr: HdrKind,
    /// Optional serialized JSON with stream and chapter details.
    pub details_json: Option<String>,
}

impl fmt::Debug for ProbeInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProbeInfo")
            .field("duration", &self.duration)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("video_codec", &self.video_codec)
            .field("hdr", &self.hdr)
            .finish_non_exhaustive()
    }
}

/// The stored outcome of probing a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileProbe {
    /// Probing succeeded.
    Ok(ProbeInfo),
    /// Probing failed with a safe diagnostic message carrying no paths or titles (ADR-0028).
    Failed(String),
}

/// Why a [`MediaProbe`] call failed. Messages carry no paths or titles (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProbeError {
    /// The underlying [`MediaSource`] could not serve the bytes.
    #[error("{0}")]
    Source(#[from] SourceError),
    /// The file could not be parsed or decoded as playable media.
    #[error("unreadable media: {0}")]
    Unreadable(String),
}

/// Reads container metadata from a file through a [`MediaSource`]. Blocking by design; callers run it off the UI
/// thread (ADR-0031).
pub trait MediaProbe: Send + Sync {
    /// Probes `path` on `source`, stopping promptly when `interrupt` is triggered.
    ///
    /// # Errors
    /// Returns [`ProbeError::Source`] for source/IO failures and [`ProbeError::Unreadable`] for malformed media.
    fn probe(
        &self,
        source: &dyn MediaSource,
        path: &VPath,
        interrupt: &Interrupt,
    ) -> Result<ProbeInfo, ProbeError>;
}

/// Whether a title search asks for a film or a show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchKind {
    /// A film.
    Film,
    /// A television show.
    Show,
}

/// One candidate returned by [`TitleSearch`]. Its `Debug` omits `key`, `title` and `original_title` (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct SearchCandidate {
    /// The stable external key for this title.
    pub key: ItemKey,
    /// The title in the search language.
    pub title: String,
    /// The title in the original language, when different.
    pub original_title: Option<String>,
    /// Release year (or first air year for a show).
    pub year: Option<u16>,
    /// Whether this candidate is a film or a show.
    pub kind: SearchKind,
}

impl fmt::Debug for SearchCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchCandidate")
            .field("year", &self.year)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Why a request to a catalogue failed: of a [`TitleSearch`] or a [`DetailsSource`](crate::DetailsSource). Messages
/// carry no paths or titles (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SearchError {
    /// The provider cannot be reached or offline mode is enabled.
    #[error("the provider is unavailable")]
    Unavailable,
    /// The provider asked the caller to slow down.
    #[error("rate limited")]
    RateLimited,
    /// The request was interrupted before completion.
    #[error("interrupted")]
    Interrupted,
    /// Any other failure with a safe diagnostic message.
    #[error("{0}")]
    Failed(String),
}

/// Searches an external catalog for films or shows. Blocking by design; callers run it off the UI thread (ADR-0031).
pub trait TitleSearch: Send + Sync {
    /// Looks up candidates matching `title`, optional `year` and `kind`.
    ///
    /// # Errors
    /// Returns [`SearchError`] when the catalog is unreachable, rate-limited, interrupted or returns an error.
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError>;
}

/// The id of a job row in `library.db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JobId(pub i64);

/// The kind of work represented by a [`Job`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobKind {
    /// Compute and store the SHA-256 content fingerprint of a file.
    Fingerprint,
    /// Probe container streams, duration, resolution, codec and HDR kind of a file.
    Probe,
    /// Match an item against a [`TitleSearch`] catalog.
    Match,
    /// Fetch the details and pictures of an item.
    Enrich,
}

/// The work kind paired with its target row id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobTarget {
    /// Fingerprint the given file.
    Fingerprint(FileId),
    /// Probe the given file.
    Probe(FileId),
    /// Match the given item.
    Match(ItemId),
    /// Fetch the details and pictures of an item.
    Enrich(ItemId),
}

impl JobTarget {
    /// Returns the [`JobKind`] corresponding to this target.
    #[must_use]
    pub const fn kind(self) -> JobKind {
        match self {
            JobTarget::Fingerprint(_) => JobKind::Fingerprint,
            JobTarget::Probe(_) => JobKind::Probe,
            JobTarget::Match(_) => JobKind::Match,
            JobTarget::Enrich(_) => JobKind::Enrich,
        }
    }
}

/// Default scheduling priorities for library jobs (higher values run first).
pub mod job_priority {
    /// Normal background work such as probing or matching newly scanned items.
    pub const NORMAL: i32 = 0;
    /// Fingerprinting runs ahead of normal work so moved files reconcile before matching.
    pub const FINGERPRINT: i32 = 10;
    /// Details and pictures wait until matching is done, so that an item is not looked at twice. The triggers of
    /// `library.db` write the same number.
    pub const DETAILS: i32 = -10;
    /// Work for items currently visible on screen.
    pub const VISIBLE: i32 = 100;
}

/// A queued background job read from `library.db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    /// Its unique id.
    pub id: JobId,
    /// What work to perform and on which row.
    pub target: JobTarget,
    /// Scheduling priority (higher runs first).
    pub priority: i32,
    /// Number of failed attempts recorded so far.
    pub attempts: u32,
    /// How often an enrichment job has come back for a picture alone.
    pub misses: u32,
    /// Earliest time this job may be attempted again.
    pub not_before: SystemTime,
}

/// Match status of an item in `library.db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MatchState {
    /// Not matched yet.
    None,
    /// Search was empty or ambiguous; waiting for the user to choose.
    Review,
    /// Automatically matched.
    Found,
    /// Explicitly chosen by the user.
    Chosen,
}

/// Item kind as stored for matching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MatchItemKind {
    /// A film.
    Film,
    /// A show.
    Show,
    /// An episode of a show.
    Episode {
        /// The parent show item id.
        show: ItemId,
        /// The season number (0 for specials), when known.
        season: Option<u16>,
        /// The episode number.
        episode: u16,
    },
    /// An unrecognised video.
    Other,
}

/// An item snapshot loaded by the matcher. Its `Debug` omits `title` and `key` (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct MatchItem {
    /// Its item id.
    pub id: ItemId,
    /// What kind of item it is.
    pub kind: MatchItemKind,
    /// Its current title.
    pub title: String,
    /// Its release or first-air year, when known.
    pub year: Option<u16>,
    /// Its current stable key, if assigned.
    pub key: Option<ItemKey>,
    /// Its current match state.
    pub state: MatchState,
}

impl fmt::Debug for MatchItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatchItem")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("year", &self.year)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// What the enrichment needs to know about an item. Its `Debug` shows no key and no path (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct DetailsItem {
    /// Its item id.
    pub id: ItemId,
    /// What kind of item it is.
    pub kind: MatchItemKind,
    /// Its current stable key, if assigned.
    pub key: Option<ItemKey>,
    /// Its current match state.
    pub state: MatchState,
    /// Its files that are there, the first version first; of a show those of its episodes.
    pub files: Vec<VPath>,
    /// What was saved last.
    pub saved: Saved,
}

/// What the details of an item that were saved came from. It decides what a later run keeps (ADR-0071).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// Nothing was saved, or not for the key that the item has now.
    Never,
    /// Saved, when neither the files nor a provider had anything to say.
    Empty,
    /// The files of the user alone, which do not get old.
    Files,
    /// A provider answered. The time is that of the oldest thing of it that is still there.
    Provider(SystemTime),
}

impl fmt::Debug for DetailsItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DetailsItem")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("state", &self.state)
            .field("files", &self.files.len())
            .field("saved", &self.saved)
            .finish_non_exhaustive()
    }
}

/// The library database operations needed by the job runner and workers. Blocking by design; callers run it off
/// the UI thread (ADR-0031).
pub trait JobStore: Send + Sync {
    /// Returns the item currently playing, if any.
    fn playing_item(&self) -> Option<ItemId>;

    /// Loads the file row for `file`, including gone files.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn file(&self, file: FileId) -> Result<Option<LibraryFile>, StoreError>;

    /// Loads the stored probe outcome for `file`, or `Ok(None)` when the file is missing or unprobed.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn file_probe(&self, file: FileId) -> Result<Option<FileProbe>, StoreError>;

    /// Loads the item snapshot needed to match `item`.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn match_item(&self, item: ItemId) -> Result<Option<MatchItem>, StoreError>;

    /// What is stored about `item`, or `None` when it does not exist. The title and year are those that are shown.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn item_metadata(&self, item: ItemId) -> Result<Option<ItemMetadata>, StoreError>;

    /// Loads what the enrichment needs to know about `item`.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn details_item(&self, item: ItemId) -> Result<Option<DetailsItem>, StoreError>;

    /// Whether `folder` of `source` (`None` for its root) or a folder below it holds a file of another item. The
    /// episodes of a show belong to the show, and another film whose files have the title and year of a file of `item`
    /// in their names is not another one. With `by_shows` only the episodes of another show count.
    ///
    /// # Errors
    /// Fails when the store cannot be read.
    fn folder_is_shared(
        &self,
        item: ItemId,
        source: SourceId,
        folder: Option<&VPath>,
        by_shows: bool,
    ) -> Result<bool, StoreError>;

    /// Returns `(episode_id, season, episode)` for episodes of `show` that have a season and are still `none` or
    /// `review`.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn show_episodes_to_match(&self, show: ItemId) -> Result<Vec<(ItemId, u16, u16)>, StoreError>;

    /// Returns the next ready job (`not_before <= now`) matching any kind in `kinds`, skipping any `Match` job for
    /// `skip_item`.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn next_job(
        &self,
        now: SystemTime,
        kinds: &[JobKind],
        skip_item: Option<ItemId>,
    ) -> Result<Option<Job>, StoreError>;

    /// Runs `change` inside one atomic transaction stamped with `now`.
    ///
    /// # Errors
    /// Returns the error from `change` or from committing the transaction.
    fn write_jobs(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn JobWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError>;
}

/// Writes performed inside one [`JobStore::write_jobs`] transaction.
pub trait JobWrite {
    /// Returns the item currently playing, if any, as read under the library lock of this transaction.
    fn playing_item(&self) -> Option<ItemId>;

    /// Stores the SHA-256 fingerprint for `file` if it still has `stat` and is not gone.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn set_fingerprint(
        &self,
        file: FileId,
        stat: FileStat,
        hash: &[u8; 32],
    ) -> Result<bool, StoreError>;

    /// Stores a successful probe result for `file` if it still has `stat` and is not gone.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn set_probe(&self, file: FileId, stat: FileStat, info: &ProbeInfo)
    -> Result<bool, StoreError>;

    /// Stores a probe failure message for `file` if it still has `stat` and is not gone.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn set_probe_error(
        &self,
        file: FileId,
        stat: FileStat,
        error: &str,
    ) -> Result<bool, StoreError>;

    /// Matches `item` to `key`, returning the item id that holds its files after any merge.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn set_match(
        &self,
        item: ItemId,
        key: &ItemKey,
        by_user: bool,
    ) -> Result<Option<ItemId>, StoreError>;

    /// Whether `item` is still there with this key and state. A job asks before it changes anything about an item that it
    /// read earlier.
    ///
    /// # Errors
    /// Fails when the store cannot be read.
    fn item_is(
        &self,
        item: ItemId,
        key: Option<&ItemKey>,
        state: MatchState,
    ) -> Result<bool, StoreError>;

    /// Saves the details of `item` and what they came from. [`Saved::Never`] clears that note.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn save_details(
        &self,
        item: ItemId,
        metadata: &ItemMetadata,
        saved: Saved,
    ) -> Result<(), StoreError>;

    /// Counts a run of `job` that comes back for a picture alone.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn count_miss(&self, job: JobId) -> Result<(), StoreError>;

    /// Reads the stored key of `item` inside the current transaction.
    ///
    /// # Errors
    /// Fails when the store cannot be read.
    fn item_key(&self, item: ItemId) -> Result<Option<ItemKey>, StoreError>;

    /// Enqueues `Match` jobs for unmatched items attached to the live file at `path` whose content key is ready.
    ///
    /// Films are queued when `state` is `none` and the item has a key. For episodes, the parent show is queued when
    /// its `state` is `none`, and the episode itself is queued when its `state` is `none` and its season is known.
    /// `Other` items and items in `review`, `found` or `chosen` state are skipped.
    ///
    /// # Errors
    /// Fails when the store cannot be read or written.
    fn enqueue_matches_for_file(&self, path: &VPath) -> Result<(), StoreError>;

    /// Marks `item` as needing user review if it is currently unmatched.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn needs_review(&self, item: ItemId) -> Result<(), StoreError>;

    /// Queues `target` with at least `priority` without resetting existing backoff state.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError>;

    /// Deletes the completed `job`.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn complete_job(&self, job: JobId) -> Result<(), StoreError>;

    /// Records a failed attempt for `job` and schedules its next retry at `not_before`, only while its stored attempt
    /// count still equals `expected_attempts`.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn fail_job(
        &self,
        job: JobId,
        expected_attempts: u32,
        not_before: SystemTime,
    ) -> Result<(), StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_wait_behind_matching() {
        let order = job_priority::DETAILS.cmp(&job_priority::NORMAL);
        assert_eq!(order, std::cmp::Ordering::Less);
    }

    #[test]
    fn hdr_kind_defaults_to_sdr() {
        assert_eq!(HdrKind::default(), HdrKind::Sdr);
    }

    #[test]
    fn debug_output_redacts_sensitive_fields() {
        let info = ProbeInfo {
            duration: MediaTime::from_millis(1000),
            width: Some(1920),
            height: Some(1080),
            video_codec: Some("hevc".to_owned()),
            hdr: HdrKind::Hdr10,
            details_json: Some("{\"title\":\"Secret Chapter\"}".to_owned()),
        };
        let probe_debug = format!("{info:?}");
        assert!(!probe_debug.contains("Secret"), "{probe_debug}");
        assert!(probe_debug.contains("hevc"), "{probe_debug}");
        assert!(probe_debug.contains("Hdr10"), "{probe_debug}");

        let candidate = SearchCandidate {
            key: ItemKey::movie(7),
            title: "Glass Harbour".to_owned(),
            original_title: Some("Port de Verre".to_owned()),
            year: Some(1994),
            kind: SearchKind::Film,
        };
        assert_eq!(
            format!("{candidate:?}"),
            "SearchCandidate { year: Some(1994), kind: Film, .. }"
        );

        let item = MatchItem {
            id: ItemId(9),
            kind: MatchItemKind::Episode {
                show: ItemId(2),
                season: Some(1),
                episode: 3,
            },
            title: "Glass Harbour".to_owned(),
            year: Some(2020),
            key: Some(ItemKey::movie(777)),
            state: MatchState::None,
        };
        assert_eq!(
            format!("{item:?}"),
            "MatchItem { id: ItemId(9), kind: Episode { show: ItemId(2), season: Some(1), episode: 3 }, year: Some(2020), state: None, .. }"
        );

        let details = DetailsItem {
            id: ItemId(9),
            kind: MatchItemKind::Film,
            key: Some(ItemKey::movie(777)),
            state: MatchState::Found,
            files: vec![VPath::new(SourceId(1), "Glass Harbour.mkv").unwrap()],
            saved: Saved::Never,
        };
        assert_eq!(
            format!("{details:?}"),
            "DetailsItem { id: ItemId(9), kind: Film, state: Found, files: 1, saved: Never, .. }"
        );
    }

    #[test]
    fn job_target_reports_its_kind() {
        assert_eq!(
            JobTarget::Fingerprint(FileId(1)).kind(),
            JobKind::Fingerprint
        );
        assert_eq!(JobTarget::Probe(FileId(2)).kind(), JobKind::Probe);
        assert_eq!(JobTarget::Match(ItemId(3)).kind(), JobKind::Match);
        assert_eq!(JobTarget::Enrich(ItemId(4)).kind(), JobKind::Enrich);
    }

    #[test]
    fn probe_and_search_errors_have_safe_display_and_conversion() {
        let converted = ProbeError::from(SourceError::TimedOut);
        assert_eq!(converted, ProbeError::Source(SourceError::TimedOut));
        assert_eq!(converted.to_string(), "timed out");
        assert_eq!(
            ProbeError::Unreadable("bad header".to_owned()).to_string(),
            "unreadable media: bad header"
        );
        assert_eq!(
            SearchError::Unavailable.to_string(),
            "the provider is unavailable"
        );
        assert_eq!(SearchError::RateLimited.to_string(), "rate limited");
        assert_eq!(SearchError::Interrupted.to_string(), "interrupted");
        assert_eq!(
            SearchError::Failed("http 500".to_owned()).to_string(),
            "http 500"
        );
    }
}
