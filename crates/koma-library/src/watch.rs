//! Watching a local folder with `notify` (ADR-0027, ADR-0028, ADR-0031).
//!
//! `notify` writes into a [`WatchInbox`], which holds the [`WatchPlan`] of one source and one slot for each wish of Koma.
//! One thread waits on it (D12 of the plan of step 11, pull request 7). No queue of events grows while that thread is busy.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use koma_core::{SourceFolder, SourceId, VPath};
use notify::event::ModifyKind;
use notify::{
    Config, ErrorKind, Event, EventHandler, EventKind, EventKindMask, RecommendedWatcher,
    RecursiveMode, Watcher,
};

use crate::watch_plan::{SETTLE, WatchPlan, is_change};

/// Why starting a [`FolderWatcher`] failed. Variants carry no OS paths (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WatchError {
    /// The operating system watch limit (for example Linux `inotify` watches) was exhausted.
    #[error("operating system watch limit reached")]
    WatchLimitReached,
    /// The watched source root does not exist.
    #[error("watched folder was not found")]
    PathNotFound,
    /// Any other watcher error with a safe diagnostic message.
    #[error("folder watcher failed: {0}")]
    Failed(String),
}

/// What has to be scanned. Its `Debug` leaves the folders out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub enum WatchAction {
    /// Scan the entire source (events were lost, the root changed, or a watcher error occurred).
    FullRescan,
    /// Scan only these folders, of which none lies in another.
    ScanFolders(Vec<VPath>),
}

impl fmt::Debug for WatchAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WatchAction::FullRescan => f.write_str("FullRescan"),
            WatchAction::ScanFolders(folders) => {
                write!(f, "ScanFolders({} folders)", folders.len())
            }
        }
    }
}

/// A wish for the folders that are on the disk. Its `Debug` leaves the folder out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct ListWish {
    /// The visit of the page that asks.
    pub visit: u64,
    /// The folder to list, `None` for the root of the source.
    pub folder: Option<VPath>,
}

impl fmt::Debug for ListWish {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListWish")
            .field("visit", &self.visit)
            .finish_non_exhaustive()
    }
}

/// What the watch thread has to do now. Several can be set at once.
#[derive(Debug, Default)]
// Each flag is a message of its own, and any number of them can be set at once: no state machine is behind them.
#[allow(clippy::struct_excessive_bools)]
pub struct WatchWork {
    /// The thread has to end. It stays set.
    pub stop: bool,
    /// The root has to be looked at.
    pub look: bool,
    /// The root itself was moved or deleted, so the watcher follows the wrong folder.
    pub rewatch: bool,
    /// The newest wish for a listing.
    pub list: Option<ListWish>,
    /// What is due to be scanned.
    pub scan: Option<WatchAction>,
    /// A folder cannot be watched because the system's limit is reached.
    pub incomplete: bool,
    /// The watcher reports nothing any more.
    pub ended: bool,
    /// The watcher reported an error: events may be lost, and on Windows it may report nothing any more.
    pub error: bool,
}

// One flag for each kind of message, as in `WatchWork`.
#[allow(clippy::struct_excessive_bools)]
struct Slots {
    plan: WatchPlan,
    stop: bool,
    look: bool,
    rewatch: bool,
    list: Option<ListWish>,
    incomplete: bool,
    ended: bool,
    /// The newest watcher reported an error. It goes with the next work there is.
    error: bool,
    /// The number of the newest watcher.
    newest: u64,
    /// Whether the newest watcher reported lost events since the last scan was handed out.
    lost_events: bool,
    /// The time the thread sleeps until, while it sleeps and nothing has woken it.
    sleeps_until: Option<Instant>,
}

impl Slots {
    /// Whether something waits that is not bound to a time.
    fn urgent(&self) -> bool {
        self.stop
            || self.look
            || self.rewatch
            || self.list.is_some()
            || self.incomplete
            || self.ended
    }

    /// Whether the sleeping thread has to wake. Notes what it then sleeps for, so that it is woken once for each time.
    fn wake(&mut self) -> bool {
        let Some(until) = self.sleeps_until else {
            return false;
        };
        if self.urgent() {
            self.sleeps_until = None;
            return true;
        }
        match self.plan.next_due() {
            Some(due) if due < until => {
                self.sleeps_until = Some(due);
                true
            }
            _ => false,
        }
    }
}

/// Where `notify` and Koma leave their messages for one watch thread (D12).
pub struct WatchInbox {
    slots: Mutex<Slots>,
    changed: Condvar,
}

impl WatchInbox {
    /// An empty inbox for `source`, whose folders in `left_out` are not scanned. The root comes with the watcher.
    #[must_use]
    pub fn new(source: SourceId, left_out: Vec<SourceFolder>) -> WatchInbox {
        Self::with_settle(source, left_out, SETTLE)
    }

    /// An empty inbox for `source` using a custom quiet time before scanning changed folders.
    #[must_use]
    pub fn with_settle(
        source: SourceId,
        left_out: Vec<SourceFolder>,
        settle: Duration,
    ) -> WatchInbox {
        WatchInbox {
            slots: Mutex::new(Slots {
                plan: WatchPlan::with_settle(source, PathBuf::new(), left_out, settle),
                stop: false,
                look: false,
                rewatch: false,
                list: None,
                incomplete: false,
                ended: false,
                error: false,
                newest: 0,
                lost_events: false,
                sleeps_until: None,
            }),
            changed: Condvar::new(),
        }
    }

    /// Asks for a look at the root.
    pub fn look_now(&self) {
        self.change(|slots| slots.look = true);
    }

    /// Asks for a listing. It replaces one that is still waiting.
    pub fn list(&self, wish: ListWish) {
        self.change(|slots| slots.list = Some(wish));
    }

    /// Takes new left-out folders. Another choice, made at `now`, asks for a scan of the whole source.
    pub fn set_left_out(&self, folders: Vec<SourceFolder>, now: Instant) {
        self.change(|slots| slots.plan.set_left_out(folders, now));
    }

    /// Ends the thread.
    pub fn stop(&self) {
        self.change(|slots| slots.stop = true);
    }

    /// Waits until there is work or until this time, and takes the work.
    pub fn wait(&self, until: Instant) -> WatchWork {
        let mut slots = self.lock();
        loop {
            let now = Instant::now();
            let scan = slots.plan.take_due(now);
            if scan.is_some() || slots.urgent() || now >= until {
                slots.sleeps_until = None;
                let mut rewatch = std::mem::take(&mut slots.rewatch);
                if scan.is_some() {
                    rewatch |= std::mem::take(&mut slots.lost_events);
                }
                return WatchWork {
                    stop: slots.stop,
                    look: std::mem::take(&mut slots.look),
                    rewatch,
                    list: slots.list.take(),
                    scan,
                    incomplete: std::mem::take(&mut slots.incomplete),
                    ended: std::mem::take(&mut slots.ended),
                    error: std::mem::take(&mut slots.error),
                };
            }
            let wake = slots.plan.next_due().map_or(until, |due| due.min(until));
            slots.sleeps_until = Some(wake);
            slots = self
                .changed
                .wait_timeout(slots, wake.saturating_duration_since(now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes one change and wakes the thread if it has to. Tells whether it did.
    fn change(&self, change: impl FnOnce(&mut Slots)) -> bool {
        let mut slots = self.lock();
        change(&mut slots);
        let wake = slots.wake();
        drop(slots);
        if wake {
            self.changed.notify_all();
        }
        wake
    }

    /// Makes room for a watcher of `root` and gives its number. What the older one had to say about itself is dropped.
    fn attach(&self, root: PathBuf) -> u64 {
        let mut slots = self.lock();
        slots.plan.set_root(root);
        slots.newest += 1;
        slots.rewatch = false;
        slots.lost_events = false;
        slots.incomplete = false;
        slots.ended = false;
        slots.error = false;
        slots.newest
    }

    /// Takes in what `notify` says, for the watcher with this number.
    fn deliver(&self, number: u64, result: notify::Result<Event>, now: Instant) -> bool {
        self.change(|slots| {
            let newest = number == slots.newest;
            match result {
                // New folders are skipped from here on; the others are still watched.
                Err(error) if matches!(error.kind, ErrorKind::MaxFilesWatch) => {
                    slots.incomplete |= newest;
                }
                Err(_) => {
                    slots.error |= newest;
                    slots.plan.push_all(now);
                }
                Ok(event) => {
                    if event.need_rescan() {
                        slots.lost_events |= newest;
                    }
                    let root = slots.plan.root();
                    if is_change(&event) && event.paths.iter().any(|path| path == root) {
                        slots.plan.push_all(now);
                        slots.look = true;
                        // Only these say that the folder at the path is another one now.
                        let gone = matches!(
                            event.kind,
                            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                        );
                        slots.rewatch |= newest && gone;
                    } else {
                        slots.plan.push_event(&event, now);
                    }
                }
            }
        })
    }

    fn watcher_ended(&self, number: u64) {
        self.change(|slots| slots.ended |= number == slots.newest);
    }
}

/// The callback of one watcher. `notify` drops it when its thread ends, also by a panic.
struct Callback {
    inbox: Arc<WatchInbox>,
    number: u64,
    /// Whether its end is news: the watcher runs and nobody has let it go.
    running: Arc<AtomicBool>,
}

impl EventHandler for Callback {
    fn handle_event(&mut self, event: notify::Result<Event>) {
        // While `watch` walks the tree, an error speaks of one folder that cannot be watched, and every new watcher
        // would say it again. The scan that follows a new watcher reads the whole source.
        if !self.running.load(Ordering::Acquire)
            && matches!(&event, Err(error) if !matches!(error.kind, ErrorKind::MaxFilesWatch))
        {
            return;
        }
        self.inbox.deliver(self.number, event, Instant::now());
    }
}

impl Drop for Callback {
    fn drop(&mut self) {
        if self.running.load(Ordering::Acquire) {
            self.inbox.watcher_ended(self.number);
        }
    }
}

/// Watches one local source recursively and writes into its [`WatchInbox`].
pub struct FolderWatcher {
    running: Arc<AtomicBool>,
    _watcher: RecommendedWatcher,
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        // Before the watcher goes, so that its callback does not report the end.
        self.running.store(false, Ordering::Release);
    }
}

impl FolderWatcher {
    /// Starts watching `root` recursively. An older watcher of the same inbox counts no more.
    ///
    /// # Errors
    /// Returns [`WatchError`] if the watcher cannot be created or `root` cannot be watched.
    pub fn new(root: PathBuf, inbox: &Arc<WatchInbox>) -> Result<FolderWatcher, WatchError> {
        Self::open_with(root, inbox, |callback| {
            let config = Config::default()
                .with_follow_symlinks(false)
                .with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE);
            RecommendedWatcher::new(callback, config)
        })
    }

    fn open_with(
        root: PathBuf,
        inbox: &Arc<WatchInbox>,
        make: fn(Callback) -> notify::Result<RecommendedWatcher>,
    ) -> Result<FolderWatcher, WatchError> {
        let root = canonical_watch_root(root);
        let running = Arc::new(AtomicBool::new(false));
        let callback = Callback {
            inbox: Arc::clone(inbox),
            number: inbox.attach(root.clone()),
            running: Arc::clone(&running),
        };
        let mut watcher = make(callback).map_err(|err| map_notify_error(&err))?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|err| map_notify_error(&err))?;
        // Only from here on is its end news: a watcher that could not be made is reported by the error.
        running.store(true, Ordering::Release);
        Ok(FolderWatcher {
            running,
            _watcher: watcher,
        })
    }
}

/// Maps `notify::Error` by [`ErrorKind`] only so OS paths never enter error messages (ADR-0028).
fn map_notify_error(error: &notify::Error) -> WatchError {
    match &error.kind {
        ErrorKind::MaxFilesWatch => WatchError::WatchLimitReached,
        ErrorKind::PathNotFound => WatchError::PathNotFound,
        ErrorKind::Io(io_err) => WatchError::Failed(io_err.kind().to_string()),
        _ => WatchError::Failed("backend error".to_owned()),
    }
}

fn canonical_watch_root(root: PathBuf) -> PathBuf {
    #[cfg(unix)]
    {
        std::fs::canonicalize(&root).unwrap_or(root)
    }
    #[cfg(not(unix))]
    {
        root
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    use notify::event::MetadataKind;
    use notify::event::{
        AccessKind, AccessMode, CreateKind, EventAttributes, Flag, RemoveKind, RenameMode,
    };

    use super::*;
    use crate::watch_plan::{LONGEST_DELAY, SETTLE};

    const SRC: SourceId = SourceId(7);
    /// Far more than anything here takes, so that only broken code reaches it.
    const LIMIT: Duration = Duration::from_secs(20);
    const LONG: Duration = Duration::from_hours(1);

    fn inbox() -> (Arc<WatchInbox>, u64) {
        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let number = inbox.attach(PathBuf::from("/media"));
        (inbox, number)
    }

    fn vpath(path: &str) -> VPath {
        VPath::new(SRC, path).unwrap()
    }

    // As `take_due` gives it.
    #[allow(clippy::unnecessary_wraps)]
    fn folders(paths: &[&str]) -> Option<WatchAction> {
        Some(WatchAction::ScanFolders(
            paths.iter().map(|path| vpath(path)).collect(),
        ))
    }

    // As `notify` gives it to its callback.
    #[allow(clippy::unnecessary_wraps)]
    fn event(kind: EventKind, path: &str) -> notify::Result<Event> {
        Ok(Event {
            kind,
            paths: vec![PathBuf::from(path)],
            attrs: EventAttributes::default(),
        })
    }

    fn created(path: &str) -> notify::Result<Event> {
        event(EventKind::Create(CreateKind::File), path)
    }

    // As `notify` says that events were lost.
    #[allow(clippy::unnecessary_wraps)]
    fn lost() -> notify::Result<Event> {
        Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan))
    }

    /// Long enough ago that what changed then is due.
    fn long_ago() -> Instant {
        Instant::now().checked_sub(SETTLE * 2).unwrap()
    }

    fn limit_reached() -> notify::Result<Event> {
        Err(notify::Error::new(ErrorKind::MaxFilesWatch))
    }

    fn callback(inbox: &Arc<WatchInbox>, number: u64, running: bool) -> Callback {
        Callback {
            inbox: Arc::clone(inbox),
            number,
            running: Arc::new(AtomicBool::new(running)),
        }
    }

    /// What waits now, without waiting.
    fn now(inbox: &WatchInbox) -> WatchWork {
        inbox.wait(Instant::now())
    }

    /// What the plan holds, however late it is due.
    fn planned(inbox: &WatchInbox) -> Option<WatchAction> {
        inbox.lock().plan.take_due(Instant::now() + LONGEST_DELAY)
    }

    /// Waits on another thread, so that a wait that does not end fails the test and hangs nothing.
    fn wait_elsewhere(inbox: &Arc<WatchInbox>, until: Instant) -> Receiver<WatchWork> {
        let (done, work) = mpsc::channel();
        let inbox = Arc::clone(inbox);
        std::thread::spawn(move || done.send(inbox.wait(until)));
        work
    }

    /// A waiter that sleeps for an hour, returned once it really does.
    fn sleeper(inbox: &Arc<WatchInbox>) -> Receiver<WatchWork> {
        let work = wait_elsewhere(inbox, Instant::now() + LONG);
        let started = Instant::now();
        while inbox.lock().sleeps_until.is_none() {
            assert!(started.elapsed() < LIMIT, "the waiter never slept");
            std::thread::yield_now();
        }
        work
    }

    #[test]
    fn a_wish_is_answered_during_a_quiet_wait() {
        let (inbox, _) = inbox();
        let wish = ListWish {
            visit: 3,
            folder: Some(vpath("Films")),
        };
        let work = sleeper(&inbox);
        inbox.list(wish.clone());
        assert_eq!(work.recv_timeout(LIMIT).unwrap().list, Some(wish));

        let work = sleeper(&inbox);
        inbox.look_now();
        assert!(work.recv_timeout(LIMIT).unwrap().look);

        let work = sleeper(&inbox);
        inbox.stop();
        assert!(work.recv_timeout(LIMIT).unwrap().stop);
        // It stays set, and the others were taken.
        let work = wait_elsewhere(&inbox, Instant::now() + LONG)
            .recv_timeout(LIMIT)
            .unwrap();
        assert!(work.stop && !work.look && work.list.is_none());
    }

    #[test]
    fn a_change_wakes_a_waiting_thread() {
        let (inbox, number) = inbox();
        let work = sleeper(&inbox);
        // Old enough to be due at once.
        let long_ago = Instant::now().checked_sub(SETTLE * 2).unwrap();
        inbox.deliver(number, created("/media/Films/a.mkv"), long_ago);
        assert_eq!(work.recv_timeout(LIMIT).unwrap().scan, folders(&["Films"]));
    }

    #[test]
    fn a_wait_ends_at_its_time_or_when_something_is_due() {
        let (inbox, number) = inbox();
        inbox.deliver(number, created("/media/Films/a.mkv"), Instant::now());
        let start = Instant::now();
        let until = start + Duration::from_millis(30);
        let work = wait_elsewhere(&inbox, until).recv_timeout(LIMIT).unwrap();
        assert!(Instant::now() >= until);
        assert_eq!(work.scan, None);

        // Due in 50 ms: the wait of an hour ends then.
        let (inbox, number) = self::inbox();
        let changed = Instant::now()
            .checked_sub(SETTLE.checked_sub(Duration::from_millis(50)).unwrap())
            .unwrap();
        inbox.deliver(number, created("/media/Films/a.mkv"), changed);
        let work = wait_elsewhere(&inbox, Instant::now() + LONG)
            .recv_timeout(LIMIT)
            .unwrap();
        assert_eq!(work.scan, folders(&["Films"]));
    }

    #[test]
    fn a_newer_wish_replaces_the_older() {
        let (inbox, _) = inbox();
        for visit in [4, 2] {
            inbox.list(ListWish {
                visit,
                folder: None,
            });
        }
        assert_eq!(now(&inbox).list.map(|wish| wish.visit), Some(2));
        assert_eq!(now(&inbox).list, None);
    }

    #[test]
    fn events_of_one_folder_wake_once() {
        let (inbox, number) = inbox();
        let start = Instant::now();
        inbox.lock().sleeps_until = Some(start + LONG);
        assert!(inbox.deliver(number, created("/media/Films/a.mkv"), start));
        for later in 1..1_000 {
            let time = start + Duration::from_millis(later);
            assert!(!inbox.deliver(number, created("/media/Films/a.mkv"), time));
        }
        // Another folder is due later than what the thread sleeps for.
        let time = start + Duration::from_secs(2);
        assert!(!inbox.deliver(number, created("/media/Shows/a.mkv"), time));
        // A due time equal to what the thread already sleeps for does not wake it again.
        let equal = start + SETTLE;
        inbox.lock().sleeps_until = Some(equal);
        assert!(!inbox.deliver(number, created("/media/Docs/a.mkv"), start));
        // What has no time wakes it, once.
        assert!(inbox.deliver(number, limit_reached(), time));
        assert!(!inbox.deliver(number, limit_reached(), time));
        // Nobody sleeps: nobody is woken.
        let (inbox, number) = self::inbox();
        assert!(!inbox.deliver(number, created("/media/Films/a.mkv"), start));
    }

    #[test]
    fn a_dead_watcher_is_told_from_silence() {
        let (inbox, number) = inbox();
        let callback = callback(&inbox, number, true);
        assert!(!now(&inbox).ended);
        let work = sleeper(&inbox);
        drop(callback);
        assert!(work.recv_timeout(LIMIT).unwrap().ended);
        assert!(!now(&inbox).ended);
    }

    #[test]
    fn the_end_of_an_old_watcher_is_ignored() {
        let (inbox, first) = inbox();
        let old = callback(&inbox, first, true);
        let second = inbox.attach(PathBuf::from("/media"));
        let new = callback(&inbox, second, true);
        drop(old);
        assert!(!now(&inbox).ended);
        drop(new);
        // Another watcher takes its place before the thread has heard of the end.
        inbox.attach(PathBuf::from("/media"));
        assert!(!now(&inbox).ended);
    }

    #[test]
    fn a_new_watcher_drops_what_the_old_one_had_to_say_of_itself() {
        let (inbox, number) = inbox();
        inbox.deliver(number, limit_reached(), Instant::now());
        let removed = EventKind::Remove(RemoveKind::Folder);
        inbox.deliver(number, event(removed, "/media"), Instant::now());
        inbox.attach(PathBuf::from("/media"));
        let work = now(&inbox);
        assert!(!work.rewatch && !work.incomplete);
        // The look that was asked for is still due.
        assert!(work.look);
    }

    #[test]
    fn lost_events_ask_for_a_new_watcher_when_the_scan_is_handed_out() {
        let (inbox, number) = inbox();
        inbox.deliver(number, lost(), Instant::now());
        // The scan is not due, and until it is, the watcher stays.
        let work = now(&inbox);
        assert_eq!((work.scan, work.rewatch), (None, false));

        let (inbox, number) = self::inbox();
        inbox.deliver(number, lost(), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(work.rewatch);
        // A second FullRescan without a new watcher asks for none.
        inbox.deliver(number, created("/media/a.mkv"), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(!work.rewatch);
    }

    #[test]
    fn events_lost_again_and_again_give_one_new_watcher_for_each_scan() {
        let (inbox, mut number) = inbox();
        for _ in 0..3 {
            for _ in 0..1_000 {
                inbox.deliver(number, lost(), long_ago());
            }
            assert!(now(&inbox).rewatch);
            // Nothing more until events are lost again.
            let work = now(&inbox);
            assert_eq!((work.scan, work.rewatch), (None, false));
            number = inbox.attach(PathBuf::from("/media"));
        }
        // A scan of the whole source for another reason asks for none.
        inbox.deliver(number, created("/media/a.mkv"), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(!work.rewatch);
    }

    #[test]
    fn only_events_that_the_running_watcher_lost_ask_for_another() {
        // Those of an older one: the newer one was made after them.
        let (inbox, first) = inbox();
        inbox.attach(PathBuf::from("/media"));
        inbox.deliver(first, lost(), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(!work.rewatch);

        // Lost, and then another watcher was made before the scan was due.
        let (inbox, number) = self::inbox();
        inbox.deliver(number, lost(), long_ago());
        inbox.attach(PathBuf::from("/media"));
        assert!(!now(&inbox).rewatch);

        // Lost from the newest watcher, then lost from an older one before the scan is handed out.
        let (inbox, first) = self::inbox();
        let second = inbox.attach(PathBuf::from("/media"));
        inbox.deliver(second, lost(), long_ago());
        inbox.deliver(first, lost(), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(work.rewatch);

        // A moved/deleted root due with FullRescan still asks for rewatch even when no events were lost.
        let (inbox, number) = self::inbox();
        let removed = EventKind::Remove(RemoveKind::Folder);
        inbox.deliver(number, event(removed, "/media"), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(work.rewatch);

        // An error says nothing about the watches, and a folder that cannot be read gives one from every new
        // watcher: a new watcher for it would never end.
        let (inbox, number) = self::inbox();
        let error = notify::Error::io(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        inbox.deliver(number, Err(error), long_ago());
        let work = now(&inbox);
        assert_eq!(work.scan, Some(WatchAction::FullRescan));
        assert!(!work.rewatch);
    }

    #[test]
    fn a_watcher_that_never_ran_reports_no_end() {
        let (inbox, number) = inbox();
        drop(callback(&inbox, number, false));
        assert!(!now(&inbox).ended);

        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        assert_eq!(
            FolderWatcher::new(missing, &inbox).err(),
            Some(WatchError::PathNotFound)
        );
        let refused = FolderWatcher::open_with(dir.path().to_path_buf(), &inbox, |_| {
            Err(notify::Error::new(ErrorKind::MaxFilesWatch))
        });
        assert_eq!(refused.err(), Some(WatchError::WatchLimitReached));
        assert!(!now(&inbox).ended);
    }

    #[test]
    fn a_watcher_that_is_let_go_reports_no_end() {
        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let watcher = FolderWatcher::new(dir.path().to_path_buf(), &inbox).unwrap();
        let running = Arc::clone(&watcher.running);
        assert!(running.load(Ordering::Acquire));
        drop(watcher);
        assert!(!running.load(Ordering::Acquire));
    }

    #[test]
    fn the_limit_is_reported_and_changes_go_on() {
        let (inbox, number) = inbox();
        inbox.deliver(number, limit_reached(), Instant::now());
        assert_eq!(planned(&inbox), None);
        let work = now(&inbox);
        assert!(work.incomplete && !work.look && !work.rewatch);
        assert!(!now(&inbox).incomplete);
        inbox.deliver(number, created("/media/Films/a.mkv"), Instant::now());
        assert_eq!(planned(&inbox), folders(&["Films"]));

        // Any other error means that events may be lost.
        inbox.deliver(number, Err(notify::Error::generic("lost")), Instant::now());
        assert_eq!(planned(&inbox), Some(WatchAction::FullRescan));
        assert!(!now(&inbox).incomplete);

        // The limit of an older watcher says nothing about the new one.
        inbox.attach(PathBuf::from("/media"));
        inbox.deliver(number, limit_reached(), Instant::now());
        assert!(!now(&inbox).incomplete);
    }

    #[test]
    fn an_error_is_told_once_and_only_of_the_newest_watcher() {
        let error = || Err(notify::Error::generic("lost"));
        let (inbox, number) = inbox();
        inbox.deliver(number, error(), Instant::now());
        assert!(now(&inbox).error);
        assert!(!now(&inbox).error);
        // Neither the limit nor lost events are errors.
        inbox.deliver(number, limit_reached(), Instant::now());
        inbox.deliver(number, lost(), Instant::now());
        assert!(!now(&inbox).error);
        // A new watcher has nothing to do with what the old one said, before or after.
        inbox.deliver(number, error(), Instant::now());
        inbox.attach(PathBuf::from("/media"));
        inbox.deliver(number, error(), Instant::now());
        assert!(!now(&inbox).error);
    }

    fn denied() -> notify::Result<Event> {
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        Err(notify::Error::io(error))
    }

    #[test]
    fn an_error_counts_only_once_the_watcher_runs() {
        let (inbox, number) = inbox();
        // While `watch` walks the tree, an error speaks of one folder that cannot be watched.
        callback(&inbox, number, false).handle_event(denied());
        assert!(!now(&inbox).error);
        assert_eq!(planned(&inbox), None);
        // The limit counts also then.
        callback(&inbox, number, false).handle_event(limit_reached());
        assert!(now(&inbox).incomplete);
        callback(&inbox, number, true).handle_event(denied());
        assert!(now(&inbox).error);
        assert_eq!(planned(&inbox), Some(WatchAction::FullRescan));
    }

    // What the test above takes as given of `notify`: the errors of the walk arrive before `watch` is back.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_that_cannot_be_read_says_nothing_of_the_watcher() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let locked = folder.path().join("lost+found");
        std::fs::create_dir(&locked).unwrap();
        let rights = |mode| {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        rights(0o000);
        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let watcher = FolderWatcher::new(folder.path().to_path_buf(), &inbox);
        rights(0o700);
        assert!(watcher.is_ok());
        let work = now(&inbox);
        assert!(!work.error && !work.incomplete);
        assert_eq!(planned(&inbox), None);
    }

    #[test]
    fn an_event_on_the_root_asks_for_a_look() {
        let (inbox, number) = inbox();
        let rights = EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any));
        let mut callback = callback(&inbox, number, false);
        callback.handle_event(event(rights, "/media"));
        let work = now(&inbox);
        assert!(work.look && !work.rewatch);
        assert_eq!(planned(&inbox), Some(WatchAction::FullRescan));
        // Looking at the root is no change of it.
        callback.handle_event(event(EventKind::Access(AccessKind::Read), "/media"));
        assert!(!now(&inbox).look);
        assert_eq!(planned(&inbox), None);
        callback.handle_event(created("/media/film.mkv"));
        assert!(!now(&inbox).look);
    }

    #[test]
    fn only_a_moved_or_deleted_root_asks_for_a_new_watcher() {
        let moved = EventKind::Modify(ModifyKind::Name(RenameMode::From));
        for kind in [moved, EventKind::Remove(RemoveKind::Folder)] {
            let (inbox, number) = inbox();
            inbox.deliver(number, event(kind, "/media"), Instant::now());
            let work = now(&inbox);
            assert!(work.look && work.rewatch, "{kind:?}");
            assert!(!now(&inbox).rewatch);
            assert_eq!(planned(&inbox), Some(WatchAction::FullRescan));

            // Something directly below the root is moved or deleted.
            inbox.deliver(number, event(kind, "/media/film.mkv"), Instant::now());
            let work = now(&inbox);
            assert!(!work.look && !work.rewatch, "{kind:?}");

            // An older watcher followed another folder.
            inbox.attach(PathBuf::from("/media"));
            inbox.deliver(number, event(kind, "/media"), Instant::now());
            let work = now(&inbox);
            assert!(work.look && !work.rewatch, "{kind:?}");
        }
        for kind in [
            EventKind::Create(CreateKind::Folder),
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
        ] {
            let (inbox, number) = inbox();
            inbox.deliver(number, event(kind, "/media"), Instant::now());
            assert!(!now(&inbox).rewatch, "{kind:?}");
        }
    }

    #[test]
    fn new_left_out_folders_reach_the_plan() {
        let (inbox, _) = inbox();
        inbox.set_left_out(Vec::new(), Instant::now());
        assert_eq!(planned(&inbox), None);
        let folders = vec![SourceFolder {
            path: vpath("Films"),
            included: false,
            favourite: false,
        }];
        // The change counts from the given time, so this one is due already.
        inbox.set_left_out(folders, long_ago());
        assert_eq!(now(&inbox).scan, Some(WatchAction::FullRescan));
    }

    #[test]
    fn maps_notify_errors_without_leaking_paths() {
        let limit = notify::Error::new(ErrorKind::MaxFilesWatch).add_path("/secret/dir".into());
        assert_eq!(map_notify_error(&limit), WatchError::WatchLimitReached);
        assert!(!WatchError::WatchLimitReached.to_string().contains("secret"));

        let missing = notify::Error::new(ErrorKind::PathNotFound).add_path("/secret/dir".into());
        assert_eq!(map_notify_error(&missing), WatchError::PathNotFound);

        let io = notify::Error::io(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            .add_path("/secret/dir".into());
        assert_eq!(
            map_notify_error(&io),
            WatchError::Failed("permission denied".to_owned())
        );

        let generic = notify::Error::generic("/secret/dir failed");
        let mapped = map_notify_error(&generic);
        assert_eq!(mapped, WatchError::Failed("backend error".to_owned()));
        assert!(!mapped.to_string().contains("secret"));
    }

    #[test]
    fn debug_output_of_work_holds_no_paths() {
        let work = WatchWork {
            list: Some(ListWish {
                visit: 5,
                folder: Some(vpath("Secret")),
            }),
            scan: folders(&["Secret", "Secret 2"]),
            ..WatchWork::default()
        };
        let shown = format!("{work:?} {:?}", WatchAction::FullRescan);
        assert!(!shown.contains("Secret"), "{shown}");
        for part in ["visit: 5", "ScanFolders(2 folders)", "FullRescan"] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
    }

    /// Polls until the inbox holds a planned action or `limit` elapses.
    fn poll_planned(inbox: &WatchInbox, limit: Duration) -> Option<WatchAction> {
        let start = Instant::now();
        loop {
            if let Some(action) = planned(inbox) {
                return Some(action);
            }
            if start.elapsed() >= limit {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Accepts a real-watcher action: on Linux it must name folders; elsewhere a full rescan satisfies `wanted`.
    fn absorb_action(wanted: &mut BTreeSet<&Path>, action: WatchAction, linux: bool) -> bool {
        match action {
            WatchAction::ScanFolders(found) => {
                for folder in found {
                    wanted.remove(Path::new(folder.path()));
                }
                true
            }
            WatchAction::FullRescan => {
                wanted.clear();
                !linux
            }
        }
    }

    #[test]
    fn a_copy_a_rename_and_a_deletion_are_seen_in_real_folders() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["Copies", "Renames/Old", "Deletions"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        std::fs::write(dir.path().join("Deletions/old.mkv"), b"old").unwrap();
        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let _watcher = FolderWatcher::new(dir.path().to_path_buf(), &inbox).unwrap();
        assert_eq!(poll_planned(&inbox, Duration::from_millis(1)), None);
        assert!(!absorb_action(
            &mut BTreeSet::new(),
            WatchAction::FullRescan,
            true
        ));
        assert!(absorb_action(
            &mut BTreeSet::new(),
            WatchAction::FullRescan,
            false
        ));
        let mut direct = BTreeSet::from([Path::new("Copies")]);
        assert!(absorb_action(
            &mut direct,
            WatchAction::ScanFolders(vec![vpath("Copies")]),
            true
        ));
        assert!(direct.is_empty());

        std::fs::write(dir.path().join("Copies/new.mkv"), b"new").unwrap();
        std::fs::rename(
            dir.path().join("Renames/Old"),
            dir.path().join("Renames/New"),
        )
        .unwrap();
        std::fs::remove_file(dir.path().join("Deletions/old.mkv")).unwrap();

        let mut wanted: BTreeSet<&Path> = ["Copies", "Renames", "Deletions"].map(Path::new).into();
        while !wanted.is_empty() {
            let action = poll_planned(&inbox, LIMIT).unwrap();
            assert!(
                absorb_action(&mut wanted, action, cfg!(target_os = "linux")),
                "expected folder scan on linux"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn watcher_does_not_follow_symlinks_and_canonicalizes_root() {
        use std::os::unix::fs::symlink;

        let outer = tempfile::tempdir().unwrap();
        let root_parent = tempfile::tempdir().unwrap();
        let root = root_parent.path().join("media");
        let real_dir = root.join("Real");
        std::fs::create_dir_all(&real_dir).unwrap();
        symlink(outer.path(), root.join("Link")).unwrap();
        let link_root = root_parent.path().join("media-link");
        symlink(&root, &link_root).unwrap();

        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let _watcher = FolderWatcher::new(link_root, &inbox).unwrap();
        let expected_root = std::fs::canonicalize(&root).unwrap();
        assert_eq!(inbox.lock().plan.root(), expected_root.as_path());

        // Writing through a symlinked directory must not trigger an event for `Link`.
        std::fs::write(outer.path().join("x.mkv"), b"outside").unwrap();
        std::fs::write(real_dir.join("a.mkv"), b"inside").unwrap();

        let action = poll_planned(&inbox, LIMIT).unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(action, WatchAction::ScanFolders(vec![vpath("Real")]));
        #[cfg(not(target_os = "linux"))]
        assert!(
            action == WatchAction::ScanFolders(vec![vpath("Real")])
                || action == WatchAction::FullRescan,
            "unexpected action: {action:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn closing_a_file_opened_for_write_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("CloseOnly");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.mkv");
        std::fs::write(&file, b"initial").unwrap();

        let inbox = Arc::new(WatchInbox::new(SRC, Vec::new()));
        let _watcher = FolderWatcher::new(dir.path().to_path_buf(), &inbox).unwrap();

        // Opening for write and closing without writing emits IN_CLOSE_WRITE only.
        let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        drop(handle);

        let action = poll_planned(&inbox, LIMIT).unwrap();
        assert_eq!(action, WatchAction::ScanFolders(vec![vpath("CloseOnly")]));
    }

    #[test]
    fn custom_settle_wakes_wait_promptly() {
        let inbox = Arc::new(WatchInbox::with_settle(
            SRC,
            Vec::new(),
            Duration::from_millis(30),
        ));
        let number = inbox.attach(PathBuf::from("/media"));
        let start = Instant::now();
        inbox.deliver(number, created("/media/Films/a.mkv"), start);
        let work = wait_elsewhere(&inbox, start + LONG)
            .recv_timeout(LIMIT)
            .unwrap();
        assert_eq!(work.scan, folders(&["Films"]));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
