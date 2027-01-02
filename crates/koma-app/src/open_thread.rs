//! The thread `koma-open`: it prepares one film at a time to be played. It reads the file, so it is the one that hangs
//! on a dead mount; the interface only leaves a wish in its inbox and takes the answer from the outbox.
#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::SystemTime;

use koma_core::{
    Card, FileId, Interrupt, ItemFile, ItemId, ItemKey, LibraryFile, MediaTime, Playable, Source,
    SourceError, SourceId, StoreError, TrackKind, VPath,
};
use koma_db::{Databases, DbError};
use koma_ffmpeg::{Demuxer, FfmpegError, MediaInfo, StreamKind};
use koma_library::jobs::fingerprint_now;
use koma_player::playable;

use crate::crash::catch_non_fatal;
use crate::film::{OpenError, OpenedFilm, PlayTarget, path_in_sources};
use crate::sidecars::discover;
use crate::source_root::{LocalRoot, SourceRoot};
use crate::store_thread::Change;
use crate::workers::{Workers, lock};

/// The source of a file that is opened on its own. No stored source has this id.
const LOOSE: SourceId = SourceId(-1);

/// A film that is asked for.
pub(crate) struct Wish {
    number: u64,
    target: PlayTarget,
    /// Triggered when the wish is no longer wanted.
    interrupt: Interrupt,
}

/// Where the interface leaves what `koma-open` has to do: the newest wish only. The lock is only held to put or take
/// it.
#[derive(Default)]
pub(crate) struct OpenInbox {
    state: Mutex<Wishes>,
    news: Condvar,
}

#[derive(Default)]
struct Wishes {
    wish: Option<Wish>,
    /// Of the last wish, also after it was taken.
    last: Interrupt,
    stopped: bool,
}

impl OpenInbox {
    /// Asks for a film. The wish before is over: its interrupt is triggered, also while it is being prepared.
    pub(crate) fn ask(&self, number: u64, target: PlayTarget) {
        let interrupt = Interrupt::new();
        let mut state = lock(&self.state);
        state.last.trigger();
        state.last = interrupt.clone();
        state.wish = Some(Wish {
            number,
            target,
            interrupt,
        });
        drop(state);
        self.news.notify_one();
    }

    /// No film is wanted any more.
    pub(crate) fn cancel(&self) {
        let mut state = lock(&self.state);
        state.last.trigger();
        state.wish = None;
    }

    /// Ends the thread.
    pub(crate) fn stop(&self) {
        self.cancel();
        lock(&self.state).stopped = true;
        self.news.notify_one();
    }

    /// The next wish, once there is one; `None` after [`OpenInbox::stop`].
    fn next(&self) -> Option<Wish> {
        let mut state = lock(&self.state);
        loop {
            if state.stopped {
                return None;
            }
            if let Some(wish) = state.wish.take() {
                return Some(wish);
            }
            state = self
                .news
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Prepares films until the inbox is stopped.
pub(crate) fn run(databases: Arc<Databases>, workers: Arc<Workers>) {
    // Its log callback notices a file with too many streams, and a second call does nothing. With an FFmpeg of another
    // version, which the packages rule out, the callback is missing and the rest goes on.
    koma_ffmpeg::init().ok();
    let opening = Opening { databases, workers };
    while let Some(wish) = opening.workers.opens.next() {
        opening.answer(&wish);
    }
}

/// Where a film was found.
struct Found {
    root: Arc<dyn SourceRoot>,
    /// The chosen file.
    path: VPath,
    source_name: String,
    item: Option<ItemId>,
    /// The parts that are played, in order.
    parts: Vec<VPath>,
    last_file: Option<FileId>,
    /// Of the item.
    card: Option<Card>,
}

/// What the preparing of a film needs.
struct Opening {
    databases: Arc<Databases>,
    workers: Arc<Workers>,
}

impl Opening {
    /// Prepares the film of `wish` and leaves it, or why there is none, in the outbox. A wish that is over gets no
    /// answer; one that slips through is told apart by its number.
    fn answer(&self, wish: &Wish) {
        let opened = catch_non_fatal(|| self.open(wish)).unwrap_or(Err(OpenError::Unreadable));
        if wish.interrupt.is_triggered() {
            // A film that was noted as playing does not play after all.
            if opened.is_ok() {
                let (answer, _) = mpsc::channel();
                self.workers
                    .store()
                    .change(Change::Play { item: None, answer });
            }
            return;
        }
        let number = wish.number;
        self.workers.outbox.put(|updates| {
            updates.opened = Some(opened.map(Box::new).map_err(|error| (number, error)));
        });
    }

    /// The film of `wish`, noted as playing.
    fn open(&self, wish: &Wish) -> Result<OpenedFilm, OpenError> {
        let mut film = self.prepare(wish)?;
        if wish.interrupt.is_triggered() {
            return Err(OpenError::Interrupted);
        }
        // Through `koma-store`, so that it comes after the end of the film before.
        let (answer, key) = mpsc::channel();
        self.workers.store().change(Change::Play {
            item: film.item,
            answer,
        });
        // No answer comes when the store has ended or could not read: then the film plays without a key.
        film.key = key.recv().ok().flatten();
        match self.position(film.key.as_ref()) {
            Ok(position) => film.position = position,
            // A save would write over what cannot be read.
            Err(_) => film.key = None,
        }
        Ok(film)
    }

    /// Everything of a film that does not depend on its being noted as playing.
    fn prepare(&self, wish: &Wish) -> Result<OpenedFilm, OpenError> {
        let found = match &wish.target {
            PlayTarget::Video { item, path } => {
                let root = self.workers.root(path.source()).ok_or(OpenError::Missing)?;
                let file = self
                    .read(self.databases.file_at(path))?
                    .ok_or(OpenError::Missing)?;
                self.in_library(root, &file, Some(*item), &wish.interrupt)?
            }
            PlayTarget::File(file) => self.launched(file, &wish.interrupt)?,
        };
        let parts = found
            .parts
            .iter()
            .map(|path| {
                probe(found.root.as_ref(), path, &wish.interrupt).map(|info| (path.clone(), info))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Subtitle files belong to a film of one file.
        let sidecars = match parts.as_slice() {
            [(path, _)] => discover(found.root.as_ref(), path, &wish.interrupt),
            _ => Vec::new(),
        };
        let playable = playable(&parts, &sidecars)
            .ok()
            .filter(|playable| {
                let tracks = playable.tracks();
                tracks.iter().any(|track| track.kind != TrackKind::Subtitle)
            })
            .ok_or(OpenError::NotPlayable)?;
        let (film_size, sample_aspect) = picture(parts.first().map(|(_, info)| info));
        Ok(OpenedFilm {
            number: wish.number,
            length: known_length(&parts, &playable),
            playable,
            sources: vec![(found.path.source(), found.root)],
            card: found.card,
            file_name: file_name(&found.path).to_owned(),
            source_name: found.source_name,
            item: found.item,
            key: None,
            last_file: found.last_file,
            position: MediaTime::ZERO,
            film_size,
            sample_aspect,
        })
    }

    /// A file that Koma was asked to open: the one of the library when a source holds it. When the databases cannot be
    /// read, it plays as one from outside the library, because playing matters more than the position (D6).
    fn launched(&self, file: &Path, interrupt: &Interrupt) -> Result<Found, OpenError> {
        let file =
            fs::canonicalize(file).map_err(|error| OpenError::from(SourceError::from(error)))?;
        if let Ok(Some(known)) = self.read(self.known(&file))
            && let Some(root) = self.workers.root(known.path.source())
            && let Ok(found) = self.in_library(root, &known, None, interrupt)
        {
            return Ok(found);
        }
        loose(&file)
    }

    /// The file of the library at the canonical path `file`, when a source holds it.
    fn known(&self, file: &Path) -> Result<Option<LibraryFile>, DbError> {
        self.databases.user().sources().and_then(|sources| {
            path_in_sources(file, &sources).map_or(Ok(None), |path| self.databases.file_at(&path))
        })
    }

    /// The film of a file of the library, which gets its fingerprint first if it has none.
    fn in_library(
        &self,
        root: Arc<dyn SourceRoot>,
        file: &LibraryFile,
        wished: Option<ItemId>,
        interrupt: &Interrupt,
    ) -> Result<Found, OpenError> {
        // Without one it plays all the same, and no position is saved.
        if let Err(error) = fingerprint_now(
            self.databases.as_ref(),
            root.media(),
            file,
            SystemTime::now(),
            interrupt,
        ) {
            tracing::warn!(%error, "no fingerprint before playing");
            if error == StoreError::Damaged {
                self.workers.damaged();
            }
        }
        // Read again: the fingerprint can move a copy to the items of the other one, and it gives a moved file its old
        // row.
        let again = self.databases.file_at(&file.path).and_then(|now| {
            // The row that was read before serves when a scan has dropped the file meanwhile.
            self.version_of(root, now.as_ref().unwrap_or(file), wished)
        });
        let mut found = self.read(again)?;
        // Cards answer for any id, so there is one for an item.
        let items: Vec<ItemId> = found.item.into_iter().collect();
        found.card = self.read(self.databases.cards(&items))?.pop();
        Ok(found)
    }

    /// The item of `file`, `wished` when it still holds it, and the parts of the version that holds it. A file that no
    /// item shows, as one in a folder that is left out, plays alone.
    fn version_of(
        &self,
        root: Arc<dyn SourceRoot>,
        file: &LibraryFile,
        wished: Option<ItemId>,
    ) -> Result<Found, DbError> {
        self.databases.items_of_file(file.id).and_then(|items| {
            let item = wished
                .filter(|wished| items.contains(wished))
                .or_else(|| items.first().copied());
            item.map_or_else(|| Ok(Vec::new()), |item| self.databases.item_files(item))
                .and_then(|files| {
                    let sources = self.databases.user().sources();
                    sources.map(|sources| found(root, file, item, files, sources))
                })
        })
    }

    /// What was read, or why not: every error of a read goes through here, and so does its damage. The error holds no
    /// path (ADR-0028).
    fn read<T>(&self, result: Result<T, DbError>) -> Result<T, OpenError> {
        result.map_err(|error| {
            tracing::warn!(%error, "the databases could not be used");
            if matches!(error, DbError::Damaged(_)) {
                self.workers.damaged();
            }
            OpenError::Unreadable
        })
    }

    /// Where playing goes on: the start without a key or without a saved position.
    fn position(&self, key: Option<&ItemKey>) -> Result<MediaTime, OpenError> {
        key.map_or(Ok(MediaTime::ZERO), |key| {
            let state = self.read(self.databases.user().item_state(key));
            state.map(|state| state.position)
        })
    }
}

/// The parts of the version of `item` that holds `file`, which is the whole film.
fn found(
    root: Arc<dyn SourceRoot>,
    file: &LibraryFile,
    item: Option<ItemId>,
    files: Vec<ItemFile>,
    sources: Vec<Source>,
) -> Found {
    let version = files
        .iter()
        .find(|one| one.id == file.id)
        .map(|one| one.version);
    let (mut ids, mut parts): (Vec<FileId>, Vec<VPath>) = files
        .into_iter()
        .filter(|one| Some(one.version) == version)
        .map(|one| (one.id, one.path))
        .unzip();
    let item = item.filter(|_| !parts.is_empty());
    if parts.is_empty() {
        ids.push(file.id);
        parts.push(file.path.clone());
    }
    let source = sources
        .into_iter()
        .find(|source| source.id == file.path.source());
    Found {
        root,
        path: file.path.clone(),
        source_name: source.map(|source| source.name).unwrap_or_default(),
        item,
        parts,
        last_file: ids.last().copied(),
        card: None,
    }
}

/// A file outside every source: its folder is its source, and nothing is saved for it.
fn loose(file: &Path) -> Result<Found, OpenError> {
    let named = file.file_name().and_then(OsStr::to_str);
    let named = named.and_then(|name| VPath::new(LOOSE, name).ok());
    let (Some(folder), Some(path)) = (file.parent(), named) else {
        return Err(OpenError::Unreadable);
    };
    Ok(Found {
        root: Arc::new(LocalRoot::at(folder)),
        parts: vec![path.clone()],
        path,
        source_name: String::new(),
        item: None,
        last_file: None,
        card: None,
    })
}

/// What the file at `path` says about itself.
fn probe(
    root: &dyn SourceRoot,
    path: &VPath,
    interrupt: &Interrupt,
) -> Result<MediaInfo, OpenError> {
    let stream = root.media().open(path, interrupt.clone())?;
    Demuxer::open(stream, interrupt.clone())
        .map(|demuxer| demuxer.info().clone())
        .map_err(|error| demux_error(&error))
}

fn demux_error(error: &FfmpegError) -> OpenError {
    match error {
        FfmpegError::Source(error) => OpenError::from(*error),
        FfmpegError::Interrupted => OpenError::Interrupted,
        _ => OpenError::NotPlayable,
    }
}

pub(crate) fn file_name(path: &VPath) -> &str {
    let path = path.path();
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// The coded size of the first picture of a film and the shape of its pixels. An attached picture is artwork.
fn picture(info: Option<&MediaInfo>) -> ((u32, u32), (u32, u32)) {
    info.into_iter()
        .flat_map(|info| &info.streams)
        .find_map(|stream| match &stream.kind {
            StreamKind::Video(video) if !stream.disposition.attached_pic => Some((
                (video.width.unwrap_or(0), video.height.unwrap_or(0)),
                video
                    .sample_aspect_ratio
                    .map_or((0, 1), |ratio| (ratio.num, ratio.den)),
            )),
            _ => None,
        })
        .unwrap_or(((0, 0), (0, 1)))
}

/// The length of the film, when every part says how long it is. Else `playable` claims a day for the part.
fn known_length(parts: &[(VPath, MediaInfo)], playable: &Playable) -> Option<MediaTime> {
    parts
        .iter()
        .all(|(_, info)| {
            info.duration.is_some() || info.streams.iter().any(|stream| stream.duration.is_some())
        })
        .then(|| playable.duration())
}

#[cfg(test)]
mod tests;
