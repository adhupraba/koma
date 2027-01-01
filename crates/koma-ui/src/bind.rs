//! Connects the shell to the generated Slint code: passes events on and shows the shell's state. It decides nothing.
#![forbid(unsafe_code)]

use crate::chrome::{self, CaptionStyle, WindowButton};
use crate::confirm::ConfirmPrompt;
use crate::focus::{
    Direction, List, Node, Point, Rect, Scope, Size, Target, WINDOW,
    list::{self, Row as Shelf},
};
use crate::input::{Command, Key, Modifiers};
use crate::nav::{Route, Tab};
use crate::overlay::{Item, ItemKind, Menu, Phase, Row, Timings, Toast, Tooltip, place};
use crate::pages::{self, PageView, Place};
use crate::restore::RestoreView;
use crate::scroll::{self, Bar};
use crate::shell::{Anchor, BAR, Event, KeyUse, MainMenu, Shell, row_id};
use crate::strings::Strings;
use crate::ui;
use slint::platform::{Key as SlintKey, PointerEventButton};
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::time::Duration;

#[path = "bind/files.rs"]
mod files;
#[path = "bind/pages.rs"]
mod pages_bind;
#[path = "bind/player.rs"]
mod player;
#[path = "bind/titles.rs"]
mod titles;
pub use pages_bind::{show_add_files, show_library, show_settings};

/// A window with its shell. Dropping it leaves the window working: the window's callbacks keep it alive.
#[derive(Clone)]
pub struct Bridge(Rc<Inner>);

struct Inner {
    window: slint::Weak<ui::AppWindow>,
    shell: RefCell<Shell>,
    /// The time since any fixed moment.
    clock: Box<dyn Fn() -> Duration>,
    events: Box<dyn Fn(Event)>,
    /// Runs until the shell has something to do.
    timer: Timer,
    pages: Rc<VecModel<ui::PageState>>,
    sheets: Rc<VecModel<ui::SheetState>>,
    menus: Rc<VecModel<ui::MenuState>>,
    toasts: Rc<VecModel<ui::ToastState>>,
    tooltips: Rc<VecModel<ui::TooltipState>>,
    /// The state of each folder page, by its scope.
    folders: RefCell<HashMap<i32, files::Folder>>,
    /// The states of the Films and Shows pages.
    titles: RefCell<titles::Titles>,
}

impl Bridge {
    /// Connects a window. `clock` gives the time since any fixed moment; `events` gets what the shell leaves to its
    /// owner, and may use the bridge.
    #[must_use]
    pub fn new(
        window: &ui::AppWindow,
        clock: impl Fn() -> Duration + 'static,
        events: impl Fn(Event) + 'static,
    ) -> Self {
        let bridge = Self(Rc::new(Inner {
            window: window.as_weak(),
            shell: RefCell::new(Shell::new(timings(window), page_timings(window))),
            clock: Box::new(clock),
            events: Box::new(events),
            timer: Timer::default(),
            pages: Rc::default(),
            sheets: Rc::default(),
            menus: Rc::default(),
            toasts: Rc::default(),
            tooltips: Rc::default(),
            folders: RefCell::default(),
            titles: RefCell::default(),
        }));
        connect_window(window);
        let pages = ui::PageBridge::get(window);
        pages.set_bar_scope(BAR.0);
        pages.set_pages(ModelRc::from(bridge.0.pages.clone()));
        let overlays = ui::OverlayBridge::get(window);
        overlays.set_sheets(ModelRc::from(bridge.0.sheets.clone()));
        overlays.set_menus(ModelRc::from(bridge.0.menus.clone()));
        overlays.set_toasts(ModelRc::from(bridge.0.toasts.clone()));
        overlays.set_tooltips(ModelRc::from(bridge.0.tooltips.clone()));
        bridge.connect_focus(window);
        bridge.connect_lists(window);
        bridge.connect_pages(window);
        bridge.connect_overlays(window);
        bridge.connect_files(window);
        bridge.connect_player(window);
        bridge
    }

    /// Changes the shell, given the time, and shows the result.
    pub fn update<R>(&self, change: impl FnOnce(&mut Shell, Duration) -> R) -> R {
        let now = (self.0.clock)();
        let result = change(&mut self.0.shell.borrow_mut(), now);
        self.show(now);
        result
    }

    /// Turns all motion off or on; see [`reduced`](crate::shell::reduced). What moves finishes at once.
    pub fn set_reduced_motion(&self, reduced: bool) {
        if let Some(window) = self.0.window.upgrade() {
            ui::Motion::get(&window).set_reduced(reduced);
            let (timings, pages) = (timings(&window), page_timings(&window));
            self.update(|shell, _| shell.set_timings(timings, pages));
        }
    }

    /// Passes an event on after a change of the shell that may have given one.
    fn change(&self, change: impl FnOnce(&mut Shell, Duration) -> Option<Event>) {
        if let Some(event) = self.update(change) {
            (self.0.events)(event);
        }
    }

    fn connect_focus(&self, window: &ui::AppWindow) {
        let focus = ui::FocusBridge::get(window);
        let bridge = self.clone();
        focus.on_active(move |scope, _| bridge.0.shell.borrow().is_active(Scope(scope)));
        let bridge = self.clone();
        focus.on_leaving(move |scope| {
            let shell = bridge.0.shell.borrow();
            shell.overlays().is_leaving(Scope(scope))
        });
        let bridge = self.clone();
        focus.on_report(move |scope, id, x, y, width, height| {
            let node = Node {
                scope: Scope(scope),
                id: id.into(),
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
            };
            bridge.0.shell.borrow_mut().report(node);
        });
        let bridge = self.clone();
        focus.on_resolve(move || bridge.update(|shell, _| shell.resolve()));
        let bridge = self.clone();
        focus.on_gained(move |scope, id, keys| {
            bridge.update(|shell, _| shell.gained(Scope(scope), &id, key_use(keys)));
        });
        let bridge = self.clone();
        focus.on_pressed(move |button, inert| {
            if !inert {
                bridge.0.is_back();
                bridge.update(|shell, _| shell.pointer_pressed());
            }
            let command = pointer_command(button);
            if let Some(command) = command {
                // In the next turn: an element that this disables would pass the press on, and it would count twice.
                let bridge = bridge.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    bridge.change(|shell, now| shell.command(command, now).1);
                });
            }
            command.is_none()
        });
        let bridge = self.clone();
        focus.on_click_begins(move |x, y, aid| {
            let now = (bridge.0.clock)();
            let mut shell = bridge.0.shell.borrow_mut();
            shell.click_begins(Point { x, y }, aid, now)
        });
        let bridge = self.clone();
        focus.on_takes_click(move |scope, aid| {
            let shell = bridge.0.shell.borrow();
            shell.takes_click(Scope(scope), aid)
        });
        let bridge = self.clone();
        focus.on_activated(move || bridge.0.is_back());
        let bridge = self.clone();
        focus.on_inserted(move |scope| {
            // In the next turn: what is open from the start does not animate.
            let bridge = bridge.clone();
            Timer::single_shot(Duration::ZERO, move || {
                bridge.update(|shell, now| shell.inserted(Scope(scope), now));
            });
        });
        let bridge = self.clone();
        focus.on_key(move |text, control, shift, other, repeat| {
            let Some(key) = key(&text) else {
                return false;
            };
            let modifiers = Modifiers {
                control,
                shift,
                other,
            };
            let (mut used, mut wakes) = (false, false);
            bridge.change(|shell, now| {
                let (taken, event) = shell.key(key, modifiers, repeat, now);
                used = taken;
                // The owner of the player hears of its own keys; any other key wakes it too.
                wakes = shell.player_open() && !matches!(event, Some(Event::Player(_)));
                event
            });
            if wakes && let Some(window) = bridge.0.window.upgrade() {
                ui::PlayerBridge::get(&window).invoke_moved();
            }
            used
        });
    }

    fn connect_lists(&self, window: &ui::AppWindow) {
        let lists = ui::ListBridge::get(window);
        lists.on_cells(|| ModelRc::new(VecModel::default()));
        lists.on_span(|offset, viewport, item, gap, count, columns| {
            let cells = list::cells(offset, viewport, item, gap, whole(count), whole(columns));
            ui::Span {
                first: number(cells.start),
                end: number(cells.end),
            }
        });
        lists.on_scrolled(list::scrolled);
        lists.on_drifts(|sideways, down, shift| {
            // On macOS the system has swapped the two already, and Slint leaves them.
            list::drifts(sideways, down, shift && !cfg!(target_os = "macos"))
        });
        let row = |viewport, inset, item, gap, count| Shelf {
            viewport,
            inset,
            item,
            gap,
            count: whole(count),
        };
        lists.on_turned(move |offset, viewport, inset, item, gap, count, forward| {
            row(viewport, inset, item, gap, count).turned(offset, forward)
        });
        lists.on_turns(move |offset, viewport, inset, item, gap, count, forward| {
            row(viewport, inset, item, gap, count).turns(offset, forward)
        });
        lists.on_thumb(|offset, viewport, content, track, least| {
            let bar = Bar {
                viewport,
                content,
                track,
                least,
            };
            ui::Thumb {
                start: bar.start(offset),
                length: bar.length(),
            }
        });
        lists.on_grip(scroll::grip);
        lists.on_dragged(|place, grip, viewport, content, track, least| {
            let bar = Bar {
                viewport,
                content,
                track,
                least,
            };
            bar.offset(place, grip)
        });
        let bridge = self.clone();
        lists.on_slide(move |scope, id, cells, span, count| {
            slide(&cells, span.first..span.end);
            let shown = whole(span.first)..whole(span.end);
            bridge.update(|shell, _| shell.list_shows(Scope(scope), &id, shown, whole(count)));
        });
        let bridge = self.clone();
        lists.on_report(move |scope, id, place, columns, count| {
            let list = List {
                scope: Scope(scope),
                id: id.into(),
                rect: rect(&place),
                columns: whole(columns),
                count: whole(count),
            };
            bridge.0.shell.borrow_mut().report_list(list);
        });
    }

    fn connect_pages(&self, window: &ui::AppWindow) {
        let pages = ui::PageBridge::get(window);
        let bridge = self.clone();
        pages.on_open_tab(move |tab| {
            let tab = match tab {
                ui::TabName::Home => Tab::Home,
                ui::TabName::Films => Tab::Films,
                ui::TabName::Shows => Tab::Shows,
                ui::TabName::Files => Tab::Files,
            };
            bridge.change(|shell, now| {
                shell.open_tab(tab, now);
                Some(Event::PageChanged)
            });
        });
        let bridge = self.clone();
        pages.on_back(move || bridge.change(|shell, now| shell.command(Command::Back, now).1));
        let bridge = self.clone();
        pages.on_search(move || bridge.change(|shell, now| shell.command(Command::Search, now).1));
        let bridge = self.clone();
        let weak = window.as_weak();
        pages.on_open_menu(move |place| {
            let window = weak.upgrade();
            let texts = window.map(|window| main_menu(&window)).unwrap_or_default();
            let anchor = Anchor {
                rect: rect(&place),
                at_right: true,
            };
            bridge.update(|shell, now| shell.open_main_menu(&texts, anchor, now));
        });
        let bridge = self.clone();
        pages.on_scrolled(move |scope, scrolled| {
            bridge.update(|shell, _| shell.page_scrolled(Scope(scope), scrolled));
        });
    }

    fn connect_overlays(&self, window: &ui::AppWindow) {
        let overlays = ui::OverlayBridge::get(window);
        let margin = ui::Space::get(window).get_overlay_gap();
        overlays.on_opens_above(move |anchor, height, down| {
            place::side(rect(&anchor), height, down, margin) == place::Side::Above
        });
        overlays.on_place_menu(
            move |anchor, at_right, above, width, height, across, down| {
                let align = if at_right {
                    place::Align::Right
                } else {
                    place::Align::Left
                };
                let lies = if above {
                    place::Side::Above
                } else {
                    place::Side::Below
                };
                let (anchor, size, window) =
                    (rect(&anchor), size(width, height), size(across, down));
                corner(place::menu(anchor, align, lies, size, window, margin))
            },
        );
        overlays.on_place_tooltip(move |anchor, width, height, across, down| {
            let (size, window) = (size(width, height), size(across, down));
            corner(place::tooltip(rect(&anchor), size, window, margin))
        });
        let bridge = self.clone();
        overlays.on_close_sheet(move |scope| {
            bridge.change(|shell, now| shell.close_sheet(Scope(scope), now));
        });
        let bridge = self.clone();
        overlays.on_close_menu(move || bridge.update(Shell::close_menu));
        let bridge = self.clone();
        overlays.on_point(move |id| bridge.update(|shell, _| shell.point_in_menu(&id)));
        let bridge = self.clone();
        overlays.on_choose(move |id| bridge.change(|shell, now| shell.choose_in_menu(&id, now)));
        let bridge = self.clone();
        overlays.on_undo(move || bridge.change(Shell::undo));
        let bridge = self.clone();
        overlays.on_hover(move |scope, id, text, anchor| {
            let element = target(scope, &id);
            bridge.update(|shell, now| shell.hover(element, &text, rect(&anchor), now));
        });
        let bridge = self.clone();
        overlays.on_unhover(move |scope, id| {
            bridge.update(|shell, _| shell.unhover(&target(scope, &id)));
        });
        let bridge = self.clone();
        overlays.on_open_select(move |scope, id, options, current, anchor| {
            let options: Vec<String> = options.iter().map(String::from).collect();
            let anchor = Anchor {
                rect: rect(&anchor),
                at_right: false,
            };
            bridge.update(|shell, now| {
                shell.open_select(target(scope, &id), &options, current, anchor, now);
            });
        });
    }

    /// Writes the shell's state into the window. Slint sees only what differs.
    fn show(&self, now: Duration) {
        let Some(window) = self.0.window.upgrade() else {
            return;
        };
        let shell = self.0.shell.borrow();
        show_focus(&window, &shell);
        show_pages(&self.0, &window, &shell);
        show_layers(&self.0, &shell);
        if let Some(choice) = shell.choice() {
            let overlays = ui::OverlayBridge::get(&window);
            overlays.set_choice_scope(choice.owner.scope.0);
            overlays.set_choice_id(choice.owner.id.as_str().into());
            overlays.set_choice_index(choice.index);
            overlays.set_choice_serial(choice.serial);
        }
        match shell.next_wake() {
            Some(wake) => {
                let bridge = Rc::downgrade(&self.0);
                self.0
                    .timer
                    .start(TimerMode::SingleShot, wake.saturating_sub(now), move || {
                        advance(&bridge);
                    });
            }
            None => self.0.timer.stop(),
        }
    }
}

impl Inner {
    /// The window is in use, so it is not minimised. A window on Wayland is not told so, and Slint would ignore the next
    /// request to minimise it.
    fn is_back(&self) {
        if let Some(window) = self.window.upgrade() {
            ui::WindowBridge::get(&window).set_minimised(false);
        }
    }
}

fn connect_window(window: &ui::AppWindow) {
    let bridge = ui::WindowBridge::get(window);
    bridge.set_scope(WINDOW.0);
    let style = chrome::caption_style(std::env::consts::OS);
    bridge.set_style(shown_style(style));
    let (space, size) = (ui::Space::get(window), ui::Size::get(window));
    let lengths = chrome::Lengths {
        page: space.get_page_inset(),
        system: space.get_mac_buttons_inset(),
        flat: size.get_caption_button_width(),
        flat_clear: space.get_caption_clear_flat(),
        round: size.get_caption_round(),
        round_gap: space.get_caption_round_gap(),
        round_inset: space.get_caption_round_inset(),
        round_clear: space.get_caption_clear_round(),
    };
    bridge.on_start_of(move |style| chrome::start(caption_style(style), &lengths));
    bridge.on_end_of(move |style, buttons| chrome::end(caption_style(style), buttons, &lengths));
}

fn shown_style(style: CaptionStyle) -> ui::CaptionStyle {
    match style {
        CaptionStyle::Round => ui::CaptionStyle::Round,
        CaptionStyle::Flat => ui::CaptionStyle::Flat,
        CaptionStyle::System => ui::CaptionStyle::System,
    }
}

fn caption_style(style: ui::CaptionStyle) -> CaptionStyle {
    match style {
        ui::CaptionStyle::Round => CaptionStyle::Round,
        ui::CaptionStyle::Flat => CaptionStyle::Flat,
        ui::CaptionStyle::System => CaptionStyle::System,
    }
}

fn advance(bridge: &Weak<Inner>) {
    if let Some(inner) = bridge.upgrade() {
        Bridge(inner).change(Shell::advance);
    }
}

fn show_focus(window: &ui::AppWindow, shell: &Shell) {
    let focus = ui::FocusBridge::get(window);
    let state = shell.focus_state();
    let (scope, id) = state.target.map_or((0, SharedString::new()), |target| {
        (target.scope.0, target.id.into())
    });
    let (list, index) = list::cell_of(&id).unwrap_or_default();
    focus.set_target_list(list.into());
    focus.set_target_index(number(index));
    focus.set_target_scope(scope);
    focus.set_target_id(id);
    focus.set_target_serial(state.serial);
    focus.set_show(state.show);
    focus.set_census(state.census);
    focus.set_revision(state.revision);
    focus.set_park(state.park);
    focus.set_ring(state.ring);
}

fn show_pages(inner: &Inner, window: &ui::AppWindow, shell: &Shell) {
    let Some(pages) = shell.pages() else {
        return;
    };
    let views = pages.views().into_iter().map(page_state);
    let views: Vec<ui::PageState> = views.collect();
    let mut folders = inner.folders.borrow_mut();
    folders.retain(|scope, _| views.iter().any(|view| view.scope == *scope));
    drop(folders);
    replace(&inner.pages, views, |a, b| a.scope == b.scope);
    let bridge = ui::PageBridge::get(window);
    bridge.set_tab(match pages.tab() {
        Tab::Home => ui::TabName::Home,
        Tab::Films => ui::TabName::Films,
        Tab::Shows => ui::TabName::Shows,
        Tab::Files => ui::TabName::Files,
    });
    bridge.set_at_first(pages.at_first_page());
    bridge.set_glass(pages.is_scrolled());
    bridge.set_covered(shell.overlays().covers());
}

fn page_state(view: PageView) -> ui::PageState {
    let (kind, key) = match view.route {
        Route::Tab(Tab::Home) => (ui::PageKind::Home, String::new()),
        Route::Tab(Tab::Films) => (ui::PageKind::Films, String::new()),
        Route::Tab(Tab::Shows) => (ui::PageKind::Shows, String::new()),
        Route::Tab(Tab::Files) => (ui::PageKind::Files, String::new()),
        Route::Film(key) => (ui::PageKind::Film, key),
        Route::Show(key) => (ui::PageKind::Show, key),
        Route::Folder(key) => (ui::PageKind::Folder, key),
        Route::Library => (ui::PageKind::Library, String::new()),
        Route::Search => (ui::PageKind::Search, String::new()),
        Route::Settings => (ui::PageKind::Settings, String::new()),
    };
    ui::PageState {
        scope: view.scope.0,
        kind,
        key: key.into(),
        place: match view.place {
            Place::Ahead => ui::PagePlace::Ahead,
            Place::Clear => ui::PagePlace::Clear,
            Place::Here => ui::PagePlace::Here,
            Place::Behind => ui::PagePlace::Behind,
        },
        visible: view.visible,
    }
}

/// Makes the model of a list, one that `ListBridge.cells` gave, hold these items. Those that stay keep their elements,
/// in the order of the list, which Tab follows.
fn slide(cells: &ModelRc<i32>, shown: Range<i32>) {
    let Some(cells) = cells.as_any().downcast_ref::<VecModel<i32>>() else {
        return;
    };
    for row in (0..cells.row_count()).rev() {
        if !cells
            .row_data(row)
            .is_some_and(|index| shown.contains(&index))
        {
            cells.remove(row);
        }
    }
    for (row, index) in shown.enumerate() {
        if cells.row_data(row) != Some(index) {
            cells.insert(row, index);
        }
    }
}

fn show_layers(inner: &Inner, shell: &Shell) {
    let sheets = shell.sheets().into_iter().map(|sheet| ui::SheetState {
        scope: sheet.scope.0,
        name: sheet.name.into(),
        phase: phase(sheet.phase),
    });
    replace(&inner.sheets, sheets.collect(), |a, b| a.scope == b.scope);

    let overlays = shell.overlays();
    let menus = shell.menus().map(|(menu, anchor)| {
        let mut shown = inner.menus.iter();
        let before = shown.find(|shown| shown.scope == menu.layer.scope.0);
        menu_state(menu, anchor, before)
    });
    let menus = menus.collect();
    replace(&inner.menus, menus, |a, b| a.scope == b.scope);

    let toasts = overlays.toast().map(toast_state);
    replace(&inner.toasts, toasts.into_iter().collect(), |a, b| {
        a.scope == b.scope
    });
    let tooltips = overlays.tooltip().map(tooltip_state);
    replace(&inner.tooltips, tooltips.into_iter().collect(), |a, b| {
        a == b
    });
}

/// Makes a model hold `rows` and keeps the elements of the rows that stay, which would lose their state otherwise. Rows
/// come at the end and go anywhere; `same` compares what a row stands for.
fn replace<T: Clone + PartialEq + 'static>(
    model: &VecModel<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
) {
    let stays = |shown: &T| rows.iter().any(|row| same(row, shown));
    for index in (0..model.row_count()).rev() {
        if !model.row_data(index).is_some_and(|shown| stays(&shown)) {
            model.remove(index);
        }
    }
    for (index, row) in rows.into_iter().enumerate() {
        match model.row_data(index) {
            None => model.push(row),
            // An element whose row is the same does not notice.
            Some(_) => model.set_row_data(index, row),
        }
    }
}

/// `shown` is what the menu shows now. While its level stays, so do the model and the elements of the rows.
fn menu_state(menu: &Menu, anchor: Anchor, shown: Option<ui::MenuState>) -> ui::MenuState {
    let items = menu.items();
    let rows = items.iter().enumerate();
    let rows = rows.map(|(index, item)| menu_row(menu.depth(), index, item));
    let rows: Vec<ui::MenuRow> = rows.collect();
    let same_level = shown.filter(|shown| shown.turns == menu.turns());
    ui::MenuState {
        scope: menu.layer.scope.0,
        phase: phase(menu.layer.phase),
        anchor: ui::Place {
            x: anchor.rect.x,
            y: anchor.rect.y,
            width: anchor.rect.width,
            height: anchor.rect.height,
        },
        at_right: anchor.at_right,
        depth: number(menu.depth()),
        slide: menu.slide(),
        turns: menu.turns(),
        back: row_id(menu.depth(), Row::Back).into(),
        title: menu.title().unwrap_or_default().into(),
        ticks: items.iter().any(|item| item.tick.is_some()),
        rows: menu_rows(same_level.map(|shown| shown.rows), rows),
    }
}

/// Puts the rows into the model that the level has already, else into a new one.
fn menu_rows(shown: Option<ModelRc<ui::MenuRow>>, rows: Vec<ui::MenuRow>) -> ModelRc<ui::MenuRow> {
    if let Some(shown) = shown
        && let Some(model) = shown.as_any().downcast_ref::<VecModel<ui::MenuRow>>()
    {
        replace(model, rows, |a, b| a.id == b.id);
        return shown.clone();
    }
    ModelRc::new(VecModel::from(rows))
}

fn menu_row(depth: usize, index: usize, item: &Item) -> ui::MenuRow {
    ui::MenuRow {
        id: row_id(depth, Row::Item(index)).into(),
        kind: match item.kind {
            ItemKind::Action(_) => ui::MenuRowKind::Action,
            ItemKind::Submenu(_) => ui::MenuRowKind::Submenu,
            ItemKind::Separator => ui::MenuRowKind::Separator,
        },
        label: item.label.as_str().into(),
        icon: item.icon.as_str().into(),
        hint: item.hint.as_str().into(),
        checkable: item.tick.is_some(),
        ticked: item.tick == Some(true),
        danger: item.danger,
    }
}

fn toast_state(toast: &Toast) -> ui::ToastState {
    ui::ToastState {
        scope: toast.layer.scope.0,
        phase: phase(toast.layer.phase),
        text: toast.text.as_str().into(),
        undo: toast.has_undo(),
    }
}

fn tooltip_state(tooltip: &Tooltip) -> ui::TooltipState {
    ui::TooltipState {
        text: tooltip.text.as_str().into(),
        anchor: ui::Place {
            x: tooltip.anchor.x,
            y: tooltip.anchor.y,
            width: tooltip.anchor.width,
            height: tooltip.anchor.height,
        },
    }
}

fn phase(phase: Phase) -> ui::LayerPhase {
    match phase {
        Phase::Entering => ui::LayerPhase::Entering,
        Phase::Open => ui::LayerPhase::Open,
        Phase::Leaving => ui::LayerPhase::Leaving,
    }
}

fn key_use(keys: ui::KeyUse) -> KeyUse {
    match keys {
        ui::KeyUse::Plain => KeyUse::Plain,
        ui::KeyUse::Sideways => KeyUse::Sideways,
        ui::KeyUse::Text => KeyUse::Text,
    }
}

fn target(scope: i32, id: &str) -> Target {
    Target {
        scope: Scope(scope),
        id: id.to_owned(),
    }
}

fn rect(place: &ui::Place) -> Rect {
    Rect {
        x: place.x,
        y: place.y,
        width: place.width,
        height: place.height,
    }
}

fn size(width: f32, height: f32) -> Size {
    Size { width, height }
}

fn corner(point: Point) -> ui::Corner {
    ui::Corner {
        x: point.x,
        y: point.y,
    }
}

/// The key that Slint reports as this text: one character, from the private use area for keys that type nothing.
fn key(text: &str) -> Option<Key> {
    let character = text.chars().next()?;
    let keys = [
        (SlintKey::UpArrow, Key::Arrow(Direction::Up)),
        (SlintKey::DownArrow, Key::Arrow(Direction::Down)),
        (SlintKey::LeftArrow, Key::Arrow(Direction::Left)),
        (SlintKey::RightArrow, Key::Arrow(Direction::Right)),
        (SlintKey::Return, Key::Enter),
        (SlintKey::Escape, Key::Escape),
        (SlintKey::Backspace, Key::Backspace),
        (SlintKey::Menu, Key::Menu),
        (SlintKey::F10, Key::F10),
        (SlintKey::Tab, Key::Tab),
        (SlintKey::Backtab, Key::Backtab),
    ];
    let named = keys
        .into_iter()
        .find(|(slint, _)| char::from(*slint) == character);
    Some(named.map_or(Key::Character(character), |(_, key)| key))
}

/// What a button of the mouse asks for wherever the pointer is; the others are for the element below it.
fn pointer_command(button: PointerEventButton) -> Option<Command> {
    (button == PointerEventButton::Back).then_some(Command::Back)
}

/// A number from Slint, which has no unsigned ones.
fn whole(number: i32) -> usize {
    usize::try_from(number).unwrap_or_default()
}

fn number(whole: usize) -> i32 {
    i32::try_from(whole).unwrap_or(i32::MAX)
}

fn page_timings(window: &ui::AppWindow) -> pages::Timings {
    let motion = ui::Motion::get(window);
    pages::Timings {
        nav: milliseconds(motion.get_nav()),
        tab: milliseconds(motion.get_tab()),
    }
}

fn milliseconds(time: i64) -> Duration {
    Duration::from_millis(time.unsigned_abs())
}

fn timings(window: &ui::AppWindow) -> Timings {
    let motion = ui::Motion::get(window);
    Timings {
        sheet: milliseconds(motion.get_sheet()),
        menu: milliseconds(motion.get_menu()),
        toast: milliseconds(motion.get_toast()),
        toast_stay: milliseconds(motion.get_toast_stay()),
        tooltip_delay: milliseconds(motion.get_tooltip_delay()),
    }
}

/// The texts of the top bar's menu, as the window shows them.
fn main_menu(window: &ui::AppWindow) -> MainMenu {
    let strings = ui::Strings::get(window);
    let hints = [
        strings.get_menu_settings_hint(),
        strings.get_menu_settings_hint_mac(),
    ];
    MainMenu {
        settings: strings.get_menu_settings().into(),
        settings_hint: hints[usize::from(cfg!(target_os = "macos"))]
            .as_str()
            .into(),
        library: strings.get_menu_manage_library().into(),
        edit_home: strings.get_menu_edit_home().into(),
        add_files: strings.get_menu_add_files().into(),
        shortcuts: strings.get_menu_keyboard_shortcuts().into(),
        about: strings.get_menu_about().into(),
    }
}

/// Shows these window buttons, from left to right: see [`button_order`](crate::chrome::button_order). Before the first
/// call the window has all three.
pub fn show_window_buttons(window: &ui::AppWindow, buttons: &[WindowButton]) {
    let actions = buttons.iter().map(|button| match button {
        WindowButton::Minimise => ui::WindowAction::Minimise,
        WindowButton::Maximise => ui::WindowAction::Maximise,
        WindowButton::Close => ui::WindowAction::Close,
    });
    let actions: VecModel<_> = actions.collect();
    ui::WindowBridge::get(window).set_buttons(ModelRc::new(actions));
}

/// Sets every property of the `Strings` global.
pub fn show_strings(window: &ui::AppWindow, strings: &Strings) {
    let global = ui::Strings::get(window);
    let text = |key: &str| SharedString::from(strings.text(key));
    global.set_wordmark(text("wordmark"));
    global.set_tab_home(text("tab-home"));
    global.set_tab_films(text("tab-films"));
    global.set_tab_shows(text("tab-shows"));
    global.set_tab_files(text("tab-files"));
    global.set_back(text("back"));
    global.set_search(text("search"));
    global.set_main_menu(text("main-menu"));
    global.set_menu_settings(text("menu-settings"));
    global.set_menu_settings_hint(text("menu-settings-hint"));
    global.set_menu_settings_hint_mac(text("menu-settings-hint-mac"));
    global.set_menu_manage_library(text("menu-manage-library"));
    global.set_menu_edit_home(text("menu-edit-home"));
    global.set_menu_add_files(text("menu-add-files"));
    global.set_menu_keyboard_shortcuts(text("menu-keyboard-shortcuts"));
    global.set_menu_about(text("menu-about"));
    global.set_window_minimise(text("window-minimise"));
    global.set_window_maximise(text("window-maximise"));
    global.set_window_restore(text("window-restore"));
    global.set_window_close(text("window-close"));
    global.set_shelf_left(text("shelf-left"));
    global.set_shelf_right(text("shelf-right"));
    global.set_sheet_close(text("sheet-close"));
    global.set_toast_undo(text("toast-undo"));
    global.set_app_title(text("app-title"));
    global.set_restore_damaged_title(text("restore-damaged-title"));
    global.set_restore_missing_title(text("restore-missing-title"));
    global.set_restore_damaged_body(text("restore-damaged-body"));
    global.set_restore_damaged_no_backup_body(text("restore-damaged-no-backup-body"));
    global.set_restore_missing_body(text("restore-missing-body"));
    global.set_restore_missing_no_backup_body(text("restore-missing-no-backup-body"));
    global.set_restore_action_restore(text("restore-action-restore"));
    global.set_restore_action_empty(text("restore-action-empty"));
    global.set_restore_action_quit(text("restore-action-quit"));
    global.set_confirm_cancel(text("confirm-cancel"));
    global.set_confirm_remove_consequence(text("confirm-remove-consequence"));
    global.set_confirm_remove_action(text("confirm-remove-action"));
    global.set_confirm_refresh_title(text("confirm-refresh-title"));
    global.set_confirm_refresh_consequence(text("confirm-refresh-consequence"));
    global.set_confirm_refresh_action(text("confirm-refresh-action"));
    global.set_notice_title(text("notice-title"));
    global.set_notice_body(text("notice-body"));
    global.set_notice_open_settings(text("notice-open-settings"));
    global.set_notice_ok(text("notice-ok"));
    global.set_files_title(text("files-title"));
    global.set_files_add(text("files-add"));
    global.set_files_sources(text("files-sources"));
    global.set_files_favourites(text("files-favourites"));
    global.set_files_empty(text("files-empty"));
    global.set_source_kind_local(text("source-kind-local"));
    global.set_source_looking(text("source-looking"));
    global.set_source_scanning(text("source-scanning"));
    global.set_source_away(text("source-away"));
    global.set_source_empty(text("source-empty"));
    global.set_favourite_add(text("favourite-add"));
    global.set_favourite_remove(text("favourite-remove"));
    global.set_folder_folders(text("folder-folders"));
    global.set_folder_titles(text("folder-titles"));
    global.set_folder_videos(text("folder-videos"));
    global.set_folder_kind(text("folder-kind"));
    global.set_video_unclear(text("video-unclear"));
    global.set_folder_hourly(text("folder-hourly"));
    global.set_folder_away_body(text("folder-away-body"));
    global.set_folder_try_again(text("folder-try-again"));
    global.set_folder_remove(text("folder-remove"));
    global.set_folder_empty_title(text("folder-empty-title"));
    global.set_folder_empty_body(text("folder-empty-body"));
    global.set_folder_no_answer_title(text("folder-no-answer-title"));
    global.set_folder_no_answer_body(text("folder-no-answer-body"));
    global.set_library_title(text("library-title"));
    global.set_library_films(text("library-films"));
    global.set_library_episodes(text("library-episodes"));
    global.set_library_others(text("library-others"));
    global.set_library_review_body(text("library-review-body"));
    global.set_library_scan(text("library-scan"));
    global.set_library_scanning(text("library-scanning"));
    global.set_library_refresh(text("library-refresh"));
    global.set_library_no_connected(text("library-no-connected"));
    global.set_toast_scan_nothing_new(text("toast-scan-nothing-new"));
    global.set_toast_scan_incomplete(text("toast-scan-incomplete"));
    global.set_add_files_title(text("add-files-title"));
    global.set_add_files_heading(text("add-files-heading"));
    global.set_add_files_body(text("add-files-body"));
    global.set_add_files_local_group(text("add-files-local-group"));
    global.set_add_files_folder(text("add-files-folder"));
    global.set_add_files_unavailable(text("add-files-unavailable"));
    global.set_add_files_name(text("add-files-name"));
    global.set_add_files_path(text("add-files-path"));
    global.set_add_files_name_required(text("add-files-name-required"));
    global.set_add_files_cancel(text("add-files-cancel"));
    global.set_add_files_add(text("add-files-add"));
    global.set_settings_title(text("settings-title"));
    global.set_settings_metadata(text("settings-metadata"));
    global.set_settings_offline(text("settings-offline"));
    global.set_settings_offline_body(text("settings-offline-body"));
    player::show_strings(&global, &text);
    show_titles_strings(&global, &text);
    show_toast_strings(&global, &text);
}

fn show_titles_strings(global: &ui::Strings<'_>, text: &dyn Fn(&str) -> SharedString) {
    global.set_sort_added(text("sort-added"));
    global.set_sort_title(text("sort-title"));
    global.set_sort_year(text("sort-year"));
    global.set_sort_rating(text("sort-rating"));
    global.set_sort_length(text("sort-length"));
    global.set_sort_show(text("sort-show"));
    global.set_sort_genre(text("sort-genre"));
    global.set_filter_all(text("filter-all"));
    global.set_filter_unwatched(text("filter-unwatched"));
    global.set_filter_in_progress(text("filter-in-progress"));
    global.set_filter_any_genre(text("filter-any-genre"));
    global.set_view_grid(text("view-grid"));
    global.set_view_list(text("view-list"));
    global.set_titles_looking(text("titles-looking"));
    global.set_titles_no_matches(text("titles-no-matches"));
    global.set_titles_empty_films(text("titles-empty-films"));
    global.set_titles_empty_shows(text("titles-empty-shows"));
    global.set_titles_no_match_films(text("titles-no-match-films"));
    global.set_titles_no_match_shows(text("titles-no-match-shows"));
    global.set_titles_clear_filters(text("titles-clear-filters"));
    global.set_sort_description(text("sort-description"));
    global.set_state_unwatched(text("state-unwatched"));
    global.set_state_watched(text("state-watched"));
    global.set_state_in_progress(text("state-in-progress"));
    global.set_count_unwatched(text("count-unwatched"));
    global.set_count_in_progress(text("count-in-progress"));
}

fn show_toast_strings(global: &ui::Strings<'_>, text: &dyn Fn(&str) -> SharedString) {
    global.set_toast_cannot_refresh(text("toast-cannot-refresh"));
    global.set_toast_library_not_saved(text("toast-library-not-saved"));
    global.set_toast_cannot_save(text("toast-cannot-save"));
    global.set_toast_damaged(text("toast-damaged"));
    global.set_toast_not_watched_unnamed(text("toast-not-watched-unnamed"));
    global.set_toast_cannot_pick_folder(text("toast-cannot-pick-folder"));
    global.set_toast_folder_not_unicode(text("toast-folder-not-unicode"));
    global.set_toast_folder_whole_system(text("toast-folder-whole-system"));
    global.set_toast_folder_inside_other(text("toast-folder-inside-other"));
    global.set_toast_folder_contains_other(text("toast-folder-contains-other"));
    global.set_toast_folder_not_readable(text("toast-folder-not-readable"));
    global.set_pick_folder_title(text("pick-folder-title"));
}

/// Fills the confirm sheet with the question of `prompt`.
pub fn show_confirm(window: &ui::AppWindow, prompt: &ConfirmPrompt) {
    let confirm = ui::ConfirmBridge::get(window);
    confirm.set_title(prompt.title.as_str().into());
    confirm.set_consequence(prompt.consequence.as_str().into());
    confirm.set_action(prompt.action.as_str().into());
}

/// Fills the database recovery sheet's title, body, and action buttons.
pub fn show_restore(window: &ui::AppWindow, view: &RestoreView) {
    let restore = ui::RestoreBridge::get(window);
    restore.set_title(view.title.as_str().into());
    restore.set_body(view.body.as_str().into());
    let actions: VecModel<ui::SheetAction> = view
        .actions
        .iter()
        .map(|action| ui::SheetAction {
            text: action.label.as_str().into(),
            kind: if action.primary {
                ui::ButtonKind::Primary
            } else {
                ui::ButtonKind::Ghost
            },
        })
        .collect();
    restore.set_actions(ModelRc::new(actions));
}

// The path is spelled out for rustfmt, which follows the gallery's `mod bind` here and would look elsewhere.
#[cfg(test)]
#[path = "bind/tests.rs"]
mod tests;
