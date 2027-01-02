//! One way from the worker threads to the interface (D11 of the plan of step 11, pull request 7).
//!
//! The threads put what is new into one [`Updates`] and the interface takes all of it at once. Only the latest of each
//! kind waits, so a slow interface has no queue to work off, and it is woken once until it takes.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use koma_core::{ItemId, SourceId, SourcesNow};
use koma_ui::data::{
    FilesData, FolderData, FolderListing, LibraryData, ScanSummary, SettingsData, TitlesCardsData,
    TitlesGenresData, TitlesListData,
};

use crate::film::{OpenError, OpenedFilm};

/// Most toasts that wait for the interface.
const MAX_MESSAGES: usize = 8;

/// What becomes a toast. The interface makes the text.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// A scan that the user asked for ended.
    ScanDone(ScanSummary),
    /// A source was added, with its name.
    SourceAdded(String),
    /// A source was removed, with its name.
    SourceRemoved(String),
    /// The details of this many titles are being fetched again.
    Refreshing(u32),
    /// A refresh was asked for while Koma cannot reach the provider.
    CannotRefresh,
    /// The library itself could not be written for several steps in a row.
    LibraryNotSaved,
    /// A change could not be saved.
    CannotSave,
    /// A database is damaged.
    Damaged,
    /// A source cannot be watched completely and is scanned every hour.
    NotWatched(SourceId),
    /// The system folder dialog could not be opened or returned an unusable answer.
    CannotPickFolder,
    /// The chosen folder cannot be added as a source.
    FolderRefused(crate::new_source::Refused),
}

impl Message {
    /// Whether this one takes the place of `older`: it is of the same kind and for the same source.
    fn replaces(&self, older: &Self) -> bool {
        match (self, older) {
            (Self::ScanDone(new), Self::ScanDone(old)) => new.source == old.source,
            (Self::Refreshing(_), Self::Refreshing(_)) => true,
            _ => self == older,
        }
    }
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The names of sources stay out (ADR-0028).
        match self {
            Self::ScanDone(summary) => f.debug_tuple("ScanDone").field(summary).finish(),
            Self::SourceAdded(_) => f.write_str("SourceAdded(..)"),
            Self::SourceRemoved(_) => f.write_str("SourceRemoved(..)"),
            Self::Refreshing(count) => f.debug_tuple("Refreshing").field(count).finish(),
            Self::CannotRefresh => f.write_str("CannotRefresh"),
            Self::LibraryNotSaved => f.write_str("LibraryNotSaved"),
            Self::CannotSave => f.write_str("CannotSave"),
            Self::Damaged => f.write_str("Damaged"),
            Self::NotWatched(id) => f.debug_tuple("NotWatched").field(id).finish(),
            Self::CannotPickFolder => f.write_str("CannotPickFolder"),
            Self::FolderRefused(reason) => f.debug_tuple("FolderRefused").field(reason).finish(),
        }
    }
}

/// Outcome of the detached system folder picker thread. `Debug` omits the path and name (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub enum PickedFolder {
    /// The user chose a readable, non-overlapping folder.
    Chosen {
        /// Canonical stored root path.
        path: String,
        /// Default display name derived from the folder name.
        default_name: String,
    },
    /// The dialog was cancelled, failed, or the chosen folder was refused.
    Cancelled,
}

impl fmt::Debug for PickedFolder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chosen { .. } => f.write_str("Chosen(..)"),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// What waits for the interface. Nothing in it grows without a limit, however long the interface does not take.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Updates {
    /// The states of the sources: one snapshot with one entry for each source. Put it with [`Outbox::put_sources`]
    /// only, which keeps the snapshots in their order.
    pub sources: Option<SourcesNow>,
    /// The Files page: one snapshot, which a newer one replaces.
    pub files: Option<FilesData>,
    /// What the library knows of the folder of a Folder page: one snapshot, which a newer one replaces.
    pub folder: Option<FolderData>,
    /// What is on the disk in the folder of a Folder page: one snapshot. Put it with [`Outbox::put_listing`] only, which
    /// keeps the one of the later visit.
    pub listing: Option<FolderListing>,
    /// The Library page: one snapshot, which a newer one replaces.
    pub library: Option<LibraryData>,
    /// The Settings page and the first start notice: one snapshot, which a newer one replaces.
    pub settings: Option<SettingsData>,
    /// The list of the Films or the Shows page: one snapshot, which a newer one replaces.
    pub titles_list: Option<TitlesListData>,
    /// The genres of the Films or the Shows page: one snapshot, which a newer one replaces.
    pub titles_genres: Option<TitlesGenresData>,
    /// Cards of the Films or the Shows page: one snapshot, which a newer one replaces.
    pub titles_cards: Option<TitlesCardsData>,
    /// Whether the library changed: one flag, however often it did.
    pub library_changed: bool,
    /// Result of the folder picker dialog.
    pub picked: Option<PickedFolder>,
    /// The film that was asked for, or why there is none, with the number of the wish: one answer, which a newer one
    /// replaces.
    pub opened: Option<Result<Box<OpenedFilm>, (u64, OpenError)>>,
    /// Titles whose pictures can be tried again: a set, so at most one entry for each title of the library.
    pub retry: BTreeSet<ItemId>,
    /// Toasts, the newest last. After each [`Outbox::put`] at most one of each kind for each source waits, and at most
    /// eight in all: a new one replaces the older one of its kind and source, then the oldest goes.
    pub messages: Vec<Message>,
}

#[derive(Default)]
struct State {
    updates: Updates,
    /// The newest states of the sources that were put, also after they were taken.
    last_sources: Option<SourcesNow>,
    /// A wake-up is open: `wake` was called and `take` not yet.
    woken: bool,
}

/// Carries what the worker threads found to the thread of the interface.
pub struct Outbox {
    state: Mutex<State>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Outbox {
    /// An empty outbox. `wake` tells the interface to call [`Outbox::take`]. It is called on the thread that puts
    /// something, without the lock, and only when no wake-up is open. It must not panic: the wake-up would stay open
    /// until a page opens.
    #[must_use]
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::default(),
            wake: Box::new(wake),
        }
    }

    /// Lets `change` add to what waits, and wakes the interface if no wake-up is open. `change` runs under the lock, so
    /// it only stores what it already has.
    pub fn put(&self, change: impl FnOnce(&mut Updates)) {
        self.update(|state| {
            change(&mut state.updates);
            trim(&mut state.updates.messages);
            true
        });
    }

    /// The only way for the states of the sources. Drops a revision that is older than the last one, also when that was
    /// taken already, and wakes nobody when the states are equal.
    pub fn put_sources(&self, sources: SourcesNow) {
        self.update(|state| {
            let last = state.last_sources.as_ref();
            if last.is_some_and(|last| sources.revision < last.revision) {
                return false;
            }
            let news = last.is_none_or(|last| sources.sources != last.sources);
            if news {
                state.updates.sources = Some(sources.clone());
            }
            // Also equal states count: a snapshot made before them is too old.
            state.last_sources = Some(sources);
            news
        });
    }

    /// The only way for a listing. Each source has its own thread, so one of an older visit can come late: it is dropped
    /// while one of a later visit waits. After that one was taken, the interface drops the late one itself.
    pub fn put_listing(&self, listing: FolderListing) {
        self.put(|updates| {
            let waiting = &mut updates.listing;
            if waiting
                .as_ref()
                .is_none_or(|old| old.visit <= listing.visit)
            {
                *waiting = Some(listing);
            }
        });
    }

    /// Takes everything and closes the wake-up, so that the next change wakes again. The interface also calls it when a
    /// page opens, which makes up for a wake-up that got lost.
    #[must_use]
    pub fn take(&self) -> Updates {
        let mut state = self.lock();
        state.woken = false;
        std::mem::take(&mut state.updates)
    }

    /// Runs `change` under the lock and then, if it says that there is something new, wakes the interface.
    fn update(&self, change: impl FnOnce(&mut State) -> bool) {
        let wake = {
            let mut state = self.lock();
            change(&mut state) && !std::mem::replace(&mut state.woken, true)
        };
        // Without the lock: `wake` may call back.
        if wake {
            (self.wake)();
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Keeps of `messages`, which are oldest first, what [`Updates::messages`] says.
fn trim(messages: &mut Vec<Message>) {
    let mut kept: Vec<Message> = Vec::new();
    for message in messages.drain(..) {
        kept.retain(|older| !message.replaces(older));
        kept.push(message);
    }
    kept.drain(..kept.len().saturating_sub(MAX_MESSAGES));
    *messages = kept;
}

#[cfg(test)]
mod tests;
