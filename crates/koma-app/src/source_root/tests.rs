use std::fs;
use std::path::Path;
use std::sync::Mutex;

use koma_core::fakes::MemorySource;
use koma_core::{EntryKind, FileStat, Interrupt, RandomAccess, SourceId};

use super::*;
use crate::workers::lock;

/// What a test does when a folder is listed, with the path of the folder, `None` for the root. It may block.
type Hook = Box<dyn FnMut(Option<&str>) + Send>;

/// A source in memory, for the tests of the worker threads.
#[derive(Default)]
pub(crate) struct FakeRoot {
    media: Mutex<MemorySource>,
    hook: Mutex<Option<Hook>>,
}

impl FakeRoot {
    /// What the source holds from now on.
    pub(crate) fn set(&self, media: MemorySource) {
        *lock(&self.media) = media;
    }

    pub(crate) fn on_listing(&self, hook: impl FnMut(Option<&str>) + Send + 'static) {
        *lock(&self.hook) = Some(Box::new(hook));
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
        Err(SourceError::NotFound)
    }

    fn list(&self, _folder: Option<&VPath>) -> Result<Vec<Entry>, SourceError> {
        Err(SourceError::NotFound)
    }

    fn watch(&self, _inbox: &Arc<WatchInbox>) -> Result<Box<dyn Send>, WatchError> {
        Err(WatchError::PathNotFound)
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
