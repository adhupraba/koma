use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use koma_core::fakes::{FakeDetails, FakePictures, FakeProbe, FakeSearch, MemorySource};
use koma_core::{
    DetailsItem, Entry, EntryKind, FileProbe, FileStat, HdrKind, ItemKind, ItemMetadata, JobId,
    JobWrite, MatchItem, MediaTime, NfoHint, ProbeInfo, Saved, SearchCandidate, SourceId, VPath,
};
use koma_db::Databases;
use tempfile::TempDir;

use super::*;
use crate::beside::tests::{Faulty, faulty};
use crate::scan::scan_source;

pub(crate) fn ts(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000 + secs)
}

fn stat(size: u64, secs: u64) -> FileStat {
    FileStat {
        size,
        modified: ts(secs),
    }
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

fn probe_info(hdr: HdrKind) -> ProbeInfo {
    ProbeInfo {
        duration: MediaTime::from_millis(60_000),
        width: Some(1920),
        height: Some(1080),
        video_codec: Some("hevc".to_owned()),
        hdr,
        details_json: None,
    }
}

pub(crate) struct TestDb {
    // Dropped before `_dir` so Windows can remove the temporary directory.
    pub(crate) databases: Databases,
    _dir: TempDir,
    source: SourceId,
}

impl TestDb {
    pub(crate) fn new() -> TestDb {
        let dir = tempfile::tempdir().unwrap();
        let databases = Databases::open(dir.path()).ok().unwrap();
        let source = databases.user().add_source("Local", "/local").unwrap();
        TestDb {
            databases,
            _dir: dir,
            source,
        }
    }

    pub(crate) fn path(&self, p: &str) -> VPath {
        VPath::new(self.source, p).unwrap()
    }

    fn add_film_with_job(
        &self,
        name: &str,
        data: &[u8],
        secs: u64,
        target_kind: JobKind,
    ) -> (FileId, ItemId, Job) {
        let file_stat = stat(data.len() as u64, secs);
        let (file_id, item_id) = self
            .databases
            .write(ts(secs), |batch| {
                let file_id = batch.save_file(&self.path(name), file_stat)?;
                let item_id = batch.add_item(ItemKind::Film, name, Some(2020))?;
                batch.add_part(item_id, file_id, 1)?;
                let target = match target_kind {
                    JobKind::Fingerprint => JobTarget::Fingerprint(file_id),
                    JobKind::Probe => JobTarget::Probe(file_id),
                    JobKind::Match => JobTarget::Match(item_id),
                    JobKind::Enrich => JobTarget::Enrich(item_id),
                };
                batch.enqueue_job(target, job_priority::NORMAL)?;
                Ok((file_id, item_id))
            })
            .unwrap();
        let job = self
            .databases
            .next_job(ts(secs), &[target_kind], None)
            .unwrap()
            .unwrap();
        (file_id, item_id, job)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterFalse {
    None,
    Gone,
    Probe,
    StatChange,
}

/// Wraps a real `Databases` to simulate concurrent file changes (`set_*` returning `false`) or misbehaving
/// `next_job` responses returning unrequested job kinds.
pub(crate) struct InterceptStore<'a> {
    inner: &'a Databases,
    override_next: Mutex<Option<Job>>,
    force_write_false: bool,
    after_false: AfterFalse,
    match_returns_none: bool,
    pre_choose_on_match: Mutex<Option<(ItemId, ItemKey)>>,
    saw_false: AtomicBool,
    details_item_gone: bool,
    after_details_item: Mutex<Option<Hook<'a>>>,
    /// How often details were written.
    pub(crate) saves: AtomicUsize,
    fail_op: Mutex<Option<usize>>,
}

/// Something that happens to the library while a job runs.
type Hook<'a> = Box<dyn FnOnce() + Send + 'a>;

impl<'a> InterceptStore<'a> {
    pub(crate) fn new(inner: &'a Databases) -> InterceptStore<'a> {
        InterceptStore {
            inner,
            override_next: Mutex::new(None),
            force_write_false: false,
            after_false: AfterFalse::None,
            match_returns_none: false,
            pre_choose_on_match: Mutex::new(None),
            saw_false: AtomicBool::new(false),
            details_item_gone: false,
            after_details_item: Mutex::new(None),
            saves: AtomicUsize::new(0),
            fail_op: Mutex::new(None),
        }
    }

    /// Runs `change` once, right after an item was read for its details.
    pub(crate) fn after_details_item(
        self,
        change: impl FnOnce() + Send + 'a,
    ) -> InterceptStore<'a> {
        *self.after_details_item.lock().unwrap() = Some(Box::new(change));
        self
    }

    fn with_forced_false(mut self) -> InterceptStore<'a> {
        self.force_write_false = true;
        self
    }

    fn with_gone_after_false(mut self) -> InterceptStore<'a> {
        self.force_write_false = true;
        self.after_false = AfterFalse::Gone;
        self
    }

    fn with_probe_after_false(mut self) -> InterceptStore<'a> {
        self.force_write_false = true;
        self.after_false = AfterFalse::Probe;
        self
    }

    fn with_stat_change_after_false(mut self) -> InterceptStore<'a> {
        self.force_write_false = true;
        self.after_false = AfterFalse::StatChange;
        self
    }

    fn with_match_returns_none(mut self) -> InterceptStore<'a> {
        self.match_returns_none = true;
        self
    }

    fn with_pre_choose_on_match(self, item: ItemId, key: ItemKey) -> InterceptStore<'a> {
        *self.pre_choose_on_match.lock().unwrap() = Some((item, key));
        self
    }

    fn with_details_item_gone(mut self) -> InterceptStore<'a> {
        self.details_item_gone = true;
        self
    }

    pub(crate) fn with_next_job(self, job: Job) -> InterceptStore<'a> {
        *self.override_next.lock().unwrap() = Some(job);
        self
    }

    pub(crate) fn fail_on_call(&self, n: usize) {
        *self.fail_op.lock().unwrap() = Some(n);
    }

    fn tick(&self) -> Result<(), StoreError> {
        let mut guard = self.fail_op.lock().unwrap();
        if let Some(left) = guard.as_mut() {
            if *left == 1 {
                *guard = None;
                return Err(StoreError::Failed("injected".to_owned()));
            }
            *left = left.saturating_sub(1);
        }
        Ok(())
    }
}

struct InterceptWrite<'a, 's> {
    store: &'a InterceptStore<'s>,
    inner: &'a dyn JobWrite,
    force_false: bool,
}

impl JobStore for InterceptStore<'_> {
    fn playing_item(&self) -> Option<ItemId> {
        self.inner.playing_item()
    }

    fn file(&self, file: FileId) -> Result<Option<LibraryFile>, StoreError> {
        self.tick()?;
        let mut row = JobStore::file(self.inner, file)?;
        if self.saw_false.load(Ordering::Relaxed)
            && let Some(file_row) = row.as_mut()
        {
            match self.after_false {
                AfterFalse::Gone => file_row.gone = true,
                AfterFalse::StatChange => file_row.stat.size += 1,
                AfterFalse::None | AfterFalse::Probe => {}
            }
        }
        Ok(row)
    }

    fn file_probe(&self, file: FileId) -> Result<Option<FileProbe>, StoreError> {
        self.tick()?;
        if self.after_false == AfterFalse::Probe && self.saw_false.load(Ordering::Relaxed) {
            return Ok(Some(FileProbe::Ok(probe_info(HdrKind::Sdr))));
        }
        JobStore::file_probe(self.inner, file)
    }

    fn item_metadata(&self, item: ItemId) -> Result<Option<ItemMetadata>, StoreError> {
        self.tick()?;
        JobStore::item_metadata(self.inner, item)
    }

    fn details_item(&self, item: ItemId) -> Result<Option<DetailsItem>, StoreError> {
        self.tick()?;
        if self.details_item_gone {
            return Ok(None);
        }
        let read = JobStore::details_item(self.inner, item);
        if let Some(change) = self.after_details_item.lock().unwrap().take() {
            change();
        }
        read
    }

    fn folder_is_shared(
        &self,
        item: ItemId,
        source: SourceId,
        folder: Option<&VPath>,
        by_shows: bool,
    ) -> Result<bool, StoreError> {
        self.tick()?;
        JobStore::folder_is_shared(self.inner, item, source, folder, by_shows)
    }

    fn match_item(&self, item: ItemId) -> Result<Option<MatchItem>, StoreError> {
        self.tick()?;
        JobStore::match_item(self.inner, item)
    }

    fn show_episodes_to_match(&self, show: ItemId) -> Result<Vec<(ItemId, u16, u16)>, StoreError> {
        self.tick()?;
        JobStore::show_episodes_to_match(self.inner, show)
    }

    fn next_job(
        &self,
        now: SystemTime,
        kinds: &[JobKind],
        skip_item: Option<ItemId>,
    ) -> Result<Option<Job>, StoreError> {
        self.tick()?;
        if let Some(job) = self.override_next.lock().unwrap().take() {
            return Ok(Some(job));
        }
        JobStore::next_job(self.inner, now, kinds, skip_item)
    }

    fn write_jobs(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn JobWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let force_false = self.force_write_false;
        JobStore::write_jobs(self.inner, now, &mut |batch| {
            let wrapper = InterceptWrite {
                store: self,
                inner: batch,
                force_false,
            };
            change(&wrapper)
        })
    }
}

impl JobWrite for InterceptWrite<'_, '_> {
    fn playing_item(&self) -> Option<ItemId> {
        self.inner.playing_item()
    }

    fn set_fingerprint(
        &self,
        file: FileId,
        stat: FileStat,
        hash: &[u8; 32],
    ) -> Result<bool, StoreError> {
        self.store.tick()?;
        if self.force_false {
            self.store.saw_false.store(true, Ordering::Relaxed);
            return Ok(false);
        }
        self.inner.set_fingerprint(file, stat, hash)
    }

    fn set_probe(
        &self,
        file: FileId,
        stat: FileStat,
        info: &ProbeInfo,
    ) -> Result<bool, StoreError> {
        self.store.tick()?;
        if self.force_false {
            self.store.saw_false.store(true, Ordering::Relaxed);
            return Ok(false);
        }
        self.inner.set_probe(file, stat, info)
    }

    fn set_probe_error(
        &self,
        file: FileId,
        stat: FileStat,
        error: &str,
    ) -> Result<bool, StoreError> {
        self.store.tick()?;
        if self.force_false {
            self.store.saw_false.store(true, Ordering::Relaxed);
            return Ok(false);
        }
        self.inner.set_probe_error(file, stat, error)
    }

    fn set_match(
        &self,
        item: ItemId,
        key: &ItemKey,
        by_user: bool,
    ) -> Result<Option<ItemId>, StoreError> {
        self.store.tick()?;
        if self.store.match_returns_none {
            return Ok(None);
        }
        if let Some((target, chosen_key)) = self.store.pre_choose_on_match.lock().unwrap().take() {
            self.inner.set_match(target, &chosen_key, true)?;
        }
        self.inner.set_match(item, key, by_user)
    }

    fn item_key(&self, item: ItemId) -> Result<Option<ItemKey>, StoreError> {
        self.store.tick()?;
        self.inner.item_key(item)
    }

    fn enqueue_matches_for_file(&self, path: &VPath) -> Result<(), StoreError> {
        self.store.tick()?;
        self.inner.enqueue_matches_for_file(path)
    }

    fn item_is(
        &self,
        item: ItemId,
        key: Option<&ItemKey>,
        state: MatchState,
    ) -> Result<bool, StoreError> {
        self.store.tick()?;
        self.inner.item_is(item, key, state)
    }

    fn save_details(
        &self,
        item: ItemId,
        metadata: &ItemMetadata,
        saved: Saved,
    ) -> Result<(), StoreError> {
        self.store.tick()?;
        self.store.saves.fetch_add(1, Ordering::SeqCst);
        self.inner.save_details(item, metadata, saved)
    }

    fn count_miss(&self, job: JobId) -> Result<(), StoreError> {
        self.store.tick()?;
        self.inner.count_miss(job)
    }

    fn needs_review(&self, item: ItemId) -> Result<(), StoreError> {
        self.store.tick()?;
        self.inner.needs_review(item)
    }

    fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError> {
        self.store.tick()?;
        self.inner.enqueue_job(target, priority)
    }

    fn complete_job(&self, job: JobId) -> Result<(), StoreError> {
        self.store.tick()?;
        self.inner.complete_job(job)
    }

    fn fail_job(
        &self,
        job: JobId,
        expected_attempts: u32,
        not_before: SystemTime,
    ) -> Result<(), StoreError> {
        self.store.tick()?;
        self.inner.fail_job(job, expected_attempts, not_before)
    }
}

/// A `MediaProbe` that triggers the provided `Interrupt` before returning `Interrupted`.
struct InterruptingProbe;

impl MediaProbe for InterruptingProbe {
    fn probe(
        &self,
        _source: &dyn MediaSource,
        _path: &VPath,
        interrupt: &Interrupt,
    ) -> Result<ProbeInfo, ProbeError> {
        interrupt.trigger();
        Err(ProbeError::Source(SourceError::Interrupted))
    }
}

/// A `TitleSearch` that triggers the provided `Interrupt` before returning `Interrupted`.
struct InterruptingSearch;

impl TitleSearch for InterruptingSearch {
    fn search(
        &self,
        _title: &str,
        _year: Option<u16>,
        _kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        interrupt.trigger();
        Err(SearchError::Interrupted)
    }
}

/// A `MediaSource` that triggers the `Interrupt` passed to `open` and returns `Interrupted`.
struct InterruptOnOpenSource;

impl MediaSource for InterruptOnOpenSource {
    fn list_with_stat(
        &self,
        _dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        Err(SourceError::Unavailable)
    }

    fn open(
        &self,
        _path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn koma_core::RandomAccess>, SourceError> {
        interrupt.trigger();
        Err(SourceError::Interrupted)
    }
}

/// A `RandomAccess` that triggers `Interrupt` on its first `read_at`.
struct InterruptOnReadSource;

struct InterruptOnReadStream(Interrupt);

impl koma_core::RandomAccess for InterruptOnReadStream {
    fn read_at(&mut self, _offset: u64, _buf: &mut [u8]) -> Result<usize, SourceError> {
        self.0.trigger();
        Err(SourceError::Interrupted)
    }

    fn size(&self) -> Option<u64> {
        Some(4)
    }
}

impl MediaSource for InterruptOnReadSource {
    fn list_with_stat(
        &self,
        _dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        Err(SourceError::Unavailable)
    }

    fn open(
        &self,
        _path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn koma_core::RandomAccess>, SourceError> {
        Ok(Box::new(InterruptOnReadStream(interrupt)))
    }
}

/// A `MediaSource` whose `open` succeeds with a stream that always fails `read_at`.
struct ReadErrorSource(SourceError);

struct ReadErrorStream(SourceError);

impl koma_core::RandomAccess for ReadErrorStream {
    fn read_at(&mut self, _offset: u64, _buf: &mut [u8]) -> Result<usize, SourceError> {
        Err(self.0)
    }

    fn size(&self) -> Option<u64> {
        Some(4)
    }
}

impl MediaSource for ReadErrorSource {
    fn list_with_stat(
        &self,
        _dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        Err(SourceError::Unavailable)
    }

    fn open(
        &self,
        _path: &VPath,
        _interrupt: Interrupt,
    ) -> Result<Box<dyn koma_core::RandomAccess>, SourceError> {
        Ok(Box::new(ReadErrorStream(self.0)))
    }
}

fn no_source<'a>(_: SourceId) -> Option<&'a dyn MediaSource> {
    None
}

#[test]
fn backoff_delay_doubles_and_caps_at_one_hour() {
    let expected = [
        5, 10, 20, 40, 80, 160, 320, 640, 1280, 2560, 3600, 3600, 3600,
    ];
    for (attempt, secs) in expected.into_iter().enumerate() {
        assert_eq!(
            backoff_delay(u32::try_from(attempt).unwrap()),
            Duration::from_secs(secs),
            "attempt={attempt}"
        );
    }
    assert_eq!(backoff_delay(64), LONGEST_WAIT);
    assert_eq!(backoff_delay(u32::MAX), LONGEST_WAIT);
}

fn probe_fixture() -> (MemorySource, FakeProbe, FakeSearch) {
    let film_bytes = b"glass-harbour-content".to_vec();
    let ep_bytes = b"signal-s01e01-content".to_vec();
    let other_bytes = b"random-clip-content".to_vec();
    let source = MemorySource::new()
        .with_dir(
            None,
            vec![
                file_entry("Glass Harbour (1994).mkv", film_bytes.len() as u64, 1),
                file_entry("clip.mkv", other_bytes.len() as u64, 1),
                (
                    Entry {
                        name: "Signal".to_owned(),
                        kind: EntryKind::Folder,
                    },
                    None,
                ),
            ],
        )
        .with_dir(
            Some("Signal"),
            vec![file_entry(
                "Signal (2020) S01E01.mkv",
                ep_bytes.len() as u64,
                1,
            )],
        )
        .with_file("Glass Harbour (1994).mkv", film_bytes)
        .with_file("Signal/Signal (2020) S01E01.mkv", ep_bytes)
        .with_file("clip.mkv", other_bytes);
    let probe = FakeProbe::new()
        .with_probe("Glass Harbour (1994).mkv", probe_info(HdrKind::Hdr10))
        .with_probe("Signal/Signal (2020) S01E01.mkv", probe_info(HdrKind::Sdr))
        .with_probe("clip.mkv", probe_info(HdrKind::Hlg));
    let search = FakeSearch::new()
        .with_results(
            "Glass Harbour",
            Some(1994),
            SearchKind::Film,
            vec![
                SearchCandidate {
                    key: ItemKey::movie(6),
                    title: "Glass Harbour".to_owned(),
                    original_title: None,
                    year: Some(1961),
                    kind: SearchKind::Film,
                },
                SearchCandidate {
                    key: ItemKey::movie(7),
                    title: "Glass Harbour".to_owned(),
                    original_title: None,
                    year: Some(1994),
                    kind: SearchKind::Film,
                },
            ],
        )
        .with_results(
            "Signal",
            Some(2020),
            SearchKind::Show,
            vec![SearchCandidate {
                key: ItemKey::show(50),
                title: "Signal".to_owned(),
                original_title: None,
                year: Some(2020),
                kind: SearchKind::Show,
            }],
        );
    (source, probe, search)
}

#[test]
fn end_to_end_scan_fingerprint_probe_and_match_pipeline() {
    let db = TestDb::new();
    let (source, probe, search) = probe_fixture();

    let report = scan_source(db.source, &source, &db.databases, ts(1), &Interrupt::new()).unwrap();
    assert_eq!(report.added, 3);

    let source_lookup = |id: SourceId| (id == db.source).then_some(&source as &dyn MediaSource);
    let services = JobServices {
        source: &source_lookup,
        probe: Some(&probe),
        search: Some(&search),
        enrich: None,
    };
    let run = run_ready_jobs(&db.databases, &services, ts(2), 20, &Interrupt::new()).unwrap();
    assert_eq!(run.deferred, 0);
    assert!(!run.interrupted);
    assert!(run.completed >= 9);

    let files = db.databases.files(db.source).unwrap();
    assert!(files.iter().all(|f| f.fingerprinted));
    for f in &files {
        assert!(matches!(
            db.databases.file_probe(f.id),
            Ok(Some(FileProbe::Ok(_)))
        ));
    }
    // Alphabetical walk: Glass Harbour (item 1), Signal show (item 2), S01E01 (item 3), clip.mkv (item 4).
    assert_eq!(
        db.databases.match_item(ItemId(1)).unwrap().unwrap().key,
        Some(ItemKey::movie(7))
    );
    assert_eq!(
        db.databases.match_item(ItemId(2)).unwrap().unwrap().key,
        Some(ItemKey::show(50))
    );
    assert_eq!(
        db.databases.match_item(ItemId(3)).unwrap().unwrap().key,
        Some(ItemKey::episode(50, 1, 1))
    );
    assert_eq!(
        db.databases.match_item(ItemId(4)).unwrap().unwrap().state,
        MatchState::None
    );
}

#[test]
// A list of cases, each with its own services; the lines are mostly those literals.
#[allow(clippy::too_many_lines)]
fn fingerprint_worker_handles_missing_offline_error_interrupt_and_stale_cases() {
    let db = TestDb::new();
    let (file_ok, _, job_gone) = db.add_film_with_job("gone.mkv", b"1234", 1, JobKind::Fingerprint);
    let (_, _, _) = db.add_film_with_job("empty.mkv", b"", 1, JobKind::Fingerprint);
    let (file_miss, _, job_miss) =
        db.add_film_with_job("miss.mkv", b"1234", 1, JobKind::Fingerprint);
    let _ = (job_gone, job_miss);

    // Delete/mark gone and drop target row to verify stale jobs complete cleanly.
    db.databases
        .write(ts(2), |batch| {
            batch.file_gone(file_ok)?;
            batch.enqueue_job(JobTarget::Fingerprint(FileId(999)), job_priority::NORMAL)
        })
        .unwrap();

    let source = MemorySource::new().with_file("miss.mkv", b"12".to_vec());
    let source_lookup = |id: SourceId| (id == db.source).then_some(&source as &dyn MediaSource);
    let services = JobServices {
        source: &source_lookup,
        probe: None,
        search: None,
        enrich: None,
    };

    let r = run_ready_jobs(&db.databases, &services, ts(3), 10, &Interrupt::new()).unwrap();
    // gone, empty, missing row (999) complete; miss (size mismatch -> Ok(None)) defers for 5 seconds.
    assert_eq!(r.completed, 3);
    assert_eq!(r.deferred, 1);
    assert_eq!(
        db.databases.next_job(
            ts(3) + Duration::from_secs(4),
            &[JobKind::Fingerprint],
            None
        ),
        Ok(None)
    );
    let retried = db
        .databases
        .next_job(
            ts(3) + Duration::from_secs(5),
            &[JobKind::Fingerprint],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(retried.target, JobTarget::Fingerprint(file_miss));
    assert_eq!(retried.attempts, 1);
    assert_eq!(retried.not_before, ts(3) + Duration::from_secs(5));

    // Offline source defers without dropping.
    let offline = JobServices {
        source: &no_source,
        probe: None,
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &offline, ts(10), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Fingerprint(file_miss)))
    );

    // open() returning SourceError::NotFound defers.
    let empty_src = MemorySource::new();
    let empty_lookup = |id: SourceId| (id == db.source).then_some(&empty_src as &dyn MediaSource);
    let empty_services = JobServices {
        source: &empty_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &empty_services, ts(100), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Fingerprint(file_miss)))
    );

    // read_at() returning IO error defers.
    let err_src = ReadErrorSource(SourceError::TimedOut);
    let err_lookup = |id: SourceId| (id == db.source).then_some(&err_src as &dyn MediaSource);
    let err_services = JobServices {
        source: &err_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &err_services, ts(200), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Fingerprint(file_miss)))
    );
}

#[test]
fn fingerprint_worker_handles_interrupts_and_stale_write() {
    let db = TestDb::new();
    let (file_miss, _, _) = db.add_film_with_job("miss.mkv", b"1234", 1, JobKind::Fingerprint);

    // open() Interrupted and read_at() Interrupted leave job ready without incrementing attempts.
    let open_int = InterruptOnOpenSource;
    let open_lookup = |id: SourceId| (id == db.source).then_some(&open_int as &dyn MediaSource);
    let open_services = JobServices {
        source: &open_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &open_services, ts(500), &Interrupt::new()),
        Ok(StepOutcome::Interrupted(JobTarget::Fingerprint(file_miss)))
    );
    let after_open_int = db
        .databases
        .next_job(ts(500), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(after_open_int.attempts, 0);
    assert!(after_open_int.not_before <= ts(500));
    let read_int = InterruptOnReadSource;
    let read_lookup = |id: SourceId| (id == db.source).then_some(&read_int as &dyn MediaSource);
    let read_services = JobServices {
        source: &read_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let report =
        run_ready_jobs(&db.databases, &read_services, ts(500), 5, &Interrupt::new()).unwrap();
    assert!(report.interrupted);
    assert_eq!(report.deferred, 0);
    let after_read_int = db
        .databases
        .next_job(ts(500), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(after_read_int.attempts, 0);
    assert!(after_read_int.not_before <= ts(500));

    // Pre-triggered interrupt returns Idle from run_next_job and interrupted: true from run_ready_jobs.
    let pre = Interrupt::new();
    pre.trigger();
    assert_eq!(
        run_next_job(&db.databases, &read_services, ts(500), &pre),
        Ok(StepOutcome::Idle)
    );
    let pre_report = run_ready_jobs(&db.databases, &read_services, ts(500), 5, &pre).unwrap();
    assert!(pre_report.interrupted);
    assert_eq!((pre_report.completed, pre_report.deferred), (0, 0));

    // Concurrent stat change (set_fingerprint returns false) defers when file is still live.
    let valid_src = MemorySource::new().with_file("miss.mkv", b"1234".to_vec());
    let valid_lookup = |id: SourceId| (id == db.source).then_some(&valid_src as &dyn MediaSource);
    let valid_services = JobServices {
        source: &valid_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let intercept = InterceptStore::new(&db.databases).with_forced_false();
    assert_eq!(
        run_next_job(&intercept, &valid_services, ts(500), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Fingerprint(file_miss)))
    );
}

#[test]
fn probe_worker_handles_success_unreadable_transient_offline_interrupt_and_stale() {
    let db = TestDb::new();
    let (file_ok, _, _) = db.add_film_with_job("ok.mkv", b"1234", 1, JobKind::Probe);
    let (file_bad, _, _) = db.add_film_with_job("bad.mkv", b"1234", 1, JobKind::Probe);
    let (file_done, _, _) = db.add_film_with_job("done.mkv", b"1234", 1, JobKind::Probe);
    let (file_removed, _, _) = db.add_film_with_job("gone.mkv", b"1234", 1, JobKind::Probe);
    let (file_tmp, _, _) = db.add_film_with_job("tmp.mkv", b"1234", 1, JobKind::Probe);
    db.databases
        .write(ts(1), |batch| {
            batch.set_probe(file_done, stat(4, 1), &probe_info(HdrKind::Sdr))?;
            batch.file_gone(file_removed)?;
            batch.enqueue_job(JobTarget::Probe(FileId(999)), job_priority::NORMAL)
        })
        .unwrap();

    let source = MemorySource::new();
    let source_lookup = |id: SourceId| (id == db.source).then_some(&source as &dyn MediaSource);
    let probe = FakeProbe::new()
        .with_probe("ok.mkv", probe_info(HdrKind::Hdr10))
        .with_error("bad.mkv", ProbeError::Unreadable("corrupt".to_owned()))
        .with_error("tmp.mkv", ProbeError::Source(SourceError::TimedOut));
    let services = JobServices {
        source: &source_lookup,
        probe: Some(&probe),
        search: None,
        enrich: None,
    };

    let report = run_ready_jobs(&db.databases, &services, ts(2), 10, &Interrupt::new()).unwrap();
    assert_eq!(report.completed, 5);
    assert_eq!(report.deferred, 1);
    assert!(!report.interrupted);
    assert_eq!(
        db.databases.file_probe(file_ok),
        Ok(Some(FileProbe::Ok(probe_info(HdrKind::Hdr10))))
    );
    assert_eq!(
        db.databases.file_probe(file_bad),
        Ok(Some(FileProbe::Failed("corrupt".to_owned())))
    );

    // Offline source defers probe.
    let offline = JobServices {
        source: &no_source,
        probe: Some(&probe),
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &offline, ts(10), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Probe(file_tmp)))
    );
}

#[test]
fn probe_worker_handles_interrupt_and_stale_writes() {
    let db = TestDb::new();
    let (file_tmp, _, _) = db.add_film_with_job("tmp.mkv", b"1234", 1, JobKind::Probe);
    let source = MemorySource::new();
    let source_lookup = |id: SourceId| (id == db.source).then_some(&source as &dyn MediaSource);

    // Interrupted probe leaves job ready.
    let int_services = JobServices {
        source: &source_lookup,
        probe: Some(&InterruptingProbe),
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &int_services, ts(100), &Interrupt::new()),
        Ok(StepOutcome::Interrupted(JobTarget::Probe(file_tmp)))
    );

    // Concurrent stat change on set_probe / set_probe_error defers when still live.
    let intercept = InterceptStore::new(&db.databases).with_forced_false();
    let ok_probe = FakeProbe::new().with_probe("tmp.mkv", probe_info(HdrKind::Sdr));
    let ok_services = JobServices {
        source: &source_lookup,
        probe: Some(&ok_probe),
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&intercept, &ok_services, ts(100), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Probe(file_tmp)))
    );
    let bad_probe =
        FakeProbe::new().with_error("tmp.mkv", ProbeError::Unreadable("bad".to_owned()));
    let bad_services = JobServices {
        source: &source_lookup,
        probe: Some(&bad_probe),
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&intercept, &bad_services, ts(200), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Probe(file_tmp)))
    );
}

fn match_fixture_search() -> FakeSearch {
    FakeSearch::new()
        .with_results(
            "Dup",
            Some(2020),
            SearchKind::Film,
            vec![
                SearchCandidate {
                    key: ItemKey::movie(10),
                    title: "Dup".to_owned(),
                    original_title: None,
                    year: Some(2020),
                    kind: SearchKind::Film,
                },
                SearchCandidate {
                    key: ItemKey::movie(10),
                    title: "Dup".to_owned(),
                    original_title: None,
                    year: Some(2020),
                    kind: SearchKind::Film,
                },
            ],
        )
        .with_results(
            "Flip",
            Some(2020),
            SearchKind::Film,
            vec![SearchCandidate {
                key: ItemKey::show(20),
                title: "Flip".to_owned(),
                original_title: None,
                year: Some(2020),
                kind: SearchKind::Show,
            }],
        )
        .with_error(
            "Err",
            Some(2020),
            SearchKind::Film,
            SearchError::RateLimited,
        )
        .with_results(
            "Beacon",
            Some(2021),
            SearchKind::Show,
            vec![SearchCandidate {
                key: ItemKey::show(77),
                title: "Beacon".to_owned(),
                original_title: None,
                year: Some(2021),
                kind: SearchKind::Show,
            }],
        )
}

#[test]
fn match_worker_deduplicates_handles_review_and_errors() {
    let db = TestDb::new();
    let (_, film_dup, _) = db.add_film_with_job("Dup", b"1", 1, JobKind::Match);
    let (_, film_empty, _) = db.add_film_with_job("Empty", b"1", 1, JobKind::Match);
    let (_, film_matched, _) = db.add_film_with_job("Matched", b"1", 1, JobKind::Match);
    let (_, film_err, _) = db.add_film_with_job("Err", b"1", 1, JobKind::Match);
    let (_, film_kind_flip, _) = db.add_film_with_job("Flip", b"1", 1, JobKind::Match);
    let other_id = db
        .databases
        .write(ts(1), |batch| {
            batch.set_match(film_matched, &ItemKey::movie(100), false)?;
            let other = batch.add_item(ItemKind::Other, "clip.mkv", None)?;
            batch.enqueue_job(JobTarget::Match(other), job_priority::NORMAL)?;
            batch.enqueue_job(JobTarget::Match(ItemId(999)), job_priority::NORMAL)?;
            Ok(other)
        })
        .unwrap();
    let search = match_fixture_search();
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    let report = run_ready_jobs(&db.databases, &services, ts(2), 20, &Interrupt::new()).unwrap();
    assert_eq!(report.deferred, 1);
    assert!(!report.interrupted);
    assert_eq!(
        db.databases.match_item(film_dup).unwrap().unwrap().key,
        Some(ItemKey::movie(10))
    );
    assert_eq!(
        db.databases.match_item(film_matched).unwrap().unwrap().key,
        Some(ItemKey::movie(100))
    );
    assert_eq!(
        db.databases.match_item(film_empty).unwrap().unwrap().state,
        MatchState::Review
    );
    assert_eq!(
        db.databases
            .match_item(film_kind_flip)
            .unwrap()
            .unwrap()
            .state,
        MatchState::Review
    );
    assert_eq!(
        db.databases.match_item(other_id).unwrap().unwrap().state,
        MatchState::None
    );
    let int_search = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&InterruptingSearch),
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &int_search, ts(100), &Interrupt::new()),
        Ok(StepOutcome::Interrupted(JobTarget::Match(film_err)))
    );
}

fn episode_item(
    batch: &koma_db::LibraryBatch<'_>,
    show: ItemId,
    season: Option<u16>,
    episode: u16,
    name: &str,
) -> Result<ItemId, koma_db::DbError> {
    batch.add_item(
        ItemKind::Episode {
            show,
            season,
            episode,
        },
        name,
        None,
    )
}

#[test]
fn match_worker_handles_episodes_and_playback_policy() {
    let db = TestDb::new();
    let (show_id, ep_playing, ep_sibling, ep_noseason, ep_review_parent) = db
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            let ep_playing = episode_item(batch, show, Some(1), 1, "ep1")?;
            let ep_sibling = episode_item(batch, show, Some(1), 2, "ep2")?;
            let ep_noseason = episode_item(batch, show, None, 3, "ep3")?;
            batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            batch.enqueue_job(JobTarget::Match(ep_noseason), job_priority::NORMAL)?;
            batch.enqueue_job(JobTarget::Fingerprint(FileId(1)), job_priority::VISIBLE)?;
            batch.enqueue_job(JobTarget::Probe(FileId(1)), job_priority::VISIBLE)?;
            let rev_show =
                batch.add_show(&ItemKey::unmatched_show("fog", None).unwrap(), "Fog", None)?;
            batch.needs_review(rev_show)?;
            let ep_rev = episode_item(batch, rev_show, Some(1), 1, "fog ep1")?;
            batch.enqueue_job(JobTarget::Match(ep_rev), job_priority::NORMAL)?;
            Ok((show, ep_playing, ep_sibling, ep_noseason, ep_rev))
        })
        .unwrap();

    let search = match_fixture_search();
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    db.databases.set_playing(Some(ep_playing)).unwrap();
    let report = run_ready_jobs(&db.databases, &services, ts(2), 30, &Interrupt::new()).unwrap();
    assert_eq!(report.deferred, 0);
    let state_of = |id| db.databases.match_item(id).unwrap().unwrap().state;
    let key_of = |id| db.databases.match_item(id).unwrap().unwrap().key;
    assert_eq!(state_of(ep_review_parent), MatchState::None);
    assert_eq!(key_of(show_id), Some(ItemKey::show(77)));
    assert_eq!(key_of(ep_sibling), Some(ItemKey::episode(77, 1, 2)));
    assert_eq!(key_of(ep_playing), None);
    assert_eq!(key_of(ep_noseason), None);
    assert!(
        db.databases
            .next_job(ts(2), &[JobKind::Fingerprint], None)
            .unwrap()
            .is_some()
    );
    assert!(
        db.databases
            .next_job(ts(2), &[JobKind::Probe], None)
            .unwrap()
            .is_some()
    );
    let ep_playing_job = db
        .databases
        .next_job(ts(2), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(ep_playing_job.target, JobTarget::Match(ep_playing));
    assert_eq!(ep_playing_job.priority, job_priority::NORMAL);
    db.databases.set_playing(None).unwrap();
    let after = run_ready_jobs(&db.databases, &services, ts(2), 10, &Interrupt::new()).unwrap();
    assert_eq!(after.deferred, 0);
    assert_eq!(key_of(ep_playing), Some(ItemKey::episode(77, 1, 1)));
    let no_search = JobServices {
        source: &no_source,
        probe: None,
        search: None,
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &no_search, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Idle)
    );
}

/// A job as a store that ignores what was asked for might give it.
fn any_job(id: i64, target: JobTarget) -> Job {
    Job {
        id: JobId(id),
        target,
        priority: 0,
        attempts: 0,
        misses: 0,
        not_before: UNIX_EPOCH,
    }
}

#[test]
fn runner_handles_unrequested_kinds_and_max_jobs_limit() {
    let db = TestDb::new();
    let services_no_opt = JobServices {
        source: &no_source,
        probe: None,
        search: None,
        enrich: None,
    };
    let fake_probe =
        InterceptStore::new(&db.databases).with_next_job(any_job(1, JobTarget::Probe(FileId(1))));
    assert_eq!(
        run_next_job(&fake_probe, &services_no_opt, ts(1), &Interrupt::new()),
        Ok(StepOutcome::Idle)
    );
    let fake_match =
        InterceptStore::new(&db.databases).with_next_job(any_job(2, JobTarget::Match(ItemId(1))));
    assert_eq!(
        run_next_job(&fake_match, &services_no_opt, ts(1), &Interrupt::new()),
        Ok(StepOutcome::Idle)
    );
    // Defense-in-depth playback guards even if a store ignores `kinds` or `skip_item`.
    let src = MemorySource::new();
    let src_lookup = |id: SourceId| (id == db.source).then_some(&src as &dyn MediaSource);
    let ok_probe = FakeProbe::new();
    let ok_search = FakeSearch::new();
    let all_services = JobServices {
        source: &src_lookup,
        probe: Some(&ok_probe),
        search: Some(&ok_search),
        enrich: None,
    };
    db.databases.set_playing(Some(ItemId(7))).unwrap();
    for target in [
        JobTarget::Fingerprint(FileId(1)),
        JobTarget::Probe(FileId(1)),
        JobTarget::Match(ItemId(7)),
        JobTarget::Enrich(ItemId(1)),
    ] {
        let misbehaving = InterceptStore::new(&db.databases).with_next_job(any_job(3, target));
        assert_eq!(
            run_next_job(&misbehaving, &all_services, ts(1), &Interrupt::new()),
            Ok(StepOutcome::Idle)
        );
    }

    // max_jobs caps work even when more jobs are ready.
    db.databases.set_playing(None).unwrap();
    db.databases
        .write(ts(1), |batch| {
            batch.enqueue_job(JobTarget::Fingerprint(FileId(10)), 0)?;
            batch.enqueue_job(JobTarget::Fingerprint(FileId(11)), 0)
        })
        .unwrap();
    let capped =
        run_ready_jobs(&db.databases, &services_no_opt, ts(1), 1, &Interrupt::new()).unwrap();
    assert_eq!(capped.completed, 1);
    assert!(
        db.databases
            .next_job(ts(1), &[JobKind::Fingerprint], None)
            .unwrap()
            .is_some()
    );
}

#[test]
fn show_matched_to_non_tmdb_key_completes_without_episode_propagation() {
    let db = TestDb::new();
    let (show, ep) = db
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("custom", Some(2022)).unwrap(),
                "Custom",
                Some(2022),
            )?;
            let ep = batch.add_item(
                ItemKind::Episode {
                    show,
                    season: Some(1),
                    episode: 1,
                },
                "ep1",
                None,
            )?;
            batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            Ok((show, ep))
        })
        .unwrap();
    let search = FakeSearch::new().with_results(
        "Custom",
        Some(2022),
        SearchKind::Show,
        vec![SearchCandidate {
            key: ItemKey::stored("other:show:1".to_owned()),
            title: "Custom".to_owned(),
            original_title: None,
            year: Some(2022),
            kind: SearchKind::Show,
        }],
    );
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(show)))
    );
    assert_eq!(
        db.databases.match_item(show).unwrap().unwrap().key,
        Some(ItemKey::stored("other:show:1".to_owned()))
    );
    let ep_row = db.databases.match_item(ep).unwrap().unwrap();
    assert_eq!(ep_row.key, None);
    assert_eq!(ep_row.state, MatchState::None);
}

fn single_film_source(name: &str, payload: &[u8], secs: u64) -> MemorySource {
    MemorySource::new()
        .with_dir(None, vec![file_entry(name, payload.len() as u64, secs)])
        .with_file(name, payload.to_vec())
}

fn glass_harbour_search() -> FakeSearch {
    FakeSearch::new().with_results(
        "Glass Harbour",
        Some(1994),
        SearchKind::Film,
        vec![SearchCandidate {
            key: ItemKey::movie(7),
            title: "Glass Harbour".to_owned(),
            original_title: None,
            year: Some(1994),
            kind: SearchKind::Film,
        }],
    )
}

#[test]
fn rename_during_playback_preserves_watch_history_and_copy_joins() {
    let db = TestDb::new();
    let payload = b"shared-film-bytes";
    let search = glass_harbour_search();
    let run =
        |src: &MemorySource, search: Option<&FakeSearch>, playing: Option<ItemId>, at: u64| {
            db.databases.set_playing(playing).unwrap();
            let lookup = |id: SourceId| (id == db.source).then_some(src as &dyn MediaSource);
            let svc = JobServices {
                source: &lookup,
                probe: None,
                search: search.map(|s| s as &dyn TitleSearch),
                enrich: None,
            };
            run_ready_jobs(&db.databases, &svc, ts(at), 10, &Interrupt::new()).unwrap()
        };
    let src_v1 = single_film_source("Glass Harbour (1994).mkv", payload, 1);
    scan_source(db.source, &src_v1, &db.databases, ts(1), &Interrupt::new()).unwrap();
    run(&src_v1, None, None, 2);
    let marked = db.databases.set_watched(ItemId(1), true).unwrap();
    assert_eq!(marked.marked(), 1);
    if let Some(old_job) = db
        .databases
        .next_job(ts(2), &[JobKind::Match], None)
        .unwrap()
    {
        db.databases
            .write(ts(2), |batch| batch.complete_job(old_job.id))
            .unwrap();
    }

    // Rename file; while playback pauses Fingerprint, Match must not run before Fingerprint.
    let src_v2 = single_film_source("Glass Harbour (1994) [Bluray].mkv", payload, 2);
    scan_source(db.source, &src_v2, &db.databases, ts(3), &Interrupt::new()).unwrap();
    let paused = run(&src_v2, Some(&search), Some(ItemId(99)), 4);
    assert_eq!((paused.completed, paused.deferred), (0, 0));

    // Once playback stops, Fingerprint runs first, reconciles the moved file, queues Match, and watch history moves.
    run(&src_v2, Some(&search), None, 5);
    assert!(
        db.databases
            .user()
            .item_state(&ItemKey::movie(7))
            .unwrap()
            .watched
    );

    // Scanning a duplicate copy joins the already-matched film instead of creating a competing Match job.
    let src_v3 = src_v2
        .with_dir(
            None,
            vec![
                file_entry("Glass Harbour (1994) [Bluray].mkv", payload.len() as u64, 2),
                file_entry("Copy Film (2001).mkv", payload.len() as u64, 3),
            ],
        )
        .with_file("Copy Film (2001).mkv", payload.to_vec());
    scan_source(db.source, &src_v3, &db.databases, ts(6), &Interrupt::new()).unwrap();
    assert_eq!(run(&src_v3, Some(&search), None, 7).deferred, 0);
    assert_eq!(db.databases.item_files(ItemId(2)).unwrap().len(), 2);
}

#[test]
fn match_worker_uses_effective_show_key_and_skips_deleted_show() {
    let db = TestDb::new();
    let (show, ep) = db
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            let ep = episode_item(batch, show, Some(1), 2, "ep2")?;
            batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            Ok((show, ep))
        })
        .unwrap();
    let search = FakeSearch::new().with_results(
        "Beacon",
        Some(2021),
        SearchKind::Show,
        vec![SearchCandidate {
            key: ItemKey::stored("other:show:5".to_owned()),
            title: "Beacon".to_owned(),
            original_title: None,
            year: Some(2021),
            kind: SearchKind::Show,
        }],
    );
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    // Simulate Fix Match setting `tmdb:show:999` while search returns non-TMDB `other:show:5`.
    let intercept =
        InterceptStore::new(&db.databases).with_pre_choose_on_match(show, ItemKey::show(999));
    assert_eq!(
        run_next_job(&intercept, &services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(show)))
    );
    assert_eq!(
        db.databases.match_item(show).unwrap().unwrap().key,
        Some(ItemKey::show(999))
    );
    assert_eq!(
        db.databases.match_item(ep).unwrap().unwrap().key,
        Some(ItemKey::episode(999, 1, 2))
    );

    // Concurrent deletion (`set_match` returns `None`) skips episode propagation and enqueueing.
    let db2 = TestDb::new();
    let (show2, ep2) = db2
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            let ep = episode_item(batch, show, Some(1), 1, "ep1")?;
            batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            Ok((show, ep))
        })
        .unwrap();
    let beacon_search = match_fixture_search();
    let beacon_services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&beacon_search),
        enrich: None,
    };
    let deleted = InterceptStore::new(&db2.databases).with_match_returns_none();
    db2.databases.set_playing(Some(ep2)).unwrap();
    assert_eq!(
        run_next_job(&deleted, &beacon_services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(show2)))
    );
    assert_eq!(db2.databases.match_item(ep2).unwrap().unwrap().key, None);
    assert_eq!(
        db2.databases
            .next_job(ts(2), &[JobKind::Match], None)
            .unwrap(),
        None
    );
}

#[test]
fn match_worker_skips_propagation_when_chosen_show_is_non_tmdb() {
    let db = TestDb::new();
    let (show, ep) = db
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            let ep = episode_item(batch, show, Some(1), 1, "ep1")?;
            batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            Ok((show, ep))
        })
        .unwrap();
    let beacon_search = match_fixture_search();
    let beacon_services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&beacon_search),
        enrich: None,
    };
    let non_tmdb_chosen = InterceptStore::new(&db.databases)
        .with_pre_choose_on_match(show, ItemKey::stored("other:show:5".to_owned()));
    assert_eq!(
        run_next_job(&non_tmdb_chosen, &beacon_services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(show)))
    );
    let ep_row = db.databases.match_item(ep).unwrap().unwrap();
    assert_eq!(ep_row.key, None);
    assert_eq!(ep_row.state, MatchState::None);
}

struct TriggerOnSearch;

impl TitleSearch for TriggerOnSearch {
    fn search(
        &self,
        _title: &str,
        _year: Option<u16>,
        _kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        interrupt.trigger();
        Ok(Vec::new())
    }
}

#[test]
fn run_ready_jobs_reports_interrupted_between_jobs() {
    let db = TestDb::new();
    let _ = db.add_film_with_job("First", b"1", 1, JobKind::Match);
    let _ = db.add_film_with_job("Second", b"2", 1, JobKind::Match);
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&TriggerOnSearch),
        enrich: None,
    };
    let report = run_ready_jobs(&db.databases, &services, ts(2), 5, &Interrupt::new()).unwrap();
    assert_eq!(
        report,
        RunReport {
            completed: 1,
            deferred: 0,
            interrupted: true,
        }
    );
}

#[test]
fn probe_completes_when_already_probed_and_stat_change_preserves_backoff_reset() {
    let db = TestDb::new();
    let (probe_file, _, _) = db.add_film_with_job("p.mkv", b"1234", 1, JobKind::Probe);
    let src = MemorySource::new().with_file("p.mkv", b"1234".to_vec());
    let src_lookup = |id: SourceId| (id == db.source).then_some(&src as &dyn MediaSource);
    let ok_probe = FakeProbe::new().with_probe("p.mkv", probe_info(HdrKind::Sdr));
    let probe_services = JobServices {
        source: &src_lookup,
        probe: Some(&ok_probe),
        search: None,
        enrich: None,
    };
    let already_probed = InterceptStore::new(&db.databases).with_probe_after_false();
    assert_eq!(
        run_next_job(&already_probed, &probe_services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Probe(probe_file)))
    );
    assert_eq!(
        db.databases
            .next_job(ts(2), &[JobKind::Probe], None)
            .unwrap(),
        None
    );

    // When `current.stat != original_stat`, `fail_job` is NOT called so `jobs_file_changed`'s reset survives.
    let db2 = TestDb::new();
    let (fp_file, _, _) = db2.add_film_with_job("f.mkv", b"1234", 1, JobKind::Fingerprint);
    let fp_src = MemorySource::new().with_file("f.mkv", b"1234".to_vec());
    let fp_lookup = |id: SourceId| (id == db2.source).then_some(&fp_src as &dyn MediaSource);
    let fp_services = JobServices {
        source: &fp_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let changed = InterceptStore::new(&db2.databases).with_stat_change_after_false();
    assert_eq!(
        run_next_job(&changed, &fp_services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Fingerprint(fp_file)))
    );
    let job = db2
        .databases
        .next_job(ts(2), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(job.attempts, 0);
    assert!(job.not_before <= ts(2));
}

#[test]
fn episode_job_enqueues_unmatched_show_job_at_same_priority() {
    let db = TestDb::new();
    let (show, ep) = db
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("aurora", Some(2023)).unwrap(),
                "Aurora",
                Some(2023),
            )?;
            let ep = batch.add_item(
                ItemKind::Episode {
                    show,
                    season: Some(1),
                    episode: 1,
                },
                "ep1",
                None,
            )?;
            batch.enqueue_job(JobTarget::Match(ep), job_priority::VISIBLE)?;
            Ok((show, ep))
        })
        .unwrap();
    let search = FakeSearch::new();
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(ep)))
    );
    let show_job = db
        .databases
        .next_job(ts(2), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(show_job.target, JobTarget::Match(show));
    assert_eq!(show_job.priority, job_priority::VISIBLE);
}

fn sweep_errors(
    services: &JobServices<'_>,
    playing: Option<ItemId>,
    max_calls: usize,
    setup: impl Fn(&TestDb),
) {
    let mut saw_err = false;
    let mut saw_ok = false;
    for call in 1..=max_calls {
        let db = TestDb::new();
        setup(&db);
        db.databases.set_playing(playing).unwrap();
        let intercept = InterceptStore::new(&db.databases);
        intercept.fail_on_call(call);
        match run_ready_jobs(&intercept, services, ts(2), 1, &Interrupt::new()) {
            Ok(_) => saw_ok = true,
            Err(_) => saw_err = true,
        }
    }
    assert!(saw_err && saw_ok);
}

#[test]
fn stale_gone_file_completes_and_file_worker_errors_propagate() {
    let db = TestDb::new();
    let (file_id, _, _) = db.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Fingerprint);
    let src = MemorySource::new().with_file("stale.mkv", b"1234".to_vec());
    let src_lookup = |id: SourceId| (id == db.source).then_some(&src as &dyn MediaSource);
    let fp_services = JobServices {
        source: &src_lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let gone_after = InterceptStore::new(&db.databases).with_gone_after_false();
    assert_eq!(
        run_next_job(&gone_after, &fp_services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Fingerprint(file_id)))
    );
    // Cover error propagation inside finish_file_write, complete_job and enqueue_matches_for_file.
    let mut saw_err = false;
    let mut saw_ok = false;
    for call in 1..=8 {
        let d = TestDb::new();
        let _ = d.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Fingerprint);
        let intercept = InterceptStore::new(&d.databases).with_gone_after_false();
        intercept.fail_on_call(call);
        match run_next_job(&intercept, &fp_services, ts(2), &Interrupt::new()) {
            Ok(_) => saw_ok = true,
            Err(_) => saw_err = true,
        }
    }
    assert!(saw_err && saw_ok);

    let offline = JobServices {
        source: &no_source,
        probe: None,
        search: None,
        enrich: None,
    };
    let ok_probe = FakeProbe::new().with_probe("stale.mkv", probe_info(HdrKind::Sdr));
    let bad_probe =
        FakeProbe::new().with_error("stale.mkv", ProbeError::Unreadable("e".to_owned()));
    let probe_ok = JobServices {
        source: &src_lookup,
        probe: Some(&ok_probe),
        search: None,
        enrich: None,
    };
    let probe_bad = JobServices {
        source: &src_lookup,
        probe: Some(&bad_probe),
        search: None,
        enrich: None,
    };
    sweep_errors(&fp_services, None, 8, |d| {
        let _ = d.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Fingerprint);
    });
    sweep_errors(&offline, None, 6, |d| {
        let _ = d.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Fingerprint);
    });
    sweep_errors(&probe_ok, None, 8, |d| {
        let _ = d.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Probe);
    });
    sweep_errors(&probe_bad, None, 8, |d| {
        let _ = d.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Probe);
    });
    // Also cover error propagation in `run_probe`'s `still_needed` `file_probe` read.
    let mut probe_err = false;
    let mut probe_done = false;
    for call in 1..=8 {
        let d = TestDb::new();
        let _ = d.add_film_with_job("stale.mkv", b"1234", 1, JobKind::Probe);
        let intercept = InterceptStore::new(&d.databases).with_forced_false();
        intercept.fail_on_call(call);
        match run_next_job(&intercept, &probe_ok, ts(2), &Interrupt::new()) {
            Ok(_) => probe_done = true,
            Err(_) => probe_err = true,
        }
    }
    assert!(probe_err && probe_done);
}

#[test]
fn match_worker_store_errors_propagate() {
    let search = match_fixture_search();
    let search_svc = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    sweep_errors(&search_svc, None, 10, |d| {
        d.databases
            .write(ts(1), |batch| {
                let s = batch.add_show(
                    &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                    "Beacon",
                    Some(2021),
                )?;
                let _ = episode_item(batch, s, Some(1), 1, "ep1")?;
                batch.enqueue_job(JobTarget::Match(s), job_priority::NORMAL)
            })
            .unwrap();
    });
    sweep_errors(&search_svc, Some(ItemId(2)), 10, |d| {
        d.databases
            .write(ts(1), |batch| {
                let s = batch.add_show(
                    &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                    "Beacon",
                    Some(2021),
                )?;
                let ep = episode_item(batch, s, Some(1), 1, "ep1")?;
                assert_eq!(ep, ItemId(2));
                batch.enqueue_job(JobTarget::Match(s), job_priority::NORMAL)
            })
            .unwrap();
    });
    sweep_errors(&search_svc, None, 6, |d| {
        let _ = d.add_film_with_job("Empty", b"1", 1, JobKind::Match);
    });
    sweep_errors(&search_svc, None, 6, |d| {
        d.databases
            .write(ts(1), |batch| {
                let s = batch.add_show(
                    &ItemKey::unmatched_show("aurora", Some(2023)).unwrap(),
                    "Aurora",
                    Some(2023),
                )?;
                let e = episode_item(batch, s, Some(1), 1, "ep1")?;
                batch.enqueue_job(JobTarget::Match(e), job_priority::NORMAL)
            })
            .unwrap();
    });
    sweep_errors(&search_svc, None, 6, |d| {
        d.databases
            .write(ts(1), |batch| {
                let s = batch.add_show(
                    &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                    "Beacon",
                    Some(2021),
                )?;
                batch.set_match(s, &ItemKey::show(77), false)?;
                let e = episode_item(batch, s, Some(1), 1, "ep1")?;
                batch.enqueue_job(JobTarget::Match(e), job_priority::NORMAL)
            })
            .unwrap();
    });
}

#[test]
fn a_kept_title_is_not_searched_again() {
    let db = TestDb::new();
    let film = "Glass Harbour (1994).mkv";
    let listing = |bytes: &[u8], episodes: &[&str]| {
        let entries = episodes
            .iter()
            .map(|name| file_entry(name, name.len() as u64, 1))
            .collect();
        let mut source = MemorySource::new()
            .with_dir(
                None,
                vec![
                    file_entry(film, bytes.len() as u64, 1),
                    (
                        Entry {
                            name: "Signal".to_owned(),
                            kind: EntryKind::Folder,
                        },
                        None,
                    ),
                ],
            )
            .with_dir(Some("Signal"), entries)
            .with_file(film, bytes.to_vec());
        for name in episodes {
            source = source.with_file(&format!("Signal/{name}"), name.as_bytes().to_vec());
        }
        source
    };
    let run = |source: &MemorySource, search: Option<&dyn TitleSearch>, at| {
        let lookup = |_| Some(source as &dyn MediaSource);
        let services = JobServices {
            source: &lookup,
            probe: None,
            search,
            enrich: None,
        };
        let interrupt = Interrupt::new();
        scan_source(db.source, source, &db.databases, ts(at), &interrupt).unwrap();
        run_ready_jobs(&db.databases, &services, ts(at), 100, &interrupt).unwrap();
    };
    let first = listing(b"glass", &["Signal S01E01.mkv"]);
    run(&first, None, 1);
    let (film_item, show) = (ItemId(1), ItemId(2));
    db.databases
        .write(ts(2), |batch| {
            batch.keep_name(film_item)?;
            batch.keep_name(show)
        })
        .unwrap();

    let search = glass_harbour_search().with_results(
        "Signal",
        None,
        SearchKind::Show,
        vec![SearchCandidate {
            key: ItemKey::show(9),
            title: "Signal".to_owned(),
            original_title: None,
            year: None,
            kind: SearchKind::Show,
        }],
    );
    let second = listing(b"other glass", &["Signal S01E01.mkv", "Signal S01E02.mkv"]);
    run(&second, Some(&search), 3);
    assert_eq!(
        db.databases.next_job(ts(3), &[JobKind::Match], None),
        Ok(None)
    );
    for (item, prefix) in [(film_item, "file:"), (show, "name:")] {
        let item = db.databases.match_item(item).unwrap().unwrap();
        assert_eq!(item.state, MatchState::Chosen);
        assert!(item.key.unwrap().as_str().starts_with(prefix));
    }
}

#[test]
fn a_copy_of_a_film_with_equal_parts_does_not_stop_the_jobs() {
    let db = TestDb::new();
    let third = db
        .databases
        .write(ts(1), |batch| {
            let item = batch.add_item(ItemKind::Film, "parts", None)?;
            for (part, name) in [(1, "cd1.mkv"), (2, "cd2.mkv")] {
                let file = batch.save_file(&db.path(name), stat(3, 1))?;
                batch.add_part(item, file, part)?;
                batch.enqueue_job(JobTarget::Fingerprint(file), job_priority::NORMAL)?;
            }
            batch.set_match(item, &ItemKey::movie(7), false)?;
            let mut files = Vec::new();
            for name in ["copy.mkv", "other.mkv"] {
                let file = batch.save_file(&db.path(name), stat(3, 1))?;
                let item = batch.add_item(ItemKind::Film, name, None)?;
                batch.add_part(item, file, 1)?;
                batch.enqueue_job(JobTarget::Fingerprint(file), job_priority::NORMAL)?;
                files.push(file);
            }
            Ok(files[1])
        })
        .unwrap();
    let source = MemorySource::new()
        .with_file("cd1.mkv", b"abc".to_vec())
        .with_file("cd2.mkv", b"abc".to_vec())
        .with_file("copy.mkv", b"abc".to_vec())
        .with_file("other.mkv", b"oth".to_vec());
    let lookup = |_| Some(&source as &dyn MediaSource);
    let services = JobServices {
        source: &lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let report = run_ready_jobs(&db.databases, &services, ts(2), 9, &Interrupt::new());
    assert_eq!(
        report,
        Ok(RunReport {
            completed: 4,
            deferred: 0,
            interrupted: false
        })
    );
    assert!(db.databases.file(third).unwrap().unwrap().fingerprinted);
}

#[test]
fn a_kept_film_with_an_unreadable_part_does_not_stop_the_jobs() {
    let db = TestDb::new();
    let other = db
        .databases
        .write(ts(1), |batch| {
            let item = batch.add_item(ItemKind::Film, "parts", None)?;
            for (part, name) in [(1, "cd1.mkv"), (2, "cd2.mkv")] {
                let file = batch.save_file(&db.path(name), stat(3, 1))?;
                batch.add_part(item, file, part)?;
                batch.enqueue_job(JobTarget::Fingerprint(file), job_priority::NORMAL)?;
            }
            batch.keep_name(item)?;
            let file = batch.save_file(&db.path("other.mkv"), stat(3, 1))?;
            let other = batch.add_item(ItemKind::Film, "other", None)?;
            batch.add_part(other, file, 1)?;
            batch.enqueue_job(JobTarget::Fingerprint(file), job_priority::NORMAL)?;
            Ok(file)
        })
        .unwrap();
    // The first part cannot be opened.
    let source = MemorySource::new()
        .with_file("cd2.mkv", b"two".to_vec())
        .with_file("other.mkv", b"oth".to_vec());
    let lookup = |_| Some(&source as &dyn MediaSource);
    let services = JobServices {
        source: &lookup,
        probe: None,
        search: None,
        enrich: None,
    };
    let report = run_ready_jobs(&db.databases, &services, ts(2), 9, &Interrupt::new());
    assert_eq!(
        report,
        Ok(RunReport {
            completed: 2,
            deferred: 1,
            interrupted: false
        })
    );
    assert!(db.databases.file(other).unwrap().unwrap().fingerprinted);
}

/// The fakes of one pass of matching.
struct Matching {
    search: CountingSearch,
    details: FakeDetails,
    pictures: FakePictures,
}

/// A [`FakeSearch`] that keeps what it was asked.
#[derive(Default)]
struct CountingSearch {
    inner: FakeSearch,
    asked: Mutex<Vec<(String, Option<u16>)>>,
}

impl CountingSearch {
    fn asked(&self) -> Vec<(String, Option<u16>)> {
        self.asked.lock().unwrap().clone()
    }
}

impl TitleSearch for CountingSearch {
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        self.asked.lock().unwrap().push((title.to_owned(), year));
        self.inner.search(title, year, kind, interrupt)
    }
}

fn found(search: FakeSearch, title: &str, year: Option<u16>, key: ItemKey) -> FakeSearch {
    let kind = if key.tmdb_show_id().is_some() {
        SearchKind::Show
    } else {
        SearchKind::Film
    };
    let candidate = SearchCandidate {
        key,
        title: title.to_owned(),
        original_title: None,
        year,
        kind,
    };
    search.with_results(title, year, kind, vec![candidate])
}

impl Matching {
    fn new(search: FakeSearch, details: FakeDetails) -> Matching {
        Matching {
            search: CountingSearch {
                inner: search,
                ..CountingSearch::default()
            },
            details,
            pictures: FakePictures::new(),
        }
    }

    fn run_on(
        &self,
        store: &dyn JobStore,
        media: Option<&dyn MediaSource>,
    ) -> Result<StepOutcome, StoreError> {
        let lookup = |_: SourceId| media;
        let services = JobServices {
            source: &lookup,
            probe: None,
            search: Some(&self.search),
            enrich: Some(EnrichServices {
                details: &self.details,
                pictures: &self.pictures,
            }),
        };
        let interrupt = Interrupt::new();
        run_next_job(store, &services, ts(5), &interrupt)
    }

    fn run(&self, db: &TestDb, media: &dyn MediaSource) -> StepOutcome {
        self.run_on(&db.databases, Some(media)).unwrap()
    }
}

/// A film from the file at `path`, with a match job.
fn film_to_match(db: &TestDb, title: &str, path: &str) -> ItemId {
    db.databases
        .write(ts(1), |batch| {
            let file = batch.save_file(&db.path(path), stat(1, 1))?;
            let item = batch.add_item(ItemKind::Film, title, Some(2020))?;
            batch.add_part(item, file, 1)?;
            batch.enqueue_job(JobTarget::Match(item), job_priority::NORMAL)?;
            Ok(item)
        })
        .unwrap()
}

/// A show with one episode, and a match job for the show.
fn show_to_match(db: &TestDb) -> (ItemId, ItemId) {
    let key = ItemKey::unmatched_show("Bloom", None).unwrap();
    db.databases
        .write(ts(1), |batch| {
            let show = batch.add_show(&key, "Bloom", None)?;
            let file = batch.save_file(&db.path("Bloom/1.mkv"), stat(1, 1))?;
            let kind = ItemKind::Episode {
                show,
                season: Some(1),
                episode: 1,
            };
            let episode = batch.add_item(kind, "Pilot", None)?;
            batch.add_part(episode, file, 1)?;
            batch.set_fingerprint(file, stat(1, 1), &[1; 32])?;
            batch.enqueue_job(JobTarget::Match(show), job_priority::NORMAL)?;
            Ok((show, episode))
        })
        .unwrap()
}

fn key_and_state(db: &TestDb, item: ItemId) -> (Option<String>, MatchState) {
    let item = db.databases.match_item(item).unwrap().unwrap();
    (item.key.map(|key| key.as_str().to_owned()), item.state)
}

const GLASS: &[&str] = &["Glass/Glass.mkv", "Glass/Glass.nfo"];

fn glass_media() -> MemorySource {
    crate::beside::tests::source(GLASS).with_file("Glass/Glass.nfo", b"nfo".to_vec())
}

fn hint(key: Option<ItemKey>, title: Option<&str>, year: Option<u16>) -> FakeDetails {
    let hint = NfoHint {
        key,
        title: title.map(str::to_owned),
        year,
    };
    FakeDetails::new().with_hint(b"nfo", hint)
}

fn harbour() -> FakeSearch {
    found(FakeSearch::new(), "Harbour", Some(1994), ItemKey::movie(8))
}

#[test]
fn an_nfo_id_matches_without_a_search() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let fakes = Matching::new(
        harbour(),
        hint(Some(ItemKey::movie(7)), Some("Harbour"), Some(1994)),
    );
    let outcome = fakes.run(&db, &glass_media());
    assert_eq!(outcome, StepOutcome::Completed(JobTarget::Match(film)));
    let matched = (Some("tmdb:movie:7".to_owned()), MatchState::Found);
    assert_eq!(key_and_state(&db, film), matched);
    assert_eq!(fakes.search.asked(), []);
    assert_eq!(
        fakes.details.hints_asked(),
        [(b"nfo".to_vec(), SearchKind::Film)]
    );
}

#[test]
fn an_nfo_id_of_a_show_matches_its_episodes() {
    let db = TestDb::new();
    let (show, episode) = show_to_match(&db);
    let media = crate::beside::tests::source(&["Bloom/1.mkv", "Bloom/tvshow.nfo"])
        .with_file("Bloom/tvshow.nfo", b"nfo".to_vec());
    let fakes = Matching::new(FakeSearch::new(), hint(Some(ItemKey::show(7)), None, None));
    let outcome = fakes.run(&db, &media);
    assert_eq!(outcome, StepOutcome::Completed(JobTarget::Match(show)));
    assert_eq!(key_and_state(&db, show).0.as_deref(), Some("tmdb:show:7"));
    let expected = ItemKey::episode(7, 1, 1).as_str().to_owned();
    assert_eq!(key_and_state(&db, episode).0, Some(expected));
    assert_eq!(
        fakes.details.hints_asked(),
        [(b"nfo".to_vec(), SearchKind::Show)]
    );
}

#[test]
fn a_title_in_an_nfo_is_searched_first() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let search = found(harbour(), "Glass", Some(2020), ItemKey::movie(9));
    let fakes = Matching::new(search, hint(None, Some("Harbour"), Some(1994)));
    fakes.run(&db, &glass_media());
    assert_eq!(key_and_state(&db, film).0.as_deref(), Some("tmdb:movie:8"));
    assert_eq!(fakes.search.asked(), [("Harbour".to_owned(), Some(1994))]);
}

#[test]
fn the_file_name_is_tried_when_the_nfo_title_finds_nothing() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let search = found(FakeSearch::new(), "Glass", Some(2020), ItemKey::movie(9));
    let fakes = Matching::new(search, hint(None, Some("Harbour"), Some(1994)));
    fakes.run(&db, &glass_media());
    assert_eq!(key_and_state(&db, film).0.as_deref(), Some("tmdb:movie:9"));
    assert_eq!(
        fakes.search.asked(),
        [
            ("Harbour".to_owned(), Some(1994)),
            ("Glass".to_owned(), Some(2020)),
        ]
    );
}

#[test]
fn equal_titles_are_searched_once() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let fakes = Matching::new(FakeSearch::new(), hint(None, Some("Glass"), Some(2020)));
    fakes.run(&db, &glass_media());
    assert_eq!(key_and_state(&db, film).1, MatchState::Review);
    assert_eq!(fakes.search.asked(), [("Glass".to_owned(), Some(2020))]);
    // A file without a year means the year of the item, and another year is another question.
    for (year, asked) in [(None, 1), (Some(1994), 2)] {
        let db = TestDb::new();
        film_to_match(&db, "Glass", "Glass/Glass.mkv");
        let fakes = Matching::new(FakeSearch::new(), hint(None, Some("Glass"), year));
        fakes.run(&db, &glass_media());
        assert_eq!(fakes.search.asked().len(), asked, "{year:?}");
    }
}

#[test]
fn an_nfo_title_without_a_year_is_judged_by_the_year_of_the_item() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    // The only film with this title is of 1994, and the file is of 2020. A provider still gives it for that year.
    let candidate = SearchCandidate {
        key: ItemKey::movie(9),
        title: "Lantern".to_owned(),
        original_title: None,
        year: Some(1994),
        kind: SearchKind::Film,
    };
    let mut search = FakeSearch::new();
    for asked in [None, Some(2020)] {
        search = search.with_results("Lantern", asked, SearchKind::Film, vec![candidate.clone()]);
    }
    let fakes = Matching::new(search, hint(None, Some("Lantern"), None));
    fakes.run(&db, &glass_media());
    assert_eq!(key_and_state(&db, film).1, MatchState::Review);
}

#[test]
fn an_unreadable_nfo_does_not_stop_the_match() {
    // The file cannot be read, the folder cannot, and the file is no XML that says anything.
    let unreadable_file = crate::beside::tests::source(GLASS);
    let unreadable_folder =
        MemorySource::new().with_dir_error(Some("Glass"), SourceError::PermissionDenied);
    let broken =
        crate::beside::tests::source(GLASS).with_file("Glass/Glass.nfo", b"<movie".to_vec());
    for media in [unreadable_file, unreadable_folder, broken] {
        let db = TestDb::new();
        let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
        let search = found(FakeSearch::new(), "Glass", Some(2020), ItemKey::movie(9));
        let fakes = Matching::new(search, hint(Some(ItemKey::movie(7)), None, None));
        let outcome = fakes.run(&db, &media);
        assert_eq!(outcome, StepOutcome::Completed(JobTarget::Match(film)));
        assert_eq!(key_and_state(&db, film).0.as_deref(), Some("tmdb:movie:9"));
    }
}

#[test]
fn an_nfo_of_more_than_a_mebibyte_is_not_read() {
    for (bytes, asked) in [(1 << 20, 1), ((1 << 20) + 1, 0)] {
        let db = TestDb::new();
        film_to_match(&db, "Glass", "Glass/Glass.mkv");
        let media =
            crate::beside::tests::source(GLASS).with_file("Glass/Glass.nfo", vec![b'x'; bytes]);
        let fakes = Matching::new(FakeSearch::new(), FakeDetails::new());
        fakes.run(&db, &media);
        assert_eq!(fakes.details.hints_asked().len(), asked, "{bytes}");
    }
}

#[test]
fn a_choice_of_the_user_stays_above_the_nfo() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    db.databases
        .write(ts(2), |batch| {
            batch.set_match(film, &ItemKey::movie(3), true)
        })
        .unwrap();
    let fakes = Matching::new(FakeSearch::new(), hint(Some(ItemKey::movie(7)), None, None));
    let outcome = fakes.run(&db, &glass_media());
    assert_eq!(outcome, StepOutcome::Completed(JobTarget::Match(film)));
    let chosen = (Some("tmdb:movie:3".to_owned()), MatchState::Chosen);
    assert_eq!(key_and_state(&db, film), chosen);
    assert_eq!(fakes.details.hints_asked(), []);
}

/// The match job is still there, after one failure.
fn assert_deferred(db: &TestDb, item: ItemId) {
    let later = ts(100_000);
    let job = db.databases.next_job(later, &[JobKind::Match], None);
    let job = job.unwrap().unwrap();
    assert_eq!((job.target, job.attempts), (JobTarget::Match(item), 1));
}

#[test]
fn a_source_that_is_away_defers_the_match() {
    // No source, and an empty mount point.
    let empty = MemorySource::new().with_dir(None, Vec::new());
    for media in [None, Some(&empty as &dyn MediaSource)] {
        let db = TestDb::new();
        let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
        let fakes = Matching::new(harbour(), FakeDetails::new());
        let outcome = fakes.run_on(&db.databases, media);
        assert_eq!(outcome, Ok(StepOutcome::Deferred(JobTarget::Match(film))));
        assert_eq!(fakes.search.asked(), []);
        assert_deferred(&db, film);
    }
    // It goes away between the listing and the NFO file.
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let media = Faulty {
        open: Some(SourceError::Unavailable),
        ..faulty(glass_media())
    };
    let fakes = Matching::new(harbour(), FakeDetails::new());
    assert_eq!(
        fakes.run(&db, &media),
        StepOutcome::Deferred(JobTarget::Match(film))
    );
}

#[test]
fn a_failed_lookup_defers_the_match() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let details = FakeDetails::new().with_error(SearchError::Unavailable);
    let fakes = Matching::new(harbour(), details);
    let outcome = fakes.run(&db, &glass_media());
    assert_eq!(outcome, StepOutcome::Deferred(JobTarget::Match(film)));
    assert_eq!(fakes.search.asked(), []);
    assert_deferred(&db, film);
}

#[test]
fn an_interrupt_leaves_the_match_ready() {
    let listing = Faulty {
        list: Some(SourceError::Interrupted),
        ..faulty(glass_media())
    };
    let reading = Faulty {
        read: Some(SourceError::Interrupted),
        ..faulty(glass_media())
    };
    let interrupted = || FakeDetails::new().with_error(SearchError::Interrupted);
    let search = || {
        FakeSearch::new().with_error(
            "Glass",
            Some(2020),
            SearchKind::Film,
            SearchError::Interrupted,
        )
    };
    let media = glass_media();
    let steps: [(&dyn MediaSource, FakeDetails); 4] = [
        (&listing, FakeDetails::new()),
        (&reading, FakeDetails::new()),
        (&media, interrupted()),
        (&media, FakeDetails::new()),
    ];
    for (media, details) in steps {
        let db = TestDb::new();
        let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
        let fakes = Matching::new(search(), details);
        let outcome = fakes.run_on(&db.databases, Some(media));
        assert_eq!(
            outcome,
            Ok(StepOutcome::Interrupted(JobTarget::Match(film)))
        );
        let job = db.databases.next_job(ts(5), &[JobKind::Match], None);
        assert_eq!(job.unwrap().unwrap().attempts, 0);
    }
}

#[test]
fn a_title_in_review_keeps_the_name_of_its_file() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let fakes = Matching::new(FakeSearch::new(), hint(None, Some("Harbour"), Some(1994)));
    fakes.run(&db, &glass_media());
    let item = db.databases.match_item(film).unwrap().unwrap();
    assert_eq!(
        (item.title.as_str(), item.year, item.state),
        ("Glass", Some(2020), MatchState::Review)
    );
}

#[test]
fn an_item_without_details_is_searched_by_its_name() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let store = InterceptStore::new(&db.databases).with_details_item_gone();
    let search = found(FakeSearch::new(), "Glass", Some(2020), ItemKey::movie(9));
    let fakes = Matching::new(search, FakeDetails::new());
    let outcome = fakes.run_on(&store, Some(&glass_media()));
    assert_eq!(outcome, Ok(StepOutcome::Completed(JobTarget::Match(film))));
}

#[test]
fn without_enrichment_matching_reads_no_file() {
    let db = TestDb::new();
    let film = film_to_match(&db, "Glass", "Glass/Glass.mkv");
    let lookup = |_: SourceId| -> Option<&dyn MediaSource> { panic!("no file is read") };
    let search = found(FakeSearch::new(), "Glass", Some(2020), ItemKey::movie(9));
    let services = JobServices {
        source: &lookup,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    let outcome = run_next_job(&db.databases, &services, ts(5), &Interrupt::new());
    assert_eq!(outcome, Ok(StepOutcome::Completed(JobTarget::Match(film))));
}

#[test]
fn every_store_call_of_a_match_with_an_nfo_can_fail() {
    // A show and a film whose folder has to be asked about, matched by their NFO files, and a film that nothing finds.
    let media = crate::beside::tests::source(&[
        "Glass/Glass.mkv",
        "Glass/movie.nfo",
        "Bloom/1.mkv",
        "Bloom/tvshow.nfo",
    ])
    .with_file("Glass/movie.nfo", b"nfo".to_vec())
    .with_file("Bloom/tvshow.nfo", b"nfo".to_vec());
    let film: fn(&TestDb) = |db| {
        film_to_match(db, "Glass", "Glass/Glass.mkv");
    };
    let show: fn(&TestDb) = |db| {
        show_to_match(db);
    };
    let cases = [
        (film, hint(Some(ItemKey::movie(7)), None, None)),
        (film, hint(None, Some("Harbour"), Some(1994))),
        (show, hint(Some(ItemKey::show(7)), None, None)),
    ];
    for (setup, details) in cases {
        let fakes = Matching::new(FakeSearch::new(), details);
        let mut failed = 0;
        for call in 1.. {
            let db = TestDb::new();
            setup(&db);
            let store = InterceptStore::new(&db.databases);
            store.fail_on_call(call);
            if fakes.run_on(&store, Some(&media)).is_ok() {
                break;
            }
            failed = call;
        }
        // next_job, match_item, details_item, folder_is_shared, the batch and what it writes.
        assert!(failed >= 6, "{failed}");
    }
}

#[test]
fn a_deferred_job_is_not_the_next_one() {
    let db = TestDb::new();
    let (_, film, _) = db.add_film_with_job("Glass", b"1", 1, JobKind::Match);
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&FakeSearch::new()),
        enrich: None,
    };
    let job = pick_job(&db.databases, &services, ts(1)).unwrap().unwrap();
    assert_eq!(job.target, JobTarget::Match(film));
    assert_eq!(
        defer_job(&db.databases, job, ts(1)),
        Ok(StepOutcome::Deferred(job.target))
    );
    assert_eq!(pick_job(&db.databases, &services, ts(1)), Ok(None));
    let later = pick_job(&db.databases, &services, ts(1) + INITIAL_BACKOFF)
        .unwrap()
        .unwrap();
    assert_eq!(later.id, job.id);
    assert_eq!(later.attempts, 1);
}

#[test]
fn defer_takes_the_job_that_ran() {
    let db = TestDb::new();
    let (_, first_film, _) = db.add_film_with_job("First", b"1", 1, JobKind::Match);
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&FakeSearch::new()),
        enrich: None,
    };
    let ran = pick_job(&db.databases, &services, ts(1)).unwrap().unwrap();
    assert_eq!(ran.target, JobTarget::Match(first_film));

    let (_, urgent_film, _) = db.add_film_with_job("Urgent", b"2", 2, JobKind::Match);
    db.databases
        .write(ts(1), |batch| {
            batch.enqueue_job(JobTarget::Match(urgent_film), job_priority::VISIBLE)
        })
        .unwrap();
    assert_eq!(
        defer_job(&db.databases, ran, ts(1)),
        Ok(StepOutcome::Deferred(JobTarget::Match(first_film)))
    );
    let next = pick_job(&db.databases, &services, ts(1)).unwrap().unwrap();
    assert_eq!(next.target, JobTarget::Match(urgent_film));
    assert_eq!(next.attempts, 0);

    let stopped = Interrupt::new();
    stopped.trigger();
    assert_eq!(
        run_job(&db.databases, &services, next, ts(1), &stopped),
        Ok(StepOutcome::Interrupted(JobTarget::Match(urgent_film)))
    );
}

#[test]
fn a_panic_does_not_undo_the_reset_of_a_new_match() {
    let db = TestDb::new();
    let (_, film, _) = db.add_film_with_job("Glass", b"1", 1, JobKind::Match);
    db.databases
        .write(ts(1), |batch| {
            batch.set_match(film, &ItemKey::movie(7), false)
        })
        .unwrap();
    let picked = db
        .databases
        .next_job(ts(1), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    db.databases
        .write(ts(1), |batch| batch.fail_job(picked.id, 0, ts(1)))
        .unwrap();
    let stale = db
        .databases
        .next_job(ts(1), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    assert_eq!(stale.attempts, 1);

    // Changing the match fires `enrich_changed`, resetting attempts and not_before on the same row.
    db.databases
        .write(ts(2), |batch| {
            batch.set_match(film, &ItemKey::movie(8), true)
        })
        .unwrap();
    assert_eq!(
        defer_job(&db.databases, stale, ts(2)),
        Ok(StepOutcome::Deferred(JobTarget::Enrich(film)))
    );
    let fresh = db
        .databases
        .next_job(ts(2), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    assert_eq!(fresh.id, stale.id);
    assert_eq!(fresh.attempts, 0);
    assert_eq!(fresh.not_before, UNIX_EPOCH);
}

struct GatedSearch {
    entered: std::sync::mpsc::Sender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    inner: FakeSearch,
}

impl TitleSearch for GatedSearch {
    fn search(
        &self,
        title: &str,
        year: Option<u16>,
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<Vec<SearchCandidate>, SearchError> {
        let _ = self.entered.send(());
        let rx = self.release.lock().unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| SearchError::Failed("gate timeout".to_owned()))?;
        self.inner.search(title, year, kind, interrupt)
    }
}

struct GatedSource {
    entered: std::sync::mpsc::Sender<()>,
    release: Mutex<std::sync::mpsc::Receiver<()>>,
    inner: MemorySource,
}

impl MediaSource for GatedSource {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        self.inner.list_with_stat(dir)
    }

    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn koma_core::RandomAccess>, SourceError> {
        let _ = self.entered.send(());
        let rx = self.release.lock().unwrap();
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| SourceError::TimedOut)?;
        self.inner.open(path, interrupt)
    }
}

fn glass_search_2020() -> FakeSearch {
    FakeSearch::new().with_results(
        "Glass Harbour",
        Some(2020),
        SearchKind::Film,
        vec![SearchCandidate {
            key: ItemKey::movie(7),
            title: "Glass Harbour".to_owned(),
            original_title: None,
            year: Some(2020),
            kind: SearchKind::Film,
        }],
    )
}

fn fingerprinted_film(db: &TestDb, title: &str, bytes: &[u8], secs: u64) -> (FileId, ItemId) {
    let (file_id, item_id, _) = db.add_film_with_job(title, bytes, secs, JobKind::Match);
    let mut hash = [0u8; 32];
    hash[..bytes.len().min(32)].copy_from_slice(&bytes[..bytes.len().min(32)]);
    db.databases
        .write(ts(secs), |batch| {
            batch.set_fingerprint(file_id, stat(bytes.len() as u64, secs), &hash)
        })
        .unwrap();
    (file_id, item_id)
}

#[test]
fn a_match_that_ends_during_playback_changes_no_key() {
    let db = TestDb::new();
    let (_, film) = fingerprinted_film(&db, "Glass Harbour", b"glass-bytes", 1);
    let old_key = db.databases.match_item(film).unwrap().unwrap().key.unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gated = GatedSearch {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        inner: glass_search_2020(),
    };
    let outcome = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let services = JobServices {
                source: &no_source,
                probe: None,
                search: Some(&gated),
                enrich: None,
            };
            run_next_job(&db.databases, &services, ts(10), &Interrupt::new())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let playing_key = db.databases.set_playing(Some(film)).unwrap();
        assert_eq!(playing_key, Some(old_key.clone()));
        release_tx.send(()).unwrap();
        handle.join().unwrap()
    });
    assert_eq!(outcome, Ok(StepOutcome::Deferred(JobTarget::Match(film))));
    let item = db.databases.match_item(film).unwrap().unwrap();
    assert_eq!(item.key, Some(old_key));
    assert_eq!(item.state, MatchState::None);
    let job = db
        .databases
        .next_job(ts(10), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(job.attempts, 0);
    assert_eq!(job.not_before, UNIX_EPOCH);
}

#[test]
fn a_show_matched_during_playback_leaves_the_playing_episode() {
    let db = TestDb::new();
    let mut show_id = ItemId(0);
    let mut ep_playing = ItemId(0);
    let mut ep_other = ItemId(0);
    db.databases
        .write(ts(1), |batch| {
            show_id = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            ep_playing = episode_item(batch, show_id, Some(1), 1, "ep1")?;
            ep_other = episode_item(batch, show_id, Some(1), 2, "ep2")?;
            batch.enqueue_job(JobTarget::Match(show_id), job_priority::NORMAL)
        })
        .unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gated = GatedSearch {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        inner: match_fixture_search(),
    };
    let outcome = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let services = JobServices {
                source: &no_source,
                probe: None,
                search: Some(&gated),
                enrich: None,
            };
            run_next_job(&db.databases, &services, ts(10), &Interrupt::new())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = db.databases.set_playing(Some(ep_playing)).unwrap();
        release_tx.send(()).unwrap();
        handle.join().unwrap()
    });
    assert_eq!(
        outcome,
        Ok(StepOutcome::Completed(JobTarget::Match(show_id)))
    );
    assert_eq!(
        db.databases.match_item(show_id).unwrap().unwrap().key,
        Some(ItemKey::show(77))
    );
    assert_eq!(
        db.databases.match_item(ep_other).unwrap().unwrap().key,
        Some(ItemKey::episode(77, 1, 2))
    );
    assert_eq!(
        db.databases.match_item(ep_playing).unwrap().unwrap().key,
        None
    );
    let queued = db
        .databases
        .next_job(ts(10), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(queued.target, JobTarget::Match(ep_playing));
}

#[test]
fn a_match_of_another_copy_keeps_the_playing_key() {
    let db = TestDb::new();
    let bytes = b"identical-copy-bytes-for-test";
    let (file_a, item_a) = fingerprinted_film(&db, "Glass Harbour", bytes, 1);
    let (file_b, item_b) = fingerprinted_film(&db, "Glass Harbour Copy", bytes, 2);
    let key_a = db
        .databases
        .match_item(item_a)
        .unwrap()
        .unwrap()
        .key
        .unwrap();
    let key_b = db
        .databases
        .match_item(item_b)
        .unwrap()
        .unwrap()
        .key
        .unwrap();
    assert_eq!(key_a, key_b);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gated = GatedSearch {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        inner: glass_search_2020(),
    };
    let pos = koma_core::MediaTime::from_millis(42_000).unwrap();
    let outcome = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let services = JobServices {
                source: &no_source,
                probe: None,
                search: Some(&gated),
                enrich: None,
            };
            run_next_job(&db.databases, &services, ts(10), &Interrupt::new())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let playing_key = db.databases.set_playing(Some(item_b)).unwrap();
        assert_eq!(playing_key, Some(key_b.clone()));
        db.databases
            .user()
            .set_position(playing_key.as_ref().unwrap(), pos, ts(10))
            .unwrap();
        release_tx.send(()).unwrap();
        handle.join().unwrap()
    });
    assert_eq!(outcome, Ok(StepOutcome::Deferred(JobTarget::Match(item_a))));
    // Playing item and its key survived; both files remain separate until playback ends.
    assert_eq!(
        db.databases.match_item(item_b).unwrap().unwrap().key,
        Some(key_b)
    );
    assert_eq!(
        db.databases.match_item(item_a).unwrap().unwrap().key,
        Some(key_a)
    );
    assert_eq!(
        db.databases
            .next_job(ts(10), &[JobKind::Match], Some(item_b)),
        Ok(None)
    );
    assert!(file_a != file_b);

    // After playback stops and the backoff elapses, both copies merge into one film with the position.
    let later = ts(10) + INITIAL_BACKOFF;
    assert_eq!(
        db.databases.next_job(
            later - Duration::from_millis(1),
            &[JobKind::Match],
            Some(item_b)
        ),
        Ok(None)
    );
    let deferred = db
        .databases
        .next_job(later, &[JobKind::Match], Some(item_b))
        .unwrap()
        .unwrap();
    assert_eq!(deferred.target, JobTarget::Match(item_a));
    assert_eq!(deferred.attempts, 1);
    db.databases.set_playing(None).unwrap();
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&glass_search_2020()),
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &services, later, &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(item_a)))
    );
    assert_eq!(
        db.databases
            .user()
            .item_state(&ItemKey::movie(7))
            .unwrap()
            .position,
        pos
    );
    assert!(db.databases.match_item(item_b).unwrap().is_none());
}

#[test]
fn match_episode_holds_back_and_rolls_back_for_playing_item() {
    let db = TestDb::new();
    let hash = [7u8; 32];
    let (show, ep_a, ep_b) = db
        .databases
        .write(ts(1), |batch| {
            let show = batch.add_show(
                &ItemKey::unmatched_show("beacon", Some(2021)).unwrap(),
                "Beacon",
                Some(2021),
            )?;
            batch.set_match(show, &ItemKey::show(77), false)?;
            let ep_a = episode_item(batch, show, Some(1), 1, "ep1-a")?;
            let ep_b = episode_item(batch, show, Some(1), 1, "ep1-b")?;
            let file_a = batch.save_file(&db.path("ep1-a.mkv"), stat(10, 1))?;
            let file_b = batch.save_file(&db.path("ep1-b.mkv"), stat(10, 2))?;
            batch.add_part(ep_a, file_a, 1)?;
            batch.add_part(ep_b, file_b, 1)?;
            batch.set_fingerprint(file_a, stat(10, 1), &hash)?;
            batch.set_fingerprint(file_b, stat(10, 2), &hash)?;
            batch.enqueue_job(JobTarget::Match(ep_a), job_priority::NORMAL)?;
            Ok((show, ep_a, ep_b))
        })
        .unwrap();
    let search = FakeSearch::default();
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&search),
        enrich: None,
    };
    // Direct hold-back when the target episode itself is playing.
    db.databases.set_playing(Some(ep_a)).unwrap();
    assert_eq!(
        run_next_job(&db.databases, &services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Idle)
    );
    let job = db
        .databases
        .next_job(ts(2), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(job.target, JobTarget::Match(ep_a));
    assert_eq!(
        match_episode(&db.databases, job, ep_a, show, Some(1), 1, ts(2)),
        Ok(StepOutcome::Deferred(JobTarget::Match(ep_a)))
    );
    assert_eq!(
        db.databases.match_item(ep_a).unwrap().unwrap().state,
        MatchState::None
    );

    // Rollback and defer when matching `ep_a` would merge the playing copy `ep_b` into `ep_a`.
    let ep_b_key = db.databases.set_playing(Some(ep_b)).unwrap().unwrap();
    let job = db
        .databases
        .next_job(ts(3), &[JobKind::Match], Some(ep_b))
        .unwrap()
        .unwrap();
    assert_eq!(job.target, JobTarget::Match(ep_a));
    assert_eq!(
        run_job(&db.databases, &services, job, ts(3), &Interrupt::new()),
        Ok(StepOutcome::Deferred(JobTarget::Match(ep_a)))
    );
    assert!(db.databases.match_item(ep_b).unwrap().is_some());
    assert_eq!(
        db.databases.match_item(ep_b).unwrap().unwrap().key,
        Some(ep_b_key)
    );
    assert_eq!(
        db.databases.match_item(ep_a).unwrap().unwrap().state,
        MatchState::None
    );
    assert_eq!(
        db.databases.next_job(
            ts(3) + INITIAL_BACKOFF - Duration::from_millis(1),
            &[JobKind::Match],
            Some(ep_b)
        ),
        Ok(None)
    );
    let deferred = db
        .databases
        .next_job(ts(3) + INITIAL_BACKOFF, &[JobKind::Match], Some(ep_b))
        .unwrap()
        .unwrap();
    assert_eq!(deferred.target, JobTarget::Match(ep_a));
    assert_eq!(deferred.attempts, 1);

    // Once playback stops, `ep_a` matches and merges `ep_b` into itself.
    db.databases.set_playing(None).unwrap();
    assert_eq!(
        run_next_job(
            &db.databases,
            &services,
            ts(3) + INITIAL_BACKOFF,
            &Interrupt::new()
        ),
        Ok(StepOutcome::Completed(JobTarget::Match(ep_a)))
    );
    assert!(db.databases.match_item(ep_b).unwrap().is_none());
    assert_eq!(
        db.databases.match_item(ep_a).unwrap().unwrap().key,
        Some(ItemKey::episode(77, 1, 1))
    );
}

#[test]
fn a_fingerprint_that_ends_during_playback_is_not_saved() {
    let db = TestDb::new();
    let bytes = b"fingerprint-during-playback";
    let src = single_film_source("Glass Harbour (1994).mkv", bytes, 1);
    scan_source(db.source, &src, &db.databases, ts(1), &Interrupt::new()).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gated = GatedSource {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        inner: src,
    };
    let outcome = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let lookup = |id: SourceId| (id == db.source).then_some(&gated as &dyn MediaSource);
            let services = JobServices {
                source: &lookup,
                probe: None,
                search: None,
                enrich: None,
            };
            run_next_job(&db.databases, &services, ts(10), &Interrupt::new())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = db.databases.set_playing(Some(ItemId(99))).unwrap();
        release_tx.send(()).unwrap();
        handle.join().unwrap()
    });
    assert_eq!(
        outcome,
        Ok(StepOutcome::Deferred(JobTarget::Fingerprint(FileId(1))))
    );
    assert!(!db.databases.file(FileId(1)).unwrap().unwrap().fingerprinted);
    let job = db
        .databases
        .next_job(ts(10), &[JobKind::Fingerprint], None)
        .unwrap()
        .unwrap();
    assert_eq!(job.attempts, 0);
    assert_eq!(job.not_before, UNIX_EPOCH);
}

#[test]
fn after_playback_they_are_done() {
    let db = TestDb::new();
    let bytes = b"after-playback-bytes";
    let src = single_film_source("Glass Harbour (1994).mkv", bytes, 1);
    scan_source(db.source, &src, &db.databases, ts(1), &Interrupt::new()).unwrap();
    db.databases.set_playing(Some(ItemId(1))).unwrap();
    let lookup = |id: SourceId| (id == db.source).then_some(&src as &dyn MediaSource);
    let services = JobServices {
        source: &lookup,
        probe: None,
        search: Some(&glass_harbour_search()),
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &services, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Idle)
    );
    db.databases.set_playing(None).unwrap();
    let report = run_ready_jobs(&db.databases, &services, ts(3), 10, &Interrupt::new()).unwrap();
    assert!(report.completed >= 2);
    assert!(db.databases.file(FileId(1)).unwrap().unwrap().fingerprinted);
    assert_eq!(
        db.databases.match_item(ItemId(1)).unwrap().unwrap().key,
        Some(ItemKey::movie(7))
    );
}

#[test]
fn a_job_held_back_is_not_picked_during_playback() {
    let db = TestDb::new();
    let (_, film, _) = db.add_film_with_job("Glass Harbour", b"held-bytes", 1, JobKind::Match);
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&glass_harbour_search()),
        enrich: None,
    };
    db.databases.set_playing(Some(film)).unwrap();
    assert_eq!(pick_job(&db.databases, &services, ts(2)), Ok(None));
    let job = db
        .databases
        .next_job(ts(2), &[JobKind::Match], None)
        .unwrap()
        .unwrap();
    assert_eq!(
        run_job(&db.databases, &services, job, ts(2), &Interrupt::new()),
        Ok(StepOutcome::Idle)
    );
}

#[test]
fn set_playing_does_not_wait_for_a_search() {
    let db = TestDb::new();
    let (_, film) = fingerprinted_film(&db, "Glass Harbour", b"search-bytes", 1);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gated = GatedSearch {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        inner: glass_search_2020(),
    };
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let services = JobServices {
                source: &no_source,
                probe: None,
                search: Some(&gated),
                enrich: None,
            };
            run_next_job(&db.databases, &services, ts(10), &Interrupt::new())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Returns immediately without waiting for release_tx, and records a gone item as playing too.
        assert_eq!(db.databases.set_playing(Some(ItemId(999))), Ok(None));
        assert_eq!(db.databases.playing_item(), Some(ItemId(999)));
        assert!(db.databases.set_playing(Some(film)).unwrap().is_some());
        release_tx.send(()).unwrap();
        assert_eq!(
            handle.join().unwrap(),
            Ok(StepOutcome::Deferred(JobTarget::Match(film)))
        );
    });
}

#[test]
fn a_position_saved_under_the_given_key_is_found() {
    let db = TestDb::new();
    let (_, film) = fingerprinted_film(&db, "Glass Harbour", b"pos-bytes", 1);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let gated = GatedSearch {
        entered: entered_tx,
        release: Mutex::new(release_rx),
        inner: glass_search_2020(),
    };
    let pos = koma_core::MediaTime::from_millis(90_000).unwrap();
    let key = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let services = JobServices {
                source: &no_source,
                probe: None,
                search: Some(&gated),
                enrich: None,
            };
            run_next_job(&db.databases, &services, ts(10), &Interrupt::new())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let key = db.databases.set_playing(Some(film)).unwrap().unwrap();
        db.databases.user().set_position(&key, pos, ts(11)).unwrap();
        release_tx.send(()).unwrap();
        assert_eq!(
            handle.join().unwrap(),
            Ok(StepOutcome::Deferred(JobTarget::Match(film)))
        );
        key
    });
    assert_eq!(db.databases.user().item_state(&key).unwrap().position, pos);
    db.databases.set_playing(None).unwrap();
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: Some(&glass_search_2020()),
        enrich: None,
    };
    assert_eq!(
        run_next_job(&db.databases, &services, ts(12), &Interrupt::new()),
        Ok(StepOutcome::Completed(JobTarget::Match(film)))
    );
    assert_eq!(
        db.databases
            .user()
            .item_state(&ItemKey::movie(7))
            .unwrap()
            .position,
        pos
    );
}

/// A listed file that has no fingerprint, with its item and the source that holds its bytes.
fn unread(db: &TestDb) -> (LibraryFile, ItemId, MemorySource) {
    let data = b"glass-harbour-content".to_vec();
    let (file, item, _) = db.add_film_with_job("a.mkv", &data, 1, JobKind::Fingerprint);
    let file = db.databases.file(file).unwrap().unwrap();
    (file, item, MemorySource::new().with_file("a.mkv", data))
}

fn fingerprinted(db: &TestDb, file: &LibraryFile) -> bool {
    db.databases.file(file.id).unwrap().unwrap().fingerprinted
}

fn now_of(db: &TestDb, media: &dyn MediaSource, file: &LibraryFile) -> bool {
    fingerprint_now(&db.databases, media, file, ts(2), &Interrupt::new()).unwrap()
}

#[test]
fn fingerprint_now_gives_the_key() {
    let db = TestDb::new();
    let (file, item, media) = unread(&db);
    assert!(now_of(&db, &media, &file));
    assert!(fingerprinted(&db, &file));
    assert!(
        db.databases
            .match_item(item)
            .unwrap()
            .unwrap()
            .key
            .is_some()
    );
    let next = db.databases.next_job(ts(3), &[JobKind::Match], None);
    assert_eq!(next.unwrap().unwrap().target, JobTarget::Match(item));
}

#[test]
fn fingerprint_now_reads_nothing_when_it_is_known() {
    let db = TestDb::new();
    let (mut file, _, _) = unread(&db);
    file.fingerprinted = true;
    assert!(now_of(&db, &MemorySource::new(), &file));
}

#[test]
fn fingerprint_now_says_false_for_a_changed_file() {
    let db = TestDb::new();
    let (file, _, media) = unread(&db);
    let mut older = file.clone();
    older.stat.modified = ts(0);
    assert!(!now_of(&db, &media, &older));
    assert!(!fingerprinted(&db, &file));

    let shorter = MemorySource::new().with_file("a.mkv", b"glass".to_vec());
    assert!(!now_of(&db, &shorter, &file));
    assert!(!now_of(&db, &MemorySource::new(), &file));
    assert!(!fingerprinted(&db, &file));

    // Nothing is read of a file that is gone or empty.
    let gone = LibraryFile {
        gone: true,
        ..file.clone()
    };
    assert!(!now_of(&db, &media, &gone));
    let mut empty = file.clone();
    empty.stat.size = 0;
    assert!(!now_of(&db, &media, &empty));
    assert!(!fingerprinted(&db, &file));
}

#[test]
fn fingerprint_now_writes_nothing_while_something_plays() {
    let db = TestDb::new();
    let (file, item, media) = unread(&db);
    db.databases.set_playing(Some(item)).unwrap();
    assert!(!now_of(&db, &media, &file));
    assert!(!fingerprinted(&db, &file));
    db.databases.set_playing(None).unwrap();
    assert!(now_of(&db, &media, &file));
}

#[test]
fn fingerprint_now_stops_when_interrupted() {
    let db = TestDb::new();
    let (mut file, _, _) = unread(&db);
    // The size that the stream of the source claims.
    file.stat.size = 4;
    let sources: [&dyn MediaSource; 2] = [&InterruptOnOpenSource, &InterruptOnReadSource];
    for source in sources {
        let interrupt = Interrupt::new();
        let done = fingerprint_now(&db.databases, source, &file, ts(2), &interrupt);
        assert!(!done.unwrap());
        assert!(interrupt.is_triggered());
    }
    assert!(!fingerprinted(&db, &file));
}

#[test]
fn the_queued_job_completes_afterwards() {
    let db = TestDb::new();
    let (file, _, media) = unread(&db);
    assert!(now_of(&db, &media, &file));
    let services = JobServices {
        source: &no_source,
        probe: None,
        search: None,
        enrich: None,
    };
    let outcome = run_next_job(&db.databases, &services, ts(3), &Interrupt::new()).unwrap();
    assert_eq!(
        outcome,
        StepOutcome::Completed(JobTarget::Fingerprint(file.id))
    );
    assert!(
        db.databases
            .next_job(ts(3), &[JobKind::Fingerprint], None)
            .unwrap()
            .is_none()
    );
}
