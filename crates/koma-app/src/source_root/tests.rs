use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use koma_core::fakes::MemorySource;
use koma_core::{EntryKind, FileStat, Interrupt, RandomAccess, SourceId};

use super::*;
use crate::workers::lock;

/// A name that is not Unicode: a lone byte on Unix, half a surrogate pair on Windows.
pub(crate) fn not_unicode_name() -> OsString {
    #[cfg(unix)]
    let name = std::os::unix::ffi::OsStringExt::from_vec(b"a\xff.mp4".to_vec());
    #[cfg(windows)]
    let name = std::os::windows::ffi::OsStringExt::from_wide(&[0x61, 0xD800]);
    name
}

/// What a test does when a folder is listed, with the path of the folder, `None` for the root. It may block.
type Hook = Box<dyn FnMut(Option<&str>) + Send>;

/// What a test does in a look or when the folder is watched. It may block.
type Call = Box<dyn FnMut() + Send>;

/// A source in memory, for the tests of the worker threads.
#[derive(Default)]
pub(crate) struct FakeRoot {
    media: Mutex<MemorySource>,
    hook: Mutex<Option<Hook>>,
    on_look: Mutex<Option<Call>>,
    on_watch: Mutex<Option<Call>>,
    /// What each look gives in turn; the last one stays. None at all: the folder is not there.
    looks: Mutex<VecDeque<Result<RootLook, SourceError>>>,
    /// The same for watching. None at all: it is watched.
    watches: Mutex<VecDeque<Result<(), WatchError>>>,
    /// What was done, in order: "look", "watch", "dropped" for a watcher, "list".
    log: Arc<Mutex<Vec<&'static str>>>,
    /// The watchers that are made from now on panic when they are dropped.
    drop_panics: AtomicBool,
    dropped: Mutex<Option<Sender<()>>>,
}

impl FakeRoot {
    /// What the source holds from now on.
    pub(crate) fn set(&self, media: MemorySource) {
        *lock(&self.media) = media;
    }

    pub(crate) fn on_listing(&self, hook: impl FnMut(Option<&str>) + Send + 'static) {
        *lock(&self.hook) = Some(Box::new(hook));
    }

    pub(crate) fn on_look(&self, call: impl FnMut() + Send + 'static) {
        *lock(&self.on_look) = Some(Box::new(call));
    }

    pub(crate) fn on_watch(&self, call: impl FnMut() + Send + 'static) {
        *lock(&self.on_watch) = Some(Box::new(call));
    }

    pub(crate) fn looks(&self, looks: impl IntoIterator<Item = Result<RootLook, SourceError>>) {
        *lock(&self.looks) = looks.into_iter().collect();
    }

    pub(crate) fn watches(&self, watches: impl IntoIterator<Item = Result<(), WatchError>>) {
        *lock(&self.watches) = watches.into_iter().collect();
    }

    pub(crate) fn panic_on_drop(&self, panics: bool) {
        self.drop_panics.store(panics, Ordering::Relaxed);
    }

    /// Tells `dropped` when nobody holds this root any more.
    pub(crate) fn tell_when_dropped(&self, dropped: Sender<()>) {
        *lock(&self.dropped) = Some(dropped);
    }

    /// What was done since the last call.
    pub(crate) fn took(&self) -> Vec<&'static str> {
        std::mem::take(&mut lock(&self.log))
    }

    fn note(&self, what: &'static str) {
        lock(&self.log).push(what);
    }
}

impl Drop for FakeRoot {
    fn drop(&mut self) {
        if let Some(dropped) = lock(&self.dropped).take() {
            dropped.send(()).ok();
        }
    }
}

/// Runs what a test put there. Taken out, so that it runs under no lock of the root. One that panics is gone.
fn run(call: &Mutex<Option<Call>>) {
    let taken = lock(call).take();
    if let Some(mut taken) = taken {
        taken();
        lock(call).get_or_insert(taken);
    }
}

/// The next of the answers; the last one is given again and again.
fn next<T: Clone>(answers: &Mutex<VecDeque<T>>) -> Option<T> {
    let mut answers = lock(answers);
    if answers.len() > 1 {
        answers.pop_front()
    } else {
        answers.front().cloned()
    }
}

struct FakeWatcher {
    log: Arc<Mutex<Vec<&'static str>>>,
    panics: bool,
}

impl Drop for FakeWatcher {
    fn drop(&mut self) {
        lock(&self.log).push("dropped");
        assert!(!self.panics, "a watcher that panics when it is dropped");
    }
}

impl MediaSource for FakeRoot {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        // Taken out, so that the hook runs under no lock of this root. One that panics is gone.
        let hook = lock(&self.hook).take();
        if let Some(mut hook) = hook {
            hook(dir.map(VPath::path));
            lock(&self.hook).get_or_insert(hook);
        }
        lock(&self.media).list_with_stat(dir)
    }

    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        lock(&self.media).open(path, interrupt)
    }
}

impl SourceRoot for FakeRoot {
    fn media(&self) -> &dyn MediaSource {
        self
    }

    fn look(&self) -> Result<RootLook, SourceError> {
        self.note("look");
        run(&self.on_look);
        next(&self.looks).unwrap_or(Err(SourceError::NotFound))
    }

    fn list(&self, folder: Option<&VPath>) -> Result<Vec<Entry>, SourceError> {
        self.note("list");
        let listed = self.list_with_stat(folder);
        listed.map(|entries| entries.into_iter().map(|(entry, _)| entry).collect())
    }

    fn watch(&self, _inbox: &Arc<WatchInbox>) -> Result<Box<dyn Send>, WatchError> {
        self.note("watch");
        run(&self.on_watch);
        next(&self.watches).unwrap_or(Ok(())).map(|()| {
            Box::new(FakeWatcher {
                log: Arc::clone(&self.log),
                panics: self.drop_panics.load(Ordering::Relaxed),
            }) as Box<dyn Send>
        })
    }
}

/// A new, empty root for each source.
pub(crate) fn fake_roots() -> SourceMaker {
    Box::new(|_| Arc::new(FakeRoot::default()))
}

fn local(root: &Path) -> Arc<dyn SourceRoot> {
    let source = Source {
        id: SourceId(7),
        name: "Films".to_owned(),
        root: root.to_str().unwrap().to_owned(),
    };
    local_roots()(&source)
}

#[test]
fn a_local_root_reads_its_folder() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("Film (2001).mkv"), b"12345").unwrap();
    fs::create_dir(folder.path().join("Shows")).unwrap();
    let root = local(folder.path());

    assert!(!root.look().unwrap().empty);
    let listed: Vec<(String, EntryKind)> = root
        .list(None)
        .unwrap()
        .into_iter()
        .map(|entry| (entry.name, entry.kind))
        .collect();
    assert_eq!(
        listed,
        [
            ("Film (2001).mkv".to_owned(), EntryKind::File),
            ("Shows".to_owned(), EntryKind::Folder),
        ]
    );
    let shows = VPath::new(SourceId(7), "Shows").unwrap();
    assert_eq!(root.list(Some(&shows)).unwrap(), []);
    assert!(root.look().is_ok());
    let sizes: Vec<Option<u64>> = root
        .media()
        .list_with_stat(None)
        .unwrap()
        .into_iter()
        .map(|(_, stat)| stat.map(|stat| stat.size))
        .collect();
    assert_eq!(sizes, [Some(5), None]);
    let inbox = Arc::new(WatchInbox::new(SourceId(7), Vec::new()));
    assert!(root.watch(&inbox).is_ok());
}

#[test]
fn a_local_root_that_is_not_there_gives_errors() {
    let folder = tempfile::tempdir().unwrap();
    let root = local(&folder.path().join("gone"));
    assert_eq!(root.look(), Err(SourceError::NotFound));
    assert_eq!(root.list(None), Err(SourceError::NotFound));
    let inbox = Arc::new(WatchInbox::new(SourceId(7), Vec::new()));
    assert!(root.watch(&inbox).is_err());
}
