use std::collections::BTreeMap;
use std::fs;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use koma_core::fakes::MemorySource;
use koma_core::{
    BesideFile, Entry, EntryKind, FileId, FileStat, Interrupt, ItemId, ItemKey, ItemKind,
    LibraryFile, LibraryStore, LibraryWrite, MediaSource, RandomAccess, SourceError, SourceFolder,
    SourceId, StoreError, TitleKind, TitleOrder, TitleQuery, VPath,
};
use koma_db::Databases;
use koma_sources::LocalSource;
use tempfile::TempDir;

use super::*;
use crate::jobs::{JobServices, run_ready_jobs};

const SRC: SourceId = SourceId(1);

/// One folder, as most tests here scan it.
fn scan_folder(
    folder: &VPath,
    media: &dyn MediaSource,
    store: &dyn LibraryStore,
    now: SystemTime,
    interrupt: &Interrupt,
) -> Result<ScanReport, StoreError> {
    scan_folders(std::slice::from_ref(folder), media, store, now, interrupt)
}

#[test]
fn every_video_extension_may_stand_in_a_log() {
    for extension in VIDEO_EXTENSIONS {
        assert!(
            koma_core::redact::LOGGED_EXTENSIONS.contains(extension),
            "{extension}"
        );
    }
}

fn t(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000 + secs)
}

fn stat(size: u64, secs: u64) -> FileStat {
    FileStat {
        size,
        modified: t(secs),
    }
}

fn vpath(path: &str) -> VPath {
    VPath::new(SRC, path).unwrap()
}

fn file_entry(name: &str, size: u64, secs: u64) -> (Entry, Option<FileStat>) {
    (
        Entry {
            name: name.to_owned(),
            kind: EntryKind::File,
        },
        Some(stat(size, secs)),
    )
}

fn entry(name: &str, kind: EntryKind) -> (Entry, Option<FileStat>) {
    (
        Entry {
            name: name.to_owned(),
            kind,
        },
        None,
    )
}

fn folder_entry(name: &str) -> (Entry, Option<FileStat>) {
    entry(name, EntryKind::Folder)
}

struct TestDb {
    // Dropped before `dir` so Windows can remove the temporary directory.
    databases: Databases,
    _dir: TempDir,
    source: SourceId,
}

impl TestDb {
    fn new() -> TestDb {
        let dir = tempfile::tempdir().unwrap();
        let databases = Databases::open(dir.path()).ok().unwrap();
        let source = databases.user().add_source("Local", "/local").unwrap();
        TestDb {
            databases,
            _dir: dir,
            source,
        }
    }

    fn path(&self, path: &str) -> VPath {
        VPath::new(self.source, path).unwrap()
    }
}

/// A recording fake `LibraryStore` used to verify write ordering, batching and error propagation.
#[derive(Default)]
struct RecordingStore {
    inner: Mutex<RecordingState>,
}

#[derive(Default)]
struct RecordingState {
    folders: Vec<SourceFolder>,
    files: Vec<LibraryFile>,
    ops: Vec<String>,
    jobs: Vec<(JobTarget, i32)>,
    fail_on: Option<&'static str>,
    fail_enqueue_at: usize,
    enqueue_calls: usize,
    interrupt_after_write: Option<Interrupt>,
    file_reads: usize,
    next_file: i64,
    next_item: i64,
    film_for_part: Option<ItemId>,
}

struct RecordingBatch<'a> {
    store: &'a RecordingStore,
}

impl RecordingStore {
    fn with_files(files: Vec<LibraryFile>) -> RecordingStore {
        let next_file = files.iter().map(|f| f.id.0).max().unwrap_or(0);
        RecordingStore {
            inner: Mutex::new(RecordingState {
                files,
                next_file,
                ..RecordingState::default()
            }),
        }
    }

    fn ops(&self) -> Vec<String> {
        self.inner.lock().unwrap().ops.clone()
    }

    fn fail_on(&self, op: &'static str) {
        self.inner.lock().unwrap().fail_on = Some(op);
    }

    fn interrupt_after_write(&self, interrupt: &Interrupt) {
        self.inner.lock().unwrap().interrupt_after_write = Some(interrupt.clone());
    }

    fn maybe_fail(state: &RecordingState, op: &'static str) -> Result<(), StoreError> {
        if state.fail_on == Some(op) {
            Err(StoreError::Failed(format!("injected error on {op}")))
        } else {
            Ok(())
        }
    }
}

impl LibraryStore for RecordingStore {
    fn source_folders(&self, _source: SourceId) -> Result<Vec<SourceFolder>, StoreError> {
        let state = self.inner.lock().unwrap();
        Self::maybe_fail(&state, "source_folders")?;
        Ok(state.folders.clone())
    }

    fn files(&self, _source: SourceId) -> Result<Vec<LibraryFile>, StoreError> {
        let mut state = self.inner.lock().unwrap();
        state.file_reads += 1;
        Self::maybe_fail(&state, "files")?;
        Ok(state.files.clone())
    }

    fn beside_files(&self, _source: SourceId) -> Result<Vec<BesideFile>, StoreError> {
        let state = self.inner.lock().unwrap();
        Self::maybe_fail(&state, "beside_files")?;
        Ok(Vec::new())
    }

    fn write(
        &self,
        _now: SystemTime,
        change: &mut dyn FnMut(&dyn LibraryWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let op_count_before = self.inner.lock().unwrap().ops.len();
        self.inner.lock().unwrap().ops.push("begin".to_owned());
        let batch = RecordingBatch { store: self };
        match change(&batch) {
            Ok(()) => {
                let mut state = self.inner.lock().unwrap();
                state.ops.push("commit".to_owned());
                if let Some(interrupt) = state.interrupt_after_write.as_ref() {
                    interrupt.trigger();
                }
                Ok(())
            }
            Err(err) => {
                self.inner.lock().unwrap().ops.truncate(op_count_before);
                Err(err)
            }
        }
    }
}

impl LibraryWrite for RecordingBatch<'_> {
    fn save_file(&self, path: &VPath, stat: FileStat) -> Result<FileId, StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "save_file")?;
        state.ops.push(format!("save:{}", path.path()));
        if let Some(existing) = state.files.iter_mut().find(|f| &f.path == path) {
            existing.stat = stat;
            existing.gone = false;
            return Ok(existing.id);
        }
        state.next_file += 1;
        let id = FileId(state.next_file);
        state.files.push(LibraryFile {
            id,
            path: path.clone(),
            stat,
            gone: false,
            fingerprinted: false,
        });
        Ok(id)
    }

    fn file_gone(&self, file: FileId) -> Result<(), StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "file_gone")?;
        state.ops.push(format!("gone:{}", file.0));
        if let Some(existing) = state.files.iter_mut().find(|f| f.id == file) {
            existing.gone = true;
        }
        Ok(())
    }

    fn listed(&self, source: SourceId, _started: SystemTime) -> Result<(), StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "listed")?;
        state.ops.push(format!("listed:{}", source.0));
        Ok(())
    }

    fn add_show(
        &self,
        key: &ItemKey,
        title: &str,
        _year: Option<u16>,
    ) -> Result<ItemId, StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "add_show")?;
        state.ops.push(format!("show:{title}"));
        let _ = key;
        state.next_item += 1;
        Ok(ItemId(state.next_item))
    }

    fn add_item(
        &self,
        kind: ItemKind,
        title: &str,
        _year: Option<u16>,
    ) -> Result<ItemId, StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "add_item")?;
        state.ops.push(format!("item:{kind:?}:{title}"));
        state.next_item += 1;
        Ok(ItemId(state.next_item))
    }

    fn add_part(&self, item: ItemId, file: FileId, part: u8) -> Result<(), StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "add_part")?;
        state.ops.push(format!("part:{}:{}:{part}", item.0, file.0));
        Ok(())
    }

    fn film_for_part(&self, _file: FileId, _part: u8) -> Result<Option<ItemId>, StoreError> {
        let state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "film_for_part")?;
        Ok(state.film_for_part)
    }

    fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError> {
        let mut state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "enqueue_job")?;
        state.enqueue_calls += 1;
        if state.fail_enqueue_at == state.enqueue_calls {
            return Err(StoreError::Failed(
                "injected error on enqueue_job".to_owned(),
            ));
        }
        state.jobs.push((target, priority));
        Ok(())
    }

    fn save_beside(&self, _file: &BesideFile) -> Result<(), StoreError> {
        let state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "save_beside")?;
        Ok(())
    }

    fn forget_beside(&self, _path: &VPath) -> Result<(), StoreError> {
        let state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "forget_beside")?;
        Ok(())
    }

    fn beside_changed(&self, _files: &[FileId]) -> Result<(), StoreError> {
        let state = self.store.inner.lock().unwrap();
        RecordingStore::maybe_fail(&state, "beside_changed")?;
        Ok(())
    }
}

type DirResult = Result<Vec<(Entry, Option<FileStat>)>, SourceError>;

/// A `MediaSource` that returns scripted sequences of listings for a single directory, to test races.
struct ScriptedSource {
    responses: Mutex<BTreeMap<Option<String>, Vec<DirResult>>>,
}

impl ScriptedSource {
    fn new() -> ScriptedSource {
        ScriptedSource {
            responses: Mutex::new(BTreeMap::new()),
        }
    }

    fn push(
        &self,
        dir: Option<&str>,
        response: Result<Vec<(Entry, Option<FileStat>)>, SourceError>,
    ) {
        self.responses
            .lock()
            .unwrap()
            .entry(dir.map(str::to_owned))
            .or_default()
            .push(response);
    }
}

impl MediaSource for ScriptedSource {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        let key = dir.map(|p| p.path().to_owned());
        let mut map = self.responses.lock().unwrap();
        let list = map.get_mut(&key).ok_or(SourceError::NotFound)?;
        if list.len() > 1 {
            list.remove(0)
        } else {
            list.first().cloned().unwrap_or(Err(SourceError::NotFound))
        }
    }

    fn open(
        &self,
        _path: &VPath,
        _interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        Err(SourceError::NotFound)
    }
}

#[test]
fn video_extension_and_ignored_folder_rules() {
    for valid in [
        "film.mkv",
        "FILM.MP4",
        "clip.M2ts",
        "a.b.c.webm",
        "movie.3g2",
        "show.rmvb",
        "old.wtv",
    ] {
        assert!(is_video_file(valid), "{valid}");
    }
    for invalid in [
        ".mkv",
        "._movie.mkv",
        "noext",
        "poster.jpg",
        "subs.srt",
        "movie.mkv.txt",
        "notes.nfo",
    ] {
        assert!(!is_video_file(invalid), "{invalid}");
    }
    for ignored in [
        ".hidden",
        ".Trash-1000",
        "$RECYCLE.BIN",
        "System Volume Information",
        "lost+found",
        "@eaDir",
        "#recycle",
        "@Recycle",
        "RECYCLER",
    ] {
        assert!(is_ignored_folder(ignored), "{ignored}");
    }
    for kept in ["Films", "Extras", "Season 1", "Recycle"] {
        assert!(!is_ignored_folder(kept), "{kept}");
    }
}

#[test]
fn unavailable_and_empty_roots_leave_known_files_untouched() {
    let store = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Film (1994).mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    }]);
    let interrupt = Interrupt::new();

    let failing = MemorySource::new().with_dir_error(None, SourceError::Unavailable);
    assert_eq!(
        scan_source(SRC, &failing, &store, t(10), &interrupt).unwrap(),
        ScanReport::default()
    );

    let empty = MemorySource::new().with_dir(None, vec![]);
    assert_eq!(
        scan_source(SRC, &empty, &store, t(10), &interrupt).unwrap(),
        ScanReport::default()
    );
    assert!(store.ops().is_empty());

    // An empty root with NO known files is available and complete and records `listed`.
    let fresh = RecordingStore::default();
    let report = scan_source(SRC, &empty, &fresh, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            ..ScanReport::default()
        }
    );
    assert_eq!(fresh.ops(), vec!["begin", "listed:1", "commit"]);
}

#[test]
fn classifies_films_episodes_other_and_ignores_extras_and_system_dirs() {
    let db = TestDb::new();
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                folder_entry(".hidden"),
                folder_entry("$RECYCLE.BIN"),
                folder_entry("Extras"),
                folder_entry("Show"),
                file_entry("Glass.Harbour.1994.1080p.mkv", 100, 1),
                file_entry("Tagged.Only.720p.mp4", 110, 1),
                file_entry("holiday_clip.mp4", 120, 1),
                file_entry("Glass.Harbour.1994-sample.mkv", 130, 1),
                file_entry("poster.jpg", 140, 1),
                file_entry("._Glass.Harbour.1994.mkv", 150, 1),
                entry("bad/name.mkv", EntryKind::File),
                entry("..", EntryKind::Folder),
                file_entry("Glass.Harbour.1994.1080p.mkv", 999, 2),
            ],
        )
        // A show named "Extras" must still be scanned.
        .with_dir(Some("Extras"), vec![folder_entry("Season 1")])
        .with_dir(
            Some("Extras/Season 1"),
            vec![file_entry("S01E01.mkv", 200, 1)],
        )
        .with_dir(
            Some("Show"),
            vec![
                file_entry("Beacon.S01E01E02.mkv", 300, 1),
                file_entry("Beacon.S01E03-E25.mkv", 310, 1),
            ],
        );

    let report = scan_source(db.source, &source, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            added: 6,
            ..ScanReport::default()
        }
    );
    let counts = db.databases.library_counts().unwrap();
    assert_eq!(counts.films, 2);
    // 1 (Extras S01E01) + 2 (E01E02) + 16 (clamped E03..=E18)
    assert_eq!(counts.episodes, 19);
    assert_eq!(counts.other, 1);
    assert!(counts.listed.is_some());
    // Duplicate entry kept the first stat (size 100, not 999).
    let files = db.databases.files(db.source).unwrap();
    let dup = files
        .iter()
        .find(|f| f.path.path() == "Glass.Harbour.1994.1080p.mkv")
        .unwrap();
    assert_eq!(dup.stat.size, 100);
}

#[test]
fn episode_without_plain_show_key_falls_back_to_other() {
    let parsed = name::ParsedName {
        title: "   ".to_owned(),
        episodes: Some(name::Episodes {
            season: Some(1),
            first: 1,
            last: 1,
        }),
        ..name::ParsedName::default()
    };
    let classified = classify_parsed("folder/S01E01.mkv", parsed);
    assert!(matches!(
        classified,
        Some(NewItem::Other { title }) if title == "S01E01.mkv"
    ));
}

#[test]
fn unchanged_files_are_not_rewritten_and_gone_precedes_save_and_new() {
    let store = RecordingStore::with_files(vec![
        LibraryFile {
            id: FileId(1),
            path: vpath("Keep (1990).mkv"),
            stat: stat(10, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(2),
            path: vpath("Missing (1991).mkv"),
            stat: stat(20, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(3),
            path: vpath("AlreadyGone (1992).mkv"),
            stat: stat(30, 1),
            gone: true,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(4),
            path: vpath("Returned (1993).mkv"),
            stat: stat(40, 1),
            gone: true,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(5),
            path: vpath("Changed (1994).mkv"),
            stat: stat(50, 1),
            gone: false,
            fingerprinted: false,
        },
    ]);
    let source = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("Keep (1990).mkv", 10, 1),
            file_entry("Returned (1993).mkv", 40, 1),
            file_entry("Changed (1994).mkv", 55, 2),
            file_entry("Added (1995).mkv", 60, 3),
        ],
    );

    let report = scan_source(SRC, &source, &store, t(20), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            added: 1,
            changed: 1,
            returned: 1,
            gone: 1,
            ..ScanReport::default()
        }
    );
    let ops = store.ops();
    let gone_pos = ops.iter().position(|op| op == "gone:2").unwrap();
    let save_ret = ops
        .iter()
        .position(|op| op == "save:Returned (1993).mkv")
        .unwrap();
    let save_chg = ops
        .iter()
        .position(|op| op == "save:Changed (1994).mkv")
        .unwrap();
    let save_new = ops
        .iter()
        .position(|op| op == "save:Added (1995).mkv")
        .unwrap();
    let listed_pos = ops.iter().position(|op| op == "listed:1").unwrap();
    assert!(gone_pos < save_ret && gone_pos < save_chg);
    assert!(save_ret < save_new && save_chg < save_new);
    assert!(save_new < listed_pos);
    assert!(!ops.iter().any(|op| op.contains("Keep (1990)")));
    assert!(!ops.iter().any(|op| op == "gone:3"));
}

#[test]
fn links_other_and_missing_stat_are_unavailable_not_deleted() {
    let store = RecordingStore::with_files(vec![
        LibraryFile {
            id: FileId(1),
            path: vpath("LinkFile (1990).mkv"),
            stat: stat(10, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(2),
            path: vpath("OfflineDir/Film (1991).mkv"),
            stat: stat(20, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(3),
            path: vpath("NoStat (1992).mkv"),
            stat: stat(30, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(4),
            path: vpath("BecameFolder (1993).mkv"),
            stat: stat(40, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(5),
            path: vpath("DirBecameFile/Film (1994).mkv"),
            stat: stat(50, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(6),
            path: vpath("GoneLink (1995).mkv"),
            stat: stat(60, 1),
            gone: true,
            fingerprinted: false,
        },
    ]);
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                entry("LinkFile (1990).mkv", EntryKind::Link),
                entry("OfflineDir", EntryKind::LinkedFolder),
                entry("NoStat (1992).mkv", EntryKind::File),
                entry("NewNoStat (1996).mkv", EntryKind::File),
                entry("NewNoStat2 (1997).mkv", EntryKind::File),
                folder_entry("BecameFolder (1993).mkv"),
                file_entry("DirBecameFile", 1, 1),
                entry("GoneLink (1995).mkv", EntryKind::Other),
                entry("UnrelatedOther", EntryKind::Other),
            ],
        )
        .with_dir(Some("BecameFolder (1993).mkv"), vec![]);

    let report = scan_source(SRC, &source, &store, t(30), &Interrupt::new()).unwrap();
    // Known unavailable: 1, 2, 3 (NOT 6 because it was already gone). Unknown File(None): NewNoStat, NewNoStat2.
    // Total unavailable = 5 (NoStat counted once, not twice).
    // Missing: 4 (became folder) and 5 (parent became file).
    assert!(report.available);
    assert!(!report.complete);
    assert_eq!(report.unavailable, 5);
    assert_eq!(report.gone, 2);
    assert!(!store.ops().iter().any(|op| op.starts_with("listed:")));

    // Unrelated Other/Link/LinkedFolder with NO known files does NOT prevent `complete`.
    let clean_store = RecordingStore::default();
    let clean_source = MemorySource::new().with_dir(
        None,
        vec![
            entry("UnrelatedLink", EntryKind::Link),
            entry("UnrelatedLinkedFolder", EntryKind::LinkedFolder),
            entry("UnrelatedOther", EntryKind::Other),
        ],
    );
    let clean_report =
        scan_source(SRC, &clean_source, &clean_store, t(30), &Interrupt::new()).unwrap();
    assert!(clean_report.complete);
    assert_eq!(clean_report.unavailable, 0);
    assert!(clean_store.ops().iter().any(|op| op == "listed:1"));
}

#[test]
fn subfolder_error_leaves_its_known_files_untouched() {
    let store = RecordingStore::with_files(vec![
        LibraryFile {
            id: FileId(1),
            path: vpath("Broken/Film (1990).mkv"),
            stat: stat(10, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(2),
            path: vpath("Ok/Film (1991).mkv"),
            stat: stat(20, 1),
            gone: false,
            fingerprinted: false,
        },
    ]);
    let source = MemorySource::new()
        .with_dir(None, vec![folder_entry("Broken"), folder_entry("Ok")])
        .with_dir_error(Some("Broken"), SourceError::PermissionDenied)
        .with_dir(Some("Ok"), vec![]);

    let report = scan_source(SRC, &source, &store, t(40), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            gone: 1,
            folder_errors: 1,
            ..ScanReport::default()
        }
    );
    assert!(store.ops().iter().any(|op| op == "gone:2"));
    assert!(!store.ops().iter().any(|op| op == "gone:1"));
    assert!(!store.ops().iter().any(|op| op.starts_with("listed:")));
}

#[test]
fn excluded_folders_are_skipped_by_whole_component() {
    let db = TestDb::new();
    let excluded = db.path("Noir");
    db.databases
        .user()
        .set_folder_included(&excluded, false)
        .unwrap();
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                folder_entry("Noir"),
                folder_entry("Noir 2"),
                file_entry("Noir.1999.mkv", 10, 1),
            ],
        )
        .with_dir(Some("Noir"), vec![file_entry("Hidden (1990).mkv", 20, 1)])
        .with_dir(Some("Noir 2"), vec![file_entry("Kept (1991).mkv", 30, 1)]);

    let report = scan_source(db.source, &source, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 2);
    let paths: Vec<String> = db
        .databases
        .files(db.source)
        .unwrap()
        .into_iter()
        .map(|f| f.path.path().to_owned())
        .collect();
    assert_eq!(paths, vec!["Noir 2/Kept (1991).mkv", "Noir.1999.mkv"]);

    // Scanning an excluded or ignored folder directly returns available+complete with no writes,
    // even when the source would return an error for that folder.
    let failing = MemorySource::new()
        .with_dir_error(Some("Noir"), SourceError::PermissionDenied)
        .with_dir_error(Some("Noir 2/.hidden"), SourceError::PermissionDenied);
    let report = scan_folder(&excluded, &failing, &db.databases, t(11), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            ..ScanReport::default()
        }
    );
    let ignored = db.path("Noir 2/.hidden");
    let report = scan_folder(&ignored, &failing, &db.databases, t(11), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            ..ScanReport::default()
        }
    );
}

#[test]
fn depth_limit_stops_walking_and_marks_scan_incomplete() {
    let mut source = MemorySource::new();
    let mut prefix = String::new();
    for depth in 0..=MAX_DEPTH {
        let dir_name = format!("d{depth}");
        let parent = if prefix.is_empty() {
            None
        } else {
            Some(prefix.as_str())
        };
        source = source.with_dir(parent, vec![folder_entry(&dir_name)]);
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(&dir_name);
    }
    source = source.with_dir(Some(&prefix), vec![file_entry("Deep (2000).mkv", 10, 1)]);

    let store = RecordingStore::default();
    let report = scan_source(SRC, &source, &store, t(10), &Interrupt::new()).unwrap();
    assert!(report.available);
    assert!(!report.complete);
    assert_eq!(report.added, 0);
}

#[test]
fn multi_part_films_group_across_part_folders_and_replace_gone_parts() {
    let db = TestDb::new();
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                folder_entry("Harbour"),
                folder_entry("Harbour 2"),
                file_entry("Solo (1994).mkv", 5, 1),
            ],
        )
        .with_dir(
            Some("Harbour"),
            vec![folder_entry("CD1"), folder_entry("CD2")],
        )
        .with_dir(
            Some("Harbour/CD1"),
            vec![file_entry("Harbour (1994) CD1.mkv", 10, 1)],
        )
        .with_dir(
            Some("Harbour/CD2"),
            vec![file_entry("Harbour (1994) CD2.mkv", 20, 1)],
        )
        .with_dir(
            Some("Harbour 2"),
            vec![file_entry("Harbour (1994) CD2.mkv", 30, 1)],
        );

    let report = scan_source(db.source, &source, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 4);
    let titles = db
        .databases
        .titles(&TitleQuery {
            kind: Some(TitleKind::Film),
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })
        .unwrap();
    // Harbour (CD1+CD2 in Harbour/), Harbour (different folder Harbour 2/), and Solo.
    assert_eq!(titles.len(), 3);
    let harbour_item = titles
        .iter()
        .copied()
        .find(|id| db.databases.item_files(*id).unwrap().len() == 2)
        .unwrap();

    // Replace CD2.mkv with CD2.mp4 via scan_folder on Harbour/CD2.
    let updated = source.with_dir(
        Some("Harbour/CD2"),
        vec![file_entry("Harbour (1994) CD2.mp4", 25, 2)],
    );
    let report = scan_folder(
        &db.path("Harbour/CD2"),
        &updated,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 1);
    assert_eq!(report.added, 1);
    let item_files = db.databases.item_files(harbour_item).unwrap();
    assert_eq!(item_files.len(), 2);
    assert!(
        item_files
            .iter()
            .any(|f| f.part == 2 && f.path.path() == "Harbour/CD2/Harbour (1994) CD2.mp4")
    );
}

#[test]
fn root_level_multi_part_films_group_together() {
    let db = TestDb::new();
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                folder_entry("A"),
                folder_entry("B"),
                file_entry("Dusk (2001) CD1.mkv", 10, 1),
                file_entry("Dusk (2001) CD2.mkv", 20, 1),
            ],
        )
        .with_dir(Some("A"), vec![file_entry("Dawn (2002) CD1.mkv", 30, 1)])
        .with_dir(Some("B"), vec![file_entry("Dawn (2002) CD2.mkv", 40, 1)]);
    let report = scan_source(db.source, &source, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 4);
    let titles = db
        .databases
        .titles(&TitleQuery {
            kind: Some(TitleKind::Film),
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })
        .unwrap();
    // Dusk CD1+CD2 merge at root; Dawn CD1 in A/ and Dawn CD2 in B/ stay separate.
    assert_eq!(titles.len(), 3);
    assert_eq!(db.databases.item_files(titles[2]).unwrap().len(), 2);
}

/// A drive that is unmounted after `after` listings: from then on its mount point is what `root` says, and nothing is
/// in it.
struct Unmounting {
    mounted: MemorySource,
    after: usize,
    root: fn() -> DirResult,
    listed: AtomicUsize,
}

impl MediaSource for Unmounting {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        if self.listed.fetch_add(1, Ordering::Relaxed) < self.after {
            self.mounted.list_with_stat(dir)
        } else if dir.is_none() {
            (self.root)()
        } else {
            Err(SourceError::NotFound)
        }
    }

    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        self.mounted.open(path, interrupt)
    }
}

/// A folder scan marks nothing, wherever in its listings the drive goes.
#[test]
fn an_unmount_during_a_folder_scan_marks_nothing() {
    let known = |id, path: &str| LibraryFile {
        id: FileId(id),
        path: vpath(path),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    };
    let files = vec![
        known(1, "A/B/Film (1994).mkv"),
        known(2, "A/B/C/Other (1995).mkv"),
    ];
    // What a folder scan of "A/B/C" and of "A/B" lists, in this order: the root, the ancestors, the folder and what
    // is in it.
    let mounted = || {
        MemorySource::new()
            .with_dir(None, vec![folder_entry("A")])
            .with_dir(Some("A"), vec![folder_entry("B")])
            .with_dir(
                Some("A/B"),
                vec![folder_entry("C"), file_entry("Film (1994).mkv", 10, 1)],
            )
            .with_dir(Some("A/B/C"), vec![file_entry("Other (1995).mkv", 10, 1)])
    };
    let gone_roots: [fn() -> DirResult; 2] = [|| Ok(Vec::new()), || Err(SourceError::Unavailable)];
    let incomplete = ScanReport {
        available: true,
        ..ScanReport::default()
    };
    let one_error = ScanReport {
        folder_errors: 1,
        ..incomplete
    };
    let whole = ScanReport {
        complete: true,
        ..incomplete
    };
    let cases = [
        (
            "A/B",
            [
                &ScanReport::default(),
                &incomplete,
                &incomplete,
                &one_error,
                &whole,
            ],
        ),
        (
            "A/B/C",
            [
                &ScanReport::default(),
                &incomplete,
                &incomplete,
                &incomplete,
                &whole,
            ],
        ),
    ];
    for (folder, expected) in cases {
        for root in gone_roots {
            for (after, expected) in expected.into_iter().enumerate() {
                let store = RecordingStore::with_files(files.clone());
                let media = Unmounting {
                    mounted: mounted(),
                    after,
                    root,
                    listed: AtomicUsize::new(0),
                };
                let report =
                    scan_folder(&vpath(folder), &media, &store, t(10), &Interrupt::new()).unwrap();
                assert_eq!(&report, expected, "{folder}, gone after {after} listings");
                assert!(
                    store.ops().is_empty(),
                    "{folder}, gone after {after} listings"
                );
            }
        }
    }
}

#[test]
fn scan_folder_handles_missing_offline_error_and_race_cases() {
    let base_file = LibraryFile {
        id: FileId(1),
        path: vpath("A/B/Film (1994).mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    };
    let target = vpath("A/B");
    let interrupt = Interrupt::new();
    let avail = ScanReport {
        available: true,
        ..ScanReport::default()
    };

    // 1. Folder listing fails with non-NotFound error -> touches nothing, root was reachable.
    let store = RecordingStore::with_files(vec![base_file.clone()]);
    let perm = MemorySource::new()
        .with_dir(None, vec![folder_entry("A")])
        .with_dir(Some("A"), vec![folder_entry("B")])
        .with_dir_error(Some("A/B"), SourceError::PermissionDenied);
    let report = scan_folder(&target, &perm, &store, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            folder_errors: 1,
            ..avail
        }
    );
    assert!(store.ops().is_empty());

    // 2. Folder NotFound + root fails -> unavailable.
    let root_fail = MemorySource::new().with_dir_error(None, SourceError::Unavailable);
    assert_eq!(
        scan_folder(&target, &root_fail, &store, t(10), &interrupt).unwrap(),
        ScanReport::default()
    );

    // 3. Folder NotFound + empty root with known files -> unavailable.
    let empty_root = MemorySource::new().with_dir(None, vec![]);
    assert_eq!(
        scan_folder(&target, &empty_root, &store, t(10), &interrupt).unwrap(),
        ScanReport::default()
    );

    // 4. Folder NotFound + ancestor is a link -> unavailable, not gone.
    let linked = MemorySource::new().with_dir(None, vec![entry("A", EntryKind::LinkedFolder)]);
    let report = scan_folder(&target, &linked, &store, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            unavailable: 1,
            ..avail
        }
    );

    // 5. Folder NotFound + ancestor listing returns PermissionDenied -> folder_errors = 1.
    let anc_err = MemorySource::new()
        .with_dir(None, vec![folder_entry("A")])
        .with_dir_error(Some("A"), SourceError::PermissionDenied);
    let report = scan_folder(&target, &anc_err, &store, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            folder_errors: 1,
            ..avail
        }
    );

    // 6. Folder NotFound + ancestor replaced by file -> deleted.
    let anc_file = MemorySource::new().with_dir(None, vec![file_entry("A", 1, 1)]);
    let report = scan_folder(&target, &anc_file, &store, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            complete: true,
            gone: 1,
            ..avail
        }
    );

    // 7. Folder NotFound + ancestor returns NotFound -> the drive may have gone, so it is left for the next scan.
    let store7 = RecordingStore::with_files(vec![base_file.clone()]);
    let anc_missing = MemorySource::new().with_dir(None, vec![folder_entry("A")]);
    let report = scan_folder(&target, &anc_missing, &store7, t(10), &interrupt).unwrap();
    assert_eq!(report, avail);
    assert!(store7.ops().is_empty());

    // 8. Folder NotFound + component absent from parent -> deleted.
    let store8 = RecordingStore::with_files(vec![base_file.clone()]);
    let absent = MemorySource::new()
        .with_dir(None, vec![folder_entry("A")])
        .with_dir(Some("A"), vec![]);
    let report = scan_folder(&target, &absent, &store8, t(10), &interrupt).unwrap();
    assert_eq!(report.gone, 1);
    assert!(report.complete);

    // 9. Race: folder looks like a Folder in its parent, then returns NotFound when listed.
    let store9 = RecordingStore::with_files(vec![base_file]);
    let scripted = ScriptedSource::new();
    scripted.push(None, Ok(vec![folder_entry("A")]));
    scripted.push(Some("A"), Ok(vec![folder_entry("B")]));
    scripted.push(Some("A/B"), Err(SourceError::NotFound));
    let report = scan_folder(&target, &scripted, &store9, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            ..ScanReport::default()
        }
    );
    assert!(store9.ops().is_empty());
}

struct InterruptOnSub<'a>(&'a Interrupt);

impl MediaSource for InterruptOnSub<'_> {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        if dir.is_some() {
            self.0.trigger();
        }
        Ok(vec![
            folder_entry("Sub"),
            file_entry("Root (2000).mkv", 10, 1),
        ])
    }

    fn open(
        &self,
        _path: &VPath,
        _interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        Err(SourceError::NotFound)
    }
}

#[test]
fn interrupt_stops_walking_and_batch_writes() {
    let interrupt = Interrupt::new();
    let store = RecordingStore::default();
    let source = MemorySource::new();
    interrupt.trigger();
    assert_eq!(
        scan_source(SRC, &source, &store, t(10), &interrupt).unwrap(),
        ScanReport::default()
    );
    assert_eq!(
        scan_folder(&vpath("Sub"), &source, &store, t(10), &interrupt).unwrap(),
        ScanReport::default()
    );

    let intr = Interrupt::new();
    let walk_store = RecordingStore::default();
    let report = scan_source(SRC, &InterruptOnSub(&intr), &walk_store, t(10), &intr).unwrap();
    assert!(!report.complete);
    assert_eq!(report.added, 0);

    let intr2 = Interrupt::new();
    let intr_store = RecordingStore::with_files(vec![
        LibraryFile {
            id: FileId(1),
            path: vpath("Gone (1990).mkv"),
            stat: stat(10, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(2),
            path: vpath("Changed (1991).mkv"),
            stat: stat(20, 1),
            gone: false,
            fingerprinted: false,
        },
    ]);
    intr_store.interrupt_after_write(&intr2);
    let src2 = MemorySource::new().with_dir(None, vec![file_entry("Changed (1991).mkv", 25, 2)]);
    let report = scan_source(SRC, &src2, &intr_store, t(10), &intr2).unwrap();
    assert!(!report.complete);
    assert_eq!(report.gone, 1);
    assert_eq!(report.changed, 0);

    let intr3 = Interrupt::new();
    let intr_store3 = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Changed (1991).mkv"),
        stat: stat(20, 1),
        gone: false,
        fingerprinted: false,
    }]);
    intr_store3.interrupt_after_write(&intr3);
    let src3 = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("Changed (1991).mkv", 25, 2),
            file_entry("New (1992).mkv", 30, 2),
        ],
    );
    let report = scan_source(SRC, &src3, &intr_store3, t(10), &intr3).unwrap();
    assert!(!report.complete);
    assert_eq!(report.changed, 1);
    assert_eq!(report.added, 0);
}

#[test]
fn interrupt_before_gone_and_save_chunks_stops_early() {
    let known: Vec<LibraryFile> = (1..=65)
        .map(|i| LibraryFile {
            id: FileId(i),
            path: vpath(&format!("Film {i} (2000).mkv")),
            stat: stat(10, 1),
            gone: false,
            fingerprinted: false,
        })
        .collect();
    let intr = Interrupt::new();
    let store = RecordingStore::with_files(known.clone());
    store.interrupt_after_write(&intr);
    let empty_but_present =
        MemorySource::new().with_dir(None, vec![file_entry("readme.txt", 1, 1)]);
    let report = scan_source(SRC, &empty_but_present, &store, t(10), &intr).unwrap();
    assert!(!report.complete);
    assert_eq!(report.gone, BATCH_SIZE);

    let intr2 = Interrupt::new();
    let store2 = RecordingStore::with_files(known);
    store2.interrupt_after_write(&intr2);
    let entries: Vec<_> = (1..=65)
        .map(|i| file_entry(&format!("Film {i} (2000).mkv"), 99, 2))
        .collect();
    let changed_src = MemorySource::new().with_dir(None, entries);
    let report = scan_source(SRC, &changed_src, &store2, t(10), &intr2).unwrap();
    assert!(!report.complete);
    assert_eq!(report.changed, BATCH_SIZE);

    let intr3 = Interrupt::new();
    let store3 = RecordingStore::default();
    store3.interrupt_after_write(&intr3);
    let report = scan_source(SRC, &changed_src, &store3, t(10), &intr3).unwrap();
    assert!(!report.complete);
    assert_eq!(report.added, BATCH_SIZE);
}

#[test]
fn store_errors_propagate() {
    let source = MemorySource::new().with_dir(None, vec![file_entry("Film (1994).mkv", 10, 1)]);
    for op in ["source_folders", "files", "save_file", "listed"] {
        let store = RecordingStore::default();
        store.fail_on(op);
        assert!(
            scan_source(SRC, &source, &store, t(10), &Interrupt::new()).is_err(),
            "{op}"
        );
    }
    let with_existing = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Old (1990).mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    }]);
    with_existing.fail_on("file_gone");
    assert!(scan_source(SRC, &source, &with_existing, t(10), &Interrupt::new()).is_err());

    for op in ["add_item", "add_part", "film_for_part"] {
        let store = RecordingStore::default();
        store.fail_on(op);
        let src = MemorySource::new().with_dir(
            None,
            vec![
                file_entry("Film (1994) CD1.mkv", 10, 1),
                file_entry("Film (1994) CD2.mkv", 20, 1),
            ],
        );
        assert!(
            scan_source(SRC, &src, &store, t(10), &Interrupt::new()).is_err(),
            "{op}"
        );
    }

    let ep_src = MemorySource::new().with_dir(None, vec![file_entry("Show.S01E01.mkv", 10, 1)]);
    for op in ["add_show", "add_item", "add_part"] {
        let store = RecordingStore::default();
        store.fail_on(op);
        assert!(
            scan_source(SRC, &ep_src, &store, t(10), &Interrupt::new()).is_err(),
            "{op}"
        );
    }
}

#[test]
fn enqueue_job_errors_propagate() {
    let source = MemorySource::new().with_dir(None, vec![file_entry("Film (1994).mkv", 0, 1)]);
    let ep_src = MemorySource::new().with_dir(None, vec![file_entry("Show.S01E01.mkv", 0, 1)]);
    for at in 1..=3 {
        let store = RecordingStore::default();
        store.inner.lock().unwrap().fail_enqueue_at = at;
        assert!(
            scan_source(SRC, &ep_src, &store, t(10), &Interrupt::new()).is_err(),
            "zero-byte ep enqueue {at}"
        );
    }
    let film_store = RecordingStore::default();
    film_store.inner.lock().unwrap().fail_enqueue_at = 2;
    assert!(scan_source(SRC, &source, &film_store, t(10), &Interrupt::new()).is_err());

    let nonempty_ep =
        MemorySource::new().with_dir(None, vec![file_entry("Show.S01E01.mkv", 10, 1)]);
    for at in 1..=2 {
        let store = RecordingStore::default();
        store.inner.lock().unwrap().fail_enqueue_at = at;
        assert!(
            scan_source(SRC, &nonempty_ep, &store, t(10), &Interrupt::new()).is_err(),
            "nonempty ep enqueue {at}"
        );
    }

    let changed_src = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("Changed.mkv", 20, 2),
            file_entry("Returned.mkv", 10, 1),
        ],
    );
    for at in 1..=3 {
        let store = RecordingStore::with_files(vec![
            LibraryFile {
                id: FileId(1),
                path: vpath("Changed.mkv"),
                stat: stat(10, 1),
                gone: false,
                fingerprinted: false,
            },
            LibraryFile {
                id: FileId(2),
                path: vpath("Returned.mkv"),
                stat: stat(10, 1),
                gone: true,
                fingerprinted: false,
            },
        ]);
        store.inner.lock().unwrap().fail_enqueue_at = at;
        assert!(
            scan_source(SRC, &changed_src, &store, t(10), &Interrupt::new()).is_err(),
            "save enqueue {at}"
        );
    }
}

#[test]
fn store_errors_propagate_part_two() {
    let source = MemorySource::new().with_dir(None, vec![file_entry("Film (1994).mkv", 10, 1)]);
    let other_src = MemorySource::new().with_dir(None, vec![file_entry("home_video.mp4", 10, 1)]);
    for op in ["add_item", "add_part"] {
        let store = RecordingStore::default();
        store.fail_on(op);
        assert!(
            scan_source(SRC, &other_src, &store, t(10), &Interrupt::new()).is_err(),
            "{op}"
        );
    }

    // Error propagation for changed-file save in `apply_diff` and for `scan_folder` paths.
    let changed_store = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Film (1994).mkv"),
        stat: stat(5, 1),
        gone: false,
        fingerprinted: false,
    }]);
    changed_store.fail_on("save_file");
    assert!(scan_source(SRC, &source, &changed_store, t(10), &Interrupt::new()).is_err());

    let folder_src = MemorySource::new()
        .with_dir(None, vec![folder_entry("Sub")])
        .with_dir(Some("Sub"), vec![file_entry("Film (1994).mkv", 10, 1)]);
    for op in ["source_folders", "files", "save_file"] {
        let store = RecordingStore::default();
        store.fail_on(op);
        assert!(
            scan_folder(&vpath("Sub"), &folder_src, &store, t(10), &Interrupt::new()).is_err(),
            "scan_folder {op}"
        );
    }
    let missing_folder_store = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Sub/Film (1994).mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    }]);
    missing_folder_store.fail_on("file_gone");
    let root_only = MemorySource::new().with_dir(None, vec![file_entry("readme.txt", 1, 1)]);
    assert!(
        scan_folder(
            &vpath("Sub"),
            &root_only,
            &missing_folder_store,
            t(10),
            &Interrupt::new()
        )
        .is_err()
    );
}

#[test]
fn multi_part_seed_skips_known_files_in_other_folders() {
    let db = TestDb::new();
    let initial = MemorySource::new()
        .with_dir(None, vec![folder_entry("Other"), folder_entry("Harbour")])
        .with_dir(Some("Other"), vec![file_entry("Solo (1990).mkv", 10, 1)])
        .with_dir(
            Some("Harbour"),
            vec![file_entry("Standalone (1991).mkv", 12, 1)],
        );
    scan_source(db.source, &initial, &db.databases, t(10), &Interrupt::new()).unwrap();

    let updated = initial.with_dir(
        Some("Harbour"),
        vec![
            file_entry("Standalone (1991).mkv", 12, 1),
            file_entry("Harbour (1994) CD1.mkv", 20, 2),
        ],
    );
    let report = scan_source(db.source, &updated, &db.databases, t(20), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 1);
}

#[test]
fn end_to_end_scan_with_local_source_and_databases() {
    let media_dir = tempfile::tempdir().unwrap();
    let film_dir = media_dir.path().join("Films");
    let show_dir = media_dir.path().join("Shows").join("Signal");
    fs::create_dir_all(&film_dir).unwrap();
    fs::create_dir_all(&show_dir).unwrap();
    fs::write(film_dir.join("Harbour (1994).mkv"), b"film").unwrap();
    fs::write(show_dir.join("S01E01 - Pilot.mkv"), b"ep1").unwrap();
    fs::write(media_dir.path().join("random_clip.mp4"), b"other").unwrap();
    fs::write(film_dir.join("poster.jpg"), b"img").unwrap();

    let db = TestDb::new();
    let local = LocalSource::new(media_dir.path());
    let report = scan_source(db.source, &local, &db.databases, t(100), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            added: 3,
            ..ScanReport::default()
        }
    );
    let counts = db.databases.library_counts().unwrap();
    assert_eq!(counts.films, 1);
    assert_eq!(counts.episodes, 1);
    assert_eq!(counts.other, 1);

    // Rescanning with no changes does nothing.
    let second: ScanReport =
        scan_source(db.source, &local, &db.databases, t(200), &Interrupt::new()).unwrap();
    assert_eq!(
        second,
        ScanReport {
            available: true,
            complete: true,
            ..ScanReport::default()
        }
    );
    let report = scan_folder(
        &db.path("Shows"),
        &local,
        &db.databases,
        t(300),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(report.available);
    assert!(report.complete);

    // Modify a file on disk -> changed = 1 (exercises `Databases` save closure).
    fs::write(media_dir.path().join("random_clip.mp4"), b"other-updated").unwrap();
    let report = scan_source(db.source, &local, &db.databases, t(400), &Interrupt::new()).unwrap();
    assert_eq!(report.changed, 1);

    // Folder missing behind a linked/other entry -> unavailable = 1 (checked while S01E01 is still live).
    let linked = MemorySource::new().with_dir(None, vec![entry("Shows", EntryKind::LinkedFolder)]);
    let report = scan_folder(
        &db.path("Shows/Signal"),
        &linked,
        &db.databases,
        t(450),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(!report.complete);
    assert_eq!(report.unavailable, 1);

    // Remove a nested folder and scan it -> gone = 1 (exercises `check_folder_chain` deletion on Databases).
    fs::remove_dir_all(&show_dir).unwrap();
    let report = scan_folder(
        &db.path("Shows/Signal"),
        &local,
        &db.databases,
        t(500),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 1);
    assert!(report.complete);

    // Recreate the folder and file -> returned = 1.
    fs::create_dir_all(&show_dir).unwrap();
    fs::write(show_dir.join("S01E01 - Pilot.mkv"), b"ep1").unwrap();
    let report = scan_folder(
        &db.path("Shows"),
        &local,
        &db.databases,
        t(600),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.returned, 1);
    assert!(report.complete);
}

#[test]
fn duplicate_part_one_copies_stay_separate_film_items() {
    let db = TestDb::new();
    let source = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("Harbour (1994) 1080p CD1.mkv", 10, 1),
            file_entry("Harbour (1994) 2160p CD1.mkv", 20, 1),
        ],
    );
    let report = scan_source(db.source, &source, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 2);
    let titles = db
        .databases
        .titles(&TitleQuery {
            kind: Some(TitleKind::Film),
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })
        .unwrap();
    assert_eq!(titles.len(), 2);
}

#[test]
fn deeply_nested_missing_and_unlisted_files_are_handled() {
    let deep = LibraryFile {
        id: FileId(1),
        path: vpath("A/B/C/Film (1994).mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    };
    let store = RecordingStore::with_files(vec![deep.clone()]);
    let missing_c = MemorySource::new()
        .with_dir(None, vec![folder_entry("A")])
        .with_dir(Some("A"), vec![folder_entry("B")])
        .with_dir(Some("A/B"), vec![]);
    let report = scan_source(SRC, &missing_c, &store, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.gone, 1);
    assert!(report.complete);

    let store_folder = RecordingStore::with_files(vec![deep.clone()]);
    let report = scan_folder(
        &vpath("A"),
        &missing_c,
        &store_folder,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 1);
    assert!(report.complete);

    // Subfolder A/B fails to list, so A/B/C/Film is Unlisted (left alone).
    let unlisted_store = RecordingStore::with_files(vec![deep]);
    let broken_ab = MemorySource::new()
        .with_dir(None, vec![folder_entry("A")])
        .with_dir(Some("A"), vec![folder_entry("B")])
        .with_dir_error(Some("A/B"), SourceError::PermissionDenied);
    let report = scan_folder(
        &vpath("A"),
        &broken_ab,
        &unlisted_store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 0);
    assert_eq!(report.folder_errors, 1);
    assert!(!report.complete);
}

#[test]
fn scan_folder_distinguishes_file_replaced_by_folder_and_existing_file() {
    let known = LibraryFile {
        id: FileId(1),
        path: vpath("foo.mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    };

    // Known file `foo.mkv` replaced by a folder `foo.mkv/` -> marked gone.
    let store_dir = RecordingStore::with_files(vec![known.clone()]);
    let now_dir = MemorySource::new()
        .with_dir(None, vec![folder_entry("foo.mkv")])
        .with_dir(Some("foo.mkv"), vec![]);
    let report = scan_folder(
        &vpath("foo.mkv"),
        &now_dir,
        &store_dir,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 1);
    assert!(report.complete);

    // `foo.mkv` is still a regular file on disk -> NOT marked gone.
    let store_file = RecordingStore::with_files(vec![known]);
    let still_file = MemorySource::new().with_dir(None, vec![file_entry("foo.mkv", 10, 1)]);
    let report = scan_folder(
        &vpath("foo.mkv"),
        &still_file,
        &store_file,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 0);
    assert!(store_file.ops().is_empty());

    // A nested known file under a regular file `foo.mkv` IS still marked gone.
    let nested = LibraryFile {
        id: FileId(2),
        path: vpath("foo.mkv/child.mkv"),
        stat: stat(20, 1),
        gone: false,
        fingerprinted: false,
    };
    let store_nested = RecordingStore::with_files(vec![nested]);
    let report = scan_folder(
        &vpath("foo.mkv"),
        &still_file,
        &store_nested,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(report.gone, 1);
    assert!(report.complete);
}

#[test]
fn scan_folder_never_descends_into_live_linked_folders_or_their_children() {
    // 1. Live symlink loop: `scan_folder("loop_link")` must not list or duplicate `Film (2000).mkv`.
    let store = RecordingStore::default();
    let loop_src = MemorySource::new()
        .with_dir(
            None,
            vec![
                entry("loop_link", EntryKind::LinkedFolder),
                file_entry("Film (2000).mkv", 10, 1),
            ],
        )
        .with_dir(
            Some("loop_link"),
            vec![file_entry("Film (2000).mkv", 10, 1)],
        );
    let report = scan_folder(
        &vpath("loop_link"),
        &loop_src,
        &store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(report.available);
    assert!(!report.complete);
    assert_eq!(report.added, 0);
    assert!(store.ops().is_empty());

    // 2. Empty live `LinkedFolder` with known live file inside -> unavailable, NOT gone.
    let mount_store = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("nas_mount/Show (2001).mkv"),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    }]);
    let mount_src = MemorySource::new()
        .with_dir(None, vec![entry("nas_mount", EntryKind::LinkedFolder)])
        .with_dir(Some("nas_mount"), vec![]);
    let report = scan_folder(
        &vpath("nas_mount"),
        &mount_src,
        &mount_store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            unavailable: 1,
            ..ScanReport::default()
        }
    );
    assert!(mount_store.ops().is_empty());

    // 3. Normal subfolder inside a `LinkedFolder` ancestor -> never descended.
    let child_store = RecordingStore::default();
    let child_src = MemorySource::new()
        .with_dir(None, vec![entry("linked_parent", EntryKind::LinkedFolder)])
        .with_dir(Some("linked_parent"), vec![folder_entry("Sub")])
        .with_dir(
            Some("linked_parent/Sub"),
            vec![file_entry("Movie (2005).mkv", 10, 1)],
        );
    let report = scan_folder(
        &vpath("linked_parent/Sub"),
        &child_src,
        &child_store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(report.available);
    assert!(!report.complete);
    assert_eq!(report.added, 0);
    assert!(child_store.ops().is_empty());
}

#[test]
fn interrupt_during_final_save_or_new_batch_marks_scan_incomplete() {
    // Only one `to_save` write and no new files: interrupt fires inside that commit.
    let intr = Interrupt::new();
    let store = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Changed (1991).mkv"),
        stat: stat(20, 1),
        gone: false,
        fingerprinted: false,
    }]);
    store.interrupt_after_write(&intr);
    let src = MemorySource::new().with_dir(None, vec![file_entry("Changed (1991).mkv", 25, 2)]);
    let report = scan_source(SRC, &src, &store, t(10), &intr).unwrap();
    assert!(!report.complete);
    assert_eq!(report.changed, 1);
    assert!(!store.ops().iter().any(|op| op.starts_with("listed:")));

    // Only one `classified` write: interrupt fires inside that commit.
    let intr2 = Interrupt::new();
    let store2 = RecordingStore::default();
    store2.interrupt_after_write(&intr2);
    let src2 = MemorySource::new().with_dir(None, vec![file_entry("Added (1992).mkv", 30, 2)]);
    let report = scan_source(SRC, &src2, &store2, t(10), &intr2).unwrap();
    assert!(!report.complete);
    assert_eq!(report.added, 1);
    assert!(!store2.ops().iter().any(|op| op.starts_with("listed:")));
}

#[test]
fn multi_part_films_merge_across_batches_and_replace_gone_part_in_one_scan() {
    let db = TestDb::new();
    let mut entries: Vec<_> = (1..BATCH_SIZE)
        .map(|i| file_entry(&format!("Filler {i:02} (2000).mkv"), 10, 1))
        .collect();
    // Place CD1 at the end of batch 1 (index 63) and CD2 at the start of batch 2 (index 64).
    entries.push(file_entry("Zeta (2003) CD1.mkv", 20, 1));
    entries.push(file_entry("Zeta (2003) CD2.mkv", 30, 1));
    let source = MemorySource::new().with_dir(None, entries);
    let report = scan_source(db.source, &source, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, BATCH_SIZE + 1);
    let titles = db
        .databases
        .titles(&TitleQuery {
            kind: Some(TitleKind::Film),
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })
        .unwrap();
    assert_eq!(titles.len(), BATCH_SIZE);

    // Replace gone CD1.mkv with CD1.mp4 in the same scan.
    let updated = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("Zeta (2003) CD1.mp4", 25, 2),
            file_entry("Zeta (2003) CD2.mkv", 30, 1),
        ],
    );
    let report = scan_source(db.source, &updated, &db.databases, t(20), &Interrupt::new()).unwrap();
    assert_eq!(report.gone, BATCH_SIZE);
    assert_eq!(report.added, 1);
    let zeta = *titles.last().unwrap();
    let files = db.databases.item_files(zeta).unwrap();
    assert_eq!(files.len(), 2);
    assert!(
        files
            .iter()
            .any(|f| f.part == 1 && f.path.path() == "Zeta (2003) CD1.mp4")
    );
    assert!(
        files
            .iter()
            .any(|f| f.part == 2 && f.path.path() == "Zeta (2003) CD2.mkv")
    );
}

#[test]
fn scanner_enqueues_expected_jobs_for_new_changed_and_returned_files() {
    let store = RecordingStore::with_files(vec![
        LibraryFile {
            id: FileId(1),
            path: vpath("Changed (2020).mkv"),
            stat: stat(100, 1),
            gone: false,
            fingerprinted: true,
        },
        LibraryFile {
            id: FileId(2),
            path: vpath("ChangedEmpty (2020).mkv"),
            stat: stat(50, 1),
            gone: false,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(3),
            path: vpath("ReturnedDone (2020).mkv"),
            stat: stat(100, 1),
            gone: true,
            fingerprinted: true,
        },
        LibraryFile {
            id: FileId(4),
            path: vpath("ReturnedUnfp (2020).mkv"),
            stat: stat(100, 1),
            gone: true,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(5),
            path: vpath("ReturnedEmpty (2020).mkv"),
            stat: stat(0, 1),
            gone: true,
            fingerprinted: false,
        },
    ]);
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                file_entry("Changed (2020).mkv", 101, 2),
                file_entry("ChangedEmpty (2020).mkv", 0, 2),
                file_entry("ReturnedDone (2020).mkv", 100, 1),
                file_entry("ReturnedUnfp (2020).mkv", 100, 1),
                file_entry("ReturnedEmpty (2020).mkv", 0, 1),
                file_entry("Film (2021).mkv", 200, 3),
                file_entry("EmptyFilm (2021).mkv", 0, 3),
                folder_entry("Signal"),
                file_entry("clip.mkv", 300, 3),
            ],
        )
        .with_dir(
            Some("Signal"),
            vec![
                file_entry("Signal S01E01.mkv", 400, 3),
                file_entry("Signal - 05.mkv", 400, 3),
            ],
        );

    let report = scan_source(SRC, &source, &store, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.changed, 2);
    assert_eq!(report.returned, 3);
    assert_eq!(report.added, 5);

    let jobs = store.inner.lock().unwrap().jobs.clone();
    // Changed (non-empty): Fingerprint + Probe. ChangedEmpty (0 bytes): Probe only.
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(1)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(1)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Fingerprint(FileId(2)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(2)), job_priority::NORMAL)));
    // ReturnedDone: no jobs. ReturnedUnfp: Fingerprint only. ReturnedEmpty: no jobs.
    assert!(!jobs.iter().any(|(target, _)| matches!(
        target,
        JobTarget::Fingerprint(FileId(3)) | JobTarget::Probe(FileId(3))
    )));
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(4)), job_priority::FINGERPRINT)));
    assert!(!jobs.contains(&(JobTarget::Probe(FileId(4)), job_priority::NORMAL)));
    assert!(!jobs.iter().any(|(target, _)| matches!(
        target,
        JobTarget::Fingerprint(FileId(5)) | JobTarget::Probe(FileId(5))
    )));

    // Alphabetical order in `seen_files`: EmptyFilm (file 6, item 1), Film (file 7, item 2),
    // Signal - 05.mkv (file 8, show 3, ep 4), Signal S01E01.mkv (file 9, show 5, ep 6), clip.mkv (file 10, item 7)
    // (RecordingBatch::add_show allocates a fresh id on each call).
    // New EmptyFilm (file 6, item 1): Probe, Match (no Fingerprint).
    assert!(!jobs.contains(&(JobTarget::Fingerprint(FileId(6)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(6)), job_priority::NORMAL)));
    assert!(jobs.contains(&(JobTarget::Match(ItemId(1)), job_priority::NORMAL)));
    // New non-empty Film (file 7, item 2): Fingerprint, Probe only (Match is queued after fingerprinting).
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(7)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(7)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(2)), job_priority::NORMAL)));
    // New non-empty absolute episode (file 8, show 3, ep 4): Fingerprint, Probe only.
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(8)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(8)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(3)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(4)), job_priority::NORMAL)));
    // New non-empty seasonal episode (file 9, show 5, ep 6): Fingerprint, Probe only.
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(9)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(9)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(5)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(6)), job_priority::NORMAL)));
    // New Other clip (file 10, item 7): Fingerprint, Probe (no Match).
    assert!(jobs.contains(&(
        JobTarget::Fingerprint(FileId(10)),
        job_priority::FINGERPRINT
    )));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(10)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(7)), job_priority::NORMAL)));
}

#[test]
fn scanner_enqueues_jobs_for_returned_changed_and_zero_byte_items() {
    let store = RecordingStore::with_files(vec![
        LibraryFile {
            id: FileId(1),
            path: vpath("RetDoneChanged.mkv"),
            stat: stat(100, 1),
            gone: true,
            fingerprinted: true,
        },
        LibraryFile {
            id: FileId(2),
            path: vpath("RetZeroToFull.mkv"),
            stat: stat(0, 1),
            gone: true,
            fingerprinted: false,
        },
        LibraryFile {
            id: FileId(3),
            path: vpath("RetFullToZero.mkv"),
            stat: stat(50, 1),
            gone: true,
            fingerprinted: false,
        },
    ]);
    let source = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("RetDoneChanged.mkv", 200, 2),
            file_entry("RetZeroToFull.mkv", 80, 2),
            file_entry("RetFullToZero.mkv", 0, 2),
            file_entry("ZeroShow S01E01.mkv", 0, 2),
            file_entry("ZeroShow - 05.mkv", 0, 2),
            file_entry("Multi (2020) CD1.mkv", 0, 2),
        ],
    );
    let report = scan_source(SRC, &source, &store, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.returned, 3);
    assert_eq!(report.changed, 0);
    assert_eq!(report.added, 3);

    let jobs = store.inner.lock().unwrap().jobs.clone();
    // Returned + changed (previously fingerprinted -> non-empty): Fingerprint + Probe.
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(1)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(1)), job_priority::NORMAL)));
    // Returned + changed (previously 0-byte -> non-empty): Fingerprint + Probe.
    assert!(jobs.contains(&(JobTarget::Fingerprint(FileId(2)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(2)), job_priority::NORMAL)));
    // Returned + changed (previously non-empty un-fingerprinted -> 0-byte): Probe only.
    assert!(!jobs.contains(&(JobTarget::Fingerprint(FileId(3)), job_priority::FINGERPRINT)));
    assert!(jobs.contains(&(JobTarget::Probe(FileId(3)), job_priority::NORMAL)));
    // Alphabetical order: Multi CD1 (item 1), ZeroShow - 05.mkv (show 2, ep 3), ZeroShow S01E01.mkv (show 4, ep 5).
    assert!(jobs.contains(&(JobTarget::Match(ItemId(1)), job_priority::NORMAL)));
    // Zero-byte absolute episode (show 2, ep 3): Match(show 2), no Match(ep 3).
    assert!(jobs.contains(&(JobTarget::Match(ItemId(2)), job_priority::NORMAL)));
    assert!(!jobs.contains(&(JobTarget::Match(ItemId(3)), job_priority::NORMAL)));
    // Zero-byte seasonal episode (show 4, ep 5): Match(show 4) and Match(ep 5).
    assert!(jobs.contains(&(JobTarget::Match(ItemId(4)), job_priority::NORMAL)));
    assert!(jobs.contains(&(JobTarget::Match(ItemId(5)), job_priority::NORMAL)));

    // Zero-byte second part joining an existing film does not enqueue another Match job.
    let part_store = RecordingStore::with_files(vec![LibraryFile {
        id: FileId(1),
        path: vpath("Multi (2020) CD1.mkv"),
        stat: stat(0, 1),
        gone: false,
        fingerprinted: false,
    }]);
    part_store.inner.lock().unwrap().film_for_part = Some(ItemId(42));
    let part_source = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("Multi (2020) CD1.mkv", 0, 1),
            file_entry("Multi (2020) CD2.mkv", 0, 2),
        ],
    );
    scan_source(SRC, &part_source, &part_store, t(10), &Interrupt::new()).unwrap();
    let part_jobs = part_store.inner.lock().unwrap().jobs.clone();
    assert!(!part_jobs.contains(&(JobTarget::Match(ItemId(42)), job_priority::NORMAL)));
}

/// Runs the fingerprint jobs of the files of `media`.
fn fingerprint_all(db: &TestDb, media: &MemorySource, now: SystemTime) {
    let lookup = |_| Some(media as &dyn MediaSource);
    let services = JobServices {
        source: &lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let interrupt = Interrupt::new();
    run_ready_jobs(&db.databases, &services, now, usize::MAX, &interrupt).unwrap();
}

/// The titles of the films and shows, added last first.
fn recently_added(db: &TestDb) -> Vec<String> {
    let ids = db.databases.titles(&TitleQuery::default()).unwrap();
    let cards = db.databases.cards(&ids).unwrap();
    cards.into_iter().map(|card| card.title).collect()
}

/// A folder of a show with these episodes of season 1, each file with a content of its own.
fn show_folder(
    media: MemorySource,
    show: &str,
    episodes: std::ops::RangeInclusive<u8>,
) -> MemorySource {
    let names: Vec<_> = episodes
        .map(|episode| (format!("{show} S01E{episode:02}.mkv"), episode))
        .collect();
    let entries = names
        .iter()
        .map(|(name, episode)| file_entry(name, content(show, *episode).len() as u64, 1))
        .collect();
    let media = media.with_dir(Some(show), entries);
    names.iter().fold(media, |media, (name, episode)| {
        media.with_file(&format!("{show}/{name}"), content(show, *episode))
    })
}

fn content(show: &str, episode: u8) -> Vec<u8> {
    format!("{show} {episode}").into_bytes()
}

#[test]
fn a_scan_brings_a_show_to_the_front_once() {
    let db = TestDb::new();
    let scan = |media: &MemorySource, at| {
        scan_source(db.source, media, &db.databases, t(at), &Interrupt::new()).unwrap()
    };
    // Zeta is added first, so it has the lower id; its new files are stored last.
    let root = |names: &[&str]| {
        let mut entries: Vec<_> = names.iter().map(|name| folder_entry(name)).collect();
        entries.push(file_entry("Gamma (2000).mkv", 5, 1));
        entries
    };
    let film = |media: MemorySource| media.with_file("Gamma (2000).mkv", b"gamma".to_vec());
    let media = MemorySource::new().with_dir(None, vec![folder_entry("Zeta")]);
    scan(&show_folder(media, "Zeta", 1..=1), 100);
    let media =
        MemorySource::new().with_dir(None, vec![folder_entry("Zeta"), folder_entry("Alpha")]);
    scan(
        &show_folder(show_folder(media, "Zeta", 1..=1), "Alpha", 1..=1),
        150,
    );
    let media = film(MemorySource::new().with_dir(None, root(&["Zeta", "Alpha"])));
    let media = show_folder(show_folder(media, "Zeta", 1..=1), "Alpha", 1..=1);
    scan(&media, 200);
    assert_eq!(recently_added(&db), ["Gamma", "Alpha", "Zeta"]);

    // More new episodes than one batch holds.
    let media = film(MemorySource::new().with_dir(None, root(&["Zeta", "Alpha"])));
    let media = show_folder(show_folder(media, "Zeta", 1..=36), "Alpha", 1..=36);
    let report = scan(&media, 300);
    assert_eq!(report.added, 70);
    assert_eq!(recently_added(&db), ["Alpha", "Zeta", "Gamma"]);
    let report = scan(&media, 400);
    assert_eq!(report.added, 0);
    assert_eq!(recently_added(&db), ["Alpha", "Zeta", "Gamma"]);
}

#[test]
fn renamed_episodes_are_not_news() {
    let db = TestDb::new();
    let scan = |media: &MemorySource, at| {
        scan_source(db.source, media, &db.databases, t(at), &Interrupt::new()).unwrap();
        fingerprint_all(&db, media, t(at));
    };
    let media = MemorySource::new().with_dir(None, vec![folder_entry("Zeta")]);
    scan(&show_folder(media, "Zeta", 1..=2), 100);
    let entries = vec![folder_entry("Zeta"), file_entry("Gamma (2000).mkv", 5, 1)];
    let media = MemorySource::new()
        .with_dir(None, entries.clone())
        .with_file("Gamma (2000).mkv", b"gamma".to_vec());
    scan(&show_folder(media, "Zeta", 1..=2), 200);
    assert_eq!(recently_added(&db), ["Gamma", "Zeta"]);

    let renamed = |episode: u8| format!("Zeta S01E{episode:02} renamed.mkv");
    let names = [renamed(1), renamed(2)];
    let entries_of_show = names
        .iter()
        .zip(1..)
        .map(|(name, episode)| file_entry(name, content("Zeta", episode).len() as u64, 1))
        .collect();
    let mut media = MemorySource::new()
        .with_dir(None, entries)
        .with_dir(Some("Zeta"), entries_of_show)
        .with_file("Gamma (2000).mkv", b"gamma".to_vec());
    for (name, episode) in names.iter().zip(1..) {
        media = media.with_file(&format!("Zeta/{name}"), content("Zeta", episode));
    }
    scan(&media, 300);
    assert_eq!(recently_added(&db), ["Gamma", "Zeta"]);
}

fn gone_file(id: i64, path: &str) -> LibraryFile {
    LibraryFile {
        id: FileId(id),
        path: vpath(path),
        stat: stat(10, 1),
        gone: false,
        fingerprinted: false,
    }
}

fn films(db: &TestDb) -> Vec<usize> {
    let query = TitleQuery {
        kind: Some(TitleKind::Film),
        order: TitleOrder::Title,
        ..TitleQuery::default()
    };
    let mut files: Vec<usize> = db
        .databases
        .titles(&query)
        .unwrap()
        .into_iter()
        .map(|id| db.databases.item_files(id).unwrap().len())
        .collect();
    files.sort_unstable();
    files
}

#[test]
fn two_folders_read_the_files_once() {
    let store = RecordingStore::default();
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Beta"), folder_entry("Alpha")])
        .with_dir(Some("Beta"), vec![file_entry("b.mkv", 1, 1)])
        .with_dir(Some("Alpha"), vec![file_entry("a.mkv", 1, 1)]);
    let report = scan_folders(
        &[vpath("Beta"), vpath("Alpha")],
        &media,
        &store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: true,
            added: 2,
            ..ScanReport::default()
        }
    );
    assert_eq!(store.inner.lock().unwrap().file_reads, 1);
    // No source is listed by a scan of some folders.
    assert!(!store.ops().iter().any(|op| op.starts_with("listed")));
}

#[test]
fn no_folder_is_nothing_to_do() {
    let store = RecordingStore::default();
    let media = MemorySource::new().with_dir_error(None, SourceError::Unavailable);
    assert_eq!(
        scan_folders(&[], &media, &store, t(10), &Interrupt::new()).unwrap(),
        ScanReport {
            available: true,
            complete: true,
            ..ScanReport::default()
        }
    );
    assert_eq!(store.inner.lock().unwrap().file_reads, 0);
}

#[test]
fn one_missing_folder_does_not_stop_the_other() {
    let store = RecordingStore::with_files(vec![gone_file(5, "Gone/Old (1990).mkv")]);
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("New"), folder_entry("Locked")])
        .with_dir_error(Some("Locked"), SourceError::PermissionDenied)
        .with_dir(Some("New"), vec![file_entry("New (2000).mkv", 1, 1)]);
    let report = scan_folders(
        &[vpath("Gone"), vpath("Locked"), vpath("New")],
        &media,
        &store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            added: 1,
            gone: 1,
            folder_errors: 1,
            ..ScanReport::default()
        }
    );
    let mut sum = ScanReport {
        changed: 1,
        ..ScanReport::default()
    };
    sum.add(ScanReport {
        changed: 2,
        ..ScanReport::default()
    });
    assert_eq!(sum.changed, 3);
}

#[test]
fn a_root_that_goes_away_ends_the_scan() {
    let store = RecordingStore::default();
    let media = ScriptedSource::new();
    media.push(None, Ok(vec![folder_entry("A"), folder_entry("B")]));
    media.push(None, Err(SourceError::Unavailable));
    media.push(None, Ok(vec![folder_entry("C")]));
    media.push(Some("A"), Ok(vec![file_entry("a.mkv", 1, 1)]));
    media.push(Some("C"), Ok(vec![file_entry("c.mkv", 1, 1)]));
    let report = scan_folders(
        &[vpath("A"), vpath("B"), vpath("C")],
        &media,
        &store,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(
        report,
        ScanReport {
            added: 1,
            ..ScanReport::default()
        }
    );
}

#[test]
fn a_stop_between_two_folders_leaves_the_scan_incomplete() {
    let store = RecordingStore::default();
    let interrupt = Interrupt::new();
    // The last write of the first folder stops the scan.
    store.interrupt_after_write(&interrupt);
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("A"), folder_entry("B")])
        .with_dir(Some("A"), vec![file_entry("a.mkv", 1, 1)])
        // It would be counted if it were listed.
        .with_dir_error(Some("B"), SourceError::PermissionDenied);
    let report =
        scan_folders(&[vpath("A"), vpath("B")], &media, &store, t(10), &interrupt).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            added: 1,
            ..ScanReport::default()
        }
    );
}

#[test]
fn parts_of_a_film_in_two_folders_stay_two_films() {
    let db = TestDb::new();
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Port"), folder_entry("Port 2")])
        .with_dir(Some("Port"), vec![file_entry("Port (1994) CD1.mkv", 10, 1)])
        .with_dir(
            Some("Port 2"),
            vec![file_entry("Port (1994) CD2.mkv", 20, 1)],
        );
    let folders = [db.path("Port 2"), db.path("Port")];
    let report = scan_folders(&folders, &media, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 2);
    assert_eq!(films(&db), [1, 1]);
}

#[test]
fn parts_in_two_part_folders_become_one_film() {
    let db = TestDb::new();
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Port")])
        .with_dir(Some("Port"), vec![folder_entry("CD1"), folder_entry("CD2")])
        .with_dir(
            Some("Port/CD1"),
            vec![file_entry("Port (1994) CD1.mkv", 10, 1)],
        )
        .with_dir(
            Some("Port/CD2"),
            vec![file_entry("Port (1994) CD2.mkv", 20, 1)],
        );
    let folders = [db.path("Port/CD2"), db.path("Port/CD1")];
    let report = scan_folders(&folders, &media, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 2);
    assert_eq!(films(&db), [2]);
}

/// A source with a folder of two videos, one with two more and one that cannot be listed.
fn crowded() -> MemorySource {
    MemorySource::new()
        .with_dir(
            None,
            vec![folder_entry("A"), folder_entry("B"), folder_entry("C")],
        )
        .with_dir(
            Some("A"),
            vec![file_entry("a1.mkv", 1, 1), file_entry("a2.mkv", 1, 1)],
        )
        .with_dir(
            Some("B"),
            vec![file_entry("b1.mkv", 1, 1), file_entry("b2.mkv", 1, 1)],
        )
        .with_dir_error(Some("C"), SourceError::PermissionDenied)
}

#[test]
fn too_many_files_mark_nothing_as_gone() {
    // Known files that are not there: one in a listed folder, one whose folder went.
    // `crowded()` has 3 folder entries in its root, 2 videos in `A` and 2 videos in `B` (7 entries in total).
    let known = || vec![gone_file(8, "A/old.mkv"), gone_file(9, "Gone/old.mkv")];
    let store = RecordingStore::with_files(known());
    let report = scan_source_with(4, SRC, &crowded(), &store, t(10), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            too_many: true,
            added: 1,
            ..ScanReport::default()
        }
    );
    // Nothing is marked, the source is not listed, and the walk went no further.
    let ops = store.ops();
    assert!(
        !ops.iter()
            .any(|op| op.starts_with("gone") || op.starts_with("listed")),
        "{ops:?}"
    );

    // Exactly as many as fit are not too many.
    let store = RecordingStore::default();
    let report = scan_source_with(7, SRC, &crowded(), &store, t(10), &Interrupt::new()).unwrap();
    assert!(!report.too_many);
    assert_eq!((report.added, report.folder_errors), (4, 1));
}

#[test]
fn non_video_entries_also_count_against_the_limit() {
    let media = MemorySource::new().with_dir(
        None,
        vec![
            file_entry("p1.jpg", 1, 1),
            file_entry("p2.jpg", 1, 1),
            file_entry("p3.jpg", 1, 1),
            file_entry("p4.jpg", 1, 1),
            file_entry("p5.jpg", 1, 1),
        ],
    );
    let known = || {
        vec![LibraryFile {
            id: FileId(8),
            path: vpath("old.mkv"),
            stat: stat(1, 1),
            gone: false,
            fingerprinted: false,
        }]
    };
    let store = RecordingStore::with_files(known());
    let report = scan_source_with(4, SRC, &media, &store, t(10), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            too_many: true,
            added: 0,
            ..ScanReport::default()
        }
    );
    assert!(
        !store
            .ops()
            .iter()
            .any(|op| op.starts_with("gone") || op.starts_with("listed"))
    );

    let store = RecordingStore::with_files(known());
    let report = scan_source_with(5, SRC, &media, &store, t(10), &Interrupt::new()).unwrap();
    assert!(!report.too_many);
    assert!(report.complete);
    assert_eq!(report.gone, 1);
}

#[test]
fn the_folders_of_one_scan_share_the_limit() {
    let store = RecordingStore::default();
    let folders = [vpath("A"), vpath("B"), vpath("C")];
    let report =
        scan_folders_with(3, &folders, &crowded(), &store, t(10), &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        ScanReport {
            available: true,
            complete: false,
            too_many: true,
            added: 3,
            ..ScanReport::default()
        }
    );
}

/// A tree that gives `before` for its first listing, of the root, and `after` from then on.
struct ChangesAfterTheFirstListing {
    before: MemorySource,
    after: MemorySource,
    listed: AtomicUsize,
}

impl ChangesAfterTheFirstListing {
    fn new(before: MemorySource, after: MemorySource) -> Self {
        Self {
            before,
            after,
            listed: AtomicUsize::new(0),
        }
    }
}

impl MediaSource for ChangesAfterTheFirstListing {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        if self.listed.fetch_add(1, Ordering::Relaxed) == 0 {
            self.before.list_with_stat(dir)
        } else {
            self.after.list_with_stat(dir)
        }
    }

    fn open(
        &self,
        _path: &VPath,
        _interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        Err(SourceError::NotFound)
    }
}

/// The paths of the files of `db` that are not missing.
fn present(db: &TestDb) -> Vec<String> {
    let files = db.databases.files(db.source).unwrap();
    files
        .into_iter()
        .filter(|file| !file.gone)
        .map(|file| file.path.path().to_owned())
        .collect()
}

/// A root with a file and the folders `Kept` and `folder`, each with one film.
fn root_with(folder: &str, root_file: &str) -> MemorySource {
    MemorySource::new()
        .with_dir(
            None,
            vec![
                file_entry(root_file, 10, 1),
                folder_entry(folder),
                folder_entry("Kept"),
            ],
        )
        .with_dir(Some(folder), vec![file_entry("Moving (2001).mkv", 10, 1)])
        .with_dir(Some("Kept"), vec![file_entry("Staying (2002).mkv", 10, 1)])
}

#[test]
fn a_folder_renamed_during_the_scan_keeps_its_state() {
    let db = TestDb::new();
    let before = root_with("Old", "Root (2000).mkv");
    let scan = |media: &dyn MediaSource| {
        scan_source(db.source, media, &db.databases, t(10), &Interrupt::new()).unwrap()
    };
    assert_eq!(scan(&before).added, 3);
    // The root was listed with the old name; then the folder is renamed.
    let after = root_with("New", "Root (2000).mkv");
    let report = scan(&ChangesAfterTheFirstListing::new(before, after));
    assert_eq!(
        (
            report.gone,
            report.added,
            report.folder_errors,
            report.complete
        ),
        (0, 0, 1, false)
    );
    assert_eq!(
        present(&db),
        [
            "Kept/Staying (2002).mkv",
            "Old/Moving (2001).mkv",
            "Root (2000).mkv",
        ]
    );
}

#[test]
fn a_folder_removed_during_the_scan_marks_nothing_else() {
    let db = TestDb::new();
    let before = root_with("Removed", "Root (2000).mkv");
    let scan = |media: &dyn MediaSource| {
        scan_source(db.source, media, &db.databases, t(10), &Interrupt::new()).unwrap()
    };
    assert_eq!(scan(&before).added, 3);
    let after =
        MemorySource::new().with_dir(Some("Kept"), vec![file_entry("Staying (2002).mkv", 10, 1)]);
    let report = scan(&ChangesAfterTheFirstListing::new(
        before.clone(),
        after.clone(),
    ));
    assert_eq!((report.gone, report.folder_errors), (0, 1));
    assert_eq!(present(&db).len(), 3);

    // The same when only that folder is scanned: it is there for the check, and gone when it is listed.
    let checked = ChangesAfterTheFirstListing::new(before, after);
    let removed = db.path("Removed");
    let report = scan_folder(&removed, &checked, &db.databases, t(20), &Interrupt::new()).unwrap();
    assert_eq!((report.gone, report.complete), (0, false));
    assert_eq!(present(&db).len(), 3);
}

fn item_of_path(db: &TestDb, rel: &str) -> ItemId {
    let file = db
        .databases
        .files(db.source)
        .unwrap()
        .into_iter()
        .find(|f| f.path.path() == rel)
        .unwrap();
    let ids = db
        .databases
        .titles(&TitleQuery {
            kind: None,
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })
        .unwrap();
    for id in ids {
        if db
            .databases
            .item_files(id)
            .unwrap()
            .iter()
            .any(|f| f.id == file.id)
        {
            return id;
        }
    }
    panic!("no item for {rel}");
}

fn episode_of_path(db: &TestDb, episodes: &[ItemId], rel: &str) -> ItemId {
    let file = db
        .databases
        .files(db.source)
        .unwrap()
        .into_iter()
        .find(|f| f.path.path() == rel)
        .unwrap();
    episodes
        .iter()
        .copied()
        .find(|&id| {
            db.databases
                .item_files(id)
                .unwrap()
                .iter()
                .any(|f| f.id == file.id)
        })
        .unwrap()
}

fn fingerprint_file(db: &TestDb, rel: &str, hash_byte: u8) -> ItemId {
    let file = db
        .databases
        .files(db.source)
        .unwrap()
        .into_iter()
        .find(|f| f.path.path() == rel)
        .unwrap();
    db.databases
        .write(t(10), |batch| {
            batch.set_fingerprint(file.id, file.stat, &[hash_byte; 32])
        })
        .unwrap();
    item_of_path(db, rel)
}

fn match_film(db: &TestDb, item: ItemId, tmdb_id: u64) -> ItemId {
    db.databases
        .write(t(10), |batch| {
            batch.set_match(item, &ItemKey::movie(tmdb_id), false)
        })
        .unwrap()
        .unwrap()
}

fn drain_jobs(db: &TestDb, kinds: &[koma_core::JobKind]) -> Vec<koma_core::Job> {
    let mut jobs = Vec::new();
    while let Some(job) = db.databases.next_job(t(10), kinds, None).unwrap() {
        db.databases
            .write(t(10), |batch| batch.complete_job(job.id))
            .unwrap();
        jobs.push(job);
    }
    jobs
}

#[test]
fn is_beside_file_accepts_nfo_and_artwork_only() {
    for ok in [
        "movie.nfo",
        "Glass.Harbour.NFO",
        "poster.jpg",
        "season01-poster.png",
        "Glass-fanart.webp",
        "Glass-thumb.jpeg",
    ] {
        assert!(is_beside_file(ok), "{ok}");
    }
    for bad in [
        ".nfo",
        ".poster.jpg",
        "movie.txt",
        "IMG_0001.jpg",
        "poster.gif",
        "noext",
    ] {
        assert!(!is_beside_file(bad), "{bad}");
    }
}

#[test]
fn an_nfo_with_the_name_of_a_video_queues_only_that() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("Films")])
        .with_dir(
            Some("Films"),
            vec![
                file_entry("Zeta (2003).mkv", 10, 1),
                file_entry("Middle (2002).mkv", 10, 1),
                file_entry("Alpha (2001).mkv", 10, 1),
            ],
        );
    scan_source(db.source, &base, &db.databases, t(10), &Interrupt::new()).unwrap();
    let alpha = match_film(&db, fingerprint_file(&db, "Films/Alpha (2001).mkv", 1), 11);
    let middle = match_film(&db, fingerprint_file(&db, "Films/Middle (2002).mkv", 2), 22);
    let zeta = match_film(&db, fingerprint_file(&db, "Films/Zeta (2003).mkv", 3), 33);
    drain_jobs(
        &db,
        &[koma_core::JobKind::Enrich, koma_core::JobKind::Match],
    );

    let with_nfo = base.with_dir(
        Some("Films"),
        vec![
            file_entry("Zeta (2003).mkv", 10, 1),
            file_entry("Middle (2002).mkv", 10, 1),
            file_entry("Middle (2002).nfo", 50, 2),
            file_entry("Alpha (2001).mkv", 10, 1),
        ],
    );
    scan_source(
        db.source,
        &with_nfo,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    let enrich = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    let targets: Vec<ItemId> = enrich
        .into_iter()
        .filter_map(|job| match job.target {
            JobTarget::Enrich(id) => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(targets, vec![middle]);
    assert!(!targets.contains(&alpha));
    assert!(!targets.contains(&zeta));
}

#[test]
fn a_poster_in_a_shared_folder_queues_nothing() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("Shared")])
        .with_dir(
            Some("Shared"),
            vec![
                file_entry("Harbour (1994).mkv", 10, 1),
                file_entry("Lantern (2001).mkv", 10, 1),
            ],
        );
    scan_source(db.source, &base, &db.databases, t(10), &Interrupt::new()).unwrap();
    match_film(
        &db,
        fingerprint_file(&db, "Shared/Harbour (1994).mkv", 1),
        10,
    );
    match_film(
        &db,
        fingerprint_file(&db, "Shared/Lantern (2001).mkv", 2),
        20,
    );
    drain_jobs(
        &db,
        &[koma_core::JobKind::Enrich, koma_core::JobKind::Match],
    );

    let with_poster = base.with_dir(
        Some("Shared"),
        vec![
            file_entry("Harbour (1994).mkv", 10, 1),
            file_entry("Lantern (2001).mkv", 10, 1),
            file_entry("poster.jpg", 200, 2),
        ],
    );
    scan_source(
        db.source,
        &with_poster,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());
    assert_eq!(db.databases.beside_files(db.source).unwrap().len(), 1);
}

#[test]
fn an_excluded_file_is_ignored_during_scan() {
    let db = TestDb::new();
    let excluded = db.path("Film/poster.jpg");
    db.databases
        .user()
        .set_folder_included(&excluded, false)
        .unwrap();
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                file_entry("poster.jpg", 99, 10),
            ],
        );
    scan_source(db.source, &media, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert!(db.databases.beside_files(db.source).unwrap().is_empty());
}

struct ForgetFailStore {
    inner: Databases,
}

struct ForgetFailBatch<'a> {
    inner: &'a dyn LibraryWrite,
}

impl LibraryWrite for ForgetFailBatch<'_> {
    fn save_file(&self, p: &VPath, s: FileStat) -> Result<FileId, StoreError> {
        self.inner.save_file(p, s)
    }
    fn file_gone(&self, f: FileId) -> Result<(), StoreError> {
        self.inner.file_gone(f)
    }
    fn listed(&self, s: SourceId, t: SystemTime) -> Result<(), StoreError> {
        self.inner.listed(s, t)
    }
    fn add_show(&self, k: &ItemKey, t: &str, y: Option<u16>) -> Result<ItemId, StoreError> {
        self.inner.add_show(k, t, y)
    }
    fn add_item(&self, k: ItemKind, t: &str, y: Option<u16>) -> Result<ItemId, StoreError> {
        self.inner.add_item(k, t, y)
    }
    fn add_part(&self, i: ItemId, f: FileId, p: u8) -> Result<(), StoreError> {
        self.inner.add_part(i, f, p)
    }
    fn film_for_part(&self, f: FileId, p: u8) -> Result<Option<ItemId>, StoreError> {
        self.inner.film_for_part(f, p)
    }
    fn enqueue_job(&self, t: JobTarget, p: i32) -> Result<(), StoreError> {
        self.inner.enqueue_job(t, p)
    }
    fn save_beside(&self, f: &BesideFile) -> Result<(), StoreError> {
        self.inner.save_beside(f)
    }
    fn forget_beside(&self, _p: &VPath) -> Result<(), StoreError> {
        Err(StoreError::Failed("injected".to_owned()))
    }
    fn beside_changed(&self, f: &[FileId]) -> Result<(), StoreError> {
        self.inner.beside_changed(f)
    }
}

impl LibraryStore for ForgetFailStore {
    fn source_folders(&self, s: SourceId) -> Result<Vec<SourceFolder>, StoreError> {
        LibraryStore::source_folders(&self.inner, s)
    }
    fn files(&self, s: SourceId) -> Result<Vec<LibraryFile>, StoreError> {
        LibraryStore::files(&self.inner, s)
    }
    fn beside_files(&self, s: SourceId) -> Result<Vec<BesideFile>, StoreError> {
        LibraryStore::beside_files(&self.inner, s)
    }
    fn write(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn LibraryWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        LibraryStore::write(&self.inner, now, &mut |batch| {
            change(&ForgetFailBatch { inner: batch })
        })
    }
}

#[test]
fn beside_store_errors_propagate_and_exact_file_is_kept() {
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                file_entry("poster.jpg", 99, 10),
            ],
        );
    let film_dir = vpath("Film");
    for op in ["beside_files", "save_beside", "beside_changed"] {
        let store = RecordingStore::default();
        store.fail_on(op);
        assert!(
            scan_source(SRC, &media, &store, t(10), &Interrupt::new()).is_err(),
            "{op}"
        );
        if op == "beside_files" {
            assert!(scan_folder(&film_dir, &media, &store, t(10), &Interrupt::new()).is_err());
        }
    }
    let store = RecordingStore::default();
    store.fail_on("save_beside");
    assert!(scan_folder(&film_dir, &media, &store, t(10), &Interrupt::new()).is_err());

    let db = TestDb::new();
    let film_path = db.path("Film");
    scan_source(db.source, &media, &db.databases, t(10), &Interrupt::new()).unwrap();
    let fail = ForgetFailStore {
        inner: db.databases,
    };
    let empty_root = MemorySource::new().with_dir(None, vec![file_entry("other.txt", 1, 1)]);
    assert!(scan_folder(&film_path, &empty_root, &fail, t(20), &Interrupt::new()).is_err());
    let without_poster = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(Some("Film"), vec![file_entry("Film (2020).mkv", 10, 10)]);
    assert!(scan_folder(&film_path, &without_poster, &fail, t(20), &Interrupt::new()).is_err());

    // A regular file whose path matches a stored beside file is kept when scanned directly,
    // while a stale beside file stored underneath that path is forgotten.
    let db2 = TestDb::new();
    let exact_path = db2.path("poster.jpg");
    let beside = BesideFile {
        path: exact_path.clone(),
        stat: stat(10, 10),
    };
    let stale_child = BesideFile {
        path: db2.path("poster.jpg/sub.nfo"),
        stat: stat(10, 10),
    };
    db2.databases
        .write(t(10), |batch| {
            batch.save_beside(&beside)?;
            batch.save_beside(&stale_child)
        })
        .unwrap();
    let file_root = MemorySource::new().with_dir(None, vec![file_entry("poster.jpg", 10, 10)]);
    scan_folder(
        &exact_path,
        &file_root,
        &db2.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(
        db2.databases.beside_files(db2.source).unwrap(),
        vec![beside]
    );
}

#[test]
fn tvshow_nfo_queues_the_show_and_its_episodes() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("Bloom"), folder_entry("Shows")])
        .with_dir(
            Some("Bloom"),
            vec![folder_entry("Season 1"), folder_entry("Season 2")],
        )
        .with_dir(
            Some("Bloom/Season 1"),
            vec![file_entry("Bloom S01E01.mkv", 10, 1)],
        )
        .with_dir(Some("Bloom/Season 2"), vec![folder_entry("Disc 1")])
        .with_dir(
            Some("Bloom/Season 2/Disc 1"),
            vec![file_entry("Bloom S02E01.mkv", 10, 1)],
        )
        .with_dir(Some("Shows"), vec![folder_entry("Bloom S01")])
        .with_dir(
            Some("Shows/Bloom S01"),
            vec![file_entry("Bloom S01E02.mkv", 10, 1)],
        );
    scan_source(db.source, &base, &db.databases, t(10), &Interrupt::new()).unwrap();
    let show = db
        .databases
        .titles(&TitleQuery {
            kind: Some(TitleKind::Show),
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })
        .unwrap()[0];
    let show = db
        .databases
        .write(t(10), |batch| {
            batch.set_match(show, &ItemKey::show(77), false)
        })
        .unwrap()
        .unwrap();
    let episodes = db.databases.episodes(show).unwrap();
    assert_eq!(episodes.len(), 3);
    drain_jobs(
        &db,
        &[koma_core::JobKind::Enrich, koma_core::JobKind::Match],
    );

    // Adding `Shows/tvshow.nfo` does NOT queue `Shows/Bloom S01` episodes.
    let with_shows_nfo = base.clone().with_dir(
        Some("Shows"),
        vec![folder_entry("Bloom S01"), file_entry("tvshow.nfo", 30, 2)],
    );
    scan_source(
        db.source,
        &with_shows_nfo,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());

    // Adding `Bloom/tvshow.nfo` queues the show and its episodes under `Bloom/`.
    let with_bloom_nfo = with_shows_nfo.with_dir(
        Some("Bloom"),
        vec![
            folder_entry("Season 1"),
            folder_entry("Season 2"),
            file_entry("tvshow.nfo", 40, 2),
        ],
    );
    scan_source(
        db.source,
        &with_bloom_nfo,
        &db.databases,
        t(30),
        &Interrupt::new(),
    )
    .unwrap();
    let mut enriched: Vec<i64> = drain_jobs(&db, &[koma_core::JobKind::Enrich])
        .into_iter()
        .filter_map(|job| match job.target {
            JobTarget::Enrich(id) => Some(id.0),
            _ => None,
        })
        .collect();
    enriched.sort_unstable();
    let mut expected = vec![
        show.0,
        episode_of_path(&db, &episodes, "Bloom/Season 1/Bloom S01E01.mkv").0,
        episode_of_path(&db, &episodes, "Bloom/Season 2/Disc 1/Bloom S02E01.mkv").0,
    ];
    expected.sort_unstable();
    assert_eq!(enriched, expected);
}

#[test]
fn an_old_file_copied_in_is_noticed() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(Some("Film"), vec![file_entry("Film (2020).mkv", 10, 500)]);
    scan_source(db.source, &base, &db.databases, t(1000), &Interrupt::new()).unwrap();
    let item = match_film(&db, fingerprint_file(&db, "Film/Film (2020).mkv", 1), 50);
    drain_jobs(&db, &[koma_core::JobKind::Enrich]);

    // Poster carries an ancient modification timestamp from long before the scan.
    let copied = base.with_dir(
        Some("Film"),
        vec![
            file_entry("Film (2020).mkv", 10, 500),
            (
                Entry {
                    name: "poster.jpg".to_owned(),
                    kind: EntryKind::File,
                },
                Some(FileStat {
                    size: 99,
                    modified: UNIX_EPOCH + Duration::from_secs(100),
                }),
            ),
        ],
    );
    scan_source(
        db.source,
        &copied,
        &db.databases,
        t(1010),
        &Interrupt::new(),
    )
    .unwrap();
    let jobs = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].target, JobTarget::Enrich(item));
}

#[test]
fn a_file_from_the_future_is_noticed_once() {
    let db = TestDb::new();
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                file_entry("poster.jpg", 99, 100_000_000),
            ],
        );
    scan_source(db.source, &media, &db.databases, t(20), &Interrupt::new()).unwrap();
    let item = match_film(&db, fingerprint_file(&db, "Film/Film (2020).mkv", 1), 51);
    drain_jobs(&db, &[koma_core::JobKind::Enrich]);

    // Re-scanning with the exact same future timestamp queues nothing.
    scan_source(db.source, &media, &db.databases, t(30), &Interrupt::new()).unwrap();
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());

    // Changing the size queues once more.
    let changed = media.with_dir(
        Some("Film"),
        vec![
            file_entry("Film (2020).mkv", 10, 10),
            file_entry("poster.jpg", 120, 100_000_000),
        ],
    );
    scan_source(db.source, &changed, &db.databases, t(40), &Interrupt::new()).unwrap();
    let jobs = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].target, JobTarget::Enrich(item));
    // And a third scan with unchanged size+future time queues nothing again.
    scan_source(db.source, &changed, &db.databases, t(50), &Interrupt::new()).unwrap();
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());
}

#[test]
fn a_removed_poster_is_noticed() {
    let db = TestDb::new();
    let with_poster = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                file_entry("poster.jpg", 99, 10),
            ],
        );
    scan_source(
        db.source,
        &with_poster,
        &db.databases,
        t(10),
        &Interrupt::new(),
    )
    .unwrap();
    let item = match_film(&db, fingerprint_file(&db, "Film/Film (2020).mkv", 1), 52);
    drain_jobs(&db, &[koma_core::JobKind::Enrich]);

    let without_poster =
        with_poster.with_dir(Some("Film"), vec![file_entry("Film (2020).mkv", 10, 10)]);
    scan_source(
        db.source,
        &without_poster,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(db.databases.beside_files(db.source).unwrap().is_empty());
    let jobs = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].target, JobTarget::Enrich(item));
}

#[test]
fn an_unreadable_folder_forgets_nothing() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                file_entry("poster.jpg", 99, 10),
            ],
        );
    scan_source(db.source, &base, &db.databases, t(10), &Interrupt::new()).unwrap();
    match_film(&db, fingerprint_file(&db, "Film/Film (2020).mkv", 1), 53);
    drain_jobs(&db, &[koma_core::JobKind::Enrich]);

    // Unreadable folder error forgets nothing and queues nothing.
    let unreadable = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir_error(Some("Film"), SourceError::PermissionDenied);
    scan_source(
        db.source,
        &unreadable,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(db.databases.beside_files(db.source).unwrap().len(), 1);
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());

    // A dead link (`EntryKind::Other`) in place of the folder forgets nothing.
    let dead_link = MemorySource::new().with_dir(None, vec![entry("Film", EntryKind::Other)]);
    scan_source(
        db.source,
        &dead_link,
        &db.databases,
        t(30),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(db.databases.beside_files(db.source).unwrap().len(), 1);
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());

    // A file entry with missing stat (`None`) also forgets nothing.
    let missing_stat = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                entry("poster.jpg", EntryKind::File),
            ],
        );
    scan_source(
        db.source,
        &missing_stat,
        &db.databases,
        t(40),
        &Interrupt::new(),
    )
    .unwrap();
    assert_eq!(db.databases.beside_files(db.source).unwrap().len(), 1);
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());
}

#[test]
fn a_title_in_review_is_matched_again() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(Some("Film"), vec![file_entry("Film (2020).mkv", 10, 10)]);
    scan_source(db.source, &base, &db.databases, t(10), &Interrupt::new()).unwrap();
    let item = fingerprint_file(&db, "Film/Film (2020).mkv", 1);
    db.databases
        .write(t(10), |batch| batch.needs_review(item))
        .unwrap();
    drain_jobs(
        &db,
        &[koma_core::JobKind::Enrich, koma_core::JobKind::Match],
    );

    let with_nfo = base.with_dir(
        Some("Film"),
        vec![
            file_entry("Film (2020).mkv", 10, 10),
            file_entry("movie.nfo", 50, 10),
        ],
    );
    scan_source(
        db.source,
        &with_nfo,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    let matches = drain_jobs(&db, &[koma_core::JobKind::Match]);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].target, JobTarget::Match(item));
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());
}

#[test]
fn no_match_before_the_fingerprint() {
    let db = TestDb::new();
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Film")])
        .with_dir(
            Some("Film"),
            vec![
                file_entry("Film (2020).mkv", 10, 10),
                file_entry("movie.nfo", 50, 10),
            ],
        );
    scan_source(db.source, &media, &db.databases, t(10), &Interrupt::new()).unwrap();
    assert!(drain_jobs(&db, &[koma_core::JobKind::Match]).is_empty());
    assert!(drain_jobs(&db, &[koma_core::JobKind::Enrich]).is_empty());
}

struct InterruptAfterBesideBatch<'a> {
    inner: &'a Databases,
    interrupt: Interrupt,
    fired: std::sync::atomic::AtomicBool,
}

struct BesideTrackBatch<'a> {
    inner: &'a dyn LibraryWrite,
    saw_beside: std::sync::atomic::AtomicBool,
}

impl LibraryWrite for BesideTrackBatch<'_> {
    fn save_file(&self, path: &VPath, stat: FileStat) -> Result<FileId, StoreError> {
        self.inner.save_file(path, stat)
    }
    fn file_gone(&self, file: FileId) -> Result<(), StoreError> {
        self.inner.file_gone(file)
    }
    fn listed(&self, source: SourceId, started: SystemTime) -> Result<(), StoreError> {
        self.inner.listed(source, started)
    }
    fn add_show(
        &self,
        key: &ItemKey,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, StoreError> {
        self.inner.add_show(key, title, year)
    }
    fn add_item(
        &self,
        kind: ItemKind,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, StoreError> {
        self.inner.add_item(kind, title, year)
    }
    fn add_part(&self, item: ItemId, file: FileId, part: u8) -> Result<(), StoreError> {
        self.inner.add_part(item, file, part)
    }
    fn film_for_part(&self, file: FileId, part: u8) -> Result<Option<ItemId>, StoreError> {
        self.inner.film_for_part(file, part)
    }
    fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError> {
        self.inner.enqueue_job(target, priority)
    }
    fn save_beside(&self, file: &BesideFile) -> Result<(), StoreError> {
        self.saw_beside.store(true, Ordering::Relaxed);
        self.inner.save_beside(file)
    }
    fn forget_beside(&self, path: &VPath) -> Result<(), StoreError> {
        self.inner.forget_beside(path)
    }
    fn beside_changed(&self, files: &[FileId]) -> Result<(), StoreError> {
        self.inner.beside_changed(files)
    }
}

impl LibraryStore for InterruptAfterBesideBatch<'_> {
    fn source_folders(&self, source: SourceId) -> Result<Vec<SourceFolder>, StoreError> {
        LibraryStore::source_folders(self.inner, source)
    }
    fn files(&self, source: SourceId) -> Result<Vec<LibraryFile>, StoreError> {
        LibraryStore::files(self.inner, source)
    }
    fn beside_files(&self, source: SourceId) -> Result<Vec<BesideFile>, StoreError> {
        LibraryStore::beside_files(self.inner, source)
    }
    fn write(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn LibraryWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let saw = std::sync::atomic::AtomicBool::new(false);
        let result = LibraryStore::write(self.inner, now, &mut |batch| {
            let wrapped = BesideTrackBatch {
                inner: batch,
                saw_beside: std::sync::atomic::AtomicBool::new(false),
            };
            let res = change(&wrapped);
            if wrapped.saw_beside.load(Ordering::Relaxed) {
                saw.store(true, Ordering::Relaxed);
            }
            res
        });
        if result.is_ok()
            && saw.load(Ordering::Relaxed)
            && !self.fired.swap(true, Ordering::Relaxed)
        {
            self.interrupt.trigger();
        }
        result
    }
}

#[test]
fn an_interrupt_between_batches_is_made_up_for() {
    let db = TestDb::new();
    let mut root = Vec::new();
    let mut media = MemorySource::new();
    for idx in 0..65_u64 {
        let folder = format!("F{idx:02}");
        root.push(folder_entry(&folder));
        media = media.with_dir(
            Some(&folder),
            vec![file_entry(&format!("Film{idx:02} (2020).mkv"), 10, 1)],
        );
    }
    media = media.with_dir(None, root);
    scan_source(db.source, &media, &db.databases, t(10), &Interrupt::new()).unwrap();
    for idx in 0..65_u64 {
        let rel = format!("F{idx:02}/Film{idx:02} (2020).mkv");
        let item = fingerprint_file(&db, &rel, u8::try_from(idx + 1).unwrap());
        match_film(&db, item, 1000 + idx);
    }
    drain_jobs(
        &db,
        &[koma_core::JobKind::Enrich, koma_core::JobKind::Match],
    );

    let mut with_posters = media;
    for idx in 0..65_u64 {
        let folder = format!("F{idx:02}");
        with_posters = with_posters.with_dir(
            Some(&folder),
            vec![
                file_entry(&format!("Film{idx:02} (2020).mkv"), 10, 1),
                file_entry("poster.jpg", 50, 2),
            ],
        );
    }
    let interrupt = Interrupt::new();
    let wrapped = InterruptAfterBesideBatch {
        inner: &db.databases,
        interrupt: interrupt.clone(),
        fired: std::sync::atomic::AtomicBool::new(false),
    };
    let first = scan_source(db.source, &with_posters, &wrapped, t(20), &interrupt).unwrap();
    assert!(!first.complete);
    assert_eq!(db.databases.beside_files(db.source).unwrap().len(), 64);
    let first_jobs = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    assert_eq!(first_jobs.len(), 64);

    let second = scan_source(
        db.source,
        &with_posters,
        &db.databases,
        t(30),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(second.complete);
    assert_eq!(db.databases.beside_files(db.source).unwrap().len(), 65);
    let second_jobs = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    assert_eq!(second_jobs.len(), 1);
}

#[test]
fn a_scan_of_one_folder_forgets_only_there() {
    let db = TestDb::new();
    let base = MemorySource::new()
        .with_dir(None, vec![folder_entry("One"), folder_entry("Two")])
        .with_dir(
            Some("One"),
            vec![
                file_entry("One (2020).mkv", 10, 1),
                file_entry("poster.jpg", 50, 1),
            ],
        )
        .with_dir(
            Some("Two"),
            vec![
                file_entry("Two (2021).mkv", 10, 1),
                file_entry("poster.jpg", 50, 1),
            ],
        );
    scan_source(db.source, &base, &db.databases, t(10), &Interrupt::new()).unwrap();
    let one = match_film(&db, fingerprint_file(&db, "One/One (2020).mkv", 1), 101);
    let two = match_film(&db, fingerprint_file(&db, "Two/Two (2021).mkv", 2), 102);
    drain_jobs(&db, &[koma_core::JobKind::Enrich]);

    // Remove poster only in `One`, and scan only `One`.
    let one_without_poster = base
        .clone()
        .with_dir(Some("One"), vec![file_entry("One (2020).mkv", 10, 1)]);
    scan_folder(
        &db.path("One"),
        &one_without_poster,
        &db.databases,
        t(20),
        &Interrupt::new(),
    )
    .unwrap();
    let kept: Vec<String> = db
        .databases
        .beside_files(db.source)
        .unwrap()
        .into_iter()
        .map(|f| f.path.path().to_owned())
        .collect();
    assert_eq!(kept, vec!["Two/poster.jpg"]);
    let jobs = drain_jobs(&db, &[koma_core::JobKind::Enrich]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].target, JobTarget::Enrich(one));
    let _ = two;

    // Deleting `Two` completely and scanning `Two` forgets `Two/poster.jpg` via check_folder_chain.
    let without_two = MemorySource::new()
        .with_dir(None, vec![folder_entry("One")])
        .with_dir(Some("One"), vec![file_entry("One (2020).mkv", 10, 1)]);
    scan_folder(
        &db.path("Two"),
        &without_two,
        &db.databases,
        t(30),
        &Interrupt::new(),
    )
    .unwrap();
    assert!(db.databases.beside_files(db.source).unwrap().is_empty());
}
