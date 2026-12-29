//! The view-models of the Files page and of a folder page (UI spec §2.3). What they show comes from several places,
//! piece by piece and in any order; they join it. Time is what the caller passes in. `Debug` leaves out every name and
//! path (ADR-0028), so the types of what is shown have none.
#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::time::Duration;

use koma_core::{ItemId, ScanNow, SourceId, SourceNow, SourceState, SourcesNow, VPath};

use crate::data::{FilesData, FolderData, FolderListing, SourceTile};
use crate::focus::list::cell_id;
use crate::names::{on_one_line, shortened};
use crate::strings::Strings;

/// How long after "Try again" the page says that nothing has changed.
const TRY_AGAIN: Duration = Duration::from_secs(3);

/// The most folders of a breadcrumb that are all shown.
const CRUMB_FOLDERS: usize = 3;

/// What the user asks for on the Files page or a folder page. Its `Debug` leaves paths out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub enum FilesIntent {
    /// Add files to the library.
    AddFiles,
    /// Open the root of this source.
    OpenSource(SourceId),
    /// Open this folder.
    OpenFolder(VPath),
    /// Make this folder a favourite, or no longer one.
    Favourite(VPath, bool),
    /// Look at this source again.
    TryAgain(SourceId),
    /// Ask whether this source is to be removed.
    RemoveSource(SourceId),
}

impl fmt::Debug for FilesIntent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddFiles => f.write_str("AddFiles"),
            Self::OpenSource(source) => f.debug_tuple("OpenSource").field(source).finish(),
            Self::OpenFolder(path) => {
                let mut shown = f.debug_tuple("OpenFolder");
                shown.field(&path.source()).finish_non_exhaustive()
            }
            Self::Favourite(path, on) => {
                let mut shown = f.debug_tuple("Favourite");
                shown
                    .field(&path.source())
                    .field(on)
                    .finish_non_exhaustive()
            }
            Self::TryAgain(source) => f.debug_tuple("TryAgain").field(source).finish(),
            Self::RemoveSource(source) => f.debug_tuple("RemoveSource").field(source).finish(),
        }
    }
}

/// The focus goes from the element with the first name to that with the second.
pub type Moved = Option<(String, String)>;

/// A source's tile.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceEntry {
    /// The source.
    pub id: SourceId,
    /// Its name.
    pub name: String,
    /// The status line.
    pub status: String,
    /// Whether the dot is lit.
    pub lit: bool,
    /// Whether it cannot be reached.
    pub away: bool,
}

/// A folder's tile.
#[derive(Clone, PartialEq, Eq)]
pub struct FolderEntry {
    /// Where it is.
    pub path: VPath,
    /// Its name.
    pub name: String,
}

/// The row of a film or show.
#[derive(Clone, PartialEq, Eq)]
pub struct TitleEntry {
    /// The film or show.
    pub item: ItemId,
    /// Its title.
    pub title: String,
    /// The year it came out, empty when not known.
    pub year: String,
}

/// The row of a video whose name gives no clear title.
#[derive(Clone, PartialEq, Eq)]
pub struct VideoEntry {
    /// Where it is.
    pub path: VPath,
    /// What plays it.
    pub item: ItemId,
    /// The file's name.
    pub name: String,
}

/// An entry of the breadcrumb, after "Files".
#[derive(Clone, PartialEq, Eq)]
pub struct Crumb {
    /// The source's or folder's name, or "…" for folders that are left out.
    pub text: String,
    /// Whether it is a button.
    pub opens: bool,
    /// Whether it is where the page is.
    pub current: bool,
}

/// What a folder page says in place of its lists.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// The heading; empty for none.
    pub title: String,
    /// The text below it.
    pub body: String,
    /// Whether the prohibited glyph lies above it.
    pub prohibited: bool,
    /// Whether "Try again" and "Remove source" are offered.
    pub actions: bool,
}

/// What the Files page shows.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FilesView {
    /// How many sources there are, empty until the library has answered.
    pub count: String,
    /// Whether the library has no source.
    pub no_sources: bool,
    /// The sources' tiles.
    pub sources: Vec<SourceEntry>,
    /// The favourite folders.
    pub favourites: Vec<FolderEntry>,
}

/// What a folder page shows.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FolderView {
    /// The title of the page.
    pub name: String,
    /// Whether the folder is a favourite; `None` at the root of a source, which cannot be one.
    pub favourite: Option<bool>,
    /// The breadcrumb after "Files".
    pub crumbs: Vec<Crumb>,
    /// Whether the line about the hourly check shows.
    pub hourly: bool,
    /// What is said in place of the lists.
    pub note: Option<Note>,
    /// The folders.
    pub folders: Vec<FolderEntry>,
    /// The films and shows.
    pub titles: Vec<TitleEntry>,
    /// The other videos.
    pub videos: Vec<VideoEntry>,
}

/// Something on a page that can have the focus, told apart from the others by what it stands for.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Entry {
    AddFiles,
    Source(SourceId),
    Favourite(VPath),
    FavouriteButton(VPath),
    /// The "Files" of a breadcrumb, which Slint answers by itself.
    FilesCrumb,
    SourceCrumb(SourceId),
    FolderCrumb(VPath),
    TryAgain,
    Remove,
    Folder(VPath),
    Title(ItemId),
    Video(VPath),
}

/// What a page shows that can have the focus, in reading order, with the names of the focus engine.
type Entries = Vec<(Entry, String)>;

/// Takes a newer state of the sources, and says whether it did.
fn newer(kept: &mut Option<SourcesNow>, now: &SourcesNow) -> bool {
    if kept
        .as_ref()
        .is_some_and(|kept| now.revision <= kept.revision)
    {
        return false;
    }
    *kept = Some(now.clone());
    true
}

/// What is known of a source now.
fn now_of(now: Option<&SourcesNow>, source: SourceId) -> Option<SourceNow> {
    let sources = now.into_iter().flat_map(|now| &now.sources);
    sources.copied().find(|now| now.id == source)
}

/// The last part of a path.
fn file_name(path: &VPath) -> &str {
    let path = path.path();
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

fn folder_entry(path: &VPath) -> FolderEntry {
    FolderEntry {
        path: path.clone(),
        name: on_one_line(file_name(path)),
    }
}

fn source_entry(tile: &SourceTile, now: Option<SourceNow>, strings: &Strings) -> SourceEntry {
    let state = now.map_or(SourceState::Checking, |now| now.state);
    let status = match state {
        SourceState::Checking => strings.text("source-looking"),
        SourceState::Away => strings.text("source-away"),
        SourceState::Empty => strings.text("source-empty"),
        SourceState::Connected if now.is_some_and(|now| now.scan == ScanNow::Runs) => {
            strings.text("source-scanning")
        }
        SourceState::Connected => strings.format("source-videos", &[("count", tile.items.into())]),
    };
    SourceEntry {
        id: tile.id,
        name: on_one_line(&tile.name),
        status,
        lit: state == SourceState::Connected,
        away: state == SourceState::Away,
    }
}

/// The names that the focus engine gives the items of a list.
fn in_list(
    list: &'static str,
    entries: impl Iterator<Item = Entry>,
) -> impl Iterator<Item = (Entry, String)> {
    let entries = entries.enumerate();
    entries.map(move |(index, entry)| (entry, cell_id(list, index)))
}

fn entry_of<'a>(shown: &'a Entries, node: &str) -> Option<&'a Entry> {
    let mut shown = shown.iter();
    shown.find(|(_, name)| name == node).map(|(entry, _)| entry)
}

/// Where the focus goes from `focused` when a page shows `new` in place of `old`: to the same entry, else to the next
/// one of the old page that is still there, else to the one before.
fn follow(old: &Entries, new: &Entries, focused: Option<&str>) -> Moved {
    let focused = focused?;
    let at = old.iter().position(|(_, node)| node == focused)?;
    let places: HashMap<&Entry, &str> = new
        .iter()
        .map(|(entry, node)| (entry, node.as_str()))
        .collect();
    let find = |(entry, _): &(Entry, String)| places.get(entry).copied();
    let next = old[at..].iter().find_map(find);
    let to = next.or_else(|| old[..at].iter().rev().find_map(find));
    to.filter(|to| *to != focused)
        .map(|to| (focused.to_owned(), to.to_owned()))
}

/// The Files page.
pub struct FilesPage {
    visit: u64,
    data: Option<FilesData>,
    now: Option<SourcesNow>,
    shown: Entries,
}

impl FilesPage {
    /// The page as it asks the library for the first time, in this visit.
    #[must_use]
    pub fn new(visit: u64) -> Self {
        Self {
            visit,
            data: None,
            now: None,
            shown: Entries::new(),
        }
    }

    /// The page asks again, in a later visit. What it shows stays until the answer arrives.
    pub fn visit(&mut self, visit: u64) {
        self.visit = visit;
    }

    /// The library's answer. One for another visit is dropped.
    pub fn data(&mut self, data: FilesData) -> bool {
        if data.visit != self.visit {
            return false;
        }
        self.data = Some(data);
        true
    }

    /// The state of the sources. One that is not newer is dropped.
    pub fn states(&mut self, now: &SourcesNow) -> bool {
        newer(&mut self.now, now)
    }

    /// What to show now, and where the focus goes from `focused`, the element that has it.
    pub fn show(&mut self, strings: &Strings, focused: Option<&str>) -> (FilesView, Moved) {
        let mut view = FilesView::default();
        let mut entries = vec![(Entry::AddFiles, "add-files".to_owned())];
        if let Some(data) = &self.data {
            let count = data.sources.len();
            view.count = strings.format("files-count", &[("count", count.into())]);
            view.no_sources = count == 0;
            let now = self.now.as_ref();
            let sources = data.sources.iter();
            view.sources = sources
                .map(|tile| source_entry(tile, now_of(now, tile.id), strings))
                .collect();
            view.favourites = data.favourites.iter().map(folder_entry).collect();
            let sources = view.sources.iter();
            entries.extend(in_list(
                "sources",
                sources.map(|source| Entry::Source(source.id)),
            ));
            let favourites = view.favourites.iter();
            entries.extend(in_list(
                "favourites",
                favourites.map(|folder| Entry::Favourite(folder.path.clone())),
            ));
        }
        let moved = follow(&self.shown, &entries, focused);
        self.shown = entries;
        (view, moved)
    }

    /// The element with this name was chosen.
    #[must_use]
    pub fn chosen(&self, node: &str) -> Option<FilesIntent> {
        match entry_of(&self.shown, node)? {
            Entry::Source(source) => Some(FilesIntent::OpenSource(*source)),
            Entry::Favourite(folder) => Some(FilesIntent::OpenFolder(folder.clone())),
            // The button is the only other entry this page has.
            _ => Some(FilesIntent::AddFiles),
        }
    }
}

/// The page of a folder, or of the root of a source.
pub struct FolderPage {
    source: SourceId,
    folder: Option<VPath>,
    visit: u64,
    data: Option<FolderData>,
    listing: Option<FolderListing>,
    files_visit: u64,
    source_name: String,
    favourite: bool,
    now: Option<SourcesNow>,
    /// The state at the last "Try again", and when to say that nothing has changed.
    trying: Option<(SourceState, Duration)>,
    shown: Entries,
}

impl FolderPage {
    /// The page of `folder`, or of the root of `source`, as it asks for the first time, in this visit.
    #[must_use]
    pub fn new(source: SourceId, folder: Option<VPath>, visit: u64) -> Self {
        Self {
            source,
            folder,
            visit,
            data: None,
            listing: None,
            files_visit: 0,
            source_name: String::new(),
            favourite: false,
            now: None,
            trying: None,
            shown: Entries::new(),
        }
    }

    /// The page asks again, in a later visit. What it shows stays until the answers arrive.
    pub fn visit(&mut self, visit: u64) {
        self.visit = visit;
    }

    /// The source's name, for the question whether to remove it.
    #[must_use]
    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    /// What the library knows of the folder. An answer for another visit is dropped.
    pub fn data(&mut self, data: FolderData) -> bool {
        if data.visit != self.visit {
            return false;
        }
        self.data = Some(data);
        true
    }

    /// The folders on the disk. An answer for another visit is dropped.
    pub fn listing(&mut self, listing: FolderListing) -> bool {
        if listing.visit != self.visit {
            return false;
        }
        self.listing = Some(listing);
        true
    }

    /// The sources and favourites, for the source's name and the favourite button. One older than the last is dropped.
    pub fn files(&mut self, files: &FilesData) -> bool {
        if files.visit < self.files_visit {
            return false;
        }
        self.files_visit = files.visit;
        let mut sources = files.sources.iter();
        if let Some(tile) = sources.find(|tile| tile.id == self.source) {
            self.source_name.clone_from(&tile.name);
        }
        let folder = self.folder.as_ref();
        self.favourite = folder.is_some_and(|folder| files.favourites.contains(folder));
        true
    }

    /// The state of the sources. One that is not newer is dropped.
    pub fn states(&mut self, now: &SourcesNow) -> bool {
        newer(&mut self.now, now)
    }

    /// What to show now, and where the focus goes from `focused`, the element that has it.
    pub fn show(&mut self, strings: &Strings, focused: Option<&str>) -> (FolderView, Moved) {
        let name = self.folder.as_ref().map_or(&*self.source_name, file_name);
        let mut view = FolderView {
            name: on_one_line(name),
            favourite: self.folder.as_ref().map(|_| self.favourite),
            ..FolderView::default()
        };
        let mut entries = Entries::new();
        if let Some(folder) = &self.folder {
            let button = Entry::FavouriteButton(folder.clone());
            entries.push((button, "favourite".to_owned()));
        }
        entries.push((Entry::FilesCrumb, "crumb-files".to_owned()));
        let crumbs = self.crumbs();
        let last = crumbs.len() - 1;
        for (index, (text, target)) in crumbs.into_iter().enumerate() {
            view.crumbs.push(Crumb {
                text,
                opens: target.is_some(),
                current: index == last,
            });
            entries.extend(target.map(|target| (target, format!("crumb-{index}"))));
        }
        let now = now_of(self.now.as_ref(), self.source);
        view.hourly = now.is_some_and(|now| now.hourly && now.state == SourceState::Connected);
        let name = shortened(&self.source_name);
        match self.state() {
            SourceState::Away => {
                view.note = Some(Note {
                    title: strings.format("folder-away-title", &[("name", name.into())]),
                    body: strings.text("folder-away-body"),
                    prohibited: false,
                    actions: true,
                });
            }
            SourceState::Empty => {
                view.note = Some(Note {
                    title: strings.text("source-empty"),
                    body: strings.format("folder-no-files-body", &[("name", name.into())]),
                    prohibited: false,
                    actions: true,
                });
            }
            SourceState::Checking | SourceState::Connected => self.fill(&mut view, strings),
        }
        if view.note.as_ref().is_some_and(|note| note.actions) {
            entries.push((Entry::TryAgain, "try-again".to_owned()));
            entries.push((Entry::Remove, "remove".to_owned()));
        }
        let folders = view.folders.iter();
        entries.extend(in_list(
            "folders",
            folders.map(|folder| Entry::Folder(folder.path.clone())),
        ));
        let titles = view.titles.iter();
        entries.extend(in_list("titles", titles.map(|row| Entry::Title(row.item))));
        let videos = view.videos.iter();
        entries.extend(in_list(
            "videos",
            videos.map(|video| Entry::Video(video.path.clone())),
        ));
        let moved = follow(&self.shown, &entries, focused);
        self.shown = entries;
        (view, moved)
    }

    /// The element with this name was chosen.
    pub fn chosen(&mut self, node: &str, now: Duration) -> Option<FilesIntent> {
        match entry_of(&self.shown, node)?.clone() {
            Entry::SourceCrumb(source) => Some(FilesIntent::OpenSource(source)),
            Entry::FolderCrumb(folder) | Entry::Folder(folder) => {
                Some(FilesIntent::OpenFolder(folder))
            }
            Entry::FavouriteButton(folder) => Some(FilesIntent::Favourite(folder, !self.favourite)),
            Entry::TryAgain => {
                self.trying = Some((self.state(), now + TRY_AGAIN));
                Some(FilesIntent::TryAgain(self.source))
            }
            Entry::Remove => Some(FilesIntent::RemoveSource(self.source)),
            _ => None,
        }
    }

    /// What the toast says, once, when the source is after "Try again" as it was.
    pub fn due(&mut self, now: Duration, strings: &Strings) -> Option<String> {
        let (state, at) = self.trying?;
        if now < at {
            return None;
        }
        self.trying = None;
        if self.state() != state {
            return None;
        }
        // "Try again" is offered for these two states only.
        let key = if state == SourceState::Away {
            "toast-still-away"
        } else {
            "toast-still-empty"
        };
        let name = shortened(&self.source_name);
        Some(strings.format(key, &[("name", name.into())]))
    }

    /// When [`due`](Self::due) is to be asked.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        self.trying.map(|(_, at)| at)
    }

    fn state(&self) -> SourceState {
        let now = now_of(self.now.as_ref(), self.source);
        now.map_or(SourceState::Checking, |now| now.state)
    }

    /// The breadcrumb after "Files", and what each of its entries opens. The last is where the page is.
    fn crumbs(&self) -> Vec<(String, Option<Entry>)> {
        let parts: Vec<&str> = self
            .folder
            .iter()
            .flat_map(|folder| folder.path().split('/'))
            .collect();
        let mut crumbs = vec![(
            on_one_line(&self.source_name),
            Some(Entry::SourceCrumb(self.source)),
        )];
        let mut first = 0;
        if parts.len() > CRUMB_FOLDERS {
            crumbs.push(("…".to_owned(), None));
            first = parts.len() - 2;
        }
        for (index, part) in parts.iter().enumerate().skip(first) {
            let folder = VPath::new(self.source, parts[..=index].join("/")).ok();
            crumbs.push((on_one_line(part), folder.map(Entry::FolderCrumb)));
        }
        for (_, target) in crumbs.iter_mut().rev().take(1) {
            *target = None;
        }
        crumbs
    }

    /// Puts the folder's content into the view, or says that there is none.
    fn fill(&self, view: &mut FolderView, strings: &Strings) {
        // What a path has below the folder of the page.
        let prefix = self
            .folder
            .as_ref()
            .map_or_else(String::new, |folder| format!("{}/", folder.path()));
        let mut known = BTreeSet::new();
        if let Some(data) = &self.data {
            view.titles = data
                .titles
                .iter()
                .map(|row| TitleEntry {
                    item: row.item,
                    title: on_one_line(&row.title),
                    year: row.year.map(|year| year.to_string()).unwrap_or_default(),
                })
                .collect();
            for video in &data.videos {
                let Some(rest) = video.path.path().strip_prefix(&prefix) else {
                    continue;
                };
                if let Some((folder, _)) = rest.split_once('/') {
                    known.insert(format!("{prefix}{folder}"));
                } else {
                    view.videos.push(VideoEntry {
                        path: video.path.clone(),
                        item: video.item,
                        name: on_one_line(rest),
                    });
                }
            }
        }
        // Without the disk's own list, the folders are those of the known files.
        view.folders = if let Some(listing) = &self.listing {
            listing.folders.iter().map(folder_entry).collect()
        } else {
            let known = known.into_iter();
            let known = known.filter_map(|path| VPath::new(self.source, path).ok());
            known.map(|path| folder_entry(&path)).collect()
        };
        view.folders
            .sort_by_cached_key(|folder| (folder.name.to_lowercase(), folder.name.clone()));
        if !view.folders.is_empty() || !view.titles.is_empty() || !view.videos.is_empty() {
            return;
        }
        view.note = Some(if self.data.is_some() && self.listing.is_some() {
            Note {
                title: strings.text("folder-empty-title"),
                body: strings.text("folder-empty-body"),
                prohibited: true,
                actions: false,
            }
        } else {
            Note {
                body: strings.text("source-looking"),
                ..Note::default()
            }
        });
    }
}

#[cfg(test)]
mod tests;
