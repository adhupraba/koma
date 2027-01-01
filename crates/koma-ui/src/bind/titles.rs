//! Puts what the Films and Shows pages show into the window. It decides nothing: see `titles.rs`.
#![forbid(unsafe_code)]

use super::files::keep;
use super::{Bridge, number};
use crate::data::PictureRequest;
use crate::focus::Scope;
use crate::strings::Strings;
use crate::titles::{TitleCell, TitleKind, TitleState, TitlesPage, TitlesView};
use crate::ui;
use slint::{Color, Global, Model, ModelRc, VecModel};
use std::rc::Rc;

/// The states of the two tabs, in models that stay while the bridge does.
#[derive(Default)]
pub(super) struct Titles {
    pub(super) films: TitleModel,
    pub(super) shows: TitleModel,
}

/// The poster cards that the window holds for one page: the Films tab, the Shows tab or a folder.
#[derive(Default)]
pub(super) struct TitleModel {
    pub(super) cells: Rc<VecModel<ui::TitleCardCell>>,
    /// The picture requested for each row of the cells model, in the same order.
    pub(super) requests: Vec<Option<PictureRequest>>,
}

impl TitleModel {
    /// Makes the model hold the rows of these cards, each with the picture that `image` has for it, and gives the model.
    pub(super) fn show(
        &mut self,
        cells: &[TitleCell],
        velvet: Color,
        image: &dyn Fn(&PictureRequest) -> Option<slint::Image>,
    ) -> ModelRc<ui::TitleCardCell> {
        let mut rows = Vec::with_capacity(cells.len());
        let mut requests = Vec::with_capacity(cells.len());
        for cell in cells {
            let request = cell.picture.clone();
            let source = request.as_ref().and_then(image).unwrap_or_default();
            rows.push(title_card_cell(cell, source, velvet));
            requests.push(request);
        }
        self.requests = requests;
        keep(&ModelRc::from(self.cells.clone()), rows)
    }

    /// Puts each picture into the rows that asked for its key and size.
    fn apply(&self, pictures: &[(PictureRequest, slint::Image)]) {
        for (index, request) in self.requests.iter().enumerate() {
            let Some(request) = request else {
                continue;
            };
            let Some((_, image)) = pictures
                .iter()
                .find(|(each, _)| each.key == request.key && each.size == request.size)
            else {
                continue;
            };
            let Some(mut cell) = self.cells.row_data(index) else {
                continue;
            };
            cell.source = image.clone();
            self.cells.set_row_data(index, cell);
        }
    }
}

impl Titles {
    fn model_mut(&mut self, kind: TitleKind) -> &mut TitleModel {
        match kind {
            TitleKind::Film => &mut self.films,
            TitleKind::Show => &mut self.shows,
        }
    }
}

impl Bridge {
    /// Shows the Films or Shows page whose focus scope is `scope`. The focus stays with the entry it is on. `image`
    /// gives the picture that is already loaded for a request, if any; it never asks the pictures service for one.
    pub fn show_titles(
        &self,
        scope: Scope,
        kind: TitleKind,
        page: &mut TitlesPage,
        strings: &Strings,
        image: impl Fn(&PictureRequest) -> Option<slint::Image>,
    ) {
        self.show_titles_in(scope, kind, page, strings, &image);
    }

    fn show_titles_in(
        &self,
        scope: Scope,
        kind: TitleKind,
        page: &mut TitlesPage,
        strings: &Strings,
        image: &dyn Fn(&PictureRequest) -> Option<slint::Image>,
    ) {
        let focused = self.focused_in(scope);
        let (view, moved) = page.show(strings, focused.as_deref());
        if let Some(window) = self.0.window.upgrade() {
            let TitlesView {
                count,
                sort_label,
                grid,
                total,
                cells,
                note,
            } = view;
            let velvet = ui::Palette::get(&window).get_velvet();
            let cells = {
                let mut titles = self.0.titles.borrow_mut();
                titles.model_mut(kind).show(&cells, velvet, image)
            };
            let (has_note, note_title, note_body, note_clear, note_add) = match note {
                Some(note) => (
                    true,
                    note.title,
                    note.body,
                    note.clear_filters,
                    note.add_files,
                ),
                None => (false, String::new(), String::new(), false, false),
            };
            let state = ui::TitlesState {
                count: count.into(),
                sort_label: sort_label.into(),
                grid,
                total: number(total),
                note: has_note,
                note_title: note_title.into(),
                note_body: note_body.into(),
                note_clear_filters: note_clear,
                note_add_files: note_add,
                cells,
            };
            let bridge = ui::TitlesBridge::get(&window);
            match kind {
                TitleKind::Film => bridge.set_films(state),
                TitleKind::Show => bridge.set_shows(state),
            }
        }
        self.move_focus_to(scope, moved);
    }

    /// Puts the pictures that have arrived into the rows that asked for them, of the Films and Shows pages and of the
    /// folder pages. Rows match a picture by its key and size, so titles that share a poster key all receive it.
    /// Requests that match no row, and repeated requests, are ignored; every other field of a row stays.
    pub fn apply_pictures(&self, pictures: &[(PictureRequest, slint::Image)]) {
        let titles = self.0.titles.borrow();
        let folders = self.0.folders.borrow();
        let tabs = [&titles.films, &titles.shows];
        let folders = folders.values().map(|folder| &folder.titles);
        for model in tabs.into_iter().chain(folders) {
            model.apply(pictures);
        }
    }

    /// Empties one tab's cells, requests and state back to the default of a page that is looking for its first list.
    pub fn clear_titles(&self, kind: TitleKind) {
        let cells = {
            let mut titles = self.0.titles.borrow_mut();
            let model = titles.model_mut(kind);
            model.cells.clear();
            model.requests.clear();
            ModelRc::from(model.cells.clone())
        };
        if let Some(window) = self.0.window.upgrade() {
            let strings = ui::Strings::get(&window);
            let state = ui::TitlesState {
                count: "".into(),
                sort_label: strings.get_sort_added(),
                grid: true,
                total: 0,
                note: true,
                note_title: "".into(),
                note_body: strings.get_titles_looking(),
                note_clear_filters: false,
                note_add_files: false,
                cells,
            };
            let bridge = ui::TitlesBridge::get(&window);
            match kind {
                TitleKind::Film => bridge.set_films(state),
                TitleKind::Show => bridge.set_shows(state),
            }
        }
    }

    /// Drops the pictures of a page that has gone: a folder page by its scope, or a tab's titles when none of its pages
    /// remains.
    pub fn clear_pictures(&self, scope: Scope, titles: Option<TitleKind>) {
        if let Some(kind) = titles {
            self.clear_titles(kind);
        } else {
            self.0.folders.borrow_mut().remove(&scope.0);
        }
    }
}

fn title_card_cell(cell: &TitleCell, source: slint::Image, velvet: Color) -> ui::TitleCardCell {
    let (state, lit) = if cell.loaded {
        match cell.state {
            TitleState::Unwatched => (ui::TitleStateUi::Unwatched, 0),
            TitleState::InProgress(lit) => (ui::TitleStateUi::InProgress, i32::from(lit)),
            TitleState::Watched => (ui::TitleStateUi::Watched, 0),
        }
    } else {
        (ui::TitleStateUi::Loading, 0)
    };
    let placeholder = cell.placeholder.map_or(velvet, |color| {
        Color::from_rgb_u8(color[0], color[1], color[2])
    });
    ui::TitleCardCell {
        title: cell.title.as_str().into(),
        line: cell.line.as_str().into(),
        genres: cell.genres.as_str().into(),
        year: cell.year.as_str().into(),
        length: cell.length.as_str().into(),
        score: cell.score.as_str().into(),
        state,
        lit,
        source,
        placeholder,
        description: cell.description.as_str().into(),
    }
}
