//! The Files page and folder pages of the gallery, with made-up sources in every state.

use super::bind::Bridge;
use super::{Strings, ui};
use koma_core::{ItemId, ScanNow, SourceId, SourceNow, SourceState, SourcesNow, VPath};
use koma_ui::data::{
    FilesData, FolderData, FolderListing, SourceKind, SourceTile, TitleRow, VideoRow,
};
use koma_ui::files::{FilesIntent, FilesPage, FolderPage};
use koma_ui::focus::Scope;
use koma_ui::nav::{Route, Tab};
use slint::{Global, Timer};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Source number, name, video files, state, scan and whether it is checked every hour.
const SOURCES: [(i64, &str, u32, SourceState, ScanNow, bool); 6] = [
    (
        1,
        "This computer",
        31,
        SourceState::Connected,
        ScanNow::No,
        true,
    ),
    (
        2,
        "Living room NAS",
        10_000,
        SourceState::Connected,
        ScanNow::No,
        false,
    ),
    (
        3,
        "Concerts",
        12,
        SourceState::Connected,
        ScanNow::Runs,
        false,
    ),
    (4, "Travel drive", 58, SourceState::Away, ScanNow::No, false),
    (5, "Films", 37, SourceState::Empty, ScanNow::No, false),
    (
        6,
        "New folder",
        0,
        SourceState::Checking,
        ScanNow::No,
        false,
    ),
];

/// The folder that a button of the gallery opens: the source and the folder in it.
fn demo(name: &str) -> Option<(i64, &'static str)> {
    Some(match name {
        "folder" => (2, ""),
        "hourly" => (1, ""),
        "deep" => (2, "Films/Noir/Restored/1950s"),
        "looking" => (6, ""),
        "away" => (4, ""),
        "no-files" => (5, ""),
        "empty" => (2, "Home video"),
        "long" => (2, "Recordings"),
        "no-answer" => (2, "Camera card"),
        _ => return None,
    })
}

struct State {
    files: FilesPage,
    folders: HashMap<i32, FolderPage>,
    favourites: BTreeSet<(i64, String)>,
    no_sources: bool,
    visit: u64,
    start: Instant,
}

impl State {
    fn files_data(&mut self) -> FilesData {
        let sources = SOURCES.iter().filter(|_| !self.no_sources);
        let favourites = self.favourites.iter().filter(|_| !self.no_sources);
        FilesData {
            visit: self.visit,
            sources: sources
                .map(|&(id, name, items, ..)| SourceTile {
                    id: SourceId(id),
                    kind: SourceKind::Local,
                    name: name.to_owned(),
                    items,
                })
                .collect(),
            favourites: favourites
                .filter_map(|(source, path)| VPath::new(SourceId(*source), path.as_str()).ok())
                .collect(),
        }
    }

    /// The page of a folder with everything that the library would answer.
    fn folder(&mut self, source: SourceId, folder: Option<VPath>) -> FolderPage {
        let path = folder.as_ref().map_or("", VPath::path).to_owned();
        let mut page = FolderPage::new(source, folder, self.visit, self.start.elapsed());
        page.files(&self.files_data());
        page.states(&now(), self.start.elapsed());
        // Nothing is known of a source that was not looked at, and nothing of a folder whose disk hangs.
        if source.0 == 6 || path == "Camera card" {
            return page;
        }
        let below = |name: &str| {
            let path = if path.is_empty() {
                name.to_owned()
            } else {
                format!("{path}/{name}")
            };
            VPath::new(source, path).ok()
        };
        let (folders, titles, videos): (&[&str], usize, usize) = match path.as_str() {
            "Home video" => (&[], 0, 0),
            "Recordings" => (&[], 0, 10_000),
            "" => (
                &[
                    "Films",
                    "Shows",
                    "Animation",
                    "Concert films",
                    "Home video",
                    "Recordings",
                ],
                4,
                2,
            ),
            _ => (&[], 8, 0),
        };
        let names = [
            "The Lantern Keeper",
            "Low Tide Signals",
            "Orchard of Glass",
            "North of Nowhere",
        ];
        let titles = (0..titles).zip(names.iter().cycle()).zip(2018..);
        page.data(FolderData {
            visit: self.visit,
            folders: Vec::new(),
            titles: titles
                .map(|((index, title), year)| TitleRow {
                    item: ItemId(index.try_into().unwrap_or_default()),
                    title: (*title).to_owned(),
                    year: Some(year),
                })
                .collect(),
            videos: (0..videos)
                .filter_map(|index| {
                    Some(VideoRow {
                        path: below(&format!("Holiday {} – beach.mp4", 2019 + index))?,
                        item: ItemId(1000),
                    })
                })
                .collect(),
        });
        page.listing(FolderListing {
            visit: self.visit,
            folders: folders.iter().filter_map(|name| below(name)).collect(),
        });
        page
    }
}

fn now() -> SourcesNow {
    let sources = SOURCES
        .iter()
        .map(|&(id, _, _, state, scan, hourly)| SourceNow {
            id: SourceId(id),
            state,
            scan,
            hourly,
        });
    SourcesNow {
        revision: 1,
        sources: sources.collect(),
    }
}

/// The scope of the page that is current.
fn current(bridge: &Bridge) -> Scope {
    bridge
        .update(|shell, _| shell.pages().map(koma_ui::pages::Pages::current))
        .unwrap_or(Scope(0))
}

#[derive(Clone)]
struct Demo {
    bridge: Bridge,
    state: Rc<RefCell<State>>,
}

impl Demo {
    fn show_files(&self, scope: Scope) {
        let state = &mut *self.state.borrow_mut();
        let data = state.files_data();
        state.files.data(data);
        self.bridge
            .show_files(scope, &mut state.files, &Strings::english());
    }

    fn open(&self, source: SourceId, folder: Option<VPath>) {
        let key = format!("{}/{}", source.0, folder.as_ref().map_or("", VPath::path));
        self.bridge
            .update(|shell, now| shell.open_page(Route::Folder(key), now));
        let scope = current(&self.bridge);
        let state = &mut *self.state.borrow_mut();
        let mut page = state.folder(source, folder);
        self.bridge
            .show_folder(scope, &mut page, &Strings::english());
        if let Some(at) = page.next_wake() {
            let demo = self.clone();
            let wait = at.saturating_sub(state.start.elapsed());
            Timer::single_shot(wait, move || demo.wake(scope));
        }
        state.folders.insert(scope.0, page);
    }

    fn chosen(&self, scope: Scope, node: &str) {
        let intent = {
            let state = &mut *self.state.borrow_mut();
            let elapsed = state.start.elapsed();
            match state.folders.get_mut(&scope.0) {
                Some(page) => page.chosen(node, elapsed),
                None => state.files.chosen(node),
            }
        };
        let toast = |text: &str| {
            self.bridge
                .update(|shell, now| shell.show_toast(text, None, now));
        };
        match intent {
            Some(FilesIntent::AddFiles) => {
                self.bridge
                    .update(|shell, now| shell.open_sheet("Add files", now));
            }
            Some(FilesIntent::OpenSource(source)) => self.open(source, None),
            Some(FilesIntent::OpenFolder(folder)) => self.open(folder.source(), Some(folder)),
            Some(FilesIntent::Favourite(folder, on)) => self.favourite(scope, &folder, on),
            Some(FilesIntent::TryAgain(_)) => {
                let demo = self.clone();
                Timer::single_shot(Duration::from_secs(3), move || demo.wake(scope));
            }
            Some(FilesIntent::RemoveSource(_)) => toast("The app asks before it removes this"),
            None => {}
        }
    }

    fn favourite(&self, scope: Scope, folder: &VPath, on: bool) {
        let state = &mut *self.state.borrow_mut();
        let entry = (folder.source().0, folder.path().to_owned());
        if on {
            state.favourites.insert(entry);
        } else {
            state.favourites.remove(&entry);
        }
        let data = state.files_data();
        state.files.data(data.clone());
        if let Some(page) = state.folders.get_mut(&scope.0) {
            page.files(&data);
            self.bridge.show_folder(scope, page, &Strings::english());
        }
    }

    /// Ends the waits of a folder page that are over.
    fn wake(&self, scope: Scope) {
        let text = {
            let state = &mut *self.state.borrow_mut();
            let elapsed = state.start.elapsed();
            let Some(page) = state.folders.get_mut(&scope.0) else {
                return;
            };
            let text = page.due(elapsed, &Strings::english());
            self.bridge.show_folder(scope, page, &Strings::english());
            text
        };
        if let Some(text) = text {
            self.bridge
                .update(|shell, now| shell.show_toast(&text, None, now));
        }
    }
}

/// Fills the Files page and answers what is chosen on these pages.
pub fn connect(window: &ui::AppWindow, bridge: &Bridge) {
    let mut files = FilesPage::new(1);
    files.states(&now());
    let demo = Demo {
        bridge: bridge.clone(),
        state: Rc::new(RefCell::new(State {
            files,
            folders: HashMap::new(),
            favourites: [(2, "Concert films"), (2, "Animation"), (1, "Downloads")]
                .map(|(source, path)| (source, path.to_owned()))
                .into(),
            no_sources: false,
            visit: 1,
            start: Instant::now(),
        })),
    };
    demo.show_files(Scope(0));
    let chosen = demo.clone();
    ui::FilesBridge::get(window).on_chosen(move |scope, node| {
        chosen.chosen(Scope(scope), &node);
    });
    ui::Gallery::get(window).on_open_demo(move |name| {
        if let Some((source, path)) = self::demo(&name) {
            let source = SourceId(source);
            demo.open(source, VPath::new(source, path).ok());
            return;
        }
        demo.state.borrow_mut().no_sources = name == "files-none";
        demo.bridge
            .update(|shell, now| shell.open_tab(Tab::Files, now));
        demo.show_files(current(&demo.bridge));
    });
}
