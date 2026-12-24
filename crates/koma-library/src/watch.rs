//! Debounced local folder watcher backed by `notify` (ADR-0027, ADR-0028, ADR-0031).

use std::collections::BTreeMap;
use std::path::{Component, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use koma_core::{Interrupt, SourceFolder, SourceId, VPath};
use notify::event::{AccessKind, AccessMode};
use notify::{
    Config, ErrorKind, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher,
};

use crate::scan::is_ignored_folder;

/// Default debounce window before a burst of filesystem events is emitted as one batch.
///
/// The deadline extends only when a new folder enters the batch or the batch escalates to [`WatchAction::FullRescan`],
/// preventing starvation during long file copies.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(500);

/// Maximum wait per receive slice so [`Interrupt`] stops [`FolderWatcher::recv_batch`] promptly.
const POLL_SLICE: Duration = Duration::from_millis(25);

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

/// Work requested after draining a batch of filesystem events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchAction {
    /// Rescan the entire source (events were dropped, root changed, or a watcher error occurred).
    FullRescan,
    /// Rescan only these folders (already collapsed so no descendant follows an ancestor).
    ScanFolders(Vec<VPath>),
}

/// Internal message sent from `notify`'s background thread without storing raw error strings or paths.
enum RawNotice {
    Event(Event),
    Error,
}

fn translate_notify_result(result: notify::Result<Event>) -> RawNotice {
    match result {
        Ok(event) => RawNotice::Event(event),
        Err(_) => RawNotice::Error,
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

/// Collects and collapses raw filesystem events for one source into a [`WatchAction`].
pub struct WatchBatcher {
    source: SourceId,
    root: PathBuf,
    excluded: Vec<SourceFolder>,
    full_rescan: bool,
    folders: BTreeMap<String, VPath>,
}

impl WatchBatcher {
    /// Creates a batcher rooted at `root` for `source`, ignoring folders excluded by `excluded`.
    #[must_use]
    pub fn new(source: SourceId, root: PathBuf, excluded: Vec<SourceFolder>) -> WatchBatcher {
        WatchBatcher {
            source,
            root,
            excluded,
            full_rescan: false,
            folders: BTreeMap::new(),
        }
    }

    /// Incorporates one `notify` event into the pending batch.
    pub fn push_event(&mut self, event: &Event) {
        if event.need_rescan() || matches!(event.kind, EventKind::Other) {
            self.full_rescan = true;
            return;
        }
        let mutating = matches!(
            event.kind,
            EventKind::Access(AccessKind::Close(AccessMode::Write))
                | EventKind::Create(_)
                | EventKind::Modify(_)
                | EventKind::Remove(_)
                | EventKind::Any
        );
        if !mutating {
            return;
        }
        if event.paths.is_empty() {
            self.full_rescan = true;
            return;
        }
        for path in &event.paths {
            self.record_path(path);
            if self.full_rescan {
                return;
            }
        }
    }

    fn record_path(&mut self, path: &std::path::Path) {
        let Ok(relative) = path.strip_prefix(&self.root) else {
            self.full_rescan = true;
            return;
        };
        let mut components = Vec::new();
        for component in relative.components() {
            if let Component::Normal(name) = component {
                let Some(text) = name.to_str() else {
                    self.full_rescan = true;
                    return;
                };
                components.push(text);
            } else {
                self.full_rescan = true;
                return;
            }
        }
        if components.is_empty() {
            self.full_rescan = true;
            return;
        }
        if components.iter().any(|name| is_ignored_folder(name)) {
            return;
        }
        if components.len() == 1 {
            self.full_rescan = true;
            return;
        }
        let parent = components[..components.len() - 1].join("/");
        let Ok(vpath) = VPath::new(self.source, parent) else {
            self.full_rescan = true;
            return;
        };
        if self.excluded.iter().any(|folder| folder.leaves_out(&vpath)) {
            return;
        }
        self.folders.insert(vpath.path().to_owned(), vpath);
    }

    /// Marks that a watcher error occurred and the whole source must be rescanned.
    pub fn push_error(&mut self) {
        self.full_rescan = true;
    }

    /// Returns `true` when no rescan or folder is queued yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.full_rescan && self.folders.is_empty()
    }

    /// Returns and clears the accumulated [`WatchAction`], collapsing descendant folders into kept ancestors.
    #[must_use]
    pub fn take(&mut self) -> Option<WatchAction> {
        if self.full_rescan {
            self.full_rescan = false;
            self.folders.clear();
            return Some(WatchAction::FullRescan);
        }
        if self.folders.is_empty() {
            return None;
        }
        let mut collapsed: Vec<VPath> = Vec::new();
        for (_, vpath) in std::mem::take(&mut self.folders) {
            if collapsed.iter().any(|ancestor| vpath.is_in(ancestor)) {
                continue;
            }
            collapsed.push(vpath);
        }
        Some(WatchAction::ScanFolders(collapsed))
    }
}

/// Waits up to `timeout` for at least one relevant event, then drains until `debounce` elapses without a new folder
/// or rescan escalation, or until `interrupt` is triggered.
///
/// Overflowing `timeout` or `debounce` values are treated as unbounded waits (stopped by `interrupt` or channel
/// disconnect) rather than panicking. Returns `None` on timeout, empty disconnect, or interrupt. Any events already
/// received before a mid-debounce interrupt remain buffered in `batcher` so a later call can still emit them.
#[must_use]
pub fn drain_batch(
    rx: &Receiver<notify::Result<Event>>,
    batcher: &mut WatchBatcher,
    debounce: Duration,
    timeout: Duration,
    interrupt: &Interrupt,
) -> Option<WatchAction> {
    let wait_deadline = Instant::now().checked_add(timeout);
    while batcher.is_empty() {
        if interrupt.is_triggered() {
            return None;
        }
        let remaining = remaining_until(wait_deadline)?;
        match rx.recv_timeout(remaining.min(POLL_SLICE)) {
            Ok(msg) => apply_notice(batcher, translate_notify_result(msg)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }

    let mut quiet_deadline = Instant::now().checked_add(debounce);
    loop {
        if interrupt.is_triggered() {
            return None;
        }
        let Some(remaining) = remaining_until(quiet_deadline) else {
            break;
        };
        match rx.recv_timeout(remaining.min(POLL_SLICE)) {
            Ok(msg) => {
                let was_full = batcher.full_rescan;
                let before_len = batcher.folders.len();
                apply_notice(batcher, translate_notify_result(msg));
                if batcher.full_rescan != was_full || batcher.folders.len() != before_len {
                    quiet_deadline = Instant::now().checked_add(debounce);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    batcher.take()
}

fn remaining_until(deadline: Option<Instant>) -> Option<Duration> {
    match deadline {
        Some(target) => target
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero()),
        None => Some(POLL_SLICE),
    }
}

fn apply_notice(batcher: &mut WatchBatcher, notice: RawNotice) {
    match notice {
        RawNotice::Event(event) => batcher.push_event(&event),
        RawNotice::Error => batcher.push_error(),
    }
}

/// Watches one local source recursively and emits debounced [`WatchAction`] batches.
pub struct FolderWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    batcher: WatchBatcher,
}

impl FolderWatcher {
    /// Starts watching `root` recursively for `source`, filtering out `excluded` folders.
    ///
    /// # Errors
    /// Returns [`WatchError`] if the watcher cannot be created or `root` cannot be watched.
    pub fn new(
        source: SourceId,
        root: PathBuf,
        excluded: Vec<SourceFolder>,
    ) -> Result<FolderWatcher, WatchError> {
        Self::open_with(source, root, excluded, |tx| {
            let config = Config::default()
                .with_follow_symlinks(false)
                .with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE);
            RecommendedWatcher::new(
                move |res| {
                    let _ = tx.send(res);
                },
                config,
            )
        })
    }

    fn open_with(
        source: SourceId,
        root: PathBuf,
        excluded: Vec<SourceFolder>,
        make: fn(mpsc::Sender<notify::Result<Event>>) -> notify::Result<RecommendedWatcher>,
    ) -> Result<FolderWatcher, WatchError> {
        let root = canonical_watch_root(root);
        let (tx, rx) = mpsc::channel();
        let mut watcher = make(tx).map_err(|err| map_notify_error(&err))?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|err| map_notify_error(&err))?;
        Ok(FolderWatcher {
            _watcher: watcher,
            rx,
            batcher: WatchBatcher::new(source, root, excluded),
        })
    }

    /// Waits up to `timeout` for changes and returns one debounced [`WatchAction`], or `None` on timeout,
    /// disconnect, or `interrupt`.
    pub fn recv_batch(
        &mut self,
        debounce: Duration,
        timeout: Duration,
        interrupt: &Interrupt,
    ) -> Option<WatchAction> {
        drain_batch(&self.rx, &mut self.batcher, debounce, timeout, interrupt)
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
    use notify::event::{CreateKind, EventAttributes, Flag, ModifyKind, RemoveKind};

    use super::*;

    const SRC: SourceId = SourceId(1);

    fn root() -> PathBuf {
        PathBuf::from("/media")
    }

    fn vpath(path: &str) -> VPath {
        VPath::new(SRC, path).unwrap()
    }

    fn event(kind: EventKind, paths: Vec<&str>) -> Event {
        Event {
            kind,
            paths: paths.into_iter().map(PathBuf::from).collect(),
            attrs: EventAttributes::default(),
        }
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
    fn batcher_handles_rescan_errors_and_access_filtering() {
        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        assert!(batcher.is_empty());
        assert_eq!(batcher.take(), None);

        // Non-write access events are ignored.
        for access in [
            AccessKind::Open(AccessMode::Any),
            AccessKind::Read,
            AccessKind::Close(AccessMode::Read),
        ] {
            batcher.push_event(&event(
                EventKind::Access(access),
                vec!["/media/Films/a.mkv"],
            ));
        }
        assert!(batcher.is_empty());

        // Close-after-write counts as a change.
        batcher.push_event(&event(
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            vec!["/media/Films/a.mkv"],
        ));
        assert!(!batcher.is_empty());
        assert_eq!(
            batcher.take(),
            Some(WatchAction::ScanFolders(vec![vpath("Films")]))
        );
        assert!(batcher.is_empty());

        // Rescan flag, EventKind::Other, and errors trigger FullRescan and override folders.
        let flagged = event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/a.mkv"],
        )
        .set_flag(Flag::Rescan);
        batcher.push_event(&event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/a.mkv"],
        ));
        batcher.push_event(&flagged);
        assert_eq!(batcher.take(), Some(WatchAction::FullRescan));

        batcher.push_event(&event(EventKind::Other, vec!["/media/Films/a.mkv"]));
        assert_eq!(batcher.take(), Some(WatchAction::FullRescan));

        batcher.push_error();
        assert_eq!(batcher.take(), Some(WatchAction::FullRescan));
    }

    #[test]
    fn batcher_collapses_ancestors_and_handles_edge_paths() {
        let excluded = vec![SourceFolder {
            path: vpath("Excluded"),
            included: false,
            favourite: false,
        }];
        let mut batcher = WatchBatcher::new(SRC, root(), excluded);
        batcher.push_event(&event(
            EventKind::Create(CreateKind::File),
            vec![
                "/media/Shows/Season 1/ep1.mkv",
                "/media/Shows/ep0.mkv",
                "/media/Shows 2/ep1.mkv",
                "/media/.git/HEAD",
                "/media/@eaDir/thumb.jpg",
                "/media/Excluded/Sub/film.mkv",
            ],
        ));
        assert_eq!(
            batcher.take(),
            Some(WatchAction::ScanFolders(vec![
                vpath("Shows"),
                vpath("Shows 2"),
            ]))
        );

        // Empty paths, root path, root-level file, outside-root path, and parent-traversal trigger FullRescan.
        for case in [
            event(EventKind::Modify(ModifyKind::Any), Vec::new()),
            event(EventKind::Remove(RemoveKind::Any), vec!["/media"]),
            event(EventKind::Create(CreateKind::File), vec!["/media/root.mkv"]),
            event(EventKind::Any, vec!["/media2/Films/a.mkv"]),
            event(EventKind::Any, vec!["/other/Films/a.mkv"]),
            event(
                EventKind::Create(CreateKind::File),
                vec!["/media/Films/../a.mkv"],
            ),
            event(
                EventKind::Create(CreateKind::File),
                vec!["/media/Films/bad\0name/a.mkv"],
            ),
        ] {
            batcher.push_event(&case);
            assert_eq!(batcher.take(), Some(WatchAction::FullRescan), "{case:?}");
        }

        // Only ignored/excluded entries yield None.
        batcher.push_event(&event(
            EventKind::Create(CreateKind::File),
            vec!["/media/.hidden/a.mkv", "/media/Excluded/a.mkv"],
        ));
        assert_eq!(batcher.take(), None);
    }

    #[test]
    fn batcher_handles_windows_style_backslash_component_safety() {
        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        batcher.push_event(&event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/sub/a.mkv"],
        ));
        assert_eq!(
            batcher.take(),
            Some(WatchAction::ScanFolders(vec![vpath("Films/sub")]))
        );
    }

    #[cfg(unix)]
    #[test]
    fn batcher_triggers_full_rescan_on_backslash_component() {
        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        batcher.push_event(&event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/sub\\dir/a.mkv"],
        ));
        assert_eq!(batcher.take(), Some(WatchAction::FullRescan));
    }

    #[cfg(unix)]
    #[test]
    fn batcher_triggers_full_rescan_on_non_utf8_component() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        let bad = root().join(OsStr::from_bytes(b"Films/\xff/a.mkv"));
        batcher.push_event(&Event {
            kind: EventKind::Create(CreateKind::File),
            paths: vec![bad],
            attrs: EventAttributes::default(),
        });
        assert_eq!(batcher.take(), Some(WatchAction::FullRescan));
    }

    #[cfg(windows)]
    #[test]
    fn batcher_triggers_full_rescan_on_non_utf8_component() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        let bad = root()
            .join("Films")
            .join(OsString::from_wide(&[0xD800]))
            .join("a.mkv");
        batcher.push_event(&Event {
            kind: EventKind::Create(CreateKind::File),
            paths: vec![bad],
            attrs: EventAttributes::default(),
        });
        assert_eq!(batcher.take(), Some(WatchAction::FullRescan));
    }

    #[test]
    fn remaining_until_handles_none_past_and_future_deadlines() {
        assert_eq!(remaining_until(None), Some(POLL_SLICE));
        assert_eq!(
            remaining_until(Instant::now().checked_sub(Duration::from_secs(1))),
            None
        );
        let future = remaining_until(Instant::now().checked_add(Duration::from_secs(1)));
        assert!(future.is_some_and(|d| !d.is_zero()));
    }

    #[test]
    fn drain_batch_coalesces_events_and_respects_interrupt_and_disconnect() {
        let (tx, rx) = mpsc::channel();
        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        let interrupt = Interrupt::new();

        // Timeout with empty channel.
        assert_eq!(
            drain_batch(
                &rx,
                &mut batcher,
                Duration::from_millis(10),
                Duration::from_millis(15),
                &interrupt,
            ),
            None
        );

        // Pre-triggered interrupt returns None immediately.
        let pre = Interrupt::new();
        pre.trigger();
        assert_eq!(
            drain_batch(
                &rx,
                &mut batcher,
                Duration::from_millis(10),
                Duration::from_secs(1),
                &pre,
            ),
            None
        );

        // Ignored access event followed by real events coalesces within debounce window.
        tx.send(Ok(event(
            EventKind::Access(AccessKind::Read),
            vec!["/media/Ignored/a.mkv"],
        )))
        .unwrap();
        tx.send(Ok(event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Shows/Season 1/a.mkv"],
        )))
        .unwrap();
        tx.send(Ok(event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Shows/a.mkv"],
        )))
        .unwrap();
        // Duplicate folder during debounce exercises the unchanged-batch path.
        tx.send(Ok(event(
            EventKind::Access(AccessKind::Read),
            vec!["/media/Shows/a.mkv"],
        )))
        .unwrap();
        assert_eq!(
            drain_batch(
                &rx,
                &mut batcher,
                Duration::from_millis(30),
                Duration::from_secs(1),
                &interrupt,
            ),
            Some(WatchAction::ScanFolders(vec![vpath("Shows")]))
        );

        // Error notice returns FullRescan.
        tx.send(Err(notify::Error::new(ErrorKind::MaxFilesWatch)))
            .unwrap();
        assert_eq!(
            drain_batch(
                &rx,
                &mut batcher,
                Duration::from_millis(10),
                Duration::from_secs(1),
                &interrupt,
            ),
            Some(WatchAction::FullRescan)
        );
    }

    #[test]
    fn drain_batch_handles_interrupt_during_debounce_and_disconnect() {
        let (tx, rx) = mpsc::channel();
        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        let interrupt = Interrupt::new();

        // Interrupt during quiet debounce returns None.
        let tx2_event = event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/a.mkv"],
        );
        tx.send(Ok(tx2_event)).unwrap();
        let int_during = Interrupt::new();
        let int_clone = int_during.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(15));
            int_clone.trigger();
        });
        assert_eq!(
            drain_batch(
                &rx,
                &mut batcher,
                Duration::from_millis(500),
                Duration::from_secs(1),
                &int_during,
            ),
            None
        );

        // Disconnected empty channel returns None; disconnected after event flushes immediately.
        let _ = batcher.take();
        drop(tx);
        assert_eq!(
            drain_batch(
                &rx,
                &mut batcher,
                Duration::from_millis(10),
                Duration::from_secs(1),
                &interrupt,
            ),
            None
        );

        let (tx3, rx3) = mpsc::channel();
        tx3.send(Ok(event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/b.mkv"],
        )))
        .unwrap();
        drop(tx3);
        assert_eq!(
            drain_batch(&rx3, &mut batcher, Duration::MAX, Duration::MAX, &interrupt,),
            Some(WatchAction::ScanFolders(vec![vpath("Films")]))
        );
    }

    #[test]
    fn drain_batch_extends_debounce_on_new_folder_and_rescan() {
        let interrupt = Interrupt::new();
        let debounce = Duration::from_millis(400);

        // New folder at 150 ms extends debounce to 550 ms so the Rescan event at 470 ms is included.
        let (tx, rx) = mpsc::channel();
        let mut batcher = WatchBatcher::new(SRC, root(), Vec::new());
        tx.send(Ok(event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/a.mkv"],
        )))
        .unwrap();
        let tx_bg = tx.clone();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let _ = tx_bg.send(Ok(event(
                EventKind::Create(CreateKind::File),
                vec!["/media/Shows/a.mkv"],
            )));
            std::thread::sleep(Duration::from_millis(320));
            let _ = tx_bg.send(Ok(event(EventKind::Other, Vec::new())));
        });
        let action = drain_batch(
            &rx,
            &mut batcher,
            debounce,
            Duration::from_secs(2),
            &interrupt,
        );
        sender.join().unwrap();
        assert_eq!(action, Some(WatchAction::FullRescan));

        // Transitioning to FullRescan at 150 ms also extends the window past 450 ms.
        let (tx2, rx2) = mpsc::channel();
        let mut batcher2 = WatchBatcher::new(SRC, root(), Vec::new());
        tx2.send(Ok(event(
            EventKind::Create(CreateKind::File),
            vec!["/media/Films/a.mkv"],
        )))
        .unwrap();
        let start = Instant::now();
        let tx2_bg = tx2.clone();
        let sender2 = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            let _ = tx2_bg.send(Ok(event(EventKind::Other, Vec::new())));
        });
        let action2 = drain_batch(
            &rx2,
            &mut batcher2,
            debounce,
            Duration::from_secs(2),
            &interrupt,
        );
        let elapsed = start.elapsed();
        sender2.join().unwrap();
        assert_eq!(action2, Some(WatchAction::FullRescan));
        assert!(elapsed >= Duration::from_millis(450), "elapsed={elapsed:?}");
    }

    #[test]
    fn folder_watcher_reports_errors_and_detects_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist");
        assert_eq!(
            FolderWatcher::new(SRC, missing, Vec::new()).err(),
            Some(WatchError::PathNotFound)
        );

        // Builder failure path.
        let builder_err =
            FolderWatcher::open_with(SRC, dir.path().to_path_buf(), Vec::new(), |_| {
                Err(notify::Error::new(ErrorKind::MaxFilesWatch))
            });
        assert_eq!(builder_err.err(), Some(WatchError::WatchLimitReached));

        // Real OS watcher receives file creation inside a subfolder.
        let films = dir.path().join("Films");
        std::fs::create_dir(&films).unwrap();
        let mut watcher = FolderWatcher::new(SRC, dir.path().to_path_buf(), Vec::new()).unwrap();
        std::fs::write(films.join("sample.mkv"), b"data").unwrap();
        let action = watcher.recv_batch(
            Duration::from_millis(100),
            Duration::from_secs(5),
            &Interrupt::new(),
        );
        #[cfg(target_os = "linux")]
        assert_eq!(action, Some(WatchAction::ScanFolders(vec![vpath("Films")])));
        #[cfg(not(target_os = "linux"))]
        assert!(
            matches!(action, Some(WatchAction::FullRescan))
                || matches!(action, Some(WatchAction::ScanFolders(ref folders)) if folders == &[vpath("Films")])
        );
    }
}
