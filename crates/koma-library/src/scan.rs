//! Source and folder scanner: walks a [`MediaSource`], compares listings against [`LibraryStore`], marks missing files
//! before writing changes, and classifies new video files in batches.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::time::SystemTime;

use koma_core::{
    BesideFile, Entry, EntryKind, FileId, FileStat, Interrupt, ItemId, ItemKey, ItemKind,
    JobTarget, LibraryFile, LibraryStore, LibraryWrite, MediaSource, SourceError, SourceFolder,
    SourceId, StoreError, VPath, job_priority,
};

use crate::beside_changes::{self, BesideChange, BesideOp};
use crate::local;
use crate::name::{self, Tags};
use crate::title;

/// The most entries that one scan remembers (D21 of the plan of step 11, pull request 7). Every name of every listed
/// folder is kept in memory, so it needs a bound.
pub const MOST_FILES: usize = 500_000;

/// Maximum folder nesting depth walked by the scanner.
const MAX_DEPTH: usize = 64;

/// Maximum number of episodes created from a single multi-episode file name.
const MAX_EPISODES_PER_FILE: u16 = 16;

/// Maximum number of file writes committed in one transaction batch.
const BATCH_SIZE: usize = 64;

/// Video file extensions recognised by the scanner, matched ASCII case-insensitively.
const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "mpg", "mpeg", "vob", "wmv",
    "asf", "flv", "f4v", "ogv", "3gp", "3g2", "mxf", "rmvb", "divx", "wtv",
];

/// System and recycle-bin folder names ignored during scans, matched ASCII case-insensitively.
const IGNORED_FOLDERS: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "lost+found",
    "@eadir",
    "#recycle",
    "@recycle",
    "recycler",
];

/// Summary of what a scan found and wrote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Whether the source root was reachable and appeared mounted.
    pub available: bool,
    /// Whether every in-scope directory was listed completely without interruption or unavailable known files.
    pub complete: bool,
    /// New video files added to the library.
    pub added: usize,
    /// Existing live files whose size or modification time changed.
    pub changed: usize,
    /// Previously gone files that appeared again.
    pub returned: usize,
    /// Previously live files marked gone because their folder listing no longer contained them.
    pub gone: usize,
    /// Files that could not be confirmed present or missing (links, `Other` entries, or missing metadata).
    pub unavailable: usize,
    /// Subfolder listings that returned an error.
    pub folder_errors: usize,
    /// More entries than one scan remembers: nothing was marked as gone.
    pub too_many: bool,
}

impl ScanReport {
    /// Adds what the scan of another folder of the same source found.
    fn add(&mut self, other: ScanReport) {
        self.available &= other.available;
        self.complete &= other.complete;
        self.too_many |= other.too_many;
        self.added += other.added;
        self.changed += other.changed;
        self.returned += other.returned;
        self.gone += other.gone;
        self.unavailable += other.unavailable;
        self.folder_errors += other.folder_errors;
    }
}

/// Whether `name` is a non-hidden file with a recognised video extension.
#[must_use]
pub fn is_video_file(name: &str) -> bool {
    if name.starts_with('.') {
        return false;
    }
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    VIDEO_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
}

/// Whether `name` is a non-hidden NFO file or recognised local artwork file.
pub(crate) fn is_beside_file(name: &str) -> bool {
    if name.starts_with('.') {
        return false;
    }
    if let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
        && ext.eq_ignore_ascii_case("nfo")
    {
        return true;
    }
    local::classify_local_artwork(name, None).is_some() || local::video_artwork_stem(name).is_some()
}

/// Whether `name` is a hidden or system folder ignored by the scanner.
#[must_use]
pub fn is_ignored_folder(name: &str) -> bool {
    name.starts_with('.')
        || IGNORED_FOLDERS
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
}

/// Scans an entire source starting at its root.
///
/// Missing files are marked gone before returned, changed or new files are written, so later fingerprinting sees
/// moved files as gone rather than copies. `listed` is recorded only when the scan completes without errors,
/// interruption or unavailable known files.
///
/// # Errors
/// Returns any error produced by `store`. Source errors leave the affected folders untouched and are reported in
/// [`ScanReport`].
pub fn scan_source(
    source_id: SourceId,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError> {
    scan_source_with(MOST_FILES, source_id, media, store, now, interrupt)
}

/// [`scan_source`] with a limit of its own for the entries that are remembered.
fn scan_source_with(
    most: usize,
    source_id: SourceId,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError> {
    if interrupt.is_triggered() {
        return Ok(ScanReport::default());
    }
    let folders = store.source_folders(source_id)?;
    let mut known = store.files(source_id)?;
    let known_beside = store.beside_files(source_id)?;
    let Ok(root_entries) = media.list_with_stat(None) else {
        return Ok(ScanReport::default());
    };
    if root_entries.is_empty() && !known.is_empty() {
        return Ok(ScanReport::default());
    }
    let mut report = ScanReport {
        available: true,
        complete: true,
        ..ScanReport::default()
    };
    let known_paths: BTreeSet<&str> = known.iter().map(|file| file.path.path()).collect();
    let mut walker = Walker {
        source_id,
        media,
        folders: &folders,
        known_paths: &known_paths,
        interrupt,
        most,
        seen: 0,
        result: WalkResult::default(),
        queue: VecDeque::new(),
        report: &mut report,
    };
    walker.walk(None, root_entries);
    let result = walker.result;
    let in_scope: Vec<&LibraryFile> = known
        .iter()
        .filter(|file| !is_excluded(&folders, &file.path))
        .collect();
    let diff = diff_files(None, &in_scope, &result, &mut report);
    apply_diff(store, now, interrupt, &mut known, diff, &mut report)?;
    if !interrupt.is_triggered() {
        let in_scope_beside: Vec<&BesideFile> = known_beside
            .iter()
            .filter(|file| !is_excluded(&folders, &file.path))
            .collect();
        let changes = beside_changes::plan(
            None,
            &in_scope_beside,
            &result.seen_beside,
            &result.listed_dirs,
            report.too_many,
            &known,
        );
        apply_beside(store, now, interrupt, &changes, &mut report)?;
    }
    if report.complete && !interrupt.is_triggered() {
        store.write(now, &mut |batch| batch.listed(source_id, now))?;
    }
    Ok(report)
}

/// Scans some folders of one source without calling `listed`, and reads the files of the source once for all of them. The
/// folders must not lie in each other, and all must be in the source of the first one. The reports are added up.
///
/// Excluded or ignored folders are complete without being touched. The scanner checks the source root and ancestor chain
/// (including the folder itself) before descending, so it never follows live links or junctions. When the root cannot be
/// reached, the folders that are left are not tried.
///
/// # Errors
/// Returns any error produced by `store`.
pub fn scan_folders(
    folders: &[VPath],
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError> {
    scan_folders_with(MOST_FILES, folders, media, store, now, interrupt)
}

/// [`scan_folders`] with a limit of its own for the entries that are remembered.
fn scan_folders_with(
    most: usize,
    folders: &[VPath],
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError> {
    if interrupt.is_triggered() {
        return Ok(ScanReport::default());
    }
    let mut total = ScanReport {
        available: true,
        complete: true,
        ..ScanReport::default()
    };
    let Some(first) = folders.first() else {
        return Ok(total);
    };
    let source_id = first.source();
    let chosen = store.source_folders(source_id)?;
    let mut known = store.files(source_id)?;
    let known_beside = store.beside_files(source_id)?;
    let mut room = most;
    for folder in folders {
        if interrupt.is_triggered() {
            total.complete = false;
            break;
        }
        if is_excluded(&chosen, folder) || folder.path().split('/').any(is_ignored_folder) {
            continue;
        }
        let (report, seen) = scan_one_folder(
            room,
            folder,
            media,
            store,
            now,
            interrupt,
            &chosen,
            &mut known,
            &known_beside,
        )?;
        room -= seen;
        total.add(report);
        if !total.available || total.too_many {
            break;
        }
    }
    Ok(total)
}

/// Scans one folder that is taken in, and gives the report and how many entries it remembered.
#[allow(clippy::too_many_arguments)] // what `scan_folders` holds for all folders of one scan
fn scan_one_folder(
    most: usize,
    folder: &VPath,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
    folders: &[SourceFolder],
    known: &mut Vec<LibraryFile>,
    known_beside: &[BesideFile],
) -> Result<(ScanReport, usize), StoreError> {
    let source_id = folder.source();
    let in_scope: Vec<&LibraryFile> = known
        .iter()
        .filter(|file| file.path.is_in(folder) && !is_excluded(folders, &file.path))
        .collect();
    let in_scope_beside: Vec<&BesideFile> = known_beside
        .iter()
        .filter(|file| file.path.is_in(folder) && !is_excluded(folders, &file.path))
        .collect();
    if let Some(report) = check_folder_chain(
        folder,
        media,
        store,
        now,
        interrupt,
        known,
        &in_scope,
        &in_scope_beside,
    )? {
        return Ok((report, 0));
    }
    let root_entries = match media.list_with_stat(Some(folder)) {
        Ok(entries) => entries,
        Err(SourceError::NotFound) => {
            // The folder vanished between the ancestor check and listing it; leave it for the next scan.
            let report = ScanReport {
                available: true,
                ..ScanReport::default()
            };
            return Ok((report, 0));
        }
        Err(_) => {
            let report = ScanReport {
                available: true,
                folder_errors: 1,
                ..ScanReport::default()
            };
            return Ok((report, 0));
        }
    };
    let mut report = ScanReport {
        available: true,
        complete: true,
        ..ScanReport::default()
    };
    let known_paths: BTreeSet<&str> = known.iter().map(|file| file.path.path()).collect();
    let mut walker = Walker {
        source_id,
        media,
        folders,
        known_paths: &known_paths,
        interrupt,
        most,
        seen: 0,
        result: WalkResult::default(),
        queue: VecDeque::new(),
        report: &mut report,
    };
    walker.walk(Some(folder), root_entries);
    let seen = walker.seen;
    let result = walker.result;
    let diff = diff_files(Some(folder), &in_scope, &result, &mut report);
    apply_diff(store, now, interrupt, known, diff, &mut report)?;
    if !interrupt.is_triggered() {
        let changes = beside_changes::plan(
            Some(folder),
            &in_scope_beside,
            &result.seen_beside,
            &result.listed_dirs,
            report.too_many,
            known,
        );
        apply_beside(store, now, interrupt, &changes, &mut report)?;
    }
    Ok((report, seen))
}

/// Checks the source root and every ancestor component of `folder` before descending.
///
/// Returns `Ok(None)` only when `folder` and all its ancestors are real [`EntryKind::Folder`] entries. Returning
/// `Ok(Some(report))` handles unmounted roots, links, `Other` entries, errors and genuinely deleted folders without
/// ever following a symlink or junction target.
#[allow(clippy::too_many_arguments)] // carries the folder's in-scope known video and beside files
fn check_folder_chain(
    folder: &VPath,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
    known: &[LibraryFile],
    in_scope: &[&LibraryFile],
    in_scope_beside: &[&BesideFile],
) -> Result<Option<ScanReport>, StoreError> {
    let source_id = folder.source();
    let Ok(mut current_entries) = media.list_with_stat(None) else {
        return Ok(Some(ScanReport::default()));
    };
    if current_entries.is_empty() && !known.is_empty() {
        return Ok(Some(ScanReport::default()));
    }
    let components: Vec<&str> = folder.path().split('/').collect();
    let ancestors: Vec<VPath> = folder
        .path()
        .match_indices('/')
        .filter_map(|(pos, _)| VPath::new(source_id, &folder.path()[..pos]).ok())
        .collect();
    let mut keep_exact_file = false;
    for (idx, component) in components.iter().enumerate() {
        let Some((entry, _)) = current_entries
            .iter()
            .find(|(entry, _)| entry.name == *component)
        else {
            break;
        };
        match entry.kind {
            EntryKind::File => {
                keep_exact_file = ancestors.get(idx).is_none();
                break;
            }
            EntryKind::Other | EntryKind::Link | EntryKind::LinkedFolder => {
                let unavailable = in_scope.iter().filter(|file| !file.gone).count();
                return Ok(Some(ScanReport {
                    available: true,
                    unavailable,
                    ..ScanReport::default()
                }));
            }
            EntryKind::Folder => {
                let Some(ancestor) = ancestors.get(idx) else {
                    return Ok(None);
                };
                match media.list_with_stat(Some(ancestor)) {
                    Ok(entries) => current_entries = entries,
                    Err(SourceError::NotFound) => {
                        return Ok(Some(ScanReport {
                            available: true,
                            ..ScanReport::default()
                        }));
                    }
                    Err(_) => {
                        return Ok(Some(ScanReport {
                            available: true,
                            folder_errors: 1,
                            ..ScanReport::default()
                        }));
                    }
                }
            }
        }
    }
    let mut report = ScanReport {
        available: true,
        complete: true,
        ..ScanReport::default()
    };
    let to_mark_gone: Vec<FileId> = in_scope
        .iter()
        .filter(|file| !file.gone && (!keep_exact_file || file.path != *folder))
        .map(|file| file.id)
        .collect();
    mark_gone_batches(store, now, interrupt, &to_mark_gone, &mut report)?;
    let to_forget_beside: Vec<BesideChange> = in_scope_beside
        .iter()
        .filter(|file| !keep_exact_file || file.path != *folder)
        .map(|file| BesideChange {
            op: BesideOp::Forget(file.path.clone()),
            videos: Vec::new(),
        })
        .collect();
    apply_beside(store, now, interrupt, &to_forget_beside, &mut report)?;
    Ok(Some(report))
}

pub(crate) type DirListing = BTreeMap<String, EntryKind>;

#[derive(Default)]
struct WalkResult {
    seen_files: BTreeMap<String, (VPath, FileStat)>,
    seen_beside: BTreeMap<String, (VPath, FileStat)>,
    listed_dirs: BTreeMap<Option<String>, DirListing>,
}

struct Walker<'a> {
    source_id: SourceId,
    media: &'a dyn MediaSource,
    folders: &'a [SourceFolder],
    known_paths: &'a BTreeSet<&'a str>,
    interrupt: &'a Interrupt,
    /// The most entries that are remembered.
    most: usize,
    /// How many entries have been remembered across listed directories.
    seen: usize,
    result: WalkResult,
    queue: VecDeque<VPath>,
    report: &'a mut ScanReport,
}

impl Walker<'_> {
    fn walk(&mut self, start: Option<&VPath>, initial_entries: Vec<(Entry, Option<FileStat>)>) {
        self.record_dir(start, initial_entries);
        while let Some(dir) = self.queue.pop_front() {
            if self.report.too_many {
                break;
            }
            if self.interrupt.is_triggered() {
                self.report.complete = false;
                break;
            }
            if let Ok(entries) = self.media.list_with_stat(Some(&dir)) {
                self.record_dir(Some(&dir), entries);
            } else {
                self.report.folder_errors += 1;
                self.report.complete = false;
            }
        }
    }

    /// Processes one directory's entries, queueing eligible subfolders and collecting live video files.
    fn record_dir(&mut self, dir: Option<&VPath>, entries: Vec<(Entry, Option<FileStat>)>) {
        let dir_key = dir.map(|path| path.path().to_owned());
        let depth = dir.map_or(0, |path| path.path().split('/').count());
        let mut listing = DirListing::new();
        for (entry, stat) in entries {
            if entry.name.contains('/') {
                continue;
            }
            let child_str = match dir {
                Some(parent) => format!("{}/{}", parent.path(), entry.name),
                None => entry.name.clone(),
            };
            let Ok(child_path) = VPath::new(self.source_id, child_str) else {
                continue;
            };
            if listing.contains_key(&entry.name) {
                continue;
            }
            if self.seen >= self.most {
                self.report.too_many = true;
                self.report.complete = false;
                break;
            }
            self.seen += 1;
            listing.insert(entry.name.clone(), entry.kind);
            match entry.kind {
                EntryKind::Folder => {
                    if is_ignored_folder(&entry.name) || is_excluded(self.folders, &child_path) {
                        continue;
                    }
                    if depth >= MAX_DEPTH {
                        self.report.complete = false;
                        continue;
                    }
                    self.queue.push_back(child_path);
                }
                EntryKind::File => {
                    if is_excluded(self.folders, &child_path) {
                        continue;
                    }
                    if is_video_file(&entry.name) {
                        if let Some(stat) = stat {
                            let key = child_path.path().to_owned();
                            self.result
                                .seen_files
                                .entry(key)
                                .or_insert((child_path, stat));
                        } else {
                            self.report.complete = false;
                            if !self.known_paths.contains(child_path.path()) {
                                self.report.unavailable += 1;
                            }
                        }
                    } else if is_beside_file(&entry.name)
                        && let Some(stat) = stat
                    {
                        let key = child_path.path().to_owned();
                        self.result
                            .seen_beside
                            .entry(key)
                            .or_insert((child_path, stat));
                    }
                }
                // Never follow links or treat `Other` as deleted; the ancestor walk checks whether any known file lives here.
                EntryKind::Link | EntryKind::LinkedFolder | EntryKind::Other => {}
            }
        }
        self.result.listed_dirs.insert(dir_key, listing);
    }
}

fn is_excluded(folders: &[SourceFolder], path: &VPath) -> bool {
    folders.iter().any(|folder| folder.leaves_out(path))
}

struct SavedFile {
    path: VPath,
    stat: FileStat,
    returned: bool,
    stat_changed: bool,
    fingerprinted: bool,
}

struct FileDiff {
    to_mark_gone: Vec<FileId>,
    to_save: Vec<SavedFile>,
    new_files: Vec<(VPath, FileStat)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Absence {
    Missing,
    Unavailable,
    Unlisted,
}

/// Compares in-scope known files with the walked listings and collects missing, returned, changed and new files.
fn diff_files(
    start: Option<&VPath>,
    in_scope: &[&LibraryFile],
    walked: &WalkResult,
    report: &mut ScanReport,
) -> FileDiff {
    let mut to_mark_gone = Vec::new();
    let mut to_save = Vec::new();
    let mut known_seen = BTreeSet::new();

    for file in in_scope {
        if let Some((_, stat)) = walked.seen_files.get(file.path.path()) {
            known_seen.insert(file.path.path());
            let stat_changed = *stat != file.stat;
            if file.gone || stat_changed {
                to_save.push(SavedFile {
                    path: file.path.clone(),
                    stat: *stat,
                    returned: file.gone,
                    stat_changed,
                    fingerprinted: file.fingerprinted,
                });
            }
        } else if !report.too_many {
            // Where the walk stopped, nothing can be told about a file that was not seen.
            match check_absence(start, &file.path, &walked.listed_dirs) {
                Absence::Missing => {
                    if !file.gone {
                        to_mark_gone.push(file.id);
                    }
                }
                Absence::Unavailable => {
                    report.complete = false;
                    if !file.gone {
                        report.unavailable += 1;
                    }
                }
                Absence::Unlisted => {}
            }
        }
    }

    let new_files: Vec<(VPath, FileStat)> = walked
        .seen_files
        .iter()
        .filter(|(key, _)| !known_seen.contains(key.as_str()))
        .map(|(_, (path, stat))| (path.clone(), *stat))
        .collect();

    FileDiff {
        to_mark_gone,
        to_save,
        new_files,
    }
}

/// Walks the component chain from `start` down to `path` inside `listed_dirs`.
pub(crate) fn check_absence(
    start: Option<&VPath>,
    path: &VPath,
    listed_dirs: &BTreeMap<Option<String>, DirListing>,
) -> Absence {
    let (mut parent_key, relative) = match start {
        Some(base) => {
            if path.path() == base.path() {
                // A known file at `base` was replaced by a folder that we just listed.
                return Absence::Missing;
            }
            let prefix = format!("{}/", base.path());
            let rest = path.path().strip_prefix(&prefix).unwrap_or(path.path());
            (Some(base.path().to_owned()), rest)
        }
        None => (None, path.path()),
    };
    let (parents, file_name) = match relative.rsplit_once('/') {
        Some((parents, name)) => (Some(parents), name),
        None => (None, relative),
    };
    if let Some(parents) = parents {
        for component in parents.split('/') {
            let Some(listing) = listed_dirs.get(&parent_key) else {
                return Absence::Unlisted;
            };
            let Some(&kind) = listing.get(component) else {
                return Absence::Missing;
            };
            match kind {
                EntryKind::File => return Absence::Missing,
                EntryKind::Other | EntryKind::Link | EntryKind::LinkedFolder => {
                    return Absence::Unavailable;
                }
                EntryKind::Folder => {
                    parent_key = Some(match parent_key {
                        Some(prefix) => format!("{prefix}/{component}"),
                        None => component.to_owned(),
                    });
                }
            }
        }
    }
    let Some(listing) = listed_dirs.get(&parent_key) else {
        return Absence::Unlisted;
    };
    match listing.get(file_name) {
        None | Some(EntryKind::Folder | EntryKind::LinkedFolder) => Absence::Missing,
        Some(EntryKind::File | EntryKind::Other | EntryKind::Link) => Absence::Unavailable,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PartGroupKey {
    folder: String,
    plain_title: String,
    year: Option<u16>,
}

pub(crate) enum NewItem {
    Film {
        title: String,
        year: Option<u16>,
        part: Option<(u8, PartGroupKey)>,
    },
    Episode {
        show_key: ItemKey,
        show_title: String,
        show_year: Option<u16>,
        season: Option<u16>,
        first: u16,
        last: u16,
        episode_title: String,
    },
    Other {
        title: String,
    },
}

pub(crate) fn classify(path: &VPath) -> Option<NewItem> {
    let raw = path.path();
    classify_parsed(raw, name::parse(raw))
}

fn classify_parsed(raw: &str, parsed: name::ParsedName) -> Option<NewItem> {
    let base_name = raw.rsplit_once('/').map_or(raw, |(_, name)| name);
    if parsed.extra {
        return None;
    }
    if let Some(ep) = parsed.episodes {
        let plain = title::plain(&parsed.title);
        return Some(match ItemKey::unmatched_show(&plain, parsed.year) {
            Some(show_key) => NewItem::Episode {
                show_key,
                show_title: parsed.title,
                show_year: parsed.year,
                season: ep.season,
                first: ep.first,
                last: ep
                    .last
                    .min(ep.first.saturating_add(MAX_EPISODES_PER_FILE - 1)),
                episode_title: parsed.episode_title.unwrap_or_default(),
            },
            None => NewItem::Other {
                title: base_name.to_owned(),
            },
        });
    }
    if parsed.year.is_some() || parsed.part.is_some() || parsed.tags != Tags::default() {
        let part = parsed.part.map(|number| {
            let group = PartGroupKey {
                folder: part_group_folder(raw),
                plain_title: title::plain(&parsed.title),
                year: parsed.year,
            };
            (number, group)
        });
        return Some(NewItem::Film {
            title: parsed.title,
            year: parsed.year,
            part,
        });
    }
    Some(NewItem::Other {
        title: base_name.to_owned(),
    })
}

/// Returns the folder key used to group multi-part films, stepping above a part subfolder such as `CD1`.
fn part_group_folder(raw_path: &str) -> String {
    let Some((parent, _)) = raw_path.rsplit_once('/') else {
        return String::new();
    };
    let (grandparent, parent_name) = parent.rsplit_once('/').unwrap_or(("", parent));
    if name::is_part_folder(parent_name) {
        grandparent.to_owned()
    } else {
        parent.to_owned()
    }
}

fn mark_gone_batches(
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
    to_mark_gone: &[FileId],
    report: &mut ScanReport,
) -> Result<(), StoreError> {
    for chunk in to_mark_gone.chunks(BATCH_SIZE) {
        if interrupt.is_triggered() {
            report.complete = false;
            return Ok(());
        }
        store.write(now, &mut |batch| {
            for &file in chunk {
                batch.file_gone(file)?;
            }
            Ok(())
        })?;
        report.gone += chunk.len();
    }
    Ok(())
}

/// Applies the diff strictly in order: mark gone files, save returned/changed files, then add new files and items.
fn apply_diff(
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
    known: &mut Vec<LibraryFile>,
    diff: FileDiff,
    report: &mut ScanReport,
) -> Result<(), StoreError> {
    mark_gone_batches(store, now, interrupt, &diff.to_mark_gone, report)?;
    let marked: BTreeSet<i64> = diff.to_mark_gone[..report.gone]
        .iter()
        .map(|id| id.0)
        .collect();
    for file in known.iter_mut() {
        if marked.contains(&file.id.0) {
            file.gone = true;
        }
    }
    if interrupt.is_triggered() {
        report.complete = false;
        return Ok(());
    }
    save_changed_batches(store, now, interrupt, known, &diff.to_save, report)?;
    if interrupt.is_triggered() {
        report.complete = false;
        return Ok(());
    }

    let mut classified: Vec<(VPath, FileStat, NewItem)> = Vec::new();
    let mut needed_folders: BTreeSet<String> = BTreeSet::new();
    for (path, stat) in diff.new_files {
        let Some(kind) = classify(&path) else {
            continue;
        };
        if let NewItem::Film {
            part: Some((_, ref key)),
            ..
        } = kind
        {
            needed_folders.insert(key.folder.clone());
        }
        classified.push((path, stat, kind));
    }

    let mut part_groups: HashMap<PartGroupKey, Vec<FileId>> = HashMap::new();
    if !needed_folders.is_empty() {
        for file in known.iter() {
            let folder = part_group_folder(file.path.path());
            if !needed_folders.contains(&folder) {
                continue;
            }
            if let Some(NewItem::Film {
                part: Some((_, key)),
                ..
            }) = classify(&file.path)
            {
                part_groups.entry(key).or_default().push(file.id);
            }
        }
    }

    for chunk in classified.chunks(BATCH_SIZE) {
        if interrupt.is_triggered() {
            report.complete = false;
            return Ok(());
        }
        let mut added = Vec::new();
        store.write(now, &mut |batch| {
            for (path, stat, kind) in chunk {
                let id = write_new_item(batch, path, *stat, kind, &mut part_groups)?;
                added.push(LibraryFile {
                    id,
                    path: path.clone(),
                    stat: *stat,
                    gone: false,
                    fingerprinted: false,
                });
            }
            Ok(())
        })?;
        report.added += chunk.len();
        // The next folder of the same scan looks among these for the other parts of a film.
        known.append(&mut added);
    }
    if interrupt.is_triggered() {
        report.complete = false;
    }
    Ok(())
}

fn save_changed_batches(
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
    known: &mut [LibraryFile],
    to_save: &[SavedFile],
    report: &mut ScanReport,
) -> Result<(), StoreError> {
    for chunk in to_save.chunks(BATCH_SIZE) {
        if interrupt.is_triggered() {
            report.complete = false;
            return Ok(());
        }
        store.write(now, &mut |batch| {
            for entry in chunk {
                let file_id = batch.save_file(&entry.path, entry.stat)?;
                if entry.stat_changed {
                    if entry.stat.size > 0 {
                        batch.enqueue_job(
                            JobTarget::Fingerprint(file_id),
                            job_priority::FINGERPRINT,
                        )?;
                    }
                    batch.enqueue_job(JobTarget::Probe(file_id), job_priority::NORMAL)?;
                } else if !entry.fingerprinted && entry.stat.size > 0 {
                    batch
                        .enqueue_job(JobTarget::Fingerprint(file_id), job_priority::FINGERPRINT)?;
                }
            }
            Ok(())
        })?;
        let mut updated: HashMap<&str, FileStat> = HashMap::new();
        for entry in chunk {
            updated.insert(entry.path.path(), entry.stat);
            if entry.returned {
                report.returned += 1;
            } else {
                report.changed += 1;
            }
        }
        for file in known.iter_mut() {
            if let Some(&stat) = updated.get(file.path.path()) {
                file.gone = false;
                file.stat = stat;
            }
        }
    }
    Ok(())
}

/// Writes beside-file changes and notifies the affected items in the same transaction, in batches of [`BATCH_SIZE`].
fn apply_beside(
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
    changes: &[BesideChange],
    report: &mut ScanReport,
) -> Result<(), StoreError> {
    for chunk in changes.chunks(BATCH_SIZE) {
        if interrupt.is_triggered() {
            report.complete = false;
            return Ok(());
        }
        let mut batch_videos = BTreeSet::new();
        for change in chunk {
            for &id in &change.videos {
                batch_videos.insert(id.0);
            }
        }
        let batch_videos: Vec<FileId> = batch_videos.into_iter().map(FileId).collect();
        store.write(now, &mut |batch| {
            for change in chunk {
                match &change.op {
                    BesideOp::Save(file) => batch.save_beside(file)?,
                    BesideOp::Forget(path) => batch.forget_beside(path)?,
                }
            }
            if !batch_videos.is_empty() {
                batch.beside_changed(&batch_videos)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn write_new_item(
    batch: &dyn LibraryWrite,
    path: &VPath,
    stat: FileStat,
    kind: &NewItem,
    part_groups: &mut HashMap<PartGroupKey, Vec<FileId>>,
) -> Result<FileId, StoreError> {
    let file_id = batch.save_file(path, stat)?;
    if stat.size > 0 {
        batch.enqueue_job(JobTarget::Fingerprint(file_id), job_priority::FINGERPRINT)?;
    }
    batch.enqueue_job(JobTarget::Probe(file_id), job_priority::NORMAL)?;
    match kind {
        NewItem::Film { title, year, part } => {
            let existing = match part {
                Some((number, key)) => find_film_for_part(batch, part_groups.get(key), *number)?,
                None => None,
            };
            let item_id = match existing {
                Some(id) => id,
                None => batch.add_item(ItemKind::Film, title, *year)?,
            };
            let part_number = part.as_ref().map_or(1, |(number, _)| *number);
            batch.add_part(item_id, file_id, part_number)?;
            // Non-empty files queue Match after fingerprinting so watch history on the content key is preserved.
            if stat.size == 0 && existing.is_none() {
                batch.enqueue_job(JobTarget::Match(item_id), job_priority::NORMAL)?;
            }
            if let Some((_, key)) = part {
                part_groups.entry(key.clone()).or_default().push(file_id);
            }
        }
        NewItem::Episode {
            show_key,
            show_title,
            show_year,
            season,
            first,
            last,
            episode_title,
        } => {
            let show = batch.add_show(show_key, show_title, *show_year)?;
            if stat.size == 0 {
                batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            }
            for episode in *first..=*last {
                let item = batch.add_item(
                    ItemKind::Episode {
                        show,
                        season: *season,
                        episode,
                    },
                    episode_title,
                    None,
                )?;
                batch.add_part(item, file_id, 1)?;
                if stat.size == 0 && season.is_some() {
                    batch.enqueue_job(JobTarget::Match(item), job_priority::NORMAL)?;
                }
            }
        }
        NewItem::Other { title } => {
            let item = batch.add_item(ItemKind::Other, title, None)?;
            batch.add_part(item, file_id, 1)?;
        }
    }
    Ok(file_id)
}

fn find_film_for_part(
    batch: &dyn LibraryWrite,
    candidates: Option<&Vec<FileId>>,
    part: u8,
) -> Result<Option<ItemId>, StoreError> {
    let Some(candidates) = candidates else {
        return Ok(None);
    };
    for &file_id in candidates {
        if let Some(item_id) = batch.film_for_part(file_id, part)? {
            return Ok(Some(item_id));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
