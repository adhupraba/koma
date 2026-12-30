use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use koma_core::fakes::MemorySource;
use koma_core::{
    Entry, EntryKind, FileStat, HdrKind, JobKind, JobStore, JobTarget, MediaTime, ProbeError,
    ProbeInfo, RootLook, SourceId, VPath, job_priority,
};
use koma_db::Databases;
use koma_ffmpeg::FfmpegProbe;
use koma_library::scan::scan_source;
use koma_metadata::keys::ApiKeys;
use koma_net::fake::FakeHttpClient;
use tempfile::TempDir;

use super::*;
use crate::online::Online;
use crate::outbox::Outbox;
use crate::source_root::tests::FakeRoot;
use crate::source_root::{SourceRoot, local_roots};
use crate::store_thread::tests::{break_pages, break_text};
use crate::threads::ThreadGroup;
use crate::workers::{Times, WatchedSource};

/// Long timeout so only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../koma-ffmpeg/tests/media/h264-aac.mp4"
);

type ProbeHook = Box<dyn Fn(&VPath, &Interrupt) -> Result<ProbeInfo, ProbeError> + Send + Sync>;

/// Probe returning a fixed info or running a test closure.
pub(crate) struct HookProbe {
    hook: Mutex<ProbeHook>,
}

impl HookProbe {
    pub(crate) fn ok() -> Self {
        Self::new(|_, _| Ok(sample_probe()))
    }

    pub(crate) fn new(
        hook: impl Fn(&VPath, &Interrupt) -> Result<ProbeInfo, ProbeError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            hook: Mutex::new(Box::new(hook)),
        }
    }

    pub(crate) fn set(
        &self,
        hook: impl Fn(&VPath, &Interrupt) -> Result<ProbeInfo, ProbeError> + Send + Sync + 'static,
    ) {
        *lock(&self.hook) = Box::new(hook);
    }
}

impl MediaProbe for HookProbe {
    fn probe(
        &self,
        _source: &dyn koma_core::MediaSource,
        path: &VPath,
        interrupt: &Interrupt,
    ) -> Result<ProbeInfo, ProbeError> {
        let hook = lock(&self.hook);
        hook(path, interrupt)
    }
}

fn sample_probe() -> ProbeInfo {
    ProbeInfo {
        duration: Some(MediaTime::from_nanos(2_000_000_000)),
        width: Some(320),
        height: Some(240),
        video_codec: Some("h264".to_owned()),
        hdr: HdrKind::Sdr,
        details_json: None,
    }
}

/// Minimal parts for tests outside `job_thread`: no real FFmpeg or network calls.
pub(crate) fn fake_parts() -> JobParts {
    JobParts {
        probe: Box::new(HookProbe::ok()),
        http: Box::new(FakeHttpClient::new()),
        keys: ApiKeys::default(),
        answers: None,
        pictures: None,
    }
}

/// Wrapper sharing an `Arc<HookProbe>` so tests can swap probe behaviour while `Workers` owns `JobParts`.
struct SharedProbe(Arc<HookProbe>);

impl MediaProbe for SharedProbe {
    fn probe(
        &self,
        source: &dyn koma_core::MediaSource,
        path: &VPath,
        interrupt: &Interrupt,
    ) -> Result<ProbeInfo, ProbeError> {
        self.0.probe(source, path, interrupt)
    }
}

/// Real fixture creating sources whose `SourceId` values are assigned by `SQLite`.
struct TestEnv {
    folder: TempDir,
    databases: Arc<Databases>,
    online: Arc<Online>,
    workers: Arc<Workers>,
    probe: Arc<HookProbe>,
    roots: std::collections::BTreeMap<SourceId, Arc<FakeRoot>>,
    ids: Vec<SourceId>,
    now: Arc<Mutex<(Instant, SystemTime)>>,
}

impl TestEnv {
    fn new(count: usize) -> Self {
        let probe = Arc::new(HookProbe::ok());
        let parts = JobParts {
            probe: Box::new(SharedProbe(Arc::clone(&probe))),
            http: Box::new(FakeHttpClient::new()),
            keys: ApiKeys::default(),
            answers: None,
            pictures: None,
        };
        Self::with_parts(count, parts, probe)
    }

    fn with_parts(count: usize, parts: JobParts, probe: Arc<HookProbe>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let databases = Arc::new(Databases::open(folder.path()).unwrap());
        let mut ids = Vec::new();
        let mut watched = Vec::new();
        let mut roots = std::collections::BTreeMap::new();
        for n in 0..count {
            let root_path = format!("/source-{n}");
            let id = databases
                .user()
                .add_source(&format!("Source {n}"), &root_path)
                .unwrap();
            let source = databases
                .user()
                .sources()
                .unwrap()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap();
            ids.push(id);
            roots.insert(id, Arc::new(FakeRoot::default()));
            watched.push(WatchedSource {
                source,
                folders: Vec::new(),
                has_files: false,
            });
        }
        let made = roots.clone();
        let online = Arc::new(Online::new());
        let workers = Arc::new(Workers::new(
            Arc::new(Outbox::new(|| {})),
            Arc::clone(&online),
            folder.path().to_path_buf(),
            Box::new(move |source| Arc::clone(&made[&source.id]) as Arc<dyn SourceRoot>),
            Times::default(),
            parts,
        ));
        let now = Instant::now();
        let wall = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        workers.set_sources(watched, now);
        for &id in &ids {
            lock(&workers.states).look_ended(
                id,
                Some(RootLook {
                    empty: false,
                    device: None,
                }),
                now,
            );
        }
        Self {
            folder,
            databases,
            online,
            workers,
            probe,
            roots,
            ids,
            now: Arc::new(Mutex::new((now, wall))),
        }
    }

    fn set_connected(&self, id: SourceId, connected: bool) {
        let now = lock(&self.now).0;
        let look = connected.then_some(RootLook {
            empty: false,
            device: None,
        });
        lock(&self.workers.states).look_ended(id, look, now);
    }

    fn scan_files(&self, id: SourceId, files: &[(&str, &[u8])]) {
        let mut memory = MemorySource::new();
        let mut entries = Vec::new();
        for (path, bytes) in files {
            let stat = FileStat {
                size: bytes.len() as u64,
                modified: UNIX_EPOCH + Duration::from_secs(10),
            };
            entries.push((
                Entry {
                    name: (*path).to_owned(),
                    kind: EntryKind::File,
                },
                Some(stat),
            ));
            memory = memory.with_file(path, bytes.to_vec());
        }
        memory = memory.with_dir(None, entries);
        self.roots[&id].set(memory);
        scan_source(
            id,
            self.roots[&id].media(),
            self.databases.as_ref(),
            lock(&self.now).1,
            &Interrupt::new(),
        )
        .unwrap();
    }

    fn advance(&self, by: Duration) {
        let mut clock = lock(&self.now);
        clock.0 += by;
        clock.1 += by;
    }

    fn run_steps(&self, count: usize) -> Vec<Duration> {
        let clock_ref = Arc::clone(&self.now);
        let clock = move || *lock(&clock_ref);
        let mut rests = Vec::with_capacity(count);
        with_jobs(&self.databases, &self.workers, &clock, &mut |jobs| {
            for _ in 0..count {
                rests.push(jobs.step_caught());
            }
        });
        rests
    }

    fn jobs_list(&self) -> Vec<(JobKind, i32, u32)> {
        let conn = rusqlite::Connection::open(self.folder.path().join("library.db")).unwrap();
        let mut stmt = conn
            .prepare("SELECT kind, priority, attempts FROM jobs ORDER BY priority DESC, id ASC")
            .unwrap();
        stmt.query_map([], |row| {
            let kind: String = row.get(0)?;
            let kind = match kind.as_str() {
                "fingerprint" => JobKind::Fingerprint,
                "probe" => JobKind::Probe,
                "match" => JobKind::Match,
                "enrich" => JobKind::Enrich,
                other => panic!("unknown kind {other}"),
            };
            Ok((kind, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }
}

fn with_jobs_triggers(folder: &Path, add: bool) {
    let conn = rusqlite::Connection::open(folder.join("library.db")).unwrap();
    if add {
        conn.execute_batch(
            "CREATE TRIGGER fail_ins BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER fail_upd BEFORE UPDATE ON jobs BEGIN SELECT RAISE(ABORT, 'full'); END;
             CREATE TRIGGER fail_del BEFORE DELETE ON jobs BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
    } else {
        conn.execute_batch(
            "DROP TRIGGER IF EXISTS fail_ins;
             DROP TRIGGER IF EXISTS fail_upd;
             DROP TRIGGER IF EXISTS fail_del;",
        )
        .unwrap();
    }
}

fn sleeper(inbox: &Arc<JobInbox>) -> Receiver<bool> {
    let spawned = Arc::clone(inbox);
    let (done, over) = mpsc::channel();
    thread::spawn(move || {
        let keeps_going = spawned.wait(LIMIT);
        done.send(keeps_going).ok();
    });
    let began = Instant::now();
    while !inbox.asleep.load(Ordering::Acquire) {
        assert!(began.elapsed() < LIMIT, "thread did not wait");
        thread::yield_now();
    }
    over
}

#[test]
fn a_wake_between_idle_and_the_wait_is_not_lost() {
    let env = TestEnv::new(1);
    assert_eq!(env.run_steps(1), [REST]);
    env.workers.jobs.wake();
    let began = Instant::now();
    assert!(env.workers.jobs.wait(LIMIT));
    assert!(began.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_lost_wake_costs_thirty_seconds() {
    let env = TestEnv::new(1);
    assert_eq!(env.run_steps(1), [Duration::from_secs(30)]);
}

#[test]
fn a_wish_and_stop_wake_the_thread_that_waits() {
    let inbox = Arc::new(JobInbox::default());
    let over = sleeper(&inbox);
    inbox.missing(koma_core::ItemId(7));
    assert!(over.recv_timeout(LIMIT).unwrap());

    let over = sleeper(&inbox);
    inbox.refresh();
    assert!(over.recv_timeout(LIMIT).unwrap());

    let over = sleeper(&inbox);
    inbox.wake();
    assert!(over.recv_timeout(LIMIT).unwrap());
    let _ = inbox.take();

    let over = sleeper(&inbox);
    inbox.stop();
    assert!(!over.recv_timeout(LIMIT).unwrap());
    // Wishes after stop do nothing.
    inbox.missing(koma_core::ItemId(3));
    inbox.refresh();
    inbox.wake();
    assert!(!inbox.wait(LIMIT));
    assert_eq!(inbox.take(), Asked::default());
}

#[test]
fn a_job_that_panics_is_deferred_and_the_next_runs() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    // Run the fingerprint first so the probe is next.
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let db = Arc::clone(&env.databases);
    let ran = Arc::new(AtomicBool::new(false));
    let ran_flag = Arc::clone(&ran);
    env.probe.set(move |_, _| {
        if !ran_flag.swap(true, Ordering::Relaxed) {
            // Queue a new fingerprint job with higher priority during the panic.
            let files = db.files(src).unwrap();
            let file_id = files[0].id;
            db.write_jobs(SystemTime::now(), &mut |batch| {
                batch.enqueue_job(JobTarget::Fingerprint(file_id), job_priority::VISIBLE)
            })
            .unwrap();
            panic!("boom");
        }
        Ok(sample_probe())
    });
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let jobs = env.jobs_list();
    let fp = jobs
        .iter()
        .find(|(k, _, _)| *k == JobKind::Fingerprint)
        .unwrap();
    let probe = jobs.iter().find(|(k, _, _)| *k == JobKind::Probe).unwrap();
    assert_eq!(fp.2, 0, "new fingerprint must keep attempts 0");
    assert_eq!(
        probe.2, 1,
        "panicking probe must be deferred with attempts 1"
    );
    // Next step runs the newly queued higher-priority fingerprint job.
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    assert!(
        env.jobs_list()
            .iter()
            .all(|(k, _, _)| *k != JobKind::Fingerprint)
    );
}

#[test]
fn a_job_that_cannot_be_saved_does_not_block_the_others() {
    let env = TestEnv::new(2);
    let (seven, three) = (env.ids[0], env.ids[1]);
    env.scan_files(seven, &[("Broken Film (2020).mkv", b"broken")]);
    env.scan_files(three, &[("Good Film (2021).mkv", b"good")]);
    // Corrupt the stored path of the first file so its job fails with DbError/StoreError.
    let TestEnv {
        folder,
        databases,
        online,
        workers,
        probe,
        roots,
        ids,
        now,
    } = env;
    drop(workers);
    Arc::try_unwrap(databases).ok().unwrap().close().unwrap();
    break_text(folder.path(), "library.db", "Broken Film (2020).mkv");
    let databases = Arc::new(Databases::open(folder.path()).unwrap());
    let made = roots;
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        online,
        folder.path().to_path_buf(),
        Box::new(move |source| Arc::clone(&made[&source.id]) as Arc<dyn SourceRoot>),
        Times::default(),
        JobParts {
            probe: Box::new(SharedProbe(probe)),
            http: Box::new(FakeHttpClient::new()),
            keys: ApiKeys::default(),
            answers: None,
            pictures: None,
        },
    ));
    let watched = ids
        .iter()
        .map(|&id| WatchedSource {
            source: databases
                .user()
                .sources()
                .unwrap()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap(),
            folders: Vec::new(),
            has_files: true,
        })
        .collect();
    let start_now = lock(&now).0;
    workers.set_sources(watched, start_now);
    for &id in &ids {
        lock(&workers.states).look_ended(
            id,
            Some(RootLook {
                empty: false,
                device: None,
            }),
            start_now,
        );
    }
    let clock_ref = Arc::clone(&now);
    let clock = move || *lock(&clock_ref);
    let mut rests = Vec::new();
    with_jobs(&databases, &workers, &clock, &mut |jobs| {
        for _ in 0..4 {
            rests.push(jobs.step_caught());
        }
    });
    assert!(rests.iter().all(|&r| r == Duration::ZERO), "{rests:?}");
    // The good file finished cleanly even though the broken row failed.
    assert!(
        databases
            .files(three)
            .unwrap()
            .iter()
            .all(|f| f.fingerprinted)
    );
    let _ = seven;
    drop(folder);
}

#[test]
fn a_full_disk_slows_down_and_tells_once() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    with_jobs_triggers(env.folder.path(), true);
    let expected = [5, 10, 20, 40, 80, 160, 300, 300];
    let clock_ref = Arc::clone(&env.now);
    let clock = move || *lock(&clock_ref);
    let mut rests = Vec::new();
    with_jobs(&env.databases, &env.workers, &clock, &mut |jobs| {
        for &secs in &expected {
            let rest = jobs.step_caught();
            rests.push(rest.as_secs());
            // A wake between two steps must not shorten the rest after a failure.
            env.workers.jobs.wake();
            let short = jobs.step_caught();
            assert_eq!(short.as_secs(), secs);
            let mut c = lock(&env.now);
            c.0 += rest;
            c.1 += rest;
        }
    });
    assert_eq!(rests, expected);
    let messages = env.workers.outbox.take().messages;
    assert_eq!(messages, [Message::LibraryNotSaved]);
}

#[test]
fn a_success_resets_the_wait() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    with_jobs_triggers(env.folder.path(), true);
    let clock_ref = Arc::clone(&env.now);
    let clock = move || *lock(&clock_ref);
    with_jobs(&env.databases, &env.workers, &clock, &mut |jobs| {
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
        env.advance(Duration::from_secs(5));
        assert_eq!(jobs.step_caught(), Duration::from_secs(10));
        env.advance(Duration::from_secs(10));
        with_jobs_triggers(env.folder.path(), false);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        with_jobs_triggers(env.folder.path(), true);
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
    });
}

#[test]
fn jobs_of_a_drive_that_is_away_do_not_hold_up_others() {
    let env = TestEnv::new(2);
    let (seven, three) = (env.ids[0], env.ids[1]);
    env.scan_files(seven, &[("Away (2020).mkv", b"away")]);
    env.scan_files(three, &[("Here (2021).mkv", b"here")]);
    env.set_connected(seven, false);
    assert_eq!(env.run_steps(2), [Duration::ZERO, Duration::ZERO]);
    assert!(
        env.databases
            .files(seven)
            .unwrap()
            .iter()
            .all(|f| !f.fingerprinted)
    );
    assert!(
        env.databases
            .files(three)
            .unwrap()
            .iter()
            .all(|f| f.fingerprinted)
    );
}

#[test]
fn a_drive_that_goes_away_during_a_job_is_not_opened_again() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(
        src,
        &[
            ("Vanish A (2020).mkv", b"vanisha"),
            ("Vanish B (2021).mkv", b"vanishb"),
        ],
    );
    // Run both fingerprints so two probes are ready.
    assert_eq!(env.run_steps(2), [Duration::ZERO, Duration::ZERO]);
    let workers = Arc::clone(&env.workers);
    let now_ref = Arc::clone(&env.now);
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    env.probe.set(move |_, _| {
        count.fetch_add(1, Ordering::Relaxed);
        lock(&workers.states).look_ended(src, None, lock(&now_ref).0);
        Ok(sample_probe())
    });
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    // Next step still has a ready probe on `src`, sees it away, and defers without calling `probe`.
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[test]
fn stop_during_a_job_leaves_it_ready() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let workers = Arc::clone(&env.workers);
    env.probe.set(move |_, interrupt| {
        workers.jobs.stop();
        assert!(interrupt.is_triggered());
        Err(ProbeError::Source(koma_core::SourceError::Interrupted))
    });
    assert_eq!(env.run_steps(1), [REST]);
    assert!(!env.workers.jobs.wait(LIMIT));
    let jobs = env.jobs_list();
    let probe = jobs.iter().find(|(k, _, _)| *k == JobKind::Probe).unwrap();
    assert_eq!(probe.2, 0);
    assert!(env.workers.outbox.take().messages.is_empty());
}

#[test]
fn damage_ends_the_jobs_and_the_scans() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(src, &[("Damaged Film (2020).mkv", b"damaged")]);
    let TestEnv {
        folder,
        databases,
        online,
        workers,
        probe,
        roots,
        ids,
        now,
    } = env;
    drop(workers);
    Arc::try_unwrap(databases).ok().unwrap().close().unwrap();
    break_pages(folder.path(), "library.db", "Damaged Film (2020).mkv");
    let databases = Arc::new(Databases::open(folder.path()).unwrap());
    let made = roots;
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        online,
        folder.path().to_path_buf(),
        Box::new(move |source| Arc::clone(&made[&source.id]) as Arc<dyn SourceRoot>),
        Times::default(),
        JobParts {
            probe: Box::new(SharedProbe(probe)),
            http: Box::new(FakeHttpClient::new()),
            keys: ApiKeys::default(),
            answers: None,
            pictures: None,
        },
    ));
    let start_now = lock(&now).0;
    let source = databases
        .user()
        .sources()
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    workers.set_sources(
        vec![WatchedSource {
            source,
            folders: Vec::new(),
            has_files: true,
        }],
        start_now,
    );
    lock(&workers.states).look_ended(
        ids[0],
        Some(RootLook {
            empty: false,
            device: None,
        }),
        start_now,
    );
    let clock_ref = Arc::clone(&now);
    let clock = move || *lock(&clock_ref);
    let mut rest = Duration::ZERO;
    with_jobs(&databases, &workers, &clock, &mut |jobs| {
        rest = jobs.step_caught();
    });
    assert_eq!(rest, REST);
    assert!(folder.path().join("check-databases").is_file());
    assert_eq!(workers.outbox.take().messages, [Message::Damaged]);
    assert!(!workers.jobs.wait(LIMIT));
    assert!(!workers.scans.wait(Instant::now() + LIMIT));
}

#[test]
fn a_late_job_keeps_the_databases() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let (entered_tx, entered) = mpsc::channel();
    let (release_tx, release) = mpsc::channel::<()>();
    let entered_slot = Mutex::new(Some(entered_tx));
    let release_rx = Mutex::new(release);
    env.probe.set(move |_, _| {
        if let Some(tx) = lock(&entered_slot).take() {
            tx.send(()).ok();
        }
        let _ = lock(&release_rx).recv_timeout(LIMIT);
        Ok(sample_probe())
    });
    // Keep the watch thread from marking `src` away before `koma-jobs` picks the probe.
    env.roots[&src].looks([Ok(RootLook {
        empty: false,
        device: None,
    })]);
    let weak: Weak<Databases> = Arc::downgrade(&env.databases);
    env.workers.first_frame_drawn(true);
    env.workers.start_threads(&env.databases);
    entered.recv_timeout(LIMIT).unwrap();
    drop(env.databases);
    env.workers.stop();
    assert!(!env.workers.join_writers(Duration::ZERO));
    assert!(weak.upgrade().is_some());
    assert!(env.workers.join_watchers(LIMIT));
    drop(release_tx);
    // Let the blocked probe return cleanly so the late job drops the databases.
    let deadline = Instant::now() + LIMIT;
    while weak.upgrade().is_some() && Instant::now() < deadline {
        thread::yield_now();
    }
    assert!(weak.upgrade().is_none());
}

#[test]
fn the_store_starts_koma_jobs_after_the_first_frame() {
    let folder = tempfile::tempdir().unwrap();
    let databases = Arc::new(Databases::open(folder.path()).unwrap());
    let online = Arc::new(Online::new());
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        online,
        folder.path().to_path_buf(),
        Box::new(|_| Arc::new(FakeRoot::default()) as Arc<dyn SourceRoot>),
        Times::default(),
        fake_parts(),
    ));
    let (seen_tx, seen) = mpsc::channel();
    let tx = Mutex::new(seen_tx);
    workers.set_writers(ThreadGroup::new(Box::new(move |name, _| {
        lock(&tx).send(name).ok();
        thread::Builder::new().spawn(|| {})
    })));
    workers.databases_open(&databases).unwrap();
    workers.first_frame_drawn(true);
    let mut names = Vec::new();
    for _ in 0..2 {
        names.push(seen.recv_timeout(LIMIT).unwrap());
    }
    assert_eq!(names, ["koma-scan", "koma-jobs"]);
    workers.stop();
    workers.finish_store();
    assert!(workers.join_writers(LIMIT));
}

#[test]
fn a_refused_job_thread_is_started_by_the_next_step() {
    let folder = tempfile::tempdir().unwrap();
    let databases = Arc::new(Databases::open(folder.path()).unwrap());
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        Arc::new(Online::new()),
        folder.path().to_path_buf(),
        Box::new(|_| Arc::new(FakeRoot::default()) as Arc<dyn SourceRoot>),
        Times::default(),
        fake_parts(),
    ));
    let (seen_tx, seen) = mpsc::channel();
    let count = AtomicUsize::new(0);
    workers.set_writers(ThreadGroup::new(Box::new(move |name, _| {
        seen_tx.send(name.clone()).ok();
        if name == "koma-jobs" && count.fetch_add(1, Ordering::Relaxed) == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::WouldBlock));
        }
        thread::Builder::new().spawn(|| {})
    })));
    workers.first_frame_drawn(true);
    workers.start_threads(&databases);
    workers.start_threads(&databases);
    let names: Vec<String> = seen.try_iter().collect();
    assert_eq!(names, ["koma-scan", "koma-jobs", "koma-jobs"]);
    workers.stop();
    assert!(workers.join_writers(LIMIT));
}

#[test]
fn a_file_is_fingerprinted_and_probed() {
    let folder = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    fs::copy(SAMPLE, media.path().join("Sample (2020).mp4")).unwrap();
    let databases = Arc::new(Databases::open(folder.path()).unwrap());
    let id = databases
        .user()
        .add_source("Media", media.path().to_str().unwrap())
        .unwrap();
    let source = databases
        .user()
        .sources()
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        Arc::new(Online::new()),
        folder.path().to_path_buf(),
        local_roots(),
        Times::default(),
        JobParts {
            probe: Box::new(FfmpegProbe),
            http: Box::new(FakeHttpClient::new()),
            keys: ApiKeys::default(),
            answers: None,
            pictures: None,
        },
    ));
    let now = Instant::now();
    let wall = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    workers.set_sources(
        vec![WatchedSource {
            source,
            folders: Vec::new(),
            has_files: false,
        }],
        now,
    );
    lock(&workers.states).look_ended(
        id,
        Some(RootLook {
            empty: false,
            device: None,
        }),
        now,
    );
    let root = workers.root(id).unwrap();
    scan_source(
        id,
        root.media(),
        databases.as_ref(),
        wall,
        &Interrupt::new(),
    )
    .unwrap();
    let clock = move || (now, wall);
    with_jobs(&databases, &workers, &clock, &mut |jobs| {
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
    });
    let files = databases.files(id).unwrap();
    assert_eq!(files.len(), 1);
    assert!(files[0].fingerprinted);
    let conn = rusqlite::Connection::open(folder.path().join("library.db")).unwrap();
    let width: Option<u32> = conn
        .query_row(
            "SELECT width FROM files WHERE id = ?1",
            [files[0].id.0],
            |r| r.get(0),
        )
        .unwrap();
    assert!(width.is_some());
}
