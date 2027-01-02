//! What `koma-open` is asked to play, what it answers, and the sources of the film that is open.
#![forbid(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use koma_core::{
    Card, FileId, ItemId, ItemKey, MediaTime, Playable, Source, SourceError, SourceId, VPath,
};
use koma_player::Opener;

use crate::source_root::SourceRoot;
use crate::workers::lock;

/// What is to be played. It has no `Debug`, because it holds a path.
#[derive(Clone, PartialEq, Eq)]
pub enum PlayTarget {
    /// A video of the library: the item that is wished for and the file of its row.
    Video {
        /// The item of the row.
        item: ItemId,
        /// The file of the row.
        path: VPath,
    },
    /// A file that Koma was asked to open, by its path on this computer.
    File(PathBuf),
}

/// A film that is ready to be played. Its `Debug` shows the number of the wish only, no path, title or key (ADR-0028).
/// Two are equal when they answer the same wish.
pub struct OpenedFilm {
    /// Of the wish that this answers.
    pub number: u64,
    /// What the player plays.
    pub playable: Playable,
    /// The sources that the files of `playable` are read from.
    pub sources: Vec<(SourceId, Arc<dyn SourceRoot>)>,
    /// Of the item, when the library has one.
    pub card: Option<Card>,
    /// The name of the chosen file.
    pub file_name: String,
    /// The name of its source, empty for a file outside every source.
    pub source_name: String,
    /// The item that plays.
    pub item: Option<ItemId>,
    /// What the position is saved under. `None` when none is saved.
    pub key: Option<ItemKey>,
    /// The last file of what is played, for `finish`.
    pub last_file: Option<FileId>,
    /// Where playing goes on.
    pub position: MediaTime,
    /// `None` when a part does not say how long it is.
    pub length: Option<MediaTime>,
    /// The coded size of the first picture, zero without one.
    pub film_size: (u32, u32),
    /// The shape of one pixel, `(0, 1)` when the file does not say.
    pub sample_aspect: (u32, u32),
}

impl fmt::Debug for OpenedFilm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedFilm")
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

impl PartialEq for OpenedFilm {
    fn eq(&self, other: &Self) -> bool {
        self.number == other.number
    }
}

impl Eq for OpenedFilm {}

/// Why a film could not be prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError {
    /// The file, or its source, is not there.
    Missing,
    /// The file or the library could not be read.
    Unreadable,
    /// The file is no video that Koma can play.
    NotPlayable,
    /// The reading was stopped.
    Interrupted,
}

impl From<SourceError> for OpenError {
    fn from(error: SourceError) -> OpenError {
        match error {
            SourceError::NotFound => OpenError::Missing,
            SourceError::Interrupted => OpenError::Interrupted,
            _ => OpenError::Unreadable,
        }
    }
}

/// The sources of the film that is open, for the one opener that the player is given.
#[derive(Default)]
pub struct FilmSources(Mutex<Vec<(SourceId, Arc<dyn SourceRoot>)>>);

impl FilmSources {
    /// Puts the sources of the next film in the place of those before.
    pub fn set(&self, sources: Vec<(SourceId, Arc<dyn SourceRoot>)>) {
        *lock(&self.0) = sources;
    }

    /// Opens files of the sources that are set at that moment. It holds no lock while a source is read.
    #[must_use]
    pub fn opener(self: &Arc<Self>) -> Opener {
        let sources = Arc::clone(self);
        Arc::new(move |path, interrupt| {
            let root = lock(&sources.0)
                .iter()
                .find(|(id, _)| *id == path.source())
                .map(|(_, root)| Arc::clone(root));
            root.ok_or(SourceError::NotFound)?
                .media()
                .open(path, interrupt)
        })
    }
}

/// The path inside a source, for a canonical `file`. The source with the longest root wins.
#[must_use]
pub fn path_in_sources(file: &Path, sources: &[Source]) -> Option<VPath> {
    sources
        .iter()
        .filter_map(|source| Some((source, file.strip_prefix(&source.root).ok()?)))
        .max_by_key(|(source, _)| Path::new(&source.root).components().count())
        .and_then(|(source, below)| {
            let names: Option<Vec<&str>> = below
                .components()
                .map(|component| component.as_os_str().to_str())
                .collect();
            VPath::new(source.id, names?.join("/")).ok()
        })
}

#[cfg(test)]
mod tests;
