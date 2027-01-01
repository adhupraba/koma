use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use koma_core::fakes::MemorySource;
use koma_core::{
    Entry, EntryKind, FileStat, HdrKind, ItemId, ItemKey, JobKind, JobStore, JobTarget, MediaTime,
    ProbeError, ProbeInfo, RootLook, SourceId, VPath, job_priority,
};
use koma_db::Databases;
use koma_ffmpeg::FfmpegProbe;
use koma_library::scan::scan_source;
use koma_metadata::keys::ApiKeys;
use koma_net::HttpRequest;
use koma_net::HttpResponse;
use koma_net::NetError;
use koma_net::OfflineFlag;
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
/// How long a woken thread may take to say so: far below the `LIMIT` it waits, so a lost wake fails the test.
const WOKEN: Duration = Duration::from_secs(2);

const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../koma-ffmpeg/tests/media/h264-aac.mp4"
);

type ProbeHook = Box<dyn Fn(&VPath, &Interrupt) -> Result<ProbeInfo, ProbeError> + Send + Sync>;
type SendHook = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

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

/// Wrapper sharing an `Arc<FakeHttpClient>` and the [`OfflineFlag`] so tests match `NetClient`'s offline short-circuit.
struct SharedHttp {
    inner: Arc<FakeHttpClient>,
    offline: OfflineFlag,
    on_send: SendHook,
}

impl HttpClient for SharedHttp {
    fn send(&self, request: &HttpRequest, interrupt: &Interrupt) -> Result<HttpResponse, NetError> {
        if self.offline.is_offline() {
            return Err(NetError::Offline);
        }
        let hook = lock(&self.on_send).take();
        if let Some(hook) = hook {
            hook();
        }
        self.inner.send(request, interrupt)
    }
}

/// Real fixture creating sources whose `SourceId` values are assigned by `SQLite`.
struct TestEnv {
    folder: TempDir,
    answers_dir: Option<TempDir>,
    pictures_dir: Option<TempDir>,
    databases: Arc<Databases>,
    online: Arc<Online>,
    workers: Arc<Workers>,
    probe: Arc<HookProbe>,
    http: Arc<FakeHttpClient>,
    on_send: SendHook,
    roots: std::collections::BTreeMap<SourceId, Arc<FakeRoot>>,
    ids: Vec<SourceId>,
    now: Arc<Mutex<(Instant, SystemTime)>>,
}

impl TestEnv {
    fn new(count: usize) -> Self {
        let probe = Arc::new(HookProbe::ok());
        let http = Arc::new(FakeHttpClient::new());
        let on_send = Arc::new(Mutex::new(None));
        let online = Arc::new(Online::new());
        let parts = JobParts {
            probe: Box::new(SharedProbe(Arc::clone(&probe))),
            http: Box::new(SharedHttp {
                inner: Arc::clone(&http),
                offline: online.flag(),
                on_send: Arc::clone(&on_send),
            }),
            keys: ApiKeys::default(),
            answers: None,
            pictures: None,
        };
        Self::with_parts(count, online, parts, probe, http, on_send, None, None)
    }

    fn with_providers(count: usize, tmdb_key: Option<&str>) -> Self {
        let probe = Arc::new(HookProbe::ok());
        let http = Arc::new(FakeHttpClient::new());
        let on_send = Arc::new(Mutex::new(None));
        let online = Arc::new(Online::new());
        let pictures_dir = tempfile::tempdir().unwrap();
        let pictures = DiskCache::open(pictures_dir.path(), 16 * 1024 * 1024).unwrap();
        let parts = JobParts {
            probe: Box::new(SharedProbe(Arc::clone(&probe))),
            http: Box::new(SharedHttp {
                inner: Arc::clone(&http),
                offline: online.flag(),
                on_send: Arc::clone(&on_send),
            }),
            keys: ApiKeys::with_built_in(tmdb_key, None),
            answers: None,
            pictures: Some(pictures),
        };
        Self::with_parts(
            count,
            online,
            parts,
            probe,
            http,
            on_send,
            None,
            Some(pictures_dir),
        )
    }

    fn with_caches(count: usize, tmdb_key: Option<&str>) -> Self {
        let probe = Arc::new(HookProbe::ok());
        let http = Arc::new(FakeHttpClient::new());
        let on_send = Arc::new(Mutex::new(None));
        let online = Arc::new(Online::new());
        let answers_dir = tempfile::tempdir().unwrap();
        let pictures_dir = tempfile::tempdir().unwrap();
        let answers = DiskCache::open(answers_dir.path(), 16 * 1024 * 1024).unwrap();
        let pictures = DiskCache::open(pictures_dir.path(), 16 * 1024 * 1024).unwrap();
        let parts = JobParts {
            probe: Box::new(SharedProbe(Arc::clone(&probe))),
            http: Box::new(SharedHttp {
                inner: Arc::clone(&http),
                offline: online.flag(),
                on_send: Arc::clone(&on_send),
            }),
            keys: ApiKeys::with_built_in(tmdb_key, None),
            answers: Some(answers),
            pictures: Some(pictures),
        };
        Self::with_parts(
            count,
            online,
            parts,
            probe,
            http,
            on_send,
            Some(answers_dir),
            Some(pictures_dir),
        )
    }

    #[allow(clippy::too_many_arguments)] // Test fixture builder keeping optional cache temp dirs alive.
    fn with_parts(
        count: usize,
        online: Arc<Online>,
        parts: JobParts,
        probe: Arc<HookProbe>,
        http: Arc<FakeHttpClient>,
        on_send: SendHook,
        answers_dir: Option<TempDir>,
        pictures_dir: Option<TempDir>,
    ) -> Self {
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
            answers_dir,
            pictures_dir,
            databases,
            online,
            workers,
            probe,
            http,
            on_send,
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
        let mut rests = Vec::with_capacity(count);
        self.in_session(&mut |jobs| {
            for _ in 0..count {
                rests.push(jobs.step_caught());
            }
        });
        rests
    }

    fn in_session(&self, work: &mut dyn FnMut(&mut Jobs<'_>)) {
        let clock_ref = Arc::clone(&self.now);
        let clock = move || *lock(&clock_ref);
        with_jobs(&self.databases, &self.workers, &clock, work);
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
    assert!(over.recv_timeout(WOKEN).unwrap());

    let over = sleeper(&inbox);
    inbox.refresh();
    assert!(over.recv_timeout(WOKEN).unwrap());

    let over = sleeper(&inbox);
    inbox.wake();
    assert!(over.recv_timeout(WOKEN).unwrap());
    let _ = inbox.take();

    let over = sleeper(&inbox);
    inbox.visible(&[koma_core::ItemId(5)]);
    assert!(over.recv_timeout(WOKEN).unwrap());
    let _ = inbox.take();

    let over = sleeper(&inbox);
    inbox.stop();
    assert!(!over.recv_timeout(WOKEN).unwrap());
    // Wishes after stop do nothing.
    inbox.missing(koma_core::ItemId(3));
    inbox.refresh();
    inbox.visible(&[koma_core::ItemId(3)]);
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
        answers_dir: _,
        pictures_dir: _,
        databases,
        online,
        workers,
        probe,
        http: _,
        on_send: _,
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
    let conn = rusqlite::Connection::open(folder.path().join("library.db")).unwrap();
    let deferred: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'fingerprint' AND attempts = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(deferred, 1);
    drop(conn);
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
        // Run the first upkeep before filling the disk so the 5-minute upkeep does not interrupt failure #7.
        jobs.upkeep_at = lock(&env.now).0 + UPKEEP;
        for (idx, &secs) in expected.iter().enumerate() {
            let rest = jobs.step_caught();
            rests.push(rest.as_secs());
            if idx == 1 {
                assert!(env.workers.outbox.take().messages.is_empty());
            } else if idx == 2 {
                assert_eq!(
                    env.workers.outbox.take().messages,
                    [Message::LibraryNotSaved]
                );
            }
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
    assert!(env.workers.outbox.take().messages.is_empty());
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
        answers_dir: _,
        pictures_dir: _,
        databases,
        online,
        workers,
        probe,
        http: _,
        on_send: _,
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
    assert_eq!(names, ["koma-scan", "koma-jobs", "koma-open", "koma-jobs"]);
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

const SEARCH_OK: &[u8] = br#"{"results":[{"id":42,"title":"Alpha","release_date":"2020-01-01"}]}"#;
const MOVIE_42: &[u8] =
    br#"{"id":42,"title":"Alpha","overview":"About Alpha.","release_date":"2020-01-01"}"#;
const LOCAL_NFO: &[u8] = br"<movie><title>Local Alpha</title><plot>From disk.</plot></movie>";

fn finish_fp_and_probe(env: &TestEnv, file_count: usize) {
    // Fingerprint and probe run before match/enrich; drain them first.
    let steps = file_count * 2;
    assert_eq!(env.run_steps(steps), vec![Duration::ZERO; steps]);
}

fn match_item_id(env: &TestEnv, title: &str) -> ItemId {
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    let id: i64 = conn
        .query_row("SELECT id FROM items WHERE title = ?1", [title], |r| {
            r.get(0)
        })
        .unwrap();
    ItemId(id)
}

fn item_title_and_summary(env: &TestEnv, item: ItemId) -> (String, Option<String>) {
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.query_row(
        "SELECT title, overview FROM items WHERE id = ?1",
        [item.0],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

fn set_item_matched(env: &TestEnv, item: ItemId, tmdb_id: u64) {
    let wall = lock(&env.now).1;
    let key = ItemKey::movie(tmdb_id);
    env.databases
        .write_jobs(wall, &mut |batch| {
            batch.set_match(item, &key, false)?;
            batch.enqueue_job(JobTarget::Enrich(item), job_priority::DETAILS)
        })
        .unwrap();
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.execute(
        "DELETE FROM jobs WHERE kind = 'match' AND target = ?1",
        [item.0],
    )
    .unwrap();
}

#[test]
fn nothing_is_asked_before_the_notice() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.stored(false); // Online, but notice is still open.
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let item = match_item_id(&env, "Alpha");
    env.databases
        .write_jobs(lock(&env.now).1, &mut |batch| {
            batch.enqueue_job(JobTarget::Enrich(item), job_priority::DETAILS)
        })
        .unwrap();
    // Both match and enrich stay untouched while notice is open.
    assert_eq!(env.run_steps(1), [REST]);
    assert!(env.http.requests().is_empty());
    let jobs = env.jobs_list();
    assert!(jobs.iter().any(|(k, _, a)| *k == JobKind::Match && *a == 0));
    assert!(
        jobs.iter()
            .any(|(k, _, a)| *k == JobKind::Enrich && *a == 0)
    );
}

#[test]
fn closing_the_notice_starts_the_matches() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    assert_eq!(env.run_steps(1), [REST]);
    assert!(env.http.requests().is_empty());
    // Clear any prior wake before reading settings via store_thread.
    let _ = env.workers.jobs.wait(Duration::ZERO);
    env.databases
        .user()
        .set_first_start_notice_seen(true)
        .unwrap();
    crate::store_thread::read_settings_once(Arc::clone(&env.databases), Arc::clone(&env.workers));
    let began = Instant::now();
    assert!(env.workers.jobs.wait(LIMIT));
    assert!(began.elapsed() < Duration::from_secs(2));
    env.http
        .push_ok("https://api.themoviedb.org/3/search/movie", SEARCH_OK);
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    assert_eq!(env.http.requests().len(), 1);
}

#[test]
fn the_client_shares_the_switch() {
    let online = Online::new();
    let parts = JobParts::new(&online, None, None);
    let request = HttpRequest::get(
        koma_net::ProviderId::Tmdb,
        "https://api.themoviedb.org/3/test",
    );
    assert_eq!(
        parts.http.send(&request, &Interrupt::new()),
        Err(NetError::Offline)
    );
}

#[test]
fn offline_a_match_waits_untouched_and_local_details_are_saved() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(true);
    env.scan_files(
        src,
        &[
            ("Alpha (2020).mkv", b"alpha"),
            ("Alpha (2020).nfo", LOCAL_NFO),
            ("Beta (2021).mkv", b"beta"),
        ],
    );
    finish_fp_and_probe(&env, 2);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    // Match on Beta stays untouched; Enrich on Alpha saves NFO details without any HTTP request.
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    assert!(env.http.requests().is_empty());
    let (title, summary) = item_title_and_summary(&env, alpha);
    assert_eq!(title, "Local Alpha");
    assert_eq!(summary.as_deref(), Some("From disk."));
    let jobs = env.jobs_list();
    assert!(jobs.iter().any(|(k, _, a)| *k == JobKind::Match && *a == 0));
}

#[test]
fn back_online_the_waiting_titles_are_tried_at_once() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    let future = i64::try_from(
        (lock(&env.now).1 + Duration::from_mins(30))
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    env.in_session(&mut |jobs| {
        // First step online sets `asked = true` while there are no jobs yet.
        assert_eq!(jobs.step_caught(), REST);
        // Going offline flips `asked` back to `false`.
        env.online.stored(true);
        assert_eq!(jobs.step_caught(), REST);
        env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
        assert_eq!(jobs.step_caught(), Duration::ZERO); // Fingerprint
        assert_eq!(jobs.step_caught(), Duration::ZERO); // Probe
        let alpha = match_item_id(&env, "Alpha");
        set_item_matched(&env, alpha, 42);
        let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
        conn.execute(
            "UPDATE jobs SET attempts = 5, not_before = ?1 WHERE kind = 'enrich' AND target = ?2",
            [future, alpha.0],
        )
        .unwrap();
        drop(conn);
        // Still offline: waiting enrichment stays deferred.
        assert_eq!(jobs.step_caught(), REST);
        assert!(env.http.requests().is_empty());
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        env.online.stored(false);
        // Coming back online resets waiting jobs via retry_source and runs the enrichment immediately.
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(!env.http.requests().is_empty());
    });
}

#[test]
fn a_failure_leaves_the_other_matches_untouched() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(
        src,
        &[
            ("Alpha (2020).mkv", b"alpha"),
            ("Beta (2021).mkv", b"beta"),
            ("Gamma (2022).mkv", b"gamma"),
        ],
    );
    finish_fp_and_probe(&env, 3);
    env.http.push(Ok(HttpResponse {
        status: 500,
        headers: Vec::new(),
        body: Vec::new(),
        final_url: "https://api.themoviedb.org/3/search/movie".to_owned(),
    }));
    // First match fails and pauses provider; next step finds no allowed match job and rests.
    assert_eq!(env.run_steps(2), [Duration::ZERO, REST]);
    assert_eq!(env.http.requests().len(), 1);
    let jobs = env.jobs_list();
    let untouched = jobs
        .iter()
        .filter(|(k, _, a)| *k == JobKind::Match && *a == 0)
        .count();
    assert_eq!(untouched, 2);
}

#[test]
fn one_job_tries_after_the_pause() {
    // Part (a): a failing match pauses other matches for exactly PROVIDER_PAUSE.
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(
        src,
        &[("Alpha (2020).mkv", b"alpha"), ("Beta (2021).mkv", b"beta")],
    );
    finish_fp_and_probe(&env, 2);
    env.in_session(&mut |jobs| {
        // Keep the 5-minute upkeep out of the exact PROVIDER_PAUSE boundary check.
        jobs.upkeep_at = lock(&env.now).0 + UPKEEP;
        env.http.push(Ok(HttpResponse {
            status: 500,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://api.themoviedb.org/3/search/movie".to_owned(),
        }));
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        env.advance(
            PROVIDER_PAUSE
                .checked_sub(Duration::from_millis(1))
                .unwrap(),
        );
        assert_eq!(jobs.step_caught(), REST);
        assert_eq!(env.http.requests().len(), 1);
        env.advance(Duration::from_millis(1));
        env.http
            .push_ok("https://api.themoviedb.org/3/search/movie", SEARCH_OK);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert_eq!(env.http.requests().len(), 2);
    });

    // Part (b): a failing enrichment anchors the pause to step-start `now`, even if the HTTP call took 2 seconds.
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    let clock_ref = Arc::clone(&env.now);
    *lock(&env.on_send) = Some(Box::new(move || {
        let mut clock = lock(&clock_ref);
        clock.0 += Duration::from_secs(2);
        clock.1 += Duration::from_secs(2);
    }));
    env.in_session(&mut |jobs| {
        jobs.upkeep_at = lock(&env.now).0 + UPKEEP;
        env.http.push(Ok(HttpResponse {
            status: 500,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://api.themoviedb.org/3/movie/42".to_owned(),
        }));
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        // Clock is now step_start + 2s; advance to step_start + PROVIDER_PAUSE - 1ms.
        env.advance(
            PROVIDER_PAUSE
                .checked_sub(Duration::from_secs(2) + Duration::from_millis(1))
                .unwrap(),
        );
        assert_eq!(jobs.step_caught(), REST);
        assert_eq!(env.http.requests().len(), 1);
        // Exactly at step_start + PROVIDER_PAUSE, the failed enrichment is eligible again.
        env.advance(Duration::from_millis(1));
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert_eq!(env.http.requests().len(), 2);
    });
}

#[test]
fn after_an_answer_the_provider_stays_open() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(
        src,
        &[("Alpha (2020).mkv", b"alpha"), ("Beta (2021).mkv", b"beta")],
    );
    finish_fp_and_probe(&env, 2);
    env.http
        .push_ok("https://api.themoviedb.org/3/search/movie", SEARCH_OK);
    env.http
        .push_ok("https://api.themoviedb.org/3/search/movie", SEARCH_OK);
    assert_eq!(env.run_steps(2), [Duration::ZERO, Duration::ZERO]);
    assert_eq!(env.http.requests().len(), 2);
}

#[test]
fn local_details_are_saved_during_the_pause() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(
        src,
        &[
            ("Alpha (2020).mkv", b"alpha"),
            ("Alpha (2020).nfo", LOCAL_NFO),
            ("Beta (2021).mkv", b"beta"),
        ],
    );
    finish_fp_and_probe(&env, 2);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    env.in_session(&mut |jobs| {
        // Keep the 5-minute upkeep out of the exact PROVIDER_PAUSE boundary check.
        jobs.upkeep_at = lock(&env.now).0 + UPKEEP;
        env.http.push(Ok(HttpResponse {
            status: 500,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://api.themoviedb.org/3/search/movie".to_owned(),
        }));
        // Beta fails and starts the 5-minute pause.
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert_eq!(env.http.requests().len(), 1);
        // Alpha's local NFO details are still saved during the pause without asking the network.
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert_eq!(env.http.requests().len(), 1);
    });
    let (title, summary) = item_title_and_summary(&env, alpha);
    assert_eq!(title, "Local Alpha");
    assert_eq!(summary.as_deref(), Some("From disk."));
}

#[test]
fn without_a_store_of_pictures_nothing_is_matched() {
    let env = TestEnv::new(1);
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    assert_eq!(env.run_steps(1), [REST]);
    assert!(env.http.requests().is_empty());
    assert!(
        env.jobs_list()
            .iter()
            .any(|(k, _, a)| *k == JobKind::Match && *a == 0)
    );
}

fn has_enrich_job(env: &TestEnv, item: ItemId) -> bool {
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM jobs WHERE kind = 'enrich' AND target = ?1",
            [item.0],
            |r| r.get(0),
        )
        .unwrap();
    count == 1
}

fn delete_enrich_job(env: &TestEnv, item: ItemId) {
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.execute(
        "DELETE FROM jobs WHERE kind = 'enrich' AND target = ?1",
        [item.0],
    )
    .unwrap();
}

fn take_clean_up(env: &TestEnv) -> bool {
    matches!(
        env.workers.scans.take(false, &env.ids),
        Some((koma_library::scan_queue::ScanTask::CleanUp, _))
    )
}

fn replace_dir_with_file(dir: &Path) {
    fs::remove_dir_all(dir).unwrap();
    fs::write(dir, b"not a directory").unwrap();
}

#[test]
fn upkeep_comes_after_five_minutes_and_a_day() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let answers = env.workers.parts.answers.as_ref().unwrap();
    let pictures = env.workers.parts.pictures.as_ref().unwrap();
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    env.in_session(&mut |jobs| {
        let wall = lock(&env.now).1;
        answers
            .put("ans", 200, b"{}", Duration::from_secs(1), wall)
            .unwrap();
        pictures
            .put("pic", 200, b"img", Duration::from_secs(1), wall)
            .unwrap();

        // One second before the first upkeep: nothing runs.
        env.advance(FIRST_UPKEEP.checked_sub(Duration::from_secs(1)).unwrap());
        assert_eq!(jobs.step_caught(), REST);
        assert!(answers.get("ans", wall).is_some());
        assert!(!has_enrich_job(&env, alpha));
        assert!(!take_clean_up(&env));

        // At 5 minutes: upkeep queues old details, sweeps caches, and asks for clean-up.
        env.advance(Duration::from_secs(1));
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(answers.get("ans", wall).is_none());
        assert!(pictures.get("pic", wall).is_none());
        assert!(has_enrich_job(&env, alpha));
        assert!(take_clean_up(&env));
        env.workers.scans.done();

        // Seed again and verify the second upkeep waits a full day.
        delete_enrich_job(&env, alpha);
        let wall = lock(&env.now).1;
        answers
            .put("ans2", 200, b"{}", Duration::from_secs(1), wall)
            .unwrap();
        env.advance(UPKEEP.checked_sub(Duration::from_secs(1)).unwrap());
        assert_eq!(jobs.step_caught(), REST);
        assert!(answers.get("ans2", wall).is_some());
        assert!(!has_enrich_job(&env, alpha));
        assert!(!take_clean_up(&env));

        env.advance(Duration::from_secs(1));
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(answers.get("ans2", wall).is_none());
        assert!(has_enrich_job(&env, alpha));
        assert!(take_clean_up(&env));
        env.workers.scans.done();
    });
}

#[test]
fn a_clock_that_jumps_does_not_move_upkeep() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    env.in_session(&mut |jobs| {
        // Wall clock jumps 10 years forward while monotonic `now` stays put.
        lock(&env.now).1 += Duration::from_hours(24 * 365 * 10);
        assert_eq!(jobs.step_caught(), REST);
        assert!(!has_enrich_job(&env, alpha));
        assert!(!take_clean_up(&env));
    });
}

#[test]
fn one_failed_sweep_does_not_stop_the_other_parts() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let answers_dir = env.answers_dir.as_ref().unwrap().path().to_path_buf();
    let pictures = env.workers.parts.pictures.as_ref().unwrap();
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    let ((), log) = crate::logging::tests::logged(|| {
        env.in_session(&mut |jobs| {
            let wall = lock(&env.now).1;
            pictures
                .put("pic", 200, b"img", Duration::from_secs(1), wall)
                .unwrap();
            replace_dir_with_file(&answers_dir);
            env.advance(FIRST_UPKEEP);
            assert_eq!(jobs.step_caught(), Duration::ZERO);
            assert!(pictures.get("pic", wall).is_none());
            assert!(has_enrich_job(&env, alpha));
            assert!(take_clean_up(&env));
            env.workers.scans.done();
        });
    });
    assert!(log.contains("cache upkeep failed"));
    assert!(log.contains("answers"));
}

#[test]
fn a_cache_folder_that_is_gone_is_no_failure() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let answers_dir = env.answers_dir.as_ref().unwrap().path().to_path_buf();
    let pictures_dir = env.pictures_dir.as_ref().unwrap().path().to_path_buf();
    let ((), log) = crate::logging::tests::logged(|| {
        env.in_session(&mut |jobs| {
            fs::remove_dir_all(&answers_dir).unwrap();
            fs::remove_dir_all(&pictures_dir).unwrap();
            env.advance(FIRST_UPKEEP);
            assert_eq!(jobs.step_caught(), Duration::ZERO);
            assert!(take_clean_up(&env));
            env.workers.scans.done();
        });
    });
    assert!(log.is_empty(), "unexpected log output: {log}");
}

#[test]
fn upkeep_comes_during_endless_work() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    let names: Vec<(String, &[u8])> = (0..10)
        .map(|i| (format!("Film {i} (2020).mkv"), b"data" as &[u8]))
        .collect();
    let refs: Vec<(&str, &[u8])> = names.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    env.scan_files(src, &refs);

    env.in_session(&mut |jobs| {
        // 20 jobs ready (10 fingerprints + 10 probes); upkeep becomes due after the 10th.
        for _ in 0..10 {
            assert_eq!(jobs.step_caught(), Duration::ZERO);
        }
        assert!(!take_clean_up(&env));
        env.advance(FIRST_UPKEEP);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(take_clean_up(&env));
        env.workers.scans.done();
    });
}

#[test]
fn upkeep_waits_for_playback() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    env.in_session(&mut |jobs| {
        env.databases.set_playing(Some(alpha)).unwrap();
        env.advance(FIRST_UPKEEP);
        assert_eq!(jobs.step_caught(), REST);
        assert!(!has_enrich_job(&env, alpha));
        assert!(!take_clean_up(&env));

        env.databases.set_playing(None).unwrap();
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(has_enrich_job(&env, alpha));
        assert!(take_clean_up(&env));
        env.workers.scans.done();
    });
}

fn enrich_priority(env: &TestEnv, item: ItemId) -> Option<i32> {
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    let mut statement = conn
        .prepare("SELECT priority FROM jobs WHERE kind = 'enrich' AND target = ?1")
        .unwrap();
    let mut rows = statement.query_map([item.0], |row| row.get(0)).unwrap();
    rows.next().map(Result::unwrap)
}

/// Two matched films whose details wait, "Alpha" queued before "Bravo".
fn two_films_with_waiting_details(env: &TestEnv) -> (ItemId, ItemId) {
    env.scan_files(
        env.ids[0],
        &[
            ("Alpha (2020).mkv", b"alpha"),
            ("Bravo (2020).mkv", b"bravo"),
        ],
    );
    finish_fp_and_probe(env, 2);
    let (alpha, bravo) = (match_item_id(env, "Alpha"), match_item_id(env, "Bravo"));
    set_item_matched(env, alpha, 99);
    set_item_matched(env, bravo, 42);
    (alpha, bravo)
}

#[test]
fn titles_on_screen_are_enriched_first() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    env.online.notice_closed();
    env.online.stored(false);
    let (_, bravo) = two_films_with_waiting_details(&env);

    env.workers.visible(&[bravo]);
    env.http
        .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let requests = env.http.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.contains("/movie/42"));
}

#[test]
fn a_wish_for_titles_on_screen_queues_no_job() {
    // The notice is open, so no details are fetched and the priorities can be read.
    let env = TestEnv::with_providers(1, Some("test-key"));
    let (alpha, bravo) = two_films_with_waiting_details(&env);
    delete_enrich_job(&env, bravo);

    env.in_session(&mut |jobs| {
        env.workers.visible(&[alpha, bravo]);
        assert_eq!(jobs.step_caught(), REST);
        assert!(jobs.visible.is_empty());
    });
    assert_eq!(enrich_priority(&env, alpha), Some(job_priority::VISIBLE));
    assert_eq!(enrich_priority(&env, bravo), None);
}

#[test]
fn a_wish_that_cannot_be_saved_is_tried_again() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let (alpha, bravo) = two_films_with_waiting_details(&env);

    env.in_session(&mut |jobs| {
        with_jobs_triggers(env.folder.path(), true);
        env.workers.visible(&[alpha]);
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
        assert_eq!(enrich_priority(&env, alpha), Some(job_priority::DETAILS));

        with_jobs_triggers(env.folder.path(), false);
        env.advance(Duration::from_secs(5));
        assert_eq!(jobs.step_caught(), REST);
    });
    assert_eq!(enrich_priority(&env, alpha), Some(job_priority::VISIBLE));
    assert_eq!(enrich_priority(&env, bravo), Some(job_priority::DETAILS));
}

#[test]
fn an_empty_wish_withdraws_one_that_could_not_be_saved() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let (alpha, _) = two_films_with_waiting_details(&env);

    env.in_session(&mut |jobs| {
        with_jobs_triggers(env.folder.path(), true);
        env.workers.visible(&[alpha]);
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));

        with_jobs_triggers(env.folder.path(), false);
        env.workers.visible(&[]);
        env.advance(Duration::from_secs(5));
        assert_eq!(jobs.step_caught(), REST);
    });
    assert_eq!(enrich_priority(&env, alpha), Some(job_priority::DETAILS));
}

#[test]
fn only_the_newest_wish_for_titles_on_screen_waits() {
    let inbox = JobInbox::default();
    inbox.visible(&[ItemId(4), ItemId(9)]);
    inbox.visible(&[ItemId(2)]);
    assert_eq!(inbox.take().visible, Some(vec![ItemId(2)]));
    assert_eq!(inbox.take().visible, None);
    inbox.visible(&[ItemId(4)]);
    inbox.visible(&[]);
    assert_eq!(inbox.take().visible, Some(Vec::new()));
}

#[test]
fn a_missing_picture_is_fetched_first() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    let names: Vec<(String, &[u8])> = (0..100)
        .map(|i| (format!("Film {i:03} (2020).mkv"), b"data" as &[u8]))
        .collect();
    let refs: Vec<(&str, &[u8])> = names.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    env.scan_files(src, &refs);
    let target_item = match_item_id(&env, "Film 099");
    set_item_matched(&env, target_item, 99);
    delete_enrich_job(&env, target_item);

    env.workers.picture_missing(target_item);
    env.http
        .push_ok("https://api.themoviedb.org/3/movie/99", MOVIE_42);
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let requests = env.http.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.contains("/movie/99"));
}

#[test]
fn an_item_reported_during_its_job_is_queued_after_it() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);

    let workers = Arc::clone(&env.workers);
    *lock(&env.on_send) = Some(Box::new(move || {
        workers.picture_missing(alpha);
    }));
    env.in_session(&mut |jobs| {
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        // The completed job did not drop the report that arrived during it; the next step queues it.
        assert!(!has_enrich_job(&env, alpha));
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(jobs.missing.is_empty());
        assert_eq!(env.http.requests().len(), 2);
    });
}

#[test]
fn every_end_of_an_enrichment_is_told() {
    // Completed.
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    env.http
        .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
    let _ = env.workers.outbox.take();
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let updates = env.workers.outbox.take();
    assert!(updates.library_changed);
    assert!(updates.retry.contains(&alpha));

    // Deferred (provider 500).
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    env.http.push(Ok(HttpResponse {
        status: 500,
        headers: Vec::new(),
        body: Vec::new(),
        final_url: "https://api.themoviedb.org/3/movie/42".to_owned(),
    }));
    let _ = env.workers.outbox.take();
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let updates = env.workers.outbox.take();
    assert!(updates.library_changed);
    assert!(updates.retry.contains(&alpha));

    // Panic inside provider call.
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    *lock(&env.on_send) = Some(Box::new(|| panic!("boom in enrich")));
    let _ = env.workers.outbox.take();
    assert_eq!(env.run_steps(1), [Duration::ZERO]);
    let updates = env.workers.outbox.take();
    assert!(updates.library_changed);
    assert!(updates.retry.contains(&alpha));
}

#[test]
fn a_missing_item_waits_for_the_disk() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    env.in_session(&mut |jobs| {
        with_jobs_triggers(env.folder.path(), true);
        env.workers.picture_missing(alpha);
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
        assert!(!has_enrich_job(&env, alpha));

        with_jobs_triggers(env.folder.path(), false);
        env.advance(Duration::from_secs(5));
        let _ = jobs.step_caught();
        assert!(has_enrich_job(&env, alpha));
    });
}

#[test]
fn a_refresh_asks_the_provider_again() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let answers = env.workers.parts.answers.as_ref().unwrap();
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);

    env.in_session(&mut |jobs| {
        let wall = lock(&env.now).1;
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        let first_count = env.http.requests().len();
        assert!(first_count >= 1);
        // Put a sentinel entry in the answers cache to verify refresh clears it before queueing.
        answers
            .put("cached", 200, b"{}", Duration::from_hours(1), wall)
            .unwrap();
        let _ = env.workers.outbox.take();
        env.workers.refresh_details();
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(answers.get("cached", wall).is_none());
        assert!(env.http.requests().len() > first_count);
        let updates = env.workers.outbox.take();
        assert!(updates.messages.contains(&Message::Refreshing(1)));
    });
}

#[test]
fn a_refresh_lifts_the_pause() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);

    env.in_session(&mut |jobs| {
        jobs.upkeep_at = lock(&env.now).0 + UPKEEP;
        env.http.push(Ok(HttpResponse {
            status: 500,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: "https://api.themoviedb.org/3/movie/42".to_owned(),
        }));
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        // Immediately paused: no request without refresh.
        assert_eq!(jobs.step_caught(), REST);
        assert_eq!(env.http.requests().len(), 1);

        env.workers.refresh_details();
        env.http
            .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert_eq!(env.http.requests().len(), 2);
    });
}

#[test]
fn a_refresh_offline_changes_nothing() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let answers = env.workers.parts.answers.as_ref().unwrap();
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(true);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    env.in_session(&mut |jobs| {
        let wall = lock(&env.now).1;
        answers
            .put("keep", 200, b"{}", Duration::from_hours(1), wall)
            .unwrap();
        let _ = env.workers.outbox.take();
        env.workers.refresh_details();
        assert_eq!(jobs.step_caught(), REST);
        assert!(!jobs.refresh);
        assert!(answers.get("keep", wall).is_some());
        assert!(!has_enrich_job(&env, alpha));
        assert!(env.http.requests().is_empty());
        let updates = env.workers.outbox.take();
        assert!(updates.messages.contains(&Message::CannotRefresh));
    });
}

#[test]
fn a_refresh_after_damage_says_so() {
    let env = TestEnv::new(1);
    env.workers.damaged();
    let _ = env.workers.outbox.take();
    env.workers.refresh_details();
    let updates = env.workers.outbox.take();
    assert!(updates.messages.contains(&Message::Damaged));
}

#[test]
fn an_outer_panic_rests_like_a_failed_write() {
    let env = TestEnv::new(1);
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&calls);
    let now_ref = Arc::clone(&env.now);
    let clock = move || {
        let n = calls_ref.fetch_add(1, Ordering::Relaxed);
        // Call 0 is `with_jobs` init, call 1 is `step()`, call 2 is `write_failed()`.
        assert!(n != 1, "outer step panic");
        *lock(&now_ref)
    };
    with_jobs(&env.databases, &env.workers, &clock, &mut |jobs| {
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
    });
}

#[test]
fn a_pick_job_error_rests_and_retries() {
    let env = TestEnv::new(1);
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.execute_batch("ALTER TABLE jobs RENAME TO jobs_gone;")
        .unwrap();
    drop(conn);
    assert_eq!(env.run_steps(1), [Duration::from_secs(5)]);
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.execute_batch("ALTER TABLE jobs_gone RENAME TO jobs;")
        .unwrap();
    drop(conn);
    env.advance(Duration::from_secs(5));
    assert_eq!(env.run_steps(1), [REST]);
}

#[test]
fn a_retry_source_error_keeps_asked_false() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    env.online.notice_closed();
    env.online.stored(false);
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.execute_batch("ALTER TABLE jobs RENAME TO jobs_gone;")
        .unwrap();
    drop(conn);
    env.in_session(&mut |jobs| {
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
        assert!(!jobs.asked);
    });
}

#[test]
fn a_refresh_write_error_stays_queued_until_healed() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    env.in_session(&mut |jobs| {
        with_jobs_triggers(env.folder.path(), true);
        env.workers.refresh_details();
        assert_eq!(jobs.step_caught(), Duration::from_secs(5));
        assert!(jobs.refresh);

        with_jobs_triggers(env.folder.path(), false);
        env.advance(Duration::from_secs(5));
        let _ = env.workers.outbox.take();
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(!jobs.refresh);
        assert!(has_enrich_job(&env, alpha));
        let updates = env.workers.outbox.take();
        assert!(updates.messages.contains(&Message::Refreshing(1)));
    });
}

#[test]
fn a_refresh_continues_when_clearing_answers_fails() {
    let env = TestEnv::with_caches(1, Some("test-key"));
    let answers_dir = env.answers_dir.as_ref().unwrap().path().to_path_buf();
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    let alpha = match_item_id(&env, "Alpha");
    set_item_matched(&env, alpha, 42);
    delete_enrich_job(&env, alpha);

    let ((), log) = crate::logging::tests::logged(|| {
        env.in_session(&mut |jobs| {
            replace_dir_with_file(&answers_dir);
            let _ = env.workers.outbox.take();
            env.workers.refresh_details();
            env.http
                .push_ok("https://api.themoviedb.org/3/movie/42", MOVIE_42);
            assert_eq!(jobs.step_caught(), Duration::ZERO);
            assert!(
                env.workers
                    .outbox
                    .take()
                    .messages
                    .contains(&Message::Refreshing(1))
            );
        });
    });
    assert!(log.contains("cache upkeep failed"));
    assert!(log.contains("clear"));
}

#[test]
fn upkeep_handles_old_details_errors_and_damage() {
    // Non-damaged error is logged and other upkeep steps still run.
    let env = TestEnv::with_caches(1, Some("test-key"));
    let conn = rusqlite::Connection::open(env.folder.path().join("library.db")).unwrap();
    conn.execute_batch("ALTER TABLE jobs RENAME TO jobs_gone;")
        .unwrap();
    drop(conn);
    let ((), log) = crate::logging::tests::logged(|| {
        env.in_session(&mut |jobs| {
            env.advance(FIRST_UPKEEP);
            assert_eq!(jobs.step_caught(), Duration::ZERO);
            assert!(take_clean_up(&env));
            env.workers.scans.done();
        });
    });
    assert!(log.contains("could not queue old details"));

    // Damaged error marks the databases damaged and stops workers.
    let mut env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    env.scan_files(src, &[("Damaged Film (2020).mkv", b"damaged")]);
    // Close Databases so SQLite checkpoints the WAL before corrupting the pages containing the row.
    env.databases = Arc::new(Databases::open(tempfile::tempdir().unwrap().path()).unwrap());
    break_pages(env.folder.path(), "library.db", "Damaged Film");
    env.databases = Arc::new(Databases::open(env.folder.path()).unwrap());
    env.in_session(&mut |jobs| {
        let _ = env.workers.outbox.take();
        env.advance(FIRST_UPKEEP);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(
            env.workers
                .outbox
                .take()
                .messages
                .contains(&Message::Damaged)
        );
        assert!(!env.workers.jobs.wait(LIMIT));
    });
}

#[test]
fn wait_returns_true_when_timeout_elapses() {
    let inbox = JobInbox::default();
    assert!(inbox.wait(Duration::from_millis(10)));
}

#[test]
fn a_damaged_write_stops_the_jobs() {
    let mut env = TestEnv::with_caches(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Damaged Film (2020).mkv", b"damaged")]);
    // Close Databases so SQLite checkpoints the WAL before corrupting the pages containing the row.
    env.databases = Arc::new(Databases::open(tempfile::tempdir().unwrap().path()).unwrap());
    break_pages(env.folder.path(), "library.db", "Damaged Film");
    env.databases = Arc::new(Databases::open(env.folder.path()).unwrap());
    env.in_session(&mut |jobs| {
        let _ = env.workers.outbox.take();
        env.workers.refresh_details();
        assert_eq!(jobs.step_caught(), REST);
        assert!(
            env.workers
                .outbox
                .take()
                .messages
                .contains(&Message::Damaged)
        );
        assert!(!env.workers.jobs.wait(LIMIT));
    });
}

#[test]
fn a_match_panic_is_deferred_and_logged() {
    let env = TestEnv::with_providers(1, Some("test-key"));
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    *lock(&env.on_send) = Some(Box::new(|| panic!("boom in match")));
    let ((), log) = crate::logging::tests::logged(|| {
        assert_eq!(env.run_steps(1), [Duration::ZERO]);
    });
    assert!(log.contains("match"));
    assert!(
        env.jobs_list()
            .iter()
            .any(|(k, _, a)| *k == JobKind::Match && *a == 1)
    );
}

#[test]
fn without_a_tmdb_key_nothing_is_matched() {
    let env = TestEnv::with_providers(1, None);
    let src = env.ids[0];
    env.online.notice_closed();
    env.online.stored(false);
    env.scan_files(src, &[("Alpha (2020).mkv", b"alpha")]);
    finish_fp_and_probe(&env, 1);
    assert_eq!(env.run_steps(1), [REST]);
    assert!(env.http.requests().is_empty());
    assert!(
        env.jobs_list()
            .iter()
            .any(|(k, _, a)| *k == JobKind::Match && *a == 0)
    );
}

#[test]
fn refresh_and_upkeep_work_without_caches() {
    // Upkeep with neither answers nor pictures cache still asks for clean-up.
    let env = TestEnv::new(1);
    env.in_session(&mut |jobs| {
        env.advance(FIRST_UPKEEP);
        assert_eq!(jobs.step_caught(), Duration::ZERO);
        assert!(take_clean_up(&env));
        env.workers.scans.done();
    });

    // Refresh without an answers cache still queues details and reports Refreshing.
    let env = TestEnv::with_providers(1, Some("test-key"));
    env.online.notice_closed();
    env.online.stored(false);
    env.in_session(&mut |jobs| {
        let _ = env.workers.outbox.take();
        env.workers.refresh_details();
        assert_eq!(jobs.step_caught(), REST);
        assert!(
            env.workers
                .outbox
                .take()
                .messages
                .contains(&Message::Refreshing(0))
        );
    });
}
