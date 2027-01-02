//! What the worker threads do with the folder of one source: look at it, list it, watch it and scan it.
//!
//! A trait, so that the tests can put a folder in memory in its place, which can also hang.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use koma_core::{Entry, MediaSource, RootLook, Source, SourceError, VPath};
use koma_library::watch::{FolderWatcher, WatchError, WatchInbox};
use koma_sources::LocalSource;

/// What the worker threads do with the folder of one source. Each call can hang in a dead mount.
pub trait SourceRoot: Send + Sync {
    /// The folder as the scanner reads it.
    fn media(&self) -> &dyn MediaSource;

    /// Looks at the root: whether it can be listed, and whether it holds anything.
    ///
    /// # Errors
    /// When the root cannot be listed.
    fn look(&self) -> Result<RootLook, SourceError>;

    /// The entries of `folder`, of the root when it is `None`. Links are not followed.
    ///
    /// # Errors
    /// When the folder cannot be listed.
    fn list(&self, folder: Option<&VPath>) -> Result<Vec<Entry>, SourceError>;

    /// Watches the folder into `inbox`, for as long as what this gives is kept.
    ///
    /// # Errors
    /// When the folder cannot be watched.
    fn watch(&self, inbox: &Arc<WatchInbox>) -> Result<Box<dyn Send>, WatchError>;
}

/// Makes the root of a source. It must not touch the disk, because it is called where nothing may hang.
pub type SourceMaker = Box<dyn Fn(&Source) -> Arc<dyn SourceRoot> + Send + Sync>;

/// A folder of this computer, or of a share that the system has mounted.
pub struct LocalRoot {
    root: PathBuf,
    files: LocalSource,
}

/// The maker for folders of this computer. It is here because `window.rs` is not measured and so holds no closure of
/// its own.
#[must_use]
pub fn local_roots() -> SourceMaker {
    Box::new(|source| Arc::new(LocalRoot::at(Path::new(&source.root))))
}

impl LocalRoot {
    /// The root at `folder`. It does not touch the disk.
    #[must_use]
    pub fn at(folder: &Path) -> LocalRoot {
        LocalRoot {
            files: LocalSource::new(folder),
            root: folder.to_path_buf(),
        }
    }
}

impl SourceRoot for LocalRoot {
    fn media(&self) -> &dyn MediaSource {
        &self.files
    }

    fn look(&self) -> Result<RootLook, SourceError> {
        self.files.look_at_root()
    }

    fn list(&self, folder: Option<&VPath>) -> Result<Vec<Entry>, SourceError> {
        self.files.list(folder)
    }

    fn watch(&self, inbox: &Arc<WatchInbox>) -> Result<Box<dyn Send>, WatchError> {
        FolderWatcher::new(self.root.clone(), inbox)
            .map(|watcher| Box::new(watcher) as Box<dyn Send>)
    }
}

#[cfg(test)]
pub(crate) mod tests;
