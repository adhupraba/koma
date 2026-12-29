//! One way from the worker threads to the interface (D11 of the plan of step 11, pull request 7).
//!
//! Each kind of view keeps only its latest snapshot, source states never go backward even after a newer snapshot has
//! already been taken, and the wake-up callback runs outside the lock at most once per [`Outbox::take`].
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use koma_core::{ItemId, SourceId, SourcesNow};
use koma_ui::data::{FilesData, FolderData, FolderListing, LibraryData, ScanSummary, SettingsData};

/// Most toast messages kept waiting for the interface.
pub const MAX_MESSAGES: usize = 8;

/// What becomes a toast. The interface makes the text.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// A scan that the user asked for ended.
    ScanDone(ScanSummary),
    /// A source was added, with its display name.
    SourceAdded(String),
    /// A source was removed, with its display name.
    SourceRemoved(String),
    /// Refreshing the metadata of this many titles started.
    Refreshing(u32),
    /// A change could not be saved.
    CannotSave,
    /// A database reported damage.
    Damaged,
    /// A source could not be watched completely and is scanned every hour.
    NotWatched(SourceId),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ScanDone(summary) => f.debug_tuple("ScanDone").field(summary).finish(),
            Self::SourceAdded(_) => f.debug_struct("SourceAdded").finish_non_exhaustive(),
            Self::SourceRemoved(_) => f.debug_struct("SourceRemoved").finish_non_exhaustive(),
            Self::Refreshing(count) => f.debug_tuple("Refreshing").field(count).finish(),
            Self::CannotSave => f.write_str("CannotSave"),
            Self::Damaged => f.write_str("Damaged"),
            Self::NotWatched(id) => f.debug_tuple("NotWatched").field(id).finish(),
        }
    }
}

impl Message {
    fn same_slot(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::ScanDone(a), Self::ScanDone(b)) => a.source == b.source,
            (Self::SourceAdded(a), Self::SourceAdded(b)) => a == b,
            (Self::SourceRemoved(a), Self::SourceRemoved(b)) => a == b,
            (Self::Refreshing(_), Self::Refreshing(_))
            | (Self::CannotSave, Self::CannotSave)
            | (Self::Damaged, Self::Damaged) => true,
            (Self::NotWatched(a), Self::NotWatched(b)) => a == b,
            _ => false,
        }
    }
}

/// Pending updates waiting for the interface thread.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Updates {
    /// Latest source states snapshot, when changed since the last snapshot sent.
    pub sources: Option<SourcesNow>,
    /// Latest Files page snapshot.
    pub files: Option<FilesData>,
    /// Latest library side of a Folder page snapshot.
    pub folder: Option<FolderData>,
    /// Latest disk listing side of a Folder page snapshot.
    pub listing: Option<FolderListing>,
    /// Latest Library page snapshot.
    pub library: Option<LibraryData>,
    /// Latest Settings and notice snapshot.
    pub settings: Option<SettingsData>,
    /// Whether the library contents changed since the last [`Outbox::take`].
    pub library_changed: bool,
    /// Items whose pictures should be retried by the artwork service.
    pub retry: BTreeSet<ItemId>,
    /// Toast messages, newest last, capped at [`MAX_MESSAGES`].
    pub messages: Vec<Message>,
}

impl Updates {
    /// Appends `message`, replacing an earlier message of the same kind for the same source and dropping the oldest if
    /// more than [`MAX_MESSAGES`] would wait.
    pub fn push_message(&mut self, message: Message) {
        self.messages.retain(|existing| !existing.same_slot(&message));
        self.messages.push(message);
        if self.messages.len() > MAX_MESSAGES {
            self.messages.remove(0);
        }
    }
}

struct OutboxState {
    updates: Updates,
    last_sources: Option<SourcesNow>,
    woken: bool,
}

/// Thread-safe slot carrying worker updates to the UI thread with coalesced wake-ups.
pub struct Outbox {
    state: Mutex<OutboxState>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Outbox {
    /// Creates an empty outbox that invokes `wake` whenever updates arrive while no wake-up is open.
    #[must_use]
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::new(OutboxState {
                updates: Updates::default(),
                last_sources: None,
                woken: false,
            }),
            wake: Box::new(wake),
        }
    }

    /// Applies `change` to the waiting [`Updates`], waking the interface if no wake-up is already open.
    ///
    /// Any duplicate messages added directly to `messages` are collapsed and capped at [`MAX_MESSAGES`].
    pub fn put(&self, change: impl FnOnce(&mut Updates)) {
        let should_wake = {
            let mut state = lock(&self.state);
            change(&mut state.updates);
            normalize_messages(&mut state.updates.messages);
            if state.woken {
                false
            } else {
                state.woken = true;
                true
            }
        };
        if should_wake {
            (self.wake)();
        }
    }

    /// The only way for the states of the sources. Drops a revision that is older than the last one, also when that was
    /// taken already, and wakes nobody when the states are equal.
    pub fn put_sources(&self, sources: SourcesNow) {
        let should_wake = {
            let mut state = lock(&self.state);
            if let Some(last) = &state.last_sources {
                if sources.revision < last.revision {
                    return;
                }
                if sources.sources == last.sources {
                    state.last_sources = Some(sources);
                    return;
                }
            }
            state.last_sources = Some(sources.clone());
            state.updates.sources = Some(sources);
            if state.woken {
                false
            } else {
                state.woken = true;
                true
            }
        };
        if should_wake {
            (self.wake)();
        }
    }

    /// Takes everything and closes the wake-up.
    #[must_use]
    pub fn take(&self) -> Updates {
        let mut state = lock(&self.state);
        state.woken = false;
        std::mem::take(&mut state.updates)
    }
}

fn normalize_messages(messages: &mut Vec<Message>) {
    let mut kept = Vec::with_capacity(messages.len().min(MAX_MESSAGES));
    for message in messages.drain(..) {
        kept.retain(|existing: &Message| !existing.same_slot(&message));
        kept.push(message);
        if kept.len() > MAX_MESSAGES {
            kept.remove(0);
        }
    }
    *messages = kept;
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
