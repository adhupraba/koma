use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{SystemTime, UNIX_EPOCH};

use koma_core::{
    FileId, FileStat, ItemId, ItemKey, ItemKind, ItemMetadata, MediaTime, RootLook, SourceFolder,
    SourceState, TitleKind, TitleOrder,
};
use koma_db::{DbFile, LibraryBatch};
use koma_library::scan_queue::ScanTask;
use koma_library::watch::WatchAction;
use koma_ui::data::{TitlesCardsData, TitlesGenresData, TitlesListData};
use koma_ui::titles::{ShowFilter, TitlesPage, query};
use tempfile::TempDir;

use super::*;
use crate::logging::tests::logged;
use crate::outbox::Outbox;
use crate::source_root::tests::fake_roots;
use crate::startup::{Answer, Cause, Question, open_databases_in};
use crate::workers::Times;

/// Far more than anything here takes, and less than [`REST`], so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);
/// More steps than a test with a few changes needs; the extra ones find nothing to do.
const STEPS: usize = 12;

struct Fixture {
    databases: Arc<Databases>,
    online: Arc<Online>,
    workers: Arc<Workers>,
    /// Stepped on the thread of the test; it never rests.
    store: Store,
    /// Last, so that the files are closed before it goes.
    folder: TempDir,
}

fn open(folder: &Path) -> Arc<Databases> {
    Arc::new(Databases::open(folder).ok().unwrap())
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::with(tempfile::tempdir().unwrap(), |_| {}, Outbox::new(|| {}))
    }

    /// Prepares the databases, lets `then` work on the closed files and opens them again.
    fn prepared(prepare: impl FnOnce(&Databases), then: impl FnOnce(&Path)) -> Fixture {
        let folder = tempfile::tempdir().unwrap();
        let databases = Databases::open(folder.path()).ok().unwrap();
        prepare(&databases);
        databases.close().unwrap();
        then(folder.path());
        Fixture::with(folder, |_| {}, Outbox::new(|| {}))
    }

    fn with(folder: TempDir, prepare: impl FnOnce(&Databases), outbox: Outbox) -> Fixture {
        let databases = open(folder.path());
        prepare(&databases);
        let online = Arc::new(Online::new());
        let workers = Arc::new(Workers::new(
            Arc::new(outbox),
            Arc::clone(&online),
            folder.path().to_path_buf(),
            fake_roots(),
            Times::default(),
            crate::job_thread::tests::fake_parts(),
        ));
        let store = Store::new(Arc::clone(&databases), Arc::clone(&workers), Duration::ZERO);
        Fixture {
            databases,
            online,
            workers,
            store,
            folder,
        }
    }

    fn inbox(&self) -> &StoreInbox {
        self.workers.store()
    }

    fn step(&mut self) {
        assert!(self.store.step());
    }

    fn run(&mut self) {
        for _ in 0..STEPS {
            self.step();
        }
    }

    /// Whether the next start is told to check the files.
    fn marked(&self) -> bool {
        self.folder.path().join("check-databases").exists()
    }

    fn take(&self) -> Updates {
        self.workers.outbox.take()
    }

    fn source(&self, name: &str, root: &str) -> SourceId {
        self.databases.user().add_source(name, root).unwrap()
    }

    fn names(&self) -> Vec<String> {
        let sources = self.databases.user().sources().unwrap();
        sources.into_iter().map(|source| source.name).collect()
    }

    /// Starts the real thread. The guard ends it, also when the test fails.
    fn start(&self) -> Ends {
        self.workers.databases_open(&self.databases).unwrap();
        Ends(Arc::clone(&self.workers))
    }
}

/// Ends the thread of a test, and fails when it does not end.
struct Ends(Arc<Workers>);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.stop();
        let ended = finish_elsewhere(&self.0).recv_timeout(LIMIT);
        if !thread::panicking() {
            ended.unwrap();
        }
    }
}

fn finish_elsewhere(workers: &Arc<Workers>) -> Receiver<()> {
    let (done, ended) = mpsc::channel();
    let workers = Arc::clone(workers);
    thread::spawn(move || {
        workers.finish_store();
        done.send(()).ok();
    });
    ended
}

fn wait_for(mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < LIMIT, "it never happened");
        thread::yield_now();
    }
}

fn add(name: &str, root: &str) -> Change {
    Change::AddSource {
        name: name.to_owned(),
        root: root.to_owned(),
    }
}

fn play_nothing() -> (Change, Receiver<Option<ItemKey>>) {
    let (answer, key) = mpsc::channel();
    (Change::Play { item: None, answer }, key)
}

fn vpath(source: SourceId, path: &str) -> VPath {
    VPath::new(source, path).unwrap()
}

fn file(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    path: &str,
) -> Result<koma_core::FileId, DbError> {
    let stat = FileStat {
        size: 1,
        modified: UNIX_EPOCH,
    };
    batch.save_file(&vpath(source, path), stat)
}

/// Makes a stored text unreadable: its last bytes are no UTF-8. The databases must be closed.
pub(crate) fn break_text(folder: &Path, database: &str, stored: &str) {
    let path = folder.join(database);
    let mut bytes = fs::read(&path).unwrap();
    let stored = stored.as_bytes();
    let found: Vec<usize> = bytes
        .windows(stored.len())
        .enumerate()
        .filter_map(|(at, window)| (window == stored).then_some(at))
        .collect();
    assert!(!found.is_empty());
    for at in found {
        bytes[at + stored.len() - 2..at + stored.len()].fill(0xFF);
    }
    fs::write(&path, bytes).unwrap();
}

/// Breaks each page that holds `stored`, so that neither reading nor writing it works. The databases must be closed.
pub(crate) fn break_pages(folder: &Path, database: &str, stored: &str) {
    const PAGE: usize = 4096;
    let path = folder.join(database);
    let mut bytes = fs::read(&path).unwrap();
    let stored = stored.as_bytes();
    let mut broken = 0;
    // Not the pages of the schema, the first one and those with its statements: a file without them is replaced.
    for page in bytes.chunks_mut(PAGE).skip(1) {
        let holds = |text: &[u8]| page.windows(text.len()).any(|window| window == text);
        if holds(stored) && !holds(b"CREATE ") {
            page.fill(0xFF);
            broken += 1;
        }
    }
    assert!(broken > 0);
    // In place, without cutting the file short first: a test also does this to databases that are open.
    let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all(&bytes).unwrap();
}

#[test]
fn a_read_after_a_change_sees_it() {
    let mut fixture = Fixture::new();
    fixture.inbox().show(View::Files, 7);
    fixture.inbox().change(add("Films", "/films"));
    let mut first = None;
    for _ in 0..STEPS {
        fixture.step();
        first = first.or(fixture.take().files);
    }
    let files = first.unwrap();
    assert_eq!(files.visit, 7);
    let names: Vec<&str> = files
        .sources
        .iter()
        .map(|tile| tile.name.as_str())
        .collect();
    assert_eq!(names, ["Films"]);
}

#[test]
fn changes_keep_their_order() {
    let mut fixture = Fixture::new();
    fixture.inbox().change(add("Second", "/b"));
    fixture.inbox().change(add("Renamed", "/b"));
    fixture.inbox().change(Change::RemoveSource(SourceId(1)));
    fixture.inbox().change(add("Zulu", "/b"));
    fixture.run();
    let added = |name: &str| Message::SourceAdded(name.to_owned());
    assert_eq!(
        fixture.take().messages,
        [
            added("Second"),
            added("Renamed"),
            Message::SourceRemoved("Renamed".to_owned()),
            added("Zulu"),
        ]
    );
    assert_eq!(fixture.names(), ["Zulu"]);
    // The inboxes follow: the removed source has none, the new one has.
    let zulu = fixture.databases.user().sources().unwrap()[0].id;
    assert!(fixture.workers.inbox(SourceId(1)).is_none());
    assert!(fixture.workers.inbox(zulu).is_some());
}

#[test]
fn removing_a_source_that_is_not_there_says_nothing() {
    let mut fixture = Fixture::new();
    fixture.source("Films", "/films");
    fixture.run();
    fixture.take();
    fixture.inbox().change(Change::RemoveSource(SourceId(7)));
    fixture.run();
    assert_eq!(fixture.take().messages, []);
    assert_eq!(fixture.names(), ["Films"]);
}

#[test]
fn a_slot_holds_the_last_wish() {
    let fixture = Fixture::new();
    let inbox = fixture.inbox();
    let folder = |source, folder| View::Folder {
        source: SourceId(source),
        folder,
    };
    inbox.show(folder(7, None), 7);
    inbox.show(folder(3, Some(vpath(SourceId(3), "Shows"))), 3);
    inbox.show(View::Files, 5);
    let now = Instant::now();
    assert!(matches!(
        inbox.next(now),
        Work::View(View::Folder { source: SourceId(3), folder: Some(path) }, 3) if path.path() == "Shows"
    ));
    assert!(matches!(inbox.next(now), Work::View(View::Files, 5)));
    assert!(matches!(inbox.next(now), Work::Idle));
}

#[test]
fn what_was_shown_is_read_again_unless_a_newer_wish_waits() {
    let fixture = Fixture::new();
    let inbox = fixture.inbox();
    let now = Instant::now();
    inbox.show(View::Files, 7);
    inbox.show(View::Library, 3);
    assert!(matches!(inbox.next(now), Work::View(View::Files, 7)));
    assert!(matches!(inbox.next(now), Work::View(View::Library, 3)));
    assert!(matches!(inbox.next(now), Work::Idle));
    inbox.show(View::Files, 9);
    inbox.again();
    assert!(matches!(inbox.next(now), Work::View(View::Files, 9)));
    assert!(matches!(inbox.next(now), Work::View(View::Library, 3)));
    assert!(matches!(inbox.next(now), Work::Idle));
    inbox.again();
    assert!(matches!(inbox.next(now), Work::View(View::Files, 9)));
}

#[test]
fn every_change_is_done_before_the_end() {
    let fixture = Fixture::new();
    // A batch holds the library, so that the first change waits.
    let (held, holds) = mpsc::channel();
    let (gate, open) = mpsc::channel::<()>();
    let databases = Arc::clone(&fixture.databases);
    let holder = thread::spawn(move || {
        databases
            .write(SystemTime::now(), |_| {
                held.send(()).unwrap();
                open.recv_timeout(LIMIT).ok();
                Ok(())
            })
            .is_ok()
    });
    holds.recv_timeout(LIMIT).unwrap();
    let guard = fixture.start();
    let (play, key) = play_nothing();
    fixture.inbox().change(play);
    for root in ["/e", "/a", "/d", "/b", "/c"] {
        fixture.inbox().change(add(root, root));
    }
    fixture.inbox().show(View::Files, 7);
    fixture.workers.stop();
    let ended = finish_elsewhere(&fixture.workers);
    wait_for(|| fixture.inbox().lock().finishing);
    gate.send(()).unwrap();
    ended.recv_timeout(LIMIT).unwrap();
    assert!(holder.join().unwrap());
    drop(guard);
    assert_eq!(key.try_recv(), Ok(None));
    assert_eq!(fixture.names(), ["/e", "/a", "/d", "/b", "/c"]);
    assert_eq!(fixture.take().files, None);
}

#[test]
fn a_change_after_the_end_is_dropped() {
    let mut fixture = Fixture::new();
    fixture.online.notice_closed();
    fixture.online.stored(false);
    fixture.inbox().finish();
    fixture.inbox().change(add("Late", "/late"));
    let (play, key) = play_nothing();
    fixture.inbox().change(play);
    // Its sender is gone, so a caller never waits for it.
    assert_eq!(key.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    // Offline mode still counts at once.
    fixture.inbox().change(Change::OfflineMode(true));
    assert!(!fixture.online.may_ask());
    assert!(!fixture.store.step());
    assert_eq!(fixture.names(), Vec::<String>::new());
}

#[test]
fn a_failed_change_says_so_and_shows_the_old_state() {
    let mut fixture = Fixture::new();
    fixture.inbox().show(View::Files, 7);
    fixture.run();
    fixture.take();
    // There is no source 7, so this cannot be saved.
    fixture.inbox().change(Change::IncludeFolder {
        folder: vpath(SourceId(7), "Films"),
        included: false,
    });
    fixture.run();
    let updates = fixture.take();
    assert_eq!(updates.messages, [Message::CannotSave]);
    assert_eq!(updates.files.map(|files| files.visit), Some(7));
    // Also what no page asked for.
    assert!(updates.settings.is_some());
    // It is no damage.
    assert!(!fixture.marked());
}

#[test]
fn a_change_that_works_reads_no_view_again() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    fixture.inbox().show(View::Files, 7);
    fixture.run();
    fixture.take();
    fixture.inbox().change(Change::FavouriteFolder {
        folder: vpath(films, "Fav"),
        favourite: true,
    });
    fixture.run();
    let updates = fixture.take();
    assert_eq!((updates.files, updates.messages), (None, Vec::new()));
    fixture.inbox().show(View::Files, 7);
    fixture.run();
    assert_eq!(
        fixture.take().files.unwrap().favourites,
        [vpath(films, "Fav")]
    );
}

#[test]
fn a_failed_offline_switch_leaves_everything_as_stored() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    fixture
        .databases
        .user()
        .set_first_start_notice_seen(true)
        .unwrap();
    fixture.run();
    fixture.take();
    assert!(fixture.online.may_ask());
    // The list is full, so the switch is refused: the same path as a save that fails.
    for _ in 0..MOST_CHANGES {
        fixture.inbox().change(Change::FavouriteFolder {
            folder: vpath(films, "Fav"),
            favourite: true,
        });
    }
    fixture.inbox().change(Change::OfflineMode(true));
    assert!(!fixture.online.may_ask());
    for _ in 0..MOST_CHANGES + STEPS {
        fixture.step();
    }
    let updates = fixture.take();
    assert_eq!(updates.messages, [Message::CannotSave]);
    assert!(!updates.settings.unwrap().offline);
    assert!(!fixture.databases.user().offline_mode().unwrap());
    assert!(fixture.online.may_ask());
}

#[test]
fn one_change_more_than_fits_is_refused() {
    let mut fixture = Fixture::new();
    for _ in 1..256 {
        fixture.inbox().change(Change::NoticeSeen);
    }
    fixture.inbox().change(add("Last", "/last"));
    fixture.inbox().change(add("Refused", "/refused"));
    for _ in 0..256 + STEPS {
        fixture.step();
    }
    assert_eq!(fixture.names(), ["Last"]);
    assert_eq!(
        fixture.take().messages,
        [Message::SourceAdded("Last".to_owned()), Message::CannotSave]
    );
}

#[test]
fn off_and_on_again_never_goes_online() {
    let mut fixture = Fixture::new();
    fixture
        .databases
        .user()
        .set_first_start_notice_seen(true)
        .unwrap();
    fixture.databases.user().set_offline_mode(true).unwrap();
    fixture.run();
    assert!(!fixture.online.may_ask());
    fixture.inbox().change(Change::OfflineMode(false));
    fixture.inbox().change(Change::OfflineMode(true));
    assert!(!fixture.online.may_ask());
    for _ in 0..STEPS {
        fixture.step();
        assert!(!fixture.online.may_ask());
    }
    assert!(fixture.databases.user().offline_mode().unwrap());
    // Without the second wish the first one does put Koma online.
    fixture.inbox().change(Change::OfflineMode(false));
    assert!(!fixture.online.may_ask());
    fixture.run();
    assert!(fixture.online.may_ask());
    assert!(!fixture.take().settings.unwrap().offline);
}

#[test]
fn a_refused_switch_to_offline_stays_offline_until_the_user_is_told() {
    let mut fixture = Fixture::new();
    let user = fixture.databases.user();
    user.set_first_start_notice_seen(true).unwrap();
    fixture.run();
    fixture.take();
    assert!(fixture.online.may_ask());
    // Each of these reads the settings again, and the switch after them is refused.
    for _ in 0..MOST_CHANGES {
        fixture.inbox().change(Change::NoticeSeen);
    }
    fixture.inbox().change(Change::OfflineMode(true));
    let mut told = None;
    for _ in 0..MOST_CHANGES + STEPS {
        fixture.step();
        let updates = fixture.take();
        if updates.messages.contains(&Message::CannotSave) {
            told = Some(updates);
            break;
        }
        assert!(!fixture.online.may_ask());
        assert_eq!(updates.settings, None);
    }
    // With the message, the switch and the requests go back to what is stored.
    assert!(!told.unwrap().settings.unwrap().offline);
    assert!(fixture.online.may_ask());
}

#[test]
fn the_switch_does_not_jump_back_while_a_newer_wish_waits() {
    let mut fixture = Fixture::new();
    fixture.databases.user().set_offline_mode(true).unwrap();
    fixture.run();
    fixture.take();
    fixture.inbox().change(Change::OfflineMode(false));
    fixture.inbox().change(Change::OfflineMode(true));
    let mut shown = Vec::new();
    for _ in 0..STEPS {
        fixture.step();
        shown.extend(fixture.take().settings.map(|settings| settings.offline));
    }
    // Nothing while the newer wish waits, and what is stored once it is saved.
    assert_eq!(shown, [true]);
}

#[test]
fn an_error_named_library_from_the_reader_is_checked() {
    let mut fixture = Fixture::prepared(
        |databases| {
            databases
                .user()
                .add_source("Films", "/media/glass-harbour")
                .unwrap();
        },
        |folder| break_pages(folder, "user.db", "glass-harbour"),
    );
    // Only the page of a folder reads now, and it asks the reader, which names `library.db`.
    fixture.store.settings_due = false;
    fixture.store.sources_due = false;
    let read = fixture.databases.folder_items(SourceId(1), None);
    assert_eq!(read, Err(DbError::Damaged(DbFile::Library)));
    assert!(!fixture.marked());
    let view = View::Folder {
        source: SourceId(1),
        folder: None,
    };
    fixture.inbox().show(view, 7);
    fixture.step();
    assert_eq!(fixture.take().messages, [Message::Damaged]);
    assert!(fixture.marked());
    // The thread goes on.
    fixture.inbox().change(add("Shows", "/media/shows"));
    let (play, key) = play_nothing();
    fixture.inbox().change(play);
    fixture.step();
    fixture.step();
    assert_eq!(key.try_recv(), Ok(None));
    // The next start looks at both files and finds that it is `user.db`.
    let Fixture {
        databases,
        store,
        workers,
        folder,
        ..
    } = fixture;
    drop((store, workers, databases));
    let mut asked = Vec::new();
    let opened = open_databases_in(folder.path(), &mut |question| {
        asked.push(question);
        assert!(asked.len() < 3);
        Answer::Quit
    })
    .unwrap();
    assert!(opened.is_none());
    assert_eq!(
        asked,
        [Question {
            cause: Cause::Damaged,
            can_restore: false
        }]
    );
}

#[test]
fn damage_that_the_store_meets_is_noted() {
    let mut fixture = Fixture::prepared(
        |databases| {
            databases
                .user()
                .add_source("Films", "/media/glass-harbour")
                .unwrap();
        },
        |folder| break_pages(folder, "user.db", "glass-harbour"),
    );
    fixture.run();
    let messages = fixture.take().messages;
    assert_eq!(messages, [Message::Damaged]);
    assert!(fixture.marked());
}

#[test]
fn the_rest_is_half_a_minute() {
    assert_eq!(REST, Duration::from_secs(30));
}

#[test]
fn turning_offline_mode_on_counts_before_it_is_saved() {
    let mut fixture = Fixture::new();
    fixture
        .databases
        .user()
        .set_first_start_notice_seen(true)
        .unwrap();
    fixture.run();
    assert!(fixture.online.may_ask());
    fixture.inbox().change(Change::OfflineMode(true));
    assert!(!fixture.online.may_ask());
    assert!(!fixture.databases.user().offline_mode().unwrap());
}

#[test]
fn closing_the_notice_is_saved_and_shown() {
    let mut fixture = Fixture::new();
    fixture.run();
    assert_eq!(
        fixture.take().settings,
        Some(SettingsData {
            offline: false,
            notice_seen: false
        })
    );
    assert!(!fixture.online.may_ask());
    fixture.inbox().change(Change::NoticeSeen);
    fixture.run();
    assert_eq!(
        fixture.take().settings,
        Some(SettingsData {
            offline: false,
            notice_seen: true
        })
    );
    assert!(fixture.databases.user().first_start_notice_seen().unwrap());
    assert!(fixture.online.may_ask());
}

#[test]
fn a_notice_that_cannot_be_saved_counts_as_closed() {
    let mut fixture = Fixture::prepared(
        |databases| databases.user().set_offline_mode(false).unwrap(),
        |folder| break_pages(folder, "user.db", "offline-mode"),
    );
    fixture.run();
    fixture.take();
    assert!(!fixture.online.notice_seen());
    fixture.inbox().change(Change::NoticeSeen);
    fixture.run();
    assert!(fixture.online.notice_seen());
    assert_eq!(fixture.take().messages, [Message::CannotSave]);
}

#[test]
fn settings_that_cannot_be_read_stay_offline_until_they_can() {
    let mut fixture = Fixture::prepared(
        |databases| {
            databases.user().set_first_start_notice_seen(true).unwrap();
            databases.user().set_offline_mode(false).unwrap();
        },
        |folder| break_text(folder, "user.db", "offline-modeoff"),
    );
    let ((), written) = logged(|| fixture.run());
    assert!(written.contains("SQLite error 0 in user.db"), "{written}");
    assert!(!fixture.online.may_ask());
    assert_eq!(fixture.take().settings, None);
    fixture.databases.user().set_offline_mode(false).unwrap();
    fixture.step();
    assert!(fixture.online.may_ask());
    assert!(fixture.take().settings.is_some());
}

#[test]
fn sources_that_cannot_be_read_are_read_again() {
    let mut fixture = Fixture::prepared(
        |databases| {
            databases
                .user()
                .add_source("Broken name", "/films")
                .unwrap();
        },
        |folder| break_text(folder, "user.db", "Broken name"),
    );
    fixture.inbox().show(View::Files, 7);
    fixture.run();
    assert!(fixture.workers.inbox(SourceId(1)).is_none());
    assert_eq!(fixture.take().files, None);
    fixture.source("Films", "/films");
    // At the next wake-up: the sources first, then the view that failed.
    fixture.run();
    assert!(fixture.workers.inbox(SourceId(1)).is_some());
    assert_eq!(fixture.take().files.map(|files| files.visit), Some(7));
}

#[test]
fn a_folder_is_listed_also_when_the_library_cannot_be_read() {
    let mut fixture = Fixture::prepared(
        |databases| {
            let films = databases.user().add_source("Films", "/films").unwrap();
            databases
                .write(SystemTime::now(), |batch| {
                    let item = batch.add_item(ItemKind::Film, "Zebra", None)?;
                    batch.add_part(item, file(batch, films, "Broken file.mkv")?, 1)
                })
                .unwrap();
        },
        |folder| break_text(folder, "library.db", "Broken file"),
    );
    fixture.run();
    fixture.take();
    fixture.inbox().show(
        View::Folder {
            source: SourceId(1),
            folder: None,
        },
        5,
    );
    fixture.run();
    assert_eq!(fixture.take().folder, None);
    let inbox = fixture.workers.inbox(SourceId(1)).unwrap();
    assert_eq!(
        inbox.wait(Instant::now()).list,
        Some(ListWish {
            visit: 5,
            folder: None
        })
    );
}

#[test]
fn a_panic_does_not_end_the_thread() {
    let (first, panics) = mpsc::channel();
    let (on_wake, woken_on) = mpsc::channel();
    let panicked = AtomicBool::new(false);
    let outbox = Outbox::new(move || {
        if panicked.swap(true, Ordering::Relaxed) {
            on_wake
                .send(thread::current().name().map(str::to_owned))
                .ok();
        } else {
            first.send(()).ok();
            panic!("the first wake-up");
        }
    });
    let fixture = Fixture::with(tempfile::tempdir().unwrap(), |_| {}, outbox);
    let _guard = fixture.start();
    panics.recv_timeout(LIMIT).unwrap();
    fixture.take();
    fixture.inbox().change(add("Films", "/films"));
    let added = Message::SourceAdded("Films".to_owned());
    loop {
        let name = woken_on.recv_timeout(LIMIT).unwrap();
        assert_eq!(name.as_deref(), Some("koma-store"));
        if fixture.take().messages.contains(&added) {
            break;
        }
    }
}

/// An outbox whose wake-up panics once each time the flag is set.
fn armed() -> (Outbox, Arc<AtomicBool>) {
    let arm = Arc::new(AtomicBool::new(false));
    let armed = Arc::clone(&arm);
    let outbox = Outbox::new(move || {
        assert!(
            !armed.swap(false, Ordering::Relaxed),
            "a wake-up that fails"
        );
    });
    (outbox, arm)
}

/// Steps until `done`, without a limit on each step but one on all of them.
fn step_until(store: &mut Store, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < LIMIT, "it never happened");
        assert!(store.step_caught());
    }
}

#[test]
fn what_a_panic_left_undone_is_read_again_after_a_rest() {
    const REST: Duration = Duration::from_millis(100);
    let (outbox, arm) = armed();
    let mut fixture = Fixture::with(tempfile::tempdir().unwrap(), |_| {}, outbox);
    fixture.run();
    fixture.take();
    fixture.inbox().show(View::Files, 7);
    fixture.store.rest = REST;
    // The wake-up for the page fails, so this step ends in a panic.
    arm.store(true, Ordering::Relaxed);
    let began = Instant::now();
    assert!(fixture.store.step_caught());
    assert!(!arm.load(Ordering::Relaxed));
    fixture.take();
    let (mut files, mut settings) = (None, None);
    let workers = Arc::clone(&fixture.workers);
    step_until(&mut fixture.store, || {
        let updates = workers.outbox.take();
        files = files.take().or(updates.files);
        settings = settings.take().or(updates.settings);
        files.is_some() && settings.is_some()
    });
    assert!(began.elapsed() >= REST);
    assert_eq!(files.map(|files| files.visit), Some(7));
}

#[test]
fn states_whose_wake_up_panicked_are_not_published_again_before_a_wait() {
    let (outbox, arm) = armed();
    let mut fixture = Fixture::with(tempfile::tempdir().unwrap(), |_| {}, outbox);
    let films = fixture.source("Films", "/films");
    fixture.run();
    fixture.take();
    let hangs = Instant::now().checked_sub(Duration::from_secs(11)).unwrap();
    fixture
        .workers
        .states
        .lock()
        .unwrap()
        .look_begins(films, hangs);
    arm.store(true, Ordering::Relaxed);
    assert!(fixture.store.step_caught());
    assert!(!arm.load(Ordering::Relaxed));
    fixture.take();
    // News again. The next step only waits in the inbox, the one after it publishes.
    fixture.workers.states.lock().unwrap().call_ended(films);
    assert!(fixture.store.step_caught());
    assert_eq!(fixture.take().sources, None);
    assert!(fixture.store.step_caught());
    assert!(fixture.take().sources.is_some());
}

#[test]
fn a_source_that_hangs_is_shown_without_a_message() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    fixture.run();
    let states = fixture.take().sources.unwrap();
    assert_eq!(states.sources[0].state, SourceState::Checking);
    let began = Instant::now().checked_sub(Duration::from_secs(11)).unwrap();
    fixture
        .workers
        .states
        .lock()
        .unwrap()
        .look_begins(films, began);
    fixture.step();
    let states = fixture.take().sources.unwrap();
    assert_eq!(states.sources[0].state, SourceState::Away);
}

#[test]
fn a_source_with_files_is_known_to_have_them() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    fixture
        .databases
        .write(SystemTime::now(), |batch| file(batch, films, "a.mkv"))
        .unwrap();
    fixture.run();
    let mut states = fixture.workers.states.lock().unwrap();
    let empty = RootLook {
        empty: true,
        device: None,
    };
    states.look_ended(films, Some(empty), Instant::now());
    assert_eq!(states.state(films, Instant::now()), SourceState::Empty);
}

#[test]
fn a_choice_of_folders_reads_the_sources_again() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    fixture.run();
    // Only a new read of the sources finds this.
    fixture
        .databases
        .write(SystemTime::now(), |batch| file(batch, films, "a.mkv"))
        .unwrap();
    fixture.inbox().change(Change::IncludeFolder {
        folder: vpath(films, "Out"),
        included: false,
    });
    fixture.run();
    let folders = fixture.databases.user().source_folders(films).unwrap();
    assert!(!folders[0].included);
    let mut states = fixture.workers.states.lock().unwrap();
    let empty = RootLook {
        empty: true,
        device: None,
    };
    states.look_ended(films, Some(empty), Instant::now());
    assert_eq!(states.state(films, Instant::now()), SourceState::Empty);
}

#[test]
fn a_folder_of_a_hanging_drive_does_not_block_the_next_change() {
    let fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    // The real thread: one that waits for the drive would not come back.
    let _guard = fixture.start();
    let folder = Some(vpath(films, "Old"));
    // Nobody waits on the inbox of the source.
    fixture.inbox().show(
        View::Folder {
            source: films,
            folder: folder.clone(),
        },
        5,
    );
    let mut visit = None;
    wait_for(|| {
        visit = visit.or(fixture.take().folder.map(|folder| folder.visit));
        visit.is_some()
    });
    assert_eq!(visit, Some(5));
    fixture.inbox().change(add("Other", "/other"));
    wait_for(|| fixture.names() == ["Films", "Other"]);
    let inbox = fixture.workers.inbox(films).unwrap();
    assert_eq!(
        inbox.wait(Instant::now()).list,
        Some(ListWish { visit: 5, folder })
    );
}

#[test]
fn the_files_page_counts_files_and_names_the_favourites() {
    let mut fixture = Fixture::new();
    let zulu = fixture.source("Zulu", "/zulu");
    let alpha = fixture.source("Alpha", "/alpha");
    fixture
        .databases
        .write(SystemTime::now(), |batch| {
            file(batch, zulu, "b.mkv")?;
            file(batch, zulu, "a.mkv")
        })
        .unwrap();
    let user = fixture.databases.user();
    user.set_folder_favourite(&vpath(alpha, "Fav"), true)
        .unwrap();
    user.set_folder_included(&vpath(zulu, "Out"), false)
        .unwrap();
    fixture.inbox().show(View::Files, 7);
    fixture.run();
    let tile = |id, name: &str, items| SourceTile {
        id,
        kind: SourceKind::Local,
        name: name.to_owned(),
        items,
    };
    assert_eq!(
        fixture.take().files,
        Some(FilesData {
            visit: 7,
            sources: vec![tile(zulu, "Zulu", 2), tile(alpha, "Alpha", 0)],
            favourites: vec![vpath(alpha, "Fav")],
        })
    );
}

#[test]
fn a_folder_page_has_each_title_once_and_each_other_video() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    // Added in another order than their paths.
    let (film, clip, show) = fixture
        .databases
        .write(SystemTime::now(), |batch| {
            let film = batch.add_item(ItemKind::Film, "Zebra", Some(1999))?;
            batch.add_part(film, file(batch, films, "Mix/b.mkv")?, 1)?;
            let clip = batch.add_item(ItemKind::Other, "clip", None)?;
            batch.add_part(clip, file(batch, films, "Mix/e.mkv")?, 1)?;
            batch.add_part(clip, file(batch, films, "Mix/c.mkv")?, 2)?;
            let key = ItemKey::unmatched_show("yak", None).unwrap();
            let show = batch.add_show(&key, "Yak", None)?;
            for (path, episode) in [("Mix/d.mkv", 2), ("Mix/a.mkv", 1)] {
                let kind = ItemKind::Episode {
                    show,
                    season: Some(1),
                    episode,
                };
                let item = batch.add_item(kind, "Yak", None)?;
                batch.add_part(item, file(batch, films, path)?, 1)?;
            }
            file(batch, films, "Mix/Sub/x.mkv")?;
            let metadata = ItemMetadata {
                wash_rgb: Some([200, 100, 50]),
                ..ItemMetadata::default()
            };
            assert!(batch.save_metadata(film, &metadata)?);
            Ok((film, clip, show))
        })
        .unwrap();
    let cards = fixture.databases.cards(&[show, film]).unwrap();
    assert_eq!(
        (cards[0].title.as_str(), cards[1].title.as_str()),
        ("Yak", "Zebra")
    );
    fixture.inbox().show(
        View::Folder {
            source: films,
            folder: Some(vpath(films, "Mix")),
        },
        3,
    );
    fixture.run();
    let video = |path: &str| VideoRow {
        path: vpath(films, path),
        item: clip,
    };
    assert_eq!(
        fixture.take().folder,
        Some(FolderData {
            visit: 3,
            folders: vec![vpath(films, "Mix/Sub")],
            // In the order of their first path; the placeholder is the wash of the card, darkened like the page.
            titles: vec![
                TitleData {
                    card: cards[0].clone(),
                    placeholder: None,
                },
                TitleData {
                    card: cards[1].clone(),
                    placeholder: Some(koma_artwork::mix_room_rgb([200, 100, 50])),
                },
            ],
            videos: vec![video("Mix/c.mkv"), video("Mix/e.mkv")],
        })
    );
}

#[test]
fn the_library_page_has_the_numbers_the_sources_and_their_folders() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    let listed = UNIX_EPOCH + Duration::from_secs(1000);
    fixture
        .databases
        .write(SystemTime::now(), |batch| {
            let key = ItemKey::unmatched_show("yak", None).unwrap();
            let show = batch.add_show(&key, "Yak", None)?;
            let episode = |episode| ItemKind::Episode {
                show,
                season: Some(1),
                episode,
            };
            let kinds = [
                ItemKind::Film,
                ItemKind::Film,
                episode(1),
                episode(2),
                episode(3),
                ItemKind::Other,
                ItemKind::Other,
                ItemKind::Other,
                ItemKind::Other,
            ];
            for (number, kind) in kinds.into_iter().enumerate() {
                let item = batch.add_item(kind, "Title", None)?;
                let path = format!("Mix/{number}.mkv");
                batch.add_part(item, file(batch, films, &path)?, 1)?;
                if number == 0 {
                    batch.needs_review(item)?;
                }
            }
            batch.listed(films, listed)
        })
        .unwrap();
    fixture
        .databases
        .user()
        .set_folder_favourite(&vpath(films, "Fav"), true)
        .unwrap();
    fixture.inbox().show(View::Library, 9);
    fixture.run();
    let folder = |path: &str, favourite| SourceFolder {
        path: vpath(films, path),
        included: true,
        favourite,
    };
    assert_eq!(
        fixture.take().library,
        Some(LibraryData {
            visit: 9,
            films: 2,
            episodes: 3,
            others: 4,
            review: 1,
            updated: Some(listed),
            sources: vec![SourceTile {
                id: films,
                kind: SourceKind::Local,
                name: "Films".to_owned(),
                items: 9,
            }],
            folders: vec![folder("Fav", true), folder("Mix", false)],
        })
    );
}

#[test]
fn a_settings_page_gets_the_settings() {
    let mut fixture = Fixture::new();
    fixture.run();
    fixture.take();
    fixture.inbox().show(View::Settings, 7);
    fixture.run();
    assert!(fixture.take().settings.is_some());
}

#[test]
fn play_answers_with_the_key() {
    let mut fixture = Fixture::new();
    let films = fixture.source("Films", "/films");
    let item = fixture
        .databases
        .write(SystemTime::now(), |batch| {
            let item = batch.add_item(ItemKind::Film, "Zebra", None)?;
            let file = file(batch, films, "a.mkv")?;
            batch.add_part(item, file, 1)?;
            let stat = FileStat {
                size: 1,
                modified: UNIX_EPOCH,
            };
            batch.set_fingerprint(file, stat, &[7; 32])?;
            Ok(item)
        })
        .unwrap();
    let (answer, key) = mpsc::channel();
    fixture.inbox().change(Change::Play {
        item: Some(item),
        answer,
    });
    fixture.run();
    assert_eq!(key.try_recv(), Ok(Some(ItemKey::file(1, &[7; 32]))));
}

#[test]
fn an_answer_that_nobody_waits_for_is_no_error() {
    let mut fixture = Fixture::new();
    let (play, key) = play_nothing();
    drop(key);
    fixture.inbox().change(play);
    fixture.inbox().change(add("Films", "/films"));
    fixture.run();
    assert_eq!(
        fixture.take().messages,
        [Message::SourceAdded("Films".to_owned())]
    );
}

#[test]
fn a_step_rests_until_there_is_news() {
    let mut fixture = Fixture::new();
    fixture.store.rest = Duration::from_millis(100);
    let began = Instant::now();
    fixture.step();
    assert!(began.elapsed() >= Duration::from_millis(100));
}

/// What a waiting thread was woken for.
fn sleeper(workers: &Arc<Workers>) -> Receiver<&'static str> {
    let (woken, news) = mpsc::channel();
    let waiting = Arc::clone(workers);
    thread::spawn(move || {
        let until = Instant::now() + Duration::from_hours(1);
        woken.send(match waiting.store().next(until) {
            Work::Change(_) => "change",
            Work::Lost => "lost",
            Work::View(..) => "view",
            Work::Idle => "idle",
            Work::End => "end",
        })
    });
    wait_for(|| workers.store().asleep.load(Ordering::Relaxed));
    news
}

#[test]
fn news_wakes_the_thread() {
    for (news, leave) in [
        (
            "change",
            (|inbox| inbox.change(Change::NoticeSeen)) as fn(&StoreInbox),
        ),
        ("view", |inbox| inbox.show(View::Files, 7)),
        ("end", |inbox| inbox.finish()),
        ("idle", |inbox| inbox.nudge()),
    ] {
        let fixture = Fixture::new();
        let woken = sleeper(&fixture.workers);
        leave(fixture.inbox());
        assert_eq!(woken.recv_timeout(LIMIT), Ok(news));
    }
}

/// What waits for `koma-scan`, with these sources usable.
fn scans_waiting(workers: &Workers, usable: &[SourceId]) -> Vec<ScanTask> {
    let mut tasks = Vec::new();
    for _ in 0..5 {
        let Some((task, _)) = workers.scans.take(false, usable) else {
            break;
        };
        tasks.push(task);
        workers.scans.done();
    }
    tasks
}

fn wished(source: SourceId) -> ScanTask {
    ScanTask::Scan {
        source,
        action: WatchAction::FullRescan,
        by_user: true,
        back: false,
    }
}

const FIRST_THREE: [SourceId; 3] = [SourceId(1), SourceId(2), SourceId(3)];

#[test]
fn a_new_source_is_scanned_as_a_wish_of_the_user() {
    let mut fixture = Fixture::new();
    fixture.source("Films", "/films");
    fixture.run();
    // A source that was there is not scanned by this.
    assert_eq!(scans_waiting(&fixture.workers, &FIRST_THREE), []);
    fixture.inbox().change(add("Shows", "/shows"));
    fixture.run();
    assert_eq!(
        scans_waiting(&fixture.workers, &FIRST_THREE),
        [wished(SourceId(2))]
    );
    // Asked for once.
    fixture.inbox().change(Change::OfflineMode(true));
    fixture.run();
    fixture.inbox().change(add("More", "/more"));
    fixture.run();
    assert_eq!(
        scans_waiting(&fixture.workers, &FIRST_THREE),
        [wished(SourceId(3))]
    );
}

#[test]
fn a_new_source_is_scanned_once_the_sources_can_be_read() {
    let mut fixture = Fixture::prepared(
        |databases| {
            databases
                .user()
                .add_source("Broken name", "/films")
                .unwrap();
        },
        |folder| break_text(folder, "user.db", "Broken name"),
    );
    fixture.run();
    fixture.inbox().change(add("Shows", "/shows"));
    fixture.inbox().change(add("Shows again", "/shows"));
    fixture.run();
    assert_eq!(scans_waiting(&fixture.workers, &FIRST_THREE), []);
    // However often its folder is added, a source waits once.
    assert_eq!(fixture.store.added.len(), 1);
    // Now the sources can be read.
    fixture.databases.user().remove_source(SourceId(1)).unwrap();
    fixture.inbox().change(Change::OfflineMode(true));
    fixture.run();
    assert_eq!(
        scans_waiting(&fixture.workers, &FIRST_THREE),
        [wished(SourceId(2))]
    );
}

#[test]
fn the_store_starts_koma_scan_after_the_first_frame() {
    let mut fixture = Fixture::new();
    fixture.step();
    // The test and the store have them.
    assert_eq!(Arc::strong_count(&fixture.databases), 2);
    fixture.workers.first_frame_drawn(true);
    fixture.step();
    assert_eq!(Arc::strong_count(&fixture.databases), 5);
    fixture.workers.stop();
    assert!(fixture.workers.join_writers(LIMIT));
    assert_eq!(Arc::strong_count(&fixture.databases), 2);
}

#[test]
fn a_nudge_gives_one_step_after_changes_and_views() {
    let fixture = Fixture::new();
    let inbox = fixture.inbox();
    inbox.nudge();
    inbox.show(View::Files, 7);
    inbox.change(Change::NoticeSeen);
    let began = Instant::now();
    assert!(matches!(
        inbox.next(began + LIMIT),
        Work::Change(Change::NoticeSeen)
    ));
    assert!(matches!(
        inbox.next(began + LIMIT),
        Work::View(View::Files, 7)
    ));
    assert!(matches!(inbox.next(began + LIMIT), Work::Idle));
    assert!(began.elapsed() < LIMIT / 2);
    // Only once.
    let soon = Instant::now() + Duration::from_millis(30);
    assert!(matches!(inbox.next(soon), Work::Idle));
    assert!(Instant::now() >= soon);
}

#[test]
fn play_updates_workers_playing_flag() {
    let mut fixture = Fixture::new();
    assert!(!fixture.workers.is_playing());
    let (tx, rx) = mpsc::channel();
    fixture.inbox().change(Change::Play {
        item: Some(ItemId(99)),
        answer: tx,
    });
    fixture.step();
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), None);
    assert!(fixture.workers.is_playing());

    let (tx, rx) = mpsc::channel();
    fixture.inbox().change(Change::Play {
        item: None,
        answer: tx,
    });
    fixture.step();
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), None);
    assert!(!fixture.workers.is_playing());
}

/// The films and the show of the reads of the Films and Shows pages, added in no order that a read has.
struct Titles {
    source: SourceId,
    birch: ItemId,
    cedar: ItemId,
    amber: ItemId,
    show: ItemId,
}

fn add_titles(databases: &Databases) -> Titles {
    let source = databases.user().add_source("Films", "/films").unwrap();
    let (birch, cedar, amber, show) = databases
        .write(SystemTime::now(), |batch| {
            let describe = |item, rating, wash, genres: &[&str]| {
                let metadata = ItemMetadata {
                    rating_tenths: Some(rating),
                    wash_rgb: wash,
                    genres: genres.iter().map(|&genre| genre.to_owned()).collect(),
                    ..ItemMetadata::default()
                };
                batch
                    .save_metadata(item, &metadata)
                    .map(|saved| assert!(saved))
            };
            let film = |title, path| {
                let item = batch.add_item(ItemKind::Film, title, None)?;
                let file = file(batch, source, path)?;
                batch.add_part(item, file, 1)?;
                // Gives the item the key under which it can be marked as watched.
                let stat = FileStat {
                    size: 1,
                    modified: UNIX_EPOCH,
                };
                let mut hash = [0; 32];
                hash[..path.len()].copy_from_slice(path.as_bytes());
                assert!(batch.set_fingerprint(file, stat, &hash)?);
                Ok::<_, DbError>(item)
            };
            let birch = film("Birch", "Left/b.mkv")?;
            describe(birch, 50, None, &["Horror"])?;
            let cedar = film("Cedar", "Kept/c.mkv")?;
            describe(cedar, 90, Some([200, 100, 50]), &["Western", "Drama"])?;
            let amber = film("Amber", "Kept/a.mkv")?;
            describe(amber, 70, None, &["Drama"])?;
            let key = ItemKey::unmatched_show("yak", None).unwrap();
            let show = batch.add_show(&key, "Yak", None)?;
            let kind = ItemKind::Episode {
                show,
                season: Some(1),
                episode: 1,
            };
            let episode = batch.add_item(kind, "Yak", None)?;
            batch.add_part(episode, file(batch, source, "Kept/y.mkv")?, 1)?;
            describe(show, 60, None, &["Comedy"])?;
            Ok((birch, cedar, amber, show))
        })
        .unwrap();
    Titles {
        source,
        birch,
        cedar,
        amber,
        show,
    }
}

/// A fixture with [`add_titles`] that has done its first reads.
fn with_titles() -> (Fixture, Titles) {
    let mut fixture = Fixture::new();
    let titles = add_titles(&fixture.databases);
    fixture.run();
    fixture.take();
    (fixture, titles)
}

fn list_view(
    visit: u64,
    request: u64,
    kind: TitleKind,
    order: TitleOrder,
    genre: Option<&str>,
) -> View {
    View::TitlesList(ListRequest {
        visit,
        request,
        kind,
        query: query(kind, order, ShowFilter::All, genre),
    })
}

/// Lets the thread read one view and gives what it put.
fn read(fixture: &mut Fixture, view: View) -> Updates {
    fixture.inbox().show(view, 1);
    fixture.step();
    fixture.take()
}

#[test]
fn a_titles_list_follows_its_query() {
    use TitleKind::{Film, Show};
    let (mut fixture, titles) = with_titles();
    let Titles {
        birch,
        cedar,
        amber,
        show,
        ..
    } = titles;
    let marked = fixture.databases.set_watched(amber, true).unwrap();
    assert_eq!(marked.marked(), 1);
    let cases = [
        (Film, TitleOrder::Title, None, vec![amber, birch, cedar]),
        (Film, TitleOrder::Rating, None, vec![cedar, amber, birch]),
        (Film, TitleOrder::Title, Some("Drama"), vec![amber, cedar]),
        (Film, TitleOrder::Title, Some("Comedy"), vec![]),
        (Show, TitleOrder::Title, None, vec![show]),
    ];
    for (serial, (kind, order, genre, ids)) in (20..).zip(cases) {
        let updates = read(&mut fixture, list_view(7, serial, kind, order, genre));
        // An empty list is an answer too.
        let list = TitlesListData {
            visit: 7,
            request: serial,
            kind,
            ids,
        };
        assert_eq!(updates.titles_list, Some(list));
    }
    let unwatched = View::TitlesList(ListRequest {
        visit: 8,
        request: 3,
        kind: Film,
        query: query(Film, TitleOrder::Title, ShowFilter::Unwatched, None),
    });
    let list = read(&mut fixture, unwatched).titles_list.unwrap();
    assert_eq!(list.ids, [birch, cedar]);
}

#[test]
fn the_genres_of_a_kind_come_by_name_without_those_of_hidden_titles() {
    let (mut fixture, titles) = with_titles();
    let genres = |fixture: &mut Fixture, kind| {
        let view = View::TitlesGenres(GenresRequest {
            visit: 7,
            request: 4,
            kind,
        });
        read(fixture, view).titles_genres.unwrap()
    };
    let data = |kind, names: &[&str]| TitlesGenresData {
        visit: 7,
        request: 4,
        kind,
        names: names.iter().map(|&name| name.to_owned()).collect(),
    };
    assert_eq!(
        genres(&mut fixture, TitleKind::Film),
        data(TitleKind::Film, &["Drama", "Horror", "Western"])
    );
    assert_eq!(
        genres(&mut fixture, TitleKind::Show),
        data(TitleKind::Show, &["Comedy"])
    );
    let left = vpath(titles.source, "Left");
    fixture
        .databases
        .user()
        .set_folder_included(&left, false)
        .unwrap();
    assert_eq!(
        genres(&mut fixture, TitleKind::Film),
        data(TitleKind::Film, &["Drama", "Western"])
    );
}

#[test]
fn cards_come_in_the_order_asked_for_with_their_placeholder() {
    let (mut fixture, titles) = with_titles();
    let removed = ItemId(999);
    let view = View::TitlesCards(CardsRequest {
        request: 6,
        kind: TitleKind::Film,
        ids: vec![titles.amber, removed, titles.cedar],
    });
    let cards = fixture
        .databases
        .cards(&[titles.amber, titles.cedar])
        .unwrap();
    assert_eq!(
        read(&mut fixture, view).titles_cards,
        Some(TitlesCardsData {
            request: 6,
            kind: TitleKind::Film,
            cards: vec![
                TitleData {
                    card: cards[0].clone(),
                    placeholder: None,
                },
                TitleData {
                    card: cards[1].clone(),
                    placeholder: Some(koma_artwork::mix_room_rgb([200, 100, 50])),
                },
            ],
        })
    );
}

#[test]
fn a_titles_list_that_cannot_be_read_is_answered_after_a_rest_with_its_serial() {
    let (mut fixture, titles) = with_titles();
    let other = rusqlite::Connection::open(fixture.folder.path().join("library.db")).unwrap();
    other
        .execute_batch("ALTER TABLE item_genres RENAME TO away")
        .unwrap();
    let view = list_view(7, 5, TitleKind::Film, TitleOrder::Title, Some("Drama"));
    assert_eq!(read(&mut fixture, view).titles_list, None);
    assert!(fixture.store.read_again);
    other
        .execute_batch("ALTER TABLE away RENAME TO item_genres")
        .unwrap();
    fixture.run();
    assert_eq!(
        fixture.take().titles_list,
        Some(TitlesListData {
            visit: 7,
            request: 5,
            kind: TitleKind::Film,
            ids: vec![titles.amber, titles.cedar],
        })
    );
    assert!(!fixture.marked());
}

#[test]
fn titles_cards_that_cannot_be_read_are_answered_after_a_rest_with_their_serial() {
    let (mut fixture, titles) = with_titles();
    let other = rusqlite::Connection::open(fixture.folder.path().join("library.db")).unwrap();
    other
        .execute_batch("ALTER TABLE item_genres RENAME TO away")
        .unwrap();
    let view = View::TitlesCards(CardsRequest {
        request: 6,
        kind: TitleKind::Film,
        ids: vec![titles.amber],
    });
    assert_eq!(read(&mut fixture, view).titles_cards, None);
    assert!(fixture.store.read_again);
    other
        .execute_batch("ALTER TABLE away RENAME TO item_genres")
        .unwrap();
    fixture.run();
    let cards = fixture.take().titles_cards.unwrap();
    assert_eq!((cards.request, cards.kind), (6, TitleKind::Film));
    assert_eq!(cards.cards.len(), 1);
}

#[test]
fn damage_that_a_titles_read_meets_is_noted() {
    let mut fixture = Fixture::prepared(
        |databases| {
            databases
                .write(SystemTime::now(), |batch| {
                    batch.add_item(ItemKind::Film, "glass-harbour", None)
                })
                .unwrap();
        },
        |folder| break_pages(folder, "library.db", "glass-harbour"),
    );
    fixture.run();
    fixture.take();
    let view = list_view(7, 5, TitleKind::Film, TitleOrder::Title, None);
    assert!(!fixture.marked());
    assert_eq!(read(&mut fixture, view).titles_list, None);
    assert!(fixture.store.read_again);
    assert!(fixture.marked());
}

#[test]
fn films_and_shows_share_the_slot_of_each_titles_read() {
    let fixture = Fixture::new();
    let inbox = fixture.inbox();
    let cards = |kind, request| {
        View::TitlesCards(CardsRequest {
            request,
            kind,
            ids: vec![ItemId(3)],
        })
    };
    let genres = |kind, request| {
        View::TitlesGenres(GenresRequest {
            visit: 2,
            request,
            kind,
        })
    };
    for (kind, request) in [(TitleKind::Film, 1), (TitleKind::Show, 2)] {
        let list = list_view(2, request, kind, TitleOrder::Title, None);
        inbox.show(list, 2);
        inbox.show(genres(kind, request), 2);
        inbox.show(cards(kind, request), 2);
    }
    let now = Instant::now();
    assert!(matches!(
        inbox.next(now),
        Work::View(
            View::TitlesList(ListRequest {
                request: 2,
                kind: TitleKind::Show,
                ..
            }),
            2
        )
    ));
    assert!(matches!(
        inbox.next(now),
        Work::View(View::TitlesGenres(GenresRequest { request: 2, .. }), 2)
    ));
    assert!(matches!(
        inbox.next(now),
        Work::View(View::TitlesCards(CardsRequest { request: 2, .. }), 2)
    ));
    assert!(matches!(inbox.next(now), Work::Idle));
}

#[test]
fn a_titles_answer_that_is_read_again_is_dropped_by_the_page() {
    let (mut fixture, titles) = with_titles();
    let mut page = TitlesPage::new(TitleKind::Film, 7);
    page.visit(7);
    let request = page.needs_list().unwrap();
    let list = read(&mut fixture, View::TitlesList(request))
        .titles_list
        .unwrap();
    // A page asks for what was added last first; these were added together.
    assert_eq!(list.ids, [titles.amber, titles.cedar, titles.birch]);
    assert!(page.list(list.clone()));
    // After damage or a panic everything that was shown is read again, with the serial of that time.
    fixture.inbox().again();
    fixture.step();
    let again = fixture.take().titles_list.unwrap();
    assert_eq!(again, list);
    assert!(!page.list(again));
}

/// A film with a key, made from the fingerprint `[7; 32]`.
fn film_with_key(fixture: &Fixture) -> (ItemId, FileId, ItemKey) {
    let films = fixture.source("Films", "/films");
    let (item, file) = fixture
        .databases
        .write(SystemTime::now(), |batch| {
            let item = batch.add_item(ItemKind::Film, "Zebra", None)?;
            let file = file(batch, films, "a.mkv")?;
            batch.add_part(item, file, 1)?;
            let stat = FileStat {
                size: 1,
                modified: UNIX_EPOCH,
            };
            batch.set_fingerprint(file, stat, &[7; 32])?;
            Ok((item, file))
        })
        .unwrap();
    (item, file, ItemKey::file(1, &[7; 32]))
}

fn position_of(fixture: &Fixture, key: &ItemKey) -> MediaTime {
    fixture.databases.user().item_state(key).unwrap().position
}

#[test]
fn a_position_is_saved() {
    let mut fixture = Fixture::new();
    let (_, _, key) = film_with_key(&fixture);
    fixture.inbox().change(Change::SavePosition {
        key: key.clone(),
        position: MediaTime::from_millis(90_000).unwrap(),
    });
    fixture.run();
    assert_eq!(
        position_of(&fixture, &key),
        MediaTime::from_millis(90_000).unwrap()
    );
    let updates = fixture.take();
    assert!(!updates.library_changed);
    assert_eq!(updates.messages, []);
}

#[test]
fn finish_marks_watched_and_shows_it() {
    let mut fixture = Fixture::new();
    let (_, file, key) = film_with_key(&fixture);
    fixture.run();
    fixture.take();
    fixture.inbox().change(Change::Finish(file));
    fixture.run();
    assert!(fixture.databases.user().item_state(&key).unwrap().watched);
    let updates = fixture.take();
    assert!(updates.library_changed);
    assert_eq!(updates.messages, []);
}

#[test]
fn a_position_waiting_at_the_end_is_still_saved() {
    let fixture = Fixture::new();
    let (_, _, key) = film_with_key(&fixture);
    let guard = fixture.start();
    fixture.inbox().change(Change::SavePosition {
        key: key.clone(),
        position: MediaTime::from_millis(5_000).unwrap(),
    });
    drop(guard);
    assert_eq!(
        position_of(&fixture, &key),
        MediaTime::from_millis(5_000).unwrap()
    );
}
