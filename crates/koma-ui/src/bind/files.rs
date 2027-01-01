//! Puts what the Files page and the folder pages show into the window. It decides nothing: see `files.rs`.
#![forbid(unsafe_code)]

use super::titles::TitleModel;
use super::{Bridge, number};
use crate::data::PictureRequest;
use crate::files::{FilesPage, FilesView, FolderEntry, FolderPage, FolderView, VideoEntry};
use crate::focus::Scope;
use crate::strings::Strings;
use crate::ui;
use slint::{Color, Global, Model, ModelRc, VecModel};
use std::rc::Rc;

/// The state of one folder page, in a model that stays while the page does.
type FolderModel = Rc<VecModel<ui::FolderState>>;

/// What the window holds of one folder page.
#[derive(Default)]
pub(super) struct Folder {
    model: FolderModel,
    /// The lists that the model has the rows of. They are made into rows again only when they differ.
    lists: Lists,
    /// The poster cards of the films and shows, and the pictures they ask for.
    pub(super) titles: TitleModel,
}

#[derive(Default)]
struct Lists {
    folders: Option<Rc<Vec<FolderEntry>>>,
    videos: Option<Rc<Vec<VideoEntry>>>,
}

impl Bridge {
    /// Shows the Files page, whose focus scope is `scope`. The focus stays with the entry it is on.
    pub fn show_files(&self, scope: Scope, page: &mut FilesPage, strings: &Strings) {
        let focused = self.focused_in(scope);
        let (view, moved) = page.show(strings, focused.as_deref());
        if let Some(window) = self.0.window.upgrade() {
            let bridge = ui::FilesBridge::get(&window);
            bridge.set_files(files_state(view, &bridge.get_files()));
        }
        self.move_focus_to(scope, moved);
    }

    /// Shows the folder page whose focus scope is `scope`. The focus stays with the entry it is on. Call it as soon as
    /// the page is open, also when nothing is known yet: a page without an element gives the focus to none. `image`
    /// gives the picture that is already loaded for a request, if any; it never asks the pictures service for one.
    pub fn show_folder(
        &self,
        scope: Scope,
        page: &mut FolderPage,
        strings: &Strings,
        image: impl Fn(&PictureRequest) -> Option<slint::Image>,
    ) {
        self.show_folder_in(scope, page, strings, &image);
    }

    fn show_folder_in(
        &self,
        scope: Scope,
        page: &mut FolderPage,
        strings: &Strings,
        image: &dyn Fn(&PictureRequest) -> Option<slint::Image>,
    ) {
        let focused = self.focused_in(scope);
        let (view, moved) = page.show(strings, focused.as_deref());
        let start = view.start.clone();
        let window = self.0.window.upgrade();
        let velvet = window.map_or_else(Color::default, |window| {
            ui::Palette::get(&window).get_velvet()
        });
        {
            let mut folders = self.0.folders.borrow_mut();
            let folder = folders.entry(scope.0).or_default();
            let cells = folder.titles.show(&view.title_cells, velvet, image);
            let shown = folder.model.row_data(0);
            let mut state = folder_state(view, shown.as_ref(), &mut folder.lists);
            state.title_cells = cells;
            if shown.is_none() {
                folder.model.push(state);
            } else if shown.as_ref() != Some(&state) {
                folder.model.set_row_data(0, state);
            }
        }
        self.update(|shell, _| shell.prefer(scope, &start));
        self.move_focus_to(scope, moved);
    }

    pub(super) fn connect_files(&self, window: &ui::AppWindow) {
        let bridge = self.clone();
        ui::FilesBridge::get(window)
            .on_folder(move |scope| ModelRc::from(bridge.folder_model(scope)));
    }

    fn folder_model(&self, scope: i32) -> FolderModel {
        let mut folders = self.0.folders.borrow_mut();
        folders.entry(scope).or_default().model.clone()
    }

    pub(super) fn focused_in(&self, scope: Scope) -> Option<String> {
        self.0.shell.borrow().focused_in(scope).map(str::to_owned)
    }

    pub(super) fn move_focus_to(&self, scope: Scope, moved: Option<(String, String)>) {
        if let Some((from, to)) = moved {
            self.update(|shell, _| shell.renamed(scope, &from, &to));
        }
    }
}

/// Makes a model hold `rows`: the one that is shown if it can, so that its elements stay. Only the rows that differ are
/// drawn again.
pub(super) fn keep<T: Clone + PartialEq + 'static>(shown: &ModelRc<T>, rows: Vec<T>) -> ModelRc<T> {
    let Some(model) = shown.as_any().downcast_ref::<VecModel<T>>() else {
        return ModelRc::new(VecModel::from(rows));
    };
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for (index, row) in rows.into_iter().enumerate() {
        if index >= model.row_count() {
            model.push(row);
        } else if model.row_data(index).as_ref() != Some(&row) {
            model.set_row_data(index, row);
        }
    }
    shown.clone()
}

/// The model of a list: as it is while the list is the one it was made from, else with the rows of the new one.
pub(super) fn rows<E, T: Clone + PartialEq + 'static>(
    list: Rc<Vec<E>>,
    made_from: &mut Option<Rc<Vec<E>>>,
    shown: &ModelRc<T>,
    row: impl Fn(&E) -> T,
) -> ModelRc<T> {
    if made_from
        .as_ref()
        .is_some_and(|made| Rc::ptr_eq(made, &list))
    {
        return shown.clone();
    }
    let kept = keep(shown, list.iter().map(row).collect());
    *made_from = Some(list);
    kept
}

fn folder_cell(folder: &FolderEntry) -> ui::FolderCell {
    ui::FolderCell {
        name: folder.name.as_str().into(),
    }
}

fn files_state(view: FilesView, shown: &ui::FilesState) -> ui::FilesState {
    let sources = view.sources.into_iter().map(|source| ui::SourceCell {
        name: source.name.into(),
        status: source.status.into(),
        lit: source.lit,
        away: source.away,
    });
    ui::FilesState {
        count: view.count.into(),
        no_sources: view.no_sources,
        sources: keep(&shown.sources, sources.collect()),
        favourites: keep(
            &shown.favourites,
            view.favourites.iter().map(folder_cell).collect(),
        ),
    }
}

fn folder_state(
    view: FolderView,
    shown: Option<&ui::FolderState>,
    made_from: &mut Lists,
) -> ui::FolderState {
    let shown = shown.cloned().unwrap_or_default();
    let crumbs = view.crumbs.into_iter().map(|crumb| ui::CrumbCell {
        text: crumb.text.into(),
        opens: crumb.opens,
        current: crumb.current,
    });
    let has_note = view.note.is_some();
    let note = view.note.unwrap_or_default();
    ui::FolderState {
        name: view.name.into(),
        can_favourite: view.favourite.is_some(),
        favourite: view.favourite == Some(true),
        crumbs: keep(&shown.crumbs, crumbs.collect()),
        hourly: view.hourly,
        note: has_note,
        note_title: note.title.into(),
        note_body: note.body.into(),
        prohibited: note.prohibited,
        actions: note.actions,
        folders: rows(
            view.folders,
            &mut made_from.folders,
            &shown.folders,
            folder_cell,
        ),
        titles_count: number(view.titles_count),
        title_cells: shown.title_cells.clone(),
        videos: rows(view.videos, &mut made_from.videos, &shown.videos, |video| {
            ui::VideoCell {
                name: video.name.as_str().into(),
            }
        }),
    }
}
