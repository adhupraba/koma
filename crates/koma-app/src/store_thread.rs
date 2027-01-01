//! The thread `koma-store`: it does what the user changed and reads what the pages show (D12 of the plan of step 11,
//! pull request 7). It never touches a folder of a source, because that can hang.
#![forbid(unsafe_code)]

use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::mem;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use koma_core::{Card, CardKind, FileId, ItemId, ItemKey, MediaTime, Source, SourceId, VPath};
use koma_db::{Databases, DbError};
use koma_library::watch::ListWish;
use koma_ui::data::{
    FilesData, FolderData, LibraryData, SettingsData, SourceKind, SourceTile, TitleData,
    TitlesCardsData, TitlesGenresData, TitlesListData, VideoRow,
};
use koma_ui::titles::{CardsRequest, GenresRequest, ListRequest};

use crate::crash::catch_non_fatal;
use crate::online::Online;
use crate::outbox::{Message, Updates};
use crate::workers::{WatchedSource, Workers};

/// Most changes that wait. Far more than a user makes while one is saved.
const MOST_CHANGES: usize = 256;

/// Longest rest without a message: a call that hangs is noticed by the clock only.
const REST: Duration = Duration::from_secs(30);

/// What the user changed. It has no `Debug`, because it holds names and paths.
pub enum Change {
    /// Adds a folder as a source.
    AddSource {
        /// What it is called.
        name: String,
        /// Its folder.
        root: String,
    },
    /// Removes a source.
    RemoveSource(SourceId),
    /// Takes a folder into the library or leaves it out.
    IncludeFolder {
        /// The folder.
        folder: VPath,
        /// Whether the library takes it in.
        included: bool,
    },
    /// Makes a folder a favourite or not.
    FavouriteFolder {
        /// The folder.
        folder: VPath,
        /// Whether it is one.
        favourite: bool,
    },
    /// The first start notice was closed.
    NoticeSeen,
    /// Turns Offline mode on or off.
    OfflineMode(bool),
    /// Saves where playing goes on.
    SavePosition {
        /// Of the item that plays.
        key: ItemKey,
        /// The zero position takes the item out of those in progress.
        position: MediaTime,
    },
    /// A video was watched: the last file of what was played.
    Finish(FileId),
    /// Starts or ends playback; the key goes to the caller (pull request 10).
    Play {
        /// What plays, `None` when playback ends.
        item: Option<ItemId>,
        /// Where its key goes. Dropped without an answer when it cannot be read.
        answer: Sender<Option<ItemKey>>,
    },
}

/// A page that can be on the screen, or a part of one that is read on its own. It has no `Debug`, because it holds a
/// path or a genre.
#[derive(Clone)]
pub enum View {
    /// The Files page.
    Files,
    /// The page of one folder.
    Folder {
        /// The source.
        source: SourceId,
        /// The folder, `None` for the root of the source.
        folder: Option<VPath>,
    },
    /// The Library page.
    Library,
    /// The Settings page and the first start notice.
    Settings,
    /// The list of the Films or the Shows page. Each of the three reads of these pages has one slot for both, although
    /// both are on the screen during a crossfade: ask only for the page that is current, and ask for everything again
    /// at each visit of a page (`TitlesPage::visit`), since the other one's request may have taken its place.
    TitlesList(ListRequest),
    /// The genres of the sort menu of the Films or the Shows page.
    TitlesGenres(GenresRequest),
    /// The cards of the visible part of the Films or the Shows page.
    TitlesCards(CardsRequest),
}

/// Where the interface leaves what `koma-store` has to do. Nobody waits for the disk here: the lock is only held to put
/// or take something.
pub struct StoreInbox {
    pub(crate) online: Arc<Online>,
    state: Mutex<Slots>,
    news: Condvar,
    /// Lets a test tell that the thread waits for news. Set under the lock, which the wait then lets go.
    #[cfg(test)]
    asleep: AtomicBool,
}

#[derive(Default)]
struct Slots {
    /// At most [`MOST_CHANGES`].
    changes: VecDeque<Change>,
    /// The views to read, the oldest wish first, at most one of each kind.
    due: Vec<(View, u64)>,
    /// The last one read of each kind.
    shown: Vec<(View, u64)>,
    /// A change was refused.
    lost: bool,
    finishing: bool,
    /// A step is asked for although nothing came.
    nudged: bool,
}

/// What [`StoreInbox::next`] found.
pub(crate) enum Work {
    Change(Change),
    /// A change was refused.
    Lost,
    View(View, u64),
    /// Nothing came in time.
    Idle,
    End,
}

impl StoreInbox {
    pub(crate) fn new(online: Arc<Online>) -> Self {
        Self {
            online,
            state: Mutex::default(),
            news: Condvar::new(),
            #[cfg(test)]
            asleep: AtomicBool::default(),
        }
    }

    /// Leaves a change. It is refused when too many wait, which the user is told, and dropped once Koma ends.
    /// Turning Offline mode on takes effect at once.
    pub fn change(&self, change: Change) {
        let mut slots = self.lock();
        // Under the same hold as the push, so that `settle_offline` either sees this change or comes before it. `Online`
        // only stores atomics: it takes no lock, waits for nothing, cannot panic and calls nobody.
        if matches!(change, Change::OfflineMode(true)) {
            self.online.go_offline();
        }
        if slots.finishing {
            return;
        }
        if slots.changes.len() < MOST_CHANGES {
            slots.changes.push_back(change);
        } else {
            slots.lost = true;
        }
        drop(slots);
        self.news.notify_one();
    }

    /// Lets the thread take a step although nothing came.
    pub(crate) fn nudge(&self) {
        self.lock().nudged = true;
        self.news.notify_one();
    }

    /// The view that is on the screen, with the number of the visit. A newer one of the same kind replaces it.
    pub fn show(&self, view: View, visit: u64) {
        replace_or_push(&mut self.lock().due, view, visit);
        self.news.notify_one();
    }

    /// Waits until there is something to do or until `until`. All changes come first, in order, then the views.
    pub(crate) fn next(&self, until: Instant) -> Work {
        let mut slots = self.lock();
        loop {
            // One at a time, so that `settle_offline` sees those behind it.
            if let Some(change) = slots.changes.pop_front() {
                return Work::Change(change);
            }
            if mem::take(&mut slots.lost) {
                return Work::Lost;
            }
            if slots.finishing {
                return Work::End;
            }
            if !slots.due.is_empty() {
                let (view, visit) = slots.due.remove(0);
                replace_or_push(&mut slots.shown, view.clone(), visit);
                return Work::View(view, visit);
            }
            if mem::take(&mut slots.nudged) {
                return Work::Idle;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Work::Idle;
            }
            #[cfg(test)]
            self.asleep.store(true, Ordering::Relaxed);
            slots = self
                .news
                .wait_timeout(slots, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Asks for every view that was read to be read again, unless a newer one of its kind waits.
    pub(crate) fn again(&self) {
        let mut slots = self.lock();
        let Slots { due, shown, .. } = &mut *slots;
        for (view, visit) in shown {
            if !due.iter().any(|(waiting, _)| same_kind(waiting, view)) {
                due.push((view.clone(), *visit));
            }
        }
    }

    /// Gives [`Online`] what is stored and says so. Not while a newer wish for Offline mode may still be open: one
    /// waits in the list, or a change was refused that the user has not been told of. Either leads to another read.
    pub(crate) fn settle_offline(&self, stored: bool) -> bool {
        // `Online` is called under the lock, as in `change`: it only stores an atomic.
        let slots = self.lock();
        let open = slots.lost
            || slots
                .changes
                .iter()
                .any(|change| matches!(change, Change::OfflineMode(_)));
        if !open {
            self.online.stored(stored);
        }
        !open
    }

    /// Drops the changes that wait, for when nothing will do them: their senders go with them. How many is logged.
    pub(crate) fn clear(&self) {
        let left = mem::take(&mut self.lock().changes);
        if !left.is_empty() {
            let count = left.len();
            tracing::warn!(count, "changes that waited were dropped");
        }
    }

    /// Whether [`StoreInbox::finish`] was called, for a test of the order of the end.
    #[cfg(test)]
    pub(crate) fn finishing(&self) -> bool {
        self.lock().finishing
    }

    /// Ends the thread once the waiting changes are done.
    pub(crate) fn finish(&self) {
        self.lock().finishing = true;
        self.news.notify_one();
    }

    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a page shows of a card: its wash, darkened like the page, is the colour behind the artwork.
fn title_data(card: Card) -> TitleData {
    TitleData {
        placeholder: card.wash.map(koma_artwork::mix_room_rgb),
        card,
    }
}

fn same_kind(one: &View, other: &View) -> bool {
    mem::discriminant(one) == mem::discriminant(other)
}

/// Puts `view` in the place of one of its kind, or at the end.
fn replace_or_push(views: &mut Vec<(View, u64)>, view: View, visit: u64) {
    match views.iter_mut().find(|(old, _)| same_kind(old, &view)) {
        Some(old) => *old = (view, visit),
        None => views.push((view, visit)),
    }
}

#[cfg(test)]
pub(crate) fn read_settings_once(databases: Arc<Databases>, workers: Arc<Workers>) {
    let mut store = Store::new(databases, workers, REST);
    store.read_settings();
}

/// Starts `koma-store`, which runs until [`StoreInbox::finish`].
pub(crate) fn start(
    databases: Arc<Databases>,
    workers: Arc<Workers>,
) -> io::Result<JoinHandle<()>> {
    let mut store = Store::new(databases, workers, REST);
    thread::Builder::new()
        .name("koma-store".to_owned())
        .spawn(move || while store.step_caught() {})
}

/// What the thread holds between two steps.
// Each flag is a piece of work of its own that waits, and any number of them can be set at once.
#[allow(clippy::struct_excessive_bools)]
struct Store {
    databases: Arc<Databases>,
    workers: Arc<Workers>,
    rest: Duration,
    /// Of the last read, for the name of a removed one.
    sources: Vec<Source>,
    /// Sources that were added and are not watched yet: each is scanned once it is. A set, so that it holds no more
    /// than the sources that were added, also while they cannot be read.
    added: BTreeSet<SourceId>,
    settings_due: bool,
    sources_due: bool,
    /// Read everything again after a rest without news: a view could not be read, or a step panicked.
    read_again: bool,
    /// A change was not saved.
    failed: bool,
    /// The last step panicked, so the next one does not publish before it has waited in the inbox.
    panicked: bool,
}

impl Store {
    fn new(databases: Arc<Databases>, workers: Arc<Workers>, rest: Duration) -> Self {
        Self {
            databases,
            workers,
            rest,
            sources: Vec::new(),
            added: BTreeSet::new(),
            settings_due: true,
            sources_due: true,
            read_again: false,
            failed: false,
            panicked: false,
        }
    }

    /// A step that panics is given up, and the thread goes on.
    fn step_caught(&mut self) -> bool {
        catch_non_fatal(|| self.step()).unwrap_or_else(|_| {
            self.panicked = true;
            self.read_again = true;
            true
        })
    }

    /// Does what is due and then one thing from the inbox. `false` ends the thread.
    ///
    /// Each flag is taken before its work and set again only for an error, so work that panics is not repeated at
    /// once. Settings and sources that could not be read are tried again after the next wait in the inbox; a view that
    /// could not be read, and everything after a panic, after a rest without news.
    fn step(&mut self) -> bool {
        if mem::take(&mut self.failed) {
            self.settings_due = true;
            self.sources_due = true;
            // The store does not know which switch it was, so every page reads again.
            self.workers.store().again();
            self.say(Message::CannotSave);
        }
        if mem::take(&mut self.settings_due) {
            self.read_settings();
        }
        if mem::take(&mut self.sources_due) {
            self.read_sources();
        }
        // Here, because this thread has the databases.
        self.workers.start_threads(&self.databases);
        // A look that hangs shows here, without anyone telling it. Publishing is the one thing that each step does, so
        // after a panic it waits its turn, lest it panic again and again without a rest.
        if !mem::take(&mut self.panicked) {
            self.workers.publish(Instant::now());
        }
        match self.workers.store().next(Instant::now() + self.rest) {
            Work::Change(change) => self.change(change),
            Work::Lost => self.failed = true,
            Work::View(view, visit) => self.view(view, visit),
            Work::Idle => {
                if mem::take(&mut self.read_again) {
                    self.settings_due = true;
                    self.sources_due = true;
                    self.workers.store().again();
                }
            }
            Work::End => return false,
        }
        true
    }

    fn read_settings(&mut self) {
        let user = self.databases.user();
        let read = user
            .offline_mode()
            .and_then(|offline| user.first_start_notice_seen().map(|seen| (offline, seen)));
        match read {
            Ok((offline, seen)) => {
                let inbox = self.workers.store();
                if seen {
                    inbox.online.notice_closed();
                }
                // Else the switch on the page would jump back before the newer wish is saved.
                if inbox.settle_offline(offline) {
                    let settings = SettingsData {
                        offline,
                        notice_seen: inbox.online.notice_seen(),
                    };
                    self.put(|updates| updates.settings = Some(settings));
                }
                self.workers.jobs.wake();
            }
            Err(error) => {
                self.log(&error);
                self.settings_due = true;
            }
        }
    }

    fn read_sources(&mut self) {
        match self.watched_sources() {
            Ok(watched) => {
                self.sources = watched.iter().map(|one| one.source.clone()).collect();
                self.workers.set_sources(watched, Instant::now());
                for id in mem::take(&mut self.added) {
                    self.workers.scan(Some(id));
                }
            }
            Err(error) => {
                self.log(&error);
                self.sources_due = true;
            }
        }
    }

    fn watched_sources(&self) -> Result<Vec<WatchedSource>, DbError> {
        let user = self.databases.user();
        user.sources().and_then(|sources| {
            sources
                .into_iter()
                .map(|source| {
                    let id = source.id;
                    user.source_folders(id).and_then(|folders| {
                        self.databases.has_files(id).map(|has_files| WatchedSource {
                            source,
                            folders,
                            has_files,
                        })
                    })
                })
                .collect()
        })
    }

    fn change(&mut self, change: Change) {
        // Set first, so that the user is also told of a change that panics.
        self.failed = true;
        match self.apply(change) {
            Ok(message) => {
                self.failed = false;
                if let Some(message) = message {
                    self.say(message);
                }
            }
            Err(error) => self.log(&error),
        }
    }

    /// Saves a change and gives what the user is told about it.
    fn apply(&mut self, change: Change) -> Result<Option<Message>, DbError> {
        let user = self.databases.user();
        match change {
            Change::AddSource { name, root } => user.add_source(&name, &root).map(|id| {
                self.sources_due = true;
                self.added.insert(id);
                Some(Message::SourceAdded(name))
            }),
            Change::RemoveSource(id) => user.remove_source(id).map(|()| {
                self.sources_due = true;
                self.sources
                    .iter()
                    .find(|source| source.id == id)
                    .map(|source| Message::SourceRemoved(source.name.clone()))
            }),
            Change::IncludeFolder { folder, included } => {
                user.set_folder_included(&folder, included).map(|()| {
                    self.sources_due = true;
                    None
                })
            }
            Change::FavouriteFolder { folder, favourite } => {
                user.set_folder_favourite(&folder, favourite).map(|()| None)
            }
            Change::NoticeSeen => {
                // Also when it cannot be saved: the user has seen it.
                self.workers.store().online.notice_closed();
                user.set_first_start_notice_seen(true).map(|()| {
                    self.settings_due = true;
                    None
                })
            }
            Change::OfflineMode(offline) => user.set_offline_mode(offline).map(|()| {
                self.settings_due = true;
                None
            }),
            Change::SavePosition { key, position } => user
                .set_position(&key, position, SystemTime::now())
                .map(|()| None),
            Change::Finish(file) => self.databases.finish(file, SystemTime::now()).map(|_| {
                self.put(|updates| updates.library_changed = true);
                None
            }),
            Change::Play { item, answer } => self.databases.set_playing(item).map(|key| {
                self.workers.set_playing(item.is_some());
                // Nobody may be waiting any more.
                answer.send(key).ok();
                None
            }),
        }
    }

    /// Reads a view and puts it. One that cannot be read is tried again after a rest without news.
    fn view(&mut self, view: View, visit: u64) {
        let read = match view {
            // One way for the settings, so that a failed switch goes back even when no page asked.
            View::Settings => {
                self.settings_due = true;
                Ok(())
            }
            View::Files => self
                .files(visit)
                .map(|files| self.put(|updates| updates.files = Some(files))),
            View::Folder { source, folder } => {
                // First, so that the folders on the disk come also when the library cannot be read.
                let wish = ListWish {
                    visit,
                    folder: folder.clone(),
                };
                self.workers.list(source, wish);
                self.folder(visit, source, folder.as_ref())
                    .map(|folder| self.put(|updates| updates.folder = Some(folder)))
            }
            View::Library => self
                .library(visit)
                .map(|library| self.put(|updates| updates.library = Some(library))),
            // Their answers carry the serial of the request, and those of lists and genres the visit, so that the page
            // can tell a late one.
            View::TitlesList(request) => self
                .titles_list(&request)
                .map(|list| self.put(|updates| updates.titles_list = Some(list))),
            View::TitlesGenres(request) => self
                .titles_genres(request)
                .map(|genres| self.put(|updates| updates.titles_genres = Some(genres))),
            View::TitlesCards(request) => self
                .titles_cards(&request)
                .map(|cards| self.put(|updates| updates.titles_cards = Some(cards))),
        };
        if let Err(error) = read {
            self.log(&error);
            self.read_again = true;
        }
    }

    fn files(&self, visit: u64) -> Result<FilesData, DbError> {
        let user = self.databases.user();
        user.sources().and_then(|sources| {
            sources
                .iter()
                .map(|source| user.source_folders(source.id))
                .collect::<Result<Vec<_>, _>>()
                .and_then(|folders| {
                    self.tiles(sources).map(|sources| FilesData {
                        visit,
                        sources,
                        favourites: folders
                            .into_iter()
                            .flatten()
                            .filter(|folder| folder.favourite)
                            .map(|folder| folder.path)
                            .collect(),
                    })
                })
        })
    }

    fn tiles(&self, sources: Vec<Source>) -> Result<Vec<SourceTile>, DbError> {
        self.databases.source_files().map(|counts| {
            sources
                .into_iter()
                .map(|source| SourceTile {
                    // A source without files is not counted.
                    items: counts
                        .iter()
                        .find(|(id, _)| *id == source.id)
                        .map_or(0, |&(_, files)| files),
                    id: source.id,
                    kind: SourceKind::Local,
                    name: source.name,
                })
                .collect()
        })
    }

    /// Films and shows once each, in the order of their first path; every other video by its path.
    fn folder(
        &self,
        visit: u64,
        source: SourceId,
        folder: Option<&VPath>,
    ) -> Result<FolderData, DbError> {
        self.databases
            .folder_items(source, folder)
            .and_then(|found| {
                let mut seen = BTreeSet::new();
                let ids: Vec<ItemId> = found
                    .iter()
                    .map(|&(_, item)| item)
                    .filter(|&item| seen.insert(item))
                    .collect();
                self.databases.cards(&ids).and_then(|cards| {
                    let mut titles = Vec::new();
                    let mut others = BTreeSet::new();
                    for card in cards {
                        if matches!(card.kind, CardKind::Film | CardKind::Show { .. }) {
                            titles.push(title_data(card));
                        } else {
                            others.insert(card.id);
                        }
                    }
                    let videos = found
                        .into_iter()
                        .filter(|(_, item)| others.contains(item))
                        .map(|(path, item)| VideoRow { path, item })
                        .collect();
                    self.databases
                        .subfolders(source, folder)
                        .map(|folders| FolderData {
                            visit,
                            folders,
                            titles,
                            videos,
                        })
                })
            })
    }

    fn titles_list(&self, request: &ListRequest) -> Result<TitlesListData, DbError> {
        self.databases
            .titles(&request.query)
            .map(|ids| TitlesListData {
                visit: request.visit,
                request: request.request,
                kind: request.kind,
                ids,
            })
    }

    fn titles_genres(&self, request: GenresRequest) -> Result<TitlesGenresData, DbError> {
        self.databases
            .genres(request.kind)
            .map(|genres| TitlesGenresData {
                visit: request.visit,
                request: request.request,
                kind: request.kind,
                names: genres.into_iter().map(|genre| genre.name).collect(),
            })
    }

    fn titles_cards(&self, request: &CardsRequest) -> Result<TitlesCardsData, DbError> {
        self.databases
            .cards(&request.ids)
            .map(|cards| TitlesCardsData {
                request: request.request,
                kind: request.kind,
                cards: cards.into_iter().map(title_data).collect(),
            })
    }

    fn library(&self, visit: u64) -> Result<LibraryData, DbError> {
        self.databases.library_counts().and_then(|counts| {
            self.databases
                .user()
                .sources()
                .and_then(|sources| self.tiles(sources))
                .and_then(|sources| {
                    self.databases.library_folders().map(|folders| LibraryData {
                        visit,
                        films: counts.films,
                        episodes: counts.episodes,
                        others: counts.other,
                        review: counts.review,
                        updated: counts.listed,
                        sources,
                        folders,
                    })
                })
        })
    }

    fn put(&self, change: impl FnOnce(&mut Updates)) {
        self.workers.outbox.put(change);
    }

    fn say(&self, message: Message) {
        self.put(|updates| updates.messages.push(message));
    }

    /// The one place for an error of the databases, and so for damage. The error holds no path (ADR-0028).
    fn log(&self, error: &DbError) {
        tracing::warn!(%error, "the databases could not be used");
        // Whichever file it names: what is read for the pages names `library.db` also for `user.db`.
        if matches!(error, DbError::Damaged(_)) {
            self.workers.damaged();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
