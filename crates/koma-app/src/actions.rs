//! Pure UI-thread coordinator translating shell events, page intents, outbox updates, and timers
//! into view-model updates and side-effect [`Action`]s (step 11, Task 23).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use koma_core::{ItemId, SourceId, SourceState, SourcesNow, VPath};
use koma_library::watch::ListWish;
use koma_ui::add_files::{ADD_FILES_SHEET, AddFiles, AddFilesAction, AddFilesView};
use koma_ui::confirm::{CONFIRM_SHEET, Confirm, ConfirmKind, ConfirmPrompt};
use koma_ui::data::{FilesData, FolderData, PictureRequest, ScanSummary};
use koma_ui::files::{FilesIntent, FilesPage, FolderPage};
use koma_ui::focus::Scope;
use koma_ui::library::{LibraryIntent, LibraryPage, LibraryView, ScanAction, format_scan_done};
use koma_ui::names::shortened;
use koma_ui::nav::{Route, Tab};
use koma_ui::notice::{NOTICE_SHEET, Notice, NoticeClosed};
use koma_ui::settings::{SettingsIntent, SettingsPage, SettingsView};
use koma_ui::shell::{Event, Shell};
use koma_ui::strings::Strings;
use koma_ui::titles::TitleKind;

use self::titles::TitlesSlot;
use crate::new_source::Refused;
use crate::outbox::{Message, PickedFolder, Updates};
use crate::store_thread::{Change, View};

mod titles;

/// Minimum interval between library-change re-reads of the active view (Task 23).
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(1);

/// Leading-plus-trailing gate ensuring `library_changed` re-reads at most once per second while
/// never dropping the last change.
#[derive(Debug, Default)]
pub struct RefreshGate {
    last: Option<Duration>,
    pending: bool,
}

impl RefreshGate {
    /// Records a library change at `now`. Returns `true` when a re-read should run immediately.
    pub fn mark(&mut self, now: Duration) -> bool {
        if self.last.is_none_or(|last| now >= last + REFRESH_INTERVAL) {
            self.last = Some(now);
            self.pending = false;
            true
        } else {
            self.pending = true;
            false
        }
    }

    /// Flushes a queued change once [`REFRESH_INTERVAL`] has elapsed.
    pub fn due(&mut self, now: Duration) -> bool {
        if self.pending && self.last.is_some_and(|last| now >= last + REFRESH_INTERVAL) {
            self.last = Some(now);
            self.pending = false;
            true
        } else {
            false
        }
    }

    /// When [`due`](Self::due) needs to be called next, if a change is waiting.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        self.pending
            .then_some(self.last)
            .flatten()
            .map(|last| last + REFRESH_INTERVAL)
    }
}

/// Encodes a source root or subfolder route key for [`Route::Folder`].
#[must_use]
pub fn folder_route(source: SourceId, folder: Option<&VPath>) -> String {
    match folder {
        None => source.0.to_string(),
        Some(path) => format!("{}:{}", source.0, path.path()),
    }
}

/// Decodes a [`Route::Folder`] key back into a source id and optional relative path.
#[must_use]
pub fn parse_folder_route(key: &str) -> Option<(SourceId, Option<VPath>)> {
    match key.split_once(':') {
        None => Some((SourceId(key.parse().ok()?), None)),
        Some((id, rel)) => {
            let source = SourceId(id.parse().ok()?);
            Some((source, Some(VPath::new(source, rel).ok()?)))
        }
    }
}

/// Side effect returned by [`AppState`] for the window layer to execute without holding UI state.
/// `Debug` omits names and paths (ADR-0028).
pub enum Action {
    /// Re-render the Files page for `scope`.
    RenderFiles(Scope),
    /// Re-render the Folder page for `scope`.
    RenderFolder(Scope),
    /// Re-render the Films or Shows page of `scope`.
    RenderTitles {
        /// The page's scope.
        scope: Scope,
        /// Which of the two pages it is.
        kind: TitleKind,
    },
    /// Tell the artwork service which pictures the page `scope` wants now; none forgets the page.
    Want {
        /// The page's scope.
        scope: Scope,
        /// The pictures of its cards near the visible part.
        requests: Vec<PictureRequest>,
    },
    /// Ask `koma-jobs` to raise the jobs of these titles, which are on screen, in place of those named before.
    RaiseVisible(Vec<ItemId>),
    /// Drop the pictures of a page that is gone: first from its models, then from the artwork service.
    ForgetPictures {
        /// The page's scope.
        scope: Scope,
        /// The Films or Shows page to clear; `None` for a folder page.
        titles: Option<TitleKind>,
    },
    /// Re-render the Library page.
    RenderLibrary,
    /// Re-render the Settings page.
    RenderSettings,
    /// Re-render the Add files sheet.
    RenderAddFiles,
    /// Populate the confirm sheet before it opens on screen.
    ShowConfirm(ConfirmPrompt),
    /// Send a persistent change to `koma-store`.
    Change(Change),
    /// Ask `koma-store` to read `view` for `visit`.
    Show(View, u64),
    /// Ask `koma-scan` to scan a source or all sources.
    Scan(Option<SourceId>),
    /// Ask `koma-watch-<n>` to re-check a source root immediately.
    LookAgain(SourceId),
    /// Ask `koma-watch-<n>` to list a folder on disk.
    ListFolder {
        /// The source id.
        source: SourceId,
        /// The listing request.
        wish: ListWish,
    },
    /// Ask `koma-jobs` to refresh metadata for all matched and kept titles.
    RefreshDetails,
    /// Open the detached folder picker thread with this dialog title.
    PickFolder(String),
    /// Tell the artwork service on the UI event loop to retry loading `item`.
    RetryArtwork(ItemId),
}

impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RenderFiles(scope) => f.debug_tuple("RenderFiles").field(scope).finish(),
            Self::RenderFolder(scope) => f.debug_tuple("RenderFolder").field(scope).finish(),
            Self::RenderTitles { scope, kind } => f
                .debug_struct("RenderTitles")
                .field("scope", scope)
                .field("kind", kind)
                .finish(),
            Self::Want { scope, requests } => f
                .debug_struct("Want")
                .field("scope", scope)
                .field("requests", &requests.len())
                .finish(),
            Self::RaiseVisible(items) => f.debug_tuple("RaiseVisible").field(&items.len()).finish(),
            Self::ForgetPictures { scope, titles } => f
                .debug_struct("ForgetPictures")
                .field("scope", scope)
                .field("titles", titles)
                .finish(),
            Self::RenderLibrary => f.write_str("RenderLibrary"),
            Self::RenderSettings => f.write_str("RenderSettings"),
            Self::RenderAddFiles => f.write_str("RenderAddFiles"),
            Self::ShowConfirm(prompt) => f.debug_tuple("ShowConfirm").field(prompt).finish(),
            Self::Change(_) => f.write_str("Change(..)"),
            Self::Show(_, visit) => f.debug_tuple("Show").field(visit).finish(),
            Self::Scan(source) => f.debug_tuple("Scan").field(source).finish(),
            Self::LookAgain(source) => f.debug_tuple("LookAgain").field(source).finish(),
            Self::ListFolder { source, wish } => f
                .debug_struct("ListFolder")
                .field("source", source)
                .field("wish", wish)
                .finish(),
            Self::RefreshDetails => f.write_str("RefreshDetails"),
            Self::PickFolder(_) => f.write_str("PickFolder(..)"),
            Self::RetryArtwork(item) => f.debug_tuple("RetryArtwork").field(item).finish(),
        }
    }
}

struct FolderSlot {
    source: SourceId,
    folder: Option<VPath>,
    visit: u64,
    page: FolderPage,
}

/// Owns the step 11 page and sheet view-models and routes every event through pure logic.
pub struct AppState {
    notice: Option<Notice>,
    confirm: Confirm,
    add_files: AddFiles,
    files: FilesPage,
    files_visit: u64,
    folders: BTreeMap<i32, FolderSlot>,
    films: TitlesSlot,
    shows: TitlesSlot,
    /// The sort menu that was opened last and the page it belongs to. It is never cleared: the scope of a menu is not
    /// used again, so that a closed one matches nothing.
    sort_menu: Option<(Scope, TitleKind)>,
    library: LibraryPage,
    library_visit: u64,
    has_library_data: bool,
    settings: SettingsPage,
    last_files: Option<FilesData>,
    last_states: Option<SourcesNow>,
    next_visit: u64,
    active_page: Option<Scope>,
    refresh: RefreshGate,
}

impl AppState {
    /// Creates coordinator state; `can_pick` reports whether the platform has a folder picker.
    #[must_use]
    pub fn new(can_pick: bool) -> Self {
        Self {
            notice: None,
            confirm: Confirm::default(),
            add_files: AddFiles::new(can_pick),
            files: FilesPage::new(0),
            files_visit: 0,
            folders: BTreeMap::new(),
            films: TitlesSlot::new(TitleKind::Film),
            shows: TitlesSlot::new(TitleKind::Show),
            sort_menu: None,
            library: LibraryPage::new(0),
            library_visit: 0,
            has_library_data: false,
            settings: SettingsPage::new(),
            last_files: None,
            last_states: None,
            next_visit: 1,
            active_page: None,
            refresh: RefreshGate::default(),
        }
    }

    /// Mutable access to the Files page view-model for `Bridge::show_files`.
    pub fn files_page_mut(&mut self) -> &mut FilesPage {
        &mut self.files
    }

    /// Mutable access to an open Folder page view-model for `Bridge::show_folder`.
    pub fn folder_page_mut(&mut self, scope: Scope) -> Option<&mut FolderPage> {
        self.folders.get_mut(&scope.0).map(|slot| &mut slot.page)
    }

    /// Builds the current Library view and any focus rename move.
    pub fn render_library(&mut self, strings: &Strings, focused: Option<&str>) -> LibraryView {
        self.library.show(strings, focused).0
    }

    /// Builds the current Settings view.
    #[must_use]
    pub fn render_settings(&self) -> SettingsView {
        self.settings.view()
    }

    /// Builds the current Add files view.
    #[must_use]
    pub fn render_add_files(&self) -> AddFilesView {
        self.add_files.view()
    }

    /// Earliest monotonic time when [`on_tick`](Self::on_tick) has work to run.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        self.folders
            .values()
            .filter_map(|slot| slot.page.next_wake())
            .chain(self.refresh.next_wake())
            .min()
    }

    /// Handles an event emitted by [`Shell`].
    pub fn on_event(
        &mut self,
        event: Event,
        shell: &mut Shell,
        now: Duration,
        strings: &Strings,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        match event {
            Event::SheetClosed(name) => {
                match name.as_str() {
                    CONFIRM_SHEET => self.confirm.closed(),
                    NOTICE_SHEET if self.notice.as_mut().and_then(Notice::closed).is_some() => {
                        out.push(Action::Change(Change::NoticeSeen));
                    }
                    ADD_FILES_SHEET => self.add_files.closed(),
                    _ => {}
                }
                self.try_show_notice(shell, now);
            }
            Event::AddFiles => self.open_add_files(shell, now, &mut out),
            Event::Library => {
                shell.open_page(Route::Library, now);
                self.sync_active_page(shell, now, &mut out);
            }
            Event::Settings => {
                shell.open_page(Route::Settings, now);
                self.sync_active_page(shell, now, &mut out);
            }
            Event::PageChanged | Event::PageGone => self.sync_active_page(shell, now, &mut out),
            Event::Chosen { menu, token } => {
                self.sort_chosen(menu, token, shell, strings, &mut out);
            }
            _ => {}
        }
        out
    }

    /// Applies one batch of worker updates from `Outbox::take`.
    pub fn on_updates(
        &mut self,
        updates: Updates,
        shell: &mut Shell,
        now: Duration,
        strings: &Strings,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        if let Some(settings) = updates.settings {
            if self.notice.is_none() {
                self.notice = Some(Notice::new(settings.notice_seen));
            }
            self.settings.data(settings);
            out.push(Action::RenderSettings);
            self.try_show_notice(shell, now);
        }
        if let Some(states) = updates.sources {
            let previous = self.last_states.clone();
            self.files.states(&states);
            self.library.states(&states);
            if let Some(scope) = active_scope_of(shell, &Route::Tab(Tab::Files)) {
                out.push(Action::RenderFiles(scope));
            }
            if active_scope_of(shell, &Route::Library).is_some() {
                out.push(Action::RenderLibrary);
            }
            for (&scope, slot) in &mut self.folders {
                let was_gone = matches!(
                    source_state_of(previous.as_ref(), slot.source),
                    Some(SourceState::Away | SourceState::Empty)
                );
                let now_connected = matches!(
                    source_state_of(Some(&states), slot.source),
                    Some(SourceState::Connected)
                );
                if slot.page.states(&states, now) {
                    out.push(Action::RenderFolder(Scope(scope)));
                    if was_gone && now_connected {
                        out.push(Action::ListFolder {
                            source: slot.source,
                            wish: ListWish {
                                visit: slot.visit,
                                folder: slot.folder.clone(),
                            },
                        });
                    }
                }
            }
            self.last_states = Some(states);
        }
        if let Some(files) = updates.files {
            if self.files.data(files.clone())
                && let Some(scope) = active_scope_of(shell, &Route::Tab(Tab::Files))
            {
                out.push(Action::RenderFiles(scope));
            }
            for (&scope, slot) in &mut self.folders {
                if slot.page.files(&files) {
                    out.push(Action::RenderFolder(Scope(scope)));
                }
            }
            self.last_files = Some(files);
        }
        self.titles_data(
            updates.titles_list,
            updates.titles_genres,
            updates.titles_cards,
            shell,
            strings,
            &mut out,
        );
        self.folder_data(updates.folder, &mut out);
        if let Some(listing) = updates.listing {
            for (&scope, slot) in &mut self.folders {
                if slot.page.listing(listing.clone()) {
                    out.push(Action::RenderFolder(Scope(scope)));
                }
            }
        }
        if let Some(library) = updates.library
            && self.library.data(library)
        {
            self.has_library_data = true;
            out.push(Action::RenderLibrary);
        }
        if let Some(picked) = updates.picked {
            match picked {
                PickedFolder::Chosen { path, default_name } => {
                    self.add_files.picked(path, &default_name);
                }
                PickedFolder::Cancelled => self.add_files.pick_cancelled(),
            }
            out.push(Action::RenderAddFiles);
        }
        if updates.library_changed && self.refresh.mark(now) {
            self.re_show_active(shell, &mut out);
        }
        for item in updates.retry {
            out.push(Action::RetryArtwork(item));
        }
        for message in updates.messages {
            self.handle_message(message, shell, now, strings, &mut out);
        }
        out
    }

    /// A visit is one page's alone. Its answer holds every card of the folder, so it is moved there, not copied.
    fn folder_data(&mut self, folder: Option<FolderData>, out: &mut Vec<Action>) {
        let active = self.active_page;
        if let Some(folder) = folder
            && let Some((&scope, slot)) = self
                .folders
                .iter_mut()
                .find(|(_, slot)| slot.visit == folder.visit)
            && slot.page.data(folder)
        {
            folder_changed(Scope(scope), &slot.page, active == Some(Scope(scope)), out);
        }
    }

    /// Handles an activated element on the Files page or a Folder page.
    pub fn on_files_chosen(
        &mut self,
        scope: Scope,
        node: &str,
        shell: &mut Shell,
        now: Duration,
        strings: &Strings,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        let intent = match self.folders.get_mut(&scope.0) {
            Some(slot) => slot.page.chosen(node, now),
            None => self.files.chosen(node),
        };
        let Some(intent) = intent else {
            return out;
        };
        match intent {
            FilesIntent::AddFiles => self.open_add_files(shell, now, &mut out),
            FilesIntent::OpenSource(source) => {
                shell.open_page(Route::Folder(folder_route(source, None)), now);
                self.sync_active_page(shell, now, &mut out);
            }
            FilesIntent::OpenFolder(folder) => {
                shell.open_page(
                    Route::Folder(folder_route(folder.source(), Some(&folder))),
                    now,
                );
                self.sync_active_page(shell, now, &mut out);
            }
            FilesIntent::Favourite(folder, favourite) => {
                out.push(Action::Change(Change::FavouriteFolder {
                    folder,
                    favourite,
                }));
                out.push(Action::Show(View::Files, self.files_visit));
            }
            FilesIntent::TryAgain(source) => {
                out.push(Action::LookAgain(source));
            }
            FilesIntent::RemoveSource(source) => {
                let name = self
                    .folders
                    .get(&scope.0)
                    .map(|slot| slot.page.source_name())
                    .unwrap_or_default()
                    .to_owned();
                let prompt = ConfirmPrompt::remove_source(source, &name, strings);
                if self.confirm.ask(&prompt, shell, now) {
                    out.push(Action::ShowConfirm(prompt));
                }
            }
        }
        out
    }

    /// The grid of films and shows of the folder page `scope` has those from `first` up to `end` near the visible part.
    pub fn on_folder_titles_visible(
        &mut self,
        scope: Scope,
        first: usize,
        end: usize,
    ) -> Vec<Action> {
        let current = self.active_page == Some(scope);
        let Some(slot) = self.folders.get_mut(&scope.0) else {
            return Vec::new();
        };
        slot.page.titles_visible(first, end);
        let mut out = Vec::new();
        folder_changed(scope, &slot.page, current, &mut out);
        out
    }

    /// Handles an activated element on the Library page.
    pub fn on_library_chosen(
        &mut self,
        node: &str,
        shell: &mut Shell,
        now: Duration,
        strings: &Strings,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        let Some(intent) = self.library.chosen(node) else {
            return out;
        };
        match intent {
            LibraryIntent::ScanAll => match self.library.scan_requested(strings) {
                ScanAction::Run => {
                    out.push(Action::Scan(None));
                    out.push(Action::RenderLibrary);
                }
                ScanAction::NoConnected(toast) => shell.show_toast(&toast, None, now),
            },
            LibraryIntent::RefreshMetadata => {
                let prompt = ConfirmPrompt::refresh_details(strings);
                if self.confirm.ask(&prompt, shell, now) {
                    out.push(Action::ShowConfirm(prompt));
                }
            }
            LibraryIntent::IncludeFolder { folder, included } => {
                out.push(Action::RenderLibrary);
                out.push(Action::Change(Change::IncludeFolder { folder, included }));
                out.push(Action::Show(View::Library, self.library_visit));
            }
        }
        out
    }

    /// Handles toggling Offline mode on the Settings page.
    pub fn on_offline_toggled(&mut self, offline: bool) -> Vec<Action> {
        let intent = self.settings.toggle_offline(offline);
        let SettingsIntent::OfflineMode(offline) = intent;
        vec![
            Action::RenderSettings,
            Action::Change(Change::OfflineMode(offline)),
        ]
    }

    /// Handles a button click on the confirm sheet.
    pub fn on_confirm_acted(
        &mut self,
        index: usize,
        shell: &mut Shell,
        now: Duration,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        let kind = self.confirm.acted(index, shell, now);
        self.try_show_notice(shell, now);
        let Some(kind) = kind else {
            return out;
        };
        match kind {
            ConfirmKind::RemoveSource(source) => {
                out.push(Action::Change(Change::RemoveSource(source)));
                let pops = shell.pages().map_or(0, |pages| {
                    pages
                        .views()
                        .iter()
                        .rev()
                        .take_while(|view| is_source_folder(&view.route, source))
                        .count()
                });
                for _ in 0..pops {
                    shell.pop_page(now);
                }
                self.sync_active_page(shell, now, &mut out);
            }
            ConfirmKind::RefreshDetails => out.push(Action::RefreshDetails),
        }
        out
    }

    /// Handles a button click on the first-start notice sheet.
    pub fn on_notice_acted(
        &mut self,
        index: usize,
        shell: &mut Shell,
        now: Duration,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(NoticeClosed { open_settings }) = self
            .notice
            .as_mut()
            .and_then(|notice| notice.acted(index, shell, now))
        {
            out.push(Action::Change(Change::NoticeSeen));
            if open_settings {
                shell.open_page(Route::Settings, now);
                self.sync_active_page(shell, now, &mut out);
            }
        }
        out
    }

    /// Handles choosing "Folder" inside the Add files sheet.
    pub fn on_add_files_choose(&mut self, strings: &Strings) -> Vec<Action> {
        match self.add_files.choose_folder() {
            Some(AddFilesAction::PickFolder) => vec![
                Action::RenderAddFiles,
                Action::PickFolder(strings.text("pick-folder-title")),
            ],
            _ => Vec::new(),
        }
    }

    /// Handles editing the source name inside the Add files sheet.
    pub fn on_add_files_name(&mut self, name: String) -> Vec<Action> {
        self.add_files.set_name(name);
        vec![Action::RenderAddFiles]
    }

    /// Handles Cancel (0) or Add (1) inside the Add files sheet.
    pub fn on_add_files_acted(
        &mut self,
        index: usize,
        shell: &mut Shell,
        now: Duration,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        if index == 0 {
            self.add_files.cancel(shell, now);
            self.try_show_notice(shell, now);
            return out;
        }
        if let Some(AddFilesAction::AddSource { name, root }) = self.add_files.submit(shell, now) {
            out.push(Action::Change(Change::AddSource { name, root }));
            out.push(Action::Show(View::Files, self.files_visit));
            self.try_show_notice(shell, now);
        } else {
            out.push(Action::RenderAddFiles);
        }
        out
    }

    /// Runs scheduled timer work: throttled library refreshes and folder-page timeouts (including covered pages).
    pub fn on_tick(&mut self, shell: &mut Shell, now: Duration, strings: &Strings) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        if self.refresh.due(now) {
            self.re_show_active(shell, &mut out);
        }
        for (&scope, slot) in &mut self.folders {
            if slot.page.next_wake().is_some_and(|wake| wake <= now) {
                if let Some(toast) = slot.page.due(now, strings) {
                    shell.show_toast(&toast, None, now);
                }
                out.push(Action::RenderFolder(Scope(scope)));
            }
        }
        out
    }

    fn poll_sheets(&mut self, shell: &mut Shell, now: Duration, out: &mut Vec<Action>) {
        if self
            .notice
            .as_mut()
            .and_then(|notice| notice.look(shell))
            .is_some()
        {
            out.push(Action::Change(Change::NoticeSeen));
            self.try_show_notice(shell, now);
        }
        self.add_files.look(shell);
    }

    fn try_show_notice(&mut self, shell: &mut Shell, now: Duration) {
        if let Some(notice) = &mut self.notice {
            notice.show_if_due(shell, now);
        }
    }

    fn open_add_files(&mut self, shell: &mut Shell, now: Duration, out: &mut Vec<Action>) {
        if self.add_files.open(shell, now) {
            out.push(Action::RenderAddFiles);
        }
    }

    fn take_visit(&mut self) -> u64 {
        let visit = self.next_visit;
        self.next_visit += 1;
        visit
    }

    fn sync_active_page(&mut self, shell: &Shell, now: Duration, out: &mut Vec<Action>) {
        let Some(pages) = shell.pages() else {
            return;
        };
        let views = pages.views();
        // Before the early return: a page that left goes while another one stays active.
        self.forget_gone_pages(&views, out);
        let current = pages.current();
        if self.active_page == Some(current) {
            return;
        }
        self.active_page = Some(current);
        let visit = self.take_visit();
        for view in views {
            if view.scope != current {
                continue;
            }
            match view.route {
                Route::Tab(Tab::Films) => self.open_titles(TitleKind::Film, current, visit, out),
                Route::Tab(Tab::Shows) => self.open_titles(TitleKind::Show, current, visit, out),
                Route::Tab(Tab::Files) => {
                    self.files_visit = visit;
                    self.files.visit(visit);
                    out.push(Action::Show(View::Files, visit));
                    out.push(Action::RenderFiles(current));
                }
                Route::Folder(key) => {
                    let Some((source, folder)) = parse_folder_route(&key) else {
                        return;
                    };
                    if let Some(slot) = self.folders.get_mut(&current.0) {
                        slot.visit = visit;
                        slot.page.visit(visit, now);
                    } else {
                        let mut page = FolderPage::new(source, folder.clone(), visit, now);
                        // Seed name, favourites, and source state before the first render.
                        if let Some(files) = &self.last_files {
                            page.files(files);
                        }
                        if let Some(states) = &self.last_states {
                            page.states(states, now);
                        }
                        self.folders.insert(
                            current.0,
                            FolderSlot {
                                source,
                                folder,
                                visit,
                                page,
                            },
                        );
                    }
                    let folder = self.folders[&current.0].folder.clone();
                    out.push(Action::Show(View::Folder { source, folder }, visit));
                    out.push(Action::RenderFolder(current));
                }
                Route::Library => {
                    self.library_visit = visit;
                    self.library.visit(visit);
                    out.push(Action::Show(View::Library, visit));
                    out.push(Action::RenderLibrary);
                }
                Route::Settings => {
                    out.push(Action::Show(View::Settings, visit));
                    out.push(Action::RenderSettings);
                }
                _ => {}
            }
        }
    }

    fn re_show_active(&mut self, shell: &Shell, out: &mut Vec<Action>) {
        let Some(pages) = shell.pages() else {
            return;
        };
        let current = pages.current();
        for view in pages.views() {
            if view.scope != current {
                continue;
            }
            match view.route {
                Route::Tab(Tab::Films) => self.refresh_titles(TitleKind::Film, out),
                Route::Tab(Tab::Shows) => self.refresh_titles(TitleKind::Show, out),
                Route::Tab(Tab::Files) => out.push(Action::Show(View::Files, self.files_visit)),
                Route::Folder(_) => {
                    if let Some(slot) = self.folders.get(&current.0) {
                        out.push(Action::Show(
                            View::Folder {
                                source: slot.source,
                                folder: slot.folder.clone(),
                            },
                            slot.visit,
                        ));
                    }
                }
                Route::Library => out.push(Action::Show(View::Library, self.library_visit)),
                _ => {}
            }
        }
    }

    fn source_name(&self, source: SourceId) -> Option<&str> {
        self.last_files
            .as_ref()?
            .sources
            .iter()
            .find(|tile| tile.id == source)
            .map(|tile| tile.name.as_str())
    }

    fn handle_message(
        &mut self,
        message: Message,
        shell: &mut Shell,
        now: Duration,
        strings: &Strings,
        out: &mut Vec<Action>,
    ) {
        let toast = match message {
            Message::ScanDone(summary) => {
                let text = if self.has_library_data {
                    self.library.scan_done(&summary, strings)
                } else {
                    scan_done_fallback(
                        &summary,
                        self.last_files.as_ref(),
                        self.last_states.as_ref(),
                        strings,
                    )
                };
                if active_scope_of(shell, &Route::Library).is_some() {
                    out.push(Action::RenderLibrary);
                }
                text
            }
            Message::SourceAdded(name) => Some(koma_ui::add_files::added_toast(&name, strings)),
            Message::SourceRemoved(name) => {
                Some(strings.format("toast-source-removed", &[("name", shortened(&name).into())]))
            }
            Message::Refreshing(count) => {
                Some(strings.format("toast-refreshing", &[("count", count.into())]))
            }
            Message::CannotRefresh => Some(strings.text("toast-cannot-refresh")),
            Message::LibraryNotSaved => Some(strings.text("toast-library-not-saved")),
            Message::CannotSave => Some(strings.text("toast-cannot-save")),
            Message::Damaged => {
                self.library.damaged();
                if active_scope_of(shell, &Route::Library).is_some() {
                    out.push(Action::RenderLibrary);
                }
                Some(strings.text("toast-damaged"))
            }
            Message::NotWatched(source) => Some(match self.source_name(source) {
                Some(name) => {
                    strings.format("toast-not-watched", &[("name", shortened(name).into())])
                }
                None => strings.text("toast-not-watched-unnamed"),
            }),
            Message::CannotPickFolder => Some(strings.text("toast-cannot-pick-folder")),
            Message::FolderRefused(reason) => Some(self.refused_toast(reason, strings)),
        };
        if let Some(toast) = toast {
            shell.show_toast(&toast, None, now);
        }
    }

    fn refused_toast(&self, reason: Refused, strings: &Strings) -> String {
        match reason {
            Refused::NotUnicode => strings.text("toast-folder-not-unicode"),
            Refused::WholeSystem => strings.text("toast-folder-whole-system"),
            Refused::InsideSource(source) => match self.source_name(source) {
                Some(name) => strings.format(
                    "toast-folder-inside-source",
                    &[("name", shortened(name).into())],
                ),
                None => strings.text("toast-folder-inside-other"),
            },
            Refused::ContainsSource(source) => match self.source_name(source) {
                Some(name) => strings.format(
                    "toast-folder-contains-source",
                    &[("name", shortened(name).into())],
                ),
                None => strings.text("toast-folder-contains-other"),
            },
            Refused::NotReadable => strings.text("toast-folder-not-readable"),
        }
    }
}

/// What follows when the films and shows of a folder page, or those of them near the visible part, have changed. Only
/// the current page raises their jobs.
fn folder_changed(scope: Scope, page: &FolderPage, current: bool, out: &mut Vec<Action>) {
    out.push(Action::RenderFolder(scope));
    out.push(Action::Want {
        scope,
        requests: page.wanted_titles(),
    });
    if current {
        out.push(Action::RaiseVisible(page.visible_titles()));
    }
}

fn active_scope_of(shell: &Shell, route: &Route) -> Option<Scope> {
    let pages = shell.pages()?;
    let current = pages.current();
    pages
        .views()
        .into_iter()
        .any(|view| view.scope == current && view.route == *route)
        .then_some(current)
}

fn source_state_of(states: Option<&SourcesNow>, source: SourceId) -> Option<SourceState> {
    states?
        .sources
        .iter()
        .find(|now| now.id == source)
        .map(|now| now.state)
}

fn is_source_folder(route: &Route, source: SourceId) -> bool {
    matches!(
        route,
        Route::Folder(key) if parse_folder_route(key).is_some_and(|(id, _)| id == source)
    )
}

fn scan_done_fallback(
    summary: &ScanSummary,
    files: Option<&FilesData>,
    states: Option<&SourcesNow>,
    strings: &Strings,
) -> Option<String> {
    let source = files?
        .sources
        .iter()
        .find(|tile| tile.id == summary.source)?;
    let connected = source_state_of(states, summary.source) == Some(SourceState::Connected);
    Some(format_scan_done(summary, &source.name, connected, strings))
}

#[cfg(test)]
mod tests;
