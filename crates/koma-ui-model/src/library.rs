//! The view-model of the Library page (UI spec §2.4).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use koma_core::{ScanNow, SourceId, SourceNow, SourceState, SourcesNow, VPath};

use crate::data::{LibraryData, ScanSummary};
use crate::files::Moved;
use crate::names::{on_one_line, shortened};
use crate::restore::format_utc_datetime;
use crate::strings::Strings;

/// Node identifier of the Scan for changes button.
pub const SCAN_NODE: &str = "library-scan";
/// Node identifier of the Refresh metadata button.
pub const REFRESH_NODE: &str = "library-refresh";
/// Prefix of folder check-row node identifiers.
const FOLDER_PREFIX: &str = "library-folder:";

/// What the user asks for on the Library page. Its `Debug` omits paths (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub enum LibraryIntent {
    /// Start a scan of all connected sources.
    ScanAll,
    /// Ask whether all details should be refreshed.
    RefreshMetadata,
    /// Include or exclude a top-level folder in the library.
    IncludeFolder {
        /// The folder.
        folder: VPath,
        /// Whether it should be included.
        included: bool,
    },
}

impl fmt::Debug for LibraryIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ScanAll => f.write_str("ScanAll"),
            Self::RefreshMetadata => f.write_str("RefreshMetadata"),
            Self::IncludeFolder { folder, included } => f
                .debug_struct("IncludeFolder")
                .field("source", &folder.source())
                .field("included", included)
                .finish_non_exhaustive(),
        }
    }
}

/// Answer to pressing Scan for changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanAction {
    /// At least one source is connected; scan all connected sources.
    Run,
    /// No source is connected; show this toast right away.
    NoConnected(String),
}

/// One folder check row on the Library page. Its `Debug` omits its name and path (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct LibraryFolderRow {
    /// Node identifier used by the focus engine and callbacks.
    pub node: String,
    /// The folder path.
    pub path: VPath,
    /// Display name on one line.
    pub name: String,
    /// Whether the folder is included in the library.
    pub included: bool,
}

impl fmt::Debug for LibraryFolderRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryFolderRow")
            .field("source", &self.path.source())
            .field("included", &self.included)
            .finish_non_exhaustive()
    }
}

/// One source heading and its folder check rows. Its `Debug` omits its name (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct LibrarySourceGroup {
    /// The source.
    pub id: SourceId,
    /// Its display name on one line.
    pub name: String,
    /// Its top-level folders.
    pub folders: Vec<LibraryFolderRow>,
}

impl fmt::Debug for LibrarySourceGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibrarySourceGroup")
            .field("id", &self.id)
            .field("folders", &self.folders.len())
            .finish_non_exhaustive()
    }
}

/// Everything the Library page shows. Its `Debug` omits names and paths (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LibraryView {
    /// Formatted timestamp line, empty before the first scan.
    pub updated: String,
    /// Film count text.
    pub films: String,
    /// Episode count text.
    pub episodes: String,
    /// Other-video count text.
    pub others: String,
    /// Review row heading, empty when `show_review` is false.
    pub review: String,
    /// Whether the non-interactive review row is shown.
    pub show_review: bool,
    /// Whether the Scan for changes button shows the bulb spinner.
    pub scanning: bool,
    /// Sources that have at least one top-level folder.
    pub groups: Vec<LibrarySourceGroup>,
}

impl fmt::Debug for LibraryView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryView")
            .field("show_review", &self.show_review)
            .field("scanning", &self.scanning)
            .field("groups", &self.groups.len())
            .finish_non_exhaustive()
    }
}

/// State of the Library page across updates from `koma-store` and `koma-scan`.
pub struct LibraryPage {
    visit: u64,
    data: Option<LibraryData>,
    revision: Option<u64>,
    states: HashMap<SourceId, SourceNow>,
    /// User-requested connected sources waiting for a scan end; value is whether `ScanNow::Runs` was seen.
    pending: BTreeMap<SourceId, bool>,
    any_runs: bool,
    any_stuck: bool,
    shown: Vec<(VPath, String)>,
}

impl fmt::Debug for LibraryPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryPage")
            .field("visit", &self.visit)
            .field("has_data", &self.data.is_some())
            .field("revision", &self.revision)
            .field("pending", &self.pending.len())
            .field("any_runs", &self.any_runs)
            .field("any_stuck", &self.any_stuck)
            .finish_non_exhaustive()
    }
}

impl LibraryPage {
    /// Creates a page waiting for visit `visit`.
    #[must_use]
    pub fn new(visit: u64) -> Self {
        Self {
            visit,
            data: None,
            revision: None,
            states: HashMap::new(),
            pending: BTreeMap::new(),
            any_runs: false,
            any_stuck: false,
            shown: Vec::new(),
        }
    }

    /// Starts waiting for a new visit.
    pub fn visit(&mut self, visit: u64) {
        self.visit = visit;
    }

    /// Applies library data for the current visit and drops pending scans of removed sources.
    pub fn data(&mut self, data: LibraryData) -> bool {
        if data.visit != self.visit {
            return false;
        }
        self.pending
            .retain(|id, _| data.sources.iter().any(|source| source.id == *id));
        self.data = Some(data);
        true
    }

    /// Applies newer source states and clears pending entries whose scan ended or left `Connected`.
    pub fn states(&mut self, now: &SourcesNow) -> bool {
        if self.revision.is_some_and(|kept| now.revision <= kept) {
            return false;
        }
        self.revision = Some(now.revision);
        self.states = now
            .sources
            .iter()
            .copied()
            .map(|source| (source.id, source))
            .collect();
        self.any_runs = now
            .sources
            .iter()
            .any(|source| source.scan == ScanNow::Runs);
        self.any_stuck = now
            .sources
            .iter()
            .any(|source| source.scan == ScanNow::Stuck);
        self.pending.retain(|id, saw_runs| {
            let Some(source) = self.states.get(id) else {
                return false;
            };
            if source.state != SourceState::Connected {
                return false;
            }
            if source.scan == ScanNow::Runs {
                *saw_runs = true;
                return true;
            }
            !(*saw_runs && source.scan == ScanNow::No)
        });
        true
    }

    /// Records a user click on Scan for changes, or reports immediately that no source is connected.
    pub fn scan_requested(&mut self, strings: &Strings) -> ScanAction {
        let Some(data) = &self.data else {
            return ScanAction::NoConnected(strings.text("library-no-connected"));
        };
        let connected: Vec<SourceId> = data
            .sources
            .iter()
            .map(|source| source.id)
            .filter(|id| {
                self.states
                    .get(id)
                    .is_some_and(|now| now.state == SourceState::Connected)
            })
            .collect();
        if connected.is_empty() {
            return ScanAction::NoConnected(strings.text("library-no-connected"));
        }
        for id in connected {
            let runs = self
                .states
                .get(&id)
                .is_some_and(|now| now.scan == ScanNow::Runs);
            self.pending.entry(id).or_insert(runs);
        }
        ScanAction::Run
    }

    /// Handles a finished scan summary, returning its toast unless the source is no longer in the library.
    pub fn scan_done(&mut self, summary: &ScanSummary, strings: &Strings) -> Option<String> {
        self.pending.remove(&summary.source);
        let source = self
            .data
            .as_ref()?
            .sources
            .iter()
            .find(|source| source.id == summary.source)?;
        let connected = self
            .states
            .get(&summary.source)
            .is_some_and(|now| now.state == SourceState::Connected);
        Some(format_scan_done(summary, &source.name, connected, strings))
    }

    /// Clears pending scans when databases are damaged because no `ScanDone` follows.
    pub fn damaged(&mut self) {
        self.pending.clear();
    }

    /// Whether the Scan for changes button shows its bulb spinner.
    #[must_use]
    pub fn scanning(&self) -> bool {
        !self.any_stuck && (self.any_runs || !self.pending.is_empty())
    }

    /// Translates an activated node into an intent, optimistically flipping folder inclusion so a failed save reverts
    /// the checkbox when `koma-store` re-sends the old `LibraryData`.
    pub fn chosen(&mut self, node: &str) -> Option<LibraryIntent> {
        if node == SCAN_NODE {
            return Some(LibraryIntent::ScanAll);
        }
        if node == REFRESH_NODE {
            return Some(LibraryIntent::RefreshMetadata);
        }
        let data = self.data.as_mut()?;
        let path = self
            .shown
            .iter()
            .find(|(_, id)| id == node)
            .map(|(path, _)| path.clone())?;
        let folder = data.folders.iter_mut().find(|entry| entry.path == path)?;
        let included = !folder.included;
        folder.included = included;
        Some(LibraryIntent::IncludeFolder {
            folder: path,
            included,
        })
    }

    /// Builds the view for the window and reports focus moves when folder rows change.
    pub fn show(&mut self, strings: &Strings, focused: Option<&str>) -> (LibraryView, Moved) {
        let mut view = LibraryView {
            scanning: self.scanning(),
            ..LibraryView::default()
        };
        let mut next_shown = Vec::new();
        if let Some(data) = &self.data {
            if let Some(updated) = data.updated {
                let time = format_utc_datetime(updated);
                view.updated = strings.format("library-updated", &[("time", time.into())]);
            }
            view.films = data.films.to_string();
            view.episodes = data.episodes.to_string();
            view.others = data.others.to_string();
            if data.review > 0 {
                view.show_review = true;
                view.review =
                    strings.format("library-review-count", &[("count", data.review.into())]);
            }
            let mut by_source: HashMap<SourceId, Vec<LibraryFolderRow>> = HashMap::new();
            for folder in &data.folders {
                let rel = folder.path.path();
                let node = format!("{FOLDER_PREFIX}{}:{rel}", folder.path.source().0);
                let name = on_one_line(rel);
                by_source
                    .entry(folder.path.source())
                    .or_default()
                    .push(LibraryFolderRow {
                        node,
                        path: folder.path.clone(),
                        name,
                        included: folder.included,
                    });
            }
            for source in &data.sources {
                let Some(mut folders) = by_source.remove(&source.id) else {
                    continue;
                };
                folders.sort_by_key(|a| a.name.to_lowercase());
                for folder in &folders {
                    next_shown.push((folder.path.clone(), folder.node.clone()));
                }
                let group_name = on_one_line(&source.name);
                view.groups.push(LibrarySourceGroup {
                    id: source.id,
                    name: group_name,
                    folders,
                });
            }
        }
        let moved = focused.and_then(|node| follow_folders(&self.shown, &next_shown, node));
        self.shown = next_shown;
        (view, moved)
    }
}

/// Formats the toast for a finished scan of `source_name`.
#[must_use]
pub fn format_scan_done(
    summary: &ScanSummary,
    source_name: &str,
    connected: bool,
    strings: &Strings,
) -> String {
    let name = shortened(source_name);
    if !summary.available {
        let key = if connected {
            "toast-scan-unreadable"
        } else {
            "toast-scan-away"
        };
        strings.format(key, &[("name", name.into())])
    } else if !summary.complete {
        strings.text("toast-scan-incomplete")
    } else {
        let new_files = summary.added.saturating_add(summary.returned);
        match (new_files, summary.missing) {
            (0, 0) => strings.text("toast-scan-nothing-new"),
            (added, 0) => strings.format("toast-scan-new", &[("count", added.into())]),
            (0, missing) => strings.format("toast-scan-missing", &[("count", missing.into())]),
            (added, missing) => strings.format(
                "toast-scan-new-missing",
                &[("added", added.into()), ("missing", missing.into())],
            ),
        }
    }
}

fn follow_folders(old: &[(VPath, String)], new: &[(VPath, String)], focused: &str) -> Moved {
    let at = old.iter().position(|(_, node)| node == focused)?;
    let places: HashMap<&VPath, &str> = new
        .iter()
        .map(|(path, node)| (path, node.as_str()))
        .collect();
    let find = |(path, _): &(VPath, String)| places.get(path).copied();
    let to = old[at..]
        .iter()
        .find_map(find)
        .or_else(|| old[..at].iter().rev().find_map(find))
        .unwrap_or(SCAN_NODE);
    (to != focused).then(|| (focused.to_owned(), to.to_owned()))
}

#[cfg(test)]
mod tests;
