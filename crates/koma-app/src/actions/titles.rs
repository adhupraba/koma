//! The part of [`AppState`] for the Films and Shows pages, and for the pictures of every page of cards.
//!
//! Each change of a page asks for what the page is then missing, and each render comes before the pictures it wants, so
//! that no picture is forgotten while a model still shows it.
//!
//! Only the page that is current asks the store and raises jobs: Films and Shows share the store's slots, and the jobs
//! keep the newest wish only, so a hidden page would take the place of the one on screen. A page loses nothing by it, as
//! a visit asks for everything, and its answer raises again.
#![forbid(unsafe_code)]

use std::time::Duration;

use koma_ui::data::{TitlesCardsData, TitlesGenresData, TitlesListData};
use koma_ui::focus::{Rect, Scope};
use koma_ui::pages::PageView;
use koma_ui::shell::{Anchor, Shell};
use koma_ui::strings::Strings;
use koma_ui::titles::{TitleKind, TitlesIntent, TitlesPage};

use super::{Action, AppState};
use crate::store_thread::View;

/// The Films or the Shows page: its state, which lasts as long as the interface, and the scope that shows it now.
pub(super) struct TitlesSlot {
    page: TitlesPage,
    scope: Option<Scope>,
}

impl TitlesSlot {
    pub(super) fn new(kind: TitleKind) -> Self {
        Self {
            page: TitlesPage::new(kind, 0),
            scope: None,
        }
    }
}

impl AppState {
    /// Mutable access to the Films or Shows page view-model for `Bridge::show_titles`.
    pub fn titles_page_mut(&mut self, kind: TitleKind) -> &mut TitlesPage {
        &mut self.titles_mut(kind).page
    }

    /// The grid or list of the page `scope` has the titles from `first` up to `end` near the visible part. A page that
    /// is covered or fades out still counts: its elements are there and report a new span when the window changes.
    pub fn on_titles_visible(
        &mut self,
        scope: Scope,
        kind: TitleKind,
        first: usize,
        end: usize,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        let current = self.active_page == Some(scope);
        let Some(page) = self.shown_page(scope, kind) else {
            return out;
        };
        let change = page.visible(first, end);
        if let Some(request) = change.cards
            && current
        {
            out.push(Action::Show(
                View::TitlesCards(request),
                page.visit_number(),
            ));
        }
        render(scope, page, &mut out);
        if current {
            out.push(Action::RaiseVisible(change.items));
        }
        out
    }

    /// Handles an activated element on the Films or Shows page.
    pub fn on_titles_chosen(
        &mut self,
        scope: Scope,
        kind: TitleKind,
        node: &str,
        shell: &mut Shell,
        now: Duration,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.poll_sheets(shell, now, &mut out);
        let current = self.active_page == Some(scope);
        let Some(page) = self.shown_page(scope, kind) else {
            return out;
        };
        match page.chosen(node) {
            Some(TitlesIntent::SetView(mode)) => {
                if page.set_view(mode) {
                    render(scope, page, &mut out);
                }
            }
            Some(TitlesIntent::ClearFilters) => {
                page.clear_filters();
                if current {
                    drain(page, &mut out);
                }
                out.push(Action::RenderTitles { scope, kind });
            }
            Some(TitlesIntent::AddFiles) => self.open_add_files(shell, now, &mut out),
            // The detail pages come later.
            Some(TitlesIntent::Activate(_)) | None => {}
        }
        out
    }

    /// Opens the sort menu of the Films or Shows page below the button at `anchor`.
    pub fn on_titles_open_sort(
        &mut self,
        scope: Scope,
        kind: TitleKind,
        anchor: Rect,
        shell: &mut Shell,
        now: Duration,
        strings: &Strings,
    ) {
        let Some(page) = self.shown_page(scope, kind) else {
            return;
        };
        let anchor = Anchor {
            rect: anchor,
            at_right: true,
        };
        let menu = shell.open_menu(page.menu_items(strings), anchor, now);
        self.sort_menu = Some((menu, kind));
    }

    /// The window is on a screen of another scale: every page that still wants pictures wants them at the new size.
    #[must_use]
    pub fn on_scale_changed(&self) -> Vec<Action> {
        let mut out = Vec::new();
        for slot in [&self.films, &self.shows] {
            if let Some(scope) = slot.scope {
                render(scope, &slot.page, &mut out);
            }
        }
        for (&scope, slot) in &self.folders {
            let scope = Scope(scope);
            out.push(Action::RenderFolder(scope));
            out.push(Action::Want {
                scope,
                requests: slot.page.wanted_titles(),
            });
        }
        out
    }

    /// A choice in the sort menu; one of another menu is left alone.
    pub(super) fn sort_chosen(
        &mut self,
        menu: Scope,
        token: i32,
        shell: &mut Shell,
        strings: &Strings,
        out: &mut Vec<Action>,
    ) {
        let Some((ours, kind)) = self.sort_menu else {
            return;
        };
        if ours != menu {
            return;
        }
        let active = self.active_page;
        let slot = self.titles_mut(kind);
        if let Some(choice) = slot.page.menu_choice(token) {
            slot.page.apply(choice);
        }
        // An order keeps the menu open and moves the tick; a closed menu ignores this.
        shell.refresh_menu(menu, slot.page.menu_items(strings));
        if let Some(scope) = slot.scope {
            if active == Some(scope) {
                drain(&mut slot.page, out);
            }
            out.push(Action::RenderTitles { scope, kind });
        }
    }

    /// The store's answers for the two pages. A page takes what is for its visit and request, also while no scope shows
    /// it.
    pub(super) fn titles_data(
        &mut self,
        mut list: Option<TitlesListData>,
        mut genres: Option<TitlesGenresData>,
        mut cards: Option<TitlesCardsData>,
        shell: &mut Shell,
        strings: &Strings,
        out: &mut Vec<Action>,
    ) {
        let sort_menu = self.sort_menu;
        let active = self.active_page;
        for kind in [TitleKind::Film, TitleKind::Show] {
            let slot = self.titles_mut(kind);
            let page = &mut slot.page;
            let listed = list
                .take_if(|data| data.kind == kind)
                .is_some_and(|data| page.list(data));
            let named = genres
                .take_if(|data| data.kind == kind)
                .is_some_and(|data| page.genres(data));
            let carded = cards
                .take_if(|data| data.kind == kind)
                .is_some_and(|data| page.cards(data));
            // A genre's token is its place in the list, so an open menu must show the new one.
            if named
                && let Some((menu, of)) = sort_menu
                && of == kind
            {
                shell.refresh_menu(menu, page.menu_items(strings));
            }
            let Some(scope) = slot.scope else {
                continue;
            };
            if !(listed || named || carded) {
                continue;
            }
            let current = active == Some(scope);
            if current {
                drain(page, out);
            }
            render(scope, page, out);
            if listed && current {
                out.push(Action::RaiseVisible(page.visible_items()));
            }
        }
    }

    /// The active page is the Films or the Shows page `scope`, new or uncovered.
    pub(super) fn open_titles(
        &mut self,
        kind: TitleKind,
        scope: Scope,
        visit: u64,
        out: &mut Vec<Action>,
    ) {
        let slot = self.titles_mut(kind);
        let old = slot.scope.replace(scope);
        if old != Some(scope) {
            // The elements of a new page are not there yet; the span of the page before is not theirs.
            slot.page.visible(0, 0);
        }
        // Also for an uncovered page: both pages share the store's slots, so a request of this one may be lost.
        slot.page.visit(visit);
        drain(&mut slot.page, out);
        render(scope, &slot.page, out);
        // The page this one takes the place of may still fade, but it draws the same models.
        if let Some(old) = old.filter(|old| *old != scope) {
            out.push(Action::Want {
                scope: old,
                requests: Vec::new(),
            });
        }
    }

    /// The library has changed under the active Films or Shows page.
    pub(super) fn refresh_titles(&mut self, kind: TitleKind, out: &mut Vec<Action>) {
        let page = &mut self.titles_mut(kind).page;
        page.refresh();
        drain(page, out);
    }

    /// Forgets the pages that are not among `views`, which holds the covered and leaving ones too.
    pub(super) fn forget_gone_pages(&mut self, views: &[PageView], out: &mut Vec<Action>) {
        let gone = |scope: Scope| !views.iter().any(|view| view.scope == scope);
        self.folders.retain(|&scope, _| {
            let scope = Scope(scope);
            let left = gone(scope);
            if left {
                out.push(Action::ForgetPictures {
                    scope,
                    titles: None,
                });
            }
            !left
        });
        for kind in [TitleKind::Film, TitleKind::Show] {
            if let Some(scope) = self.titles_mut(kind).scope.take_if(|scope| gone(*scope)) {
                out.push(Action::ForgetPictures {
                    scope,
                    titles: Some(kind),
                });
            }
        }
    }

    fn titles_mut(&mut self, kind: TitleKind) -> &mut TitlesSlot {
        match kind {
            TitleKind::Film => &mut self.films,
            TitleKind::Show => &mut self.shows,
        }
    }

    /// The page of `kind`, if `scope` is the one that shows it.
    fn shown_page(&mut self, scope: Scope, kind: TitleKind) -> Option<&mut TitlesPage> {
        let slot = self.titles_mut(kind);
        (slot.scope == Some(scope)).then_some(&mut slot.page)
    }
}

/// Asks the store for what the page is missing. It asks once for each need, so this follows every change of a page.
fn drain(page: &mut TitlesPage, out: &mut Vec<Action>) {
    let visit = page.visit_number();
    if let Some(request) = page.needs_list() {
        out.push(Action::Show(View::TitlesList(request), visit));
    }
    if let Some(request) = page.needs_cards() {
        out.push(Action::Show(View::TitlesCards(request), visit));
    }
    if let Some(request) = page.needs_genres() {
        out.push(Action::Show(View::TitlesGenres(request), visit));
    }
}

/// Draws the page and then names the pictures its cards want.
fn render(scope: Scope, page: &TitlesPage, out: &mut Vec<Action>) {
    out.push(Action::RenderTitles {
        scope,
        kind: page.kind(),
    });
    out.push(Action::Want {
        scope,
        requests: page.wanted(),
    });
}
