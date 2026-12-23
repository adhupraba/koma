//! Connects the shell to the generated Slint code: passes events on and shows the shell's state. It decides nothing.
#![forbid(unsafe_code)]

use crate::focus::{Direction, Node, Point, Rect, Scope, Size, Target};
use crate::input::{Key, Modifiers};
use crate::overlay::{Item, ItemKind, Menu, Phase, Row, Timings, Toast, Tooltip, place};
use crate::shell::{Anchor, Event, KeyUse, Shell, row_id};
use crate::strings::Strings;
use crate::ui;
use slint::platform::Key as SlintKey;
use slint::{ComponentHandle, Global, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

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
    sheets: Rc<VecModel<ui::SheetState>>,
    menus: Rc<VecModel<ui::MenuState>>,
    toasts: Rc<VecModel<ui::ToastState>>,
    tooltips: Rc<VecModel<ui::TooltipState>>,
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
            shell: RefCell::new(Shell::new(timings(window))),
            clock: Box::new(clock),
            events: Box::new(events),
            timer: Timer::default(),
            sheets: Rc::default(),
            menus: Rc::default(),
            toasts: Rc::default(),
            tooltips: Rc::default(),
        }));
        let overlays = ui::OverlayBridge::get(window);
        overlays.set_sheets(ModelRc::from(bridge.0.sheets.clone()));
        overlays.set_menus(ModelRc::from(bridge.0.menus.clone()));
        overlays.set_toasts(ModelRc::from(bridge.0.toasts.clone()));
        overlays.set_tooltips(ModelRc::from(bridge.0.tooltips.clone()));
        bridge.connect_focus(window);
        bridge.connect_overlays(window);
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
            let timings = timings(&window);
            self.update(|shell, _| shell.set_timings(timings));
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
        focus.on_pressed(move || bridge.update(|shell, _| shell.pointer_pressed()));
        let bridge = self.clone();
        focus.on_inserted(move |scope| {
            // In the next turn: what is open from the start does not animate.
            let bridge = bridge.clone();
            Timer::single_shot(Duration::ZERO, move || {
                bridge.update(|shell, _| shell.inserted(Scope(scope)));
            });
        });
        let bridge = self.clone();
        focus.on_key(move |text, control, shift, other| {
            let Some(key) = key(&text) else {
                return false;
            };
            let modifiers = Modifiers {
                control,
                shift,
                other,
            };
            let mut used = false;
            bridge.change(|shell, now| {
                let (taken, event) = shell.key(key, modifiers, now);
                used = taken;
                event
            });
            used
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
            bridge.update(|shell, now| shell.close_sheet(Scope(scope), now));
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

fn advance(bridge: &Weak<Inner>) {
    if let Some(inner) = bridge.upgrade() {
        Bridge(inner).update(Shell::advance);
    }
}

fn show_focus(window: &ui::AppWindow, shell: &Shell) {
    let focus = ui::FocusBridge::get(window);
    let state = shell.focus_state();
    let (scope, id) = state.target.map_or((0, SharedString::new()), |target| {
        (target.scope.0, target.id.into())
    });
    focus.set_target_scope(scope);
    focus.set_target_id(id);
    focus.set_target_serial(state.serial);
    focus.set_census(state.census);
    focus.set_revision(state.revision);
    focus.set_park(state.park);
    focus.set_ring(state.ring);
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
        depth: i32::try_from(menu.depth()).unwrap_or(i32::MAX),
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
    ];
    let named = keys
        .into_iter()
        .find(|(slint, _)| char::from(*slint) == character);
    Some(named.map_or(Key::Character(character), |(_, key)| key))
}

fn timings(window: &ui::AppWindow) -> Timings {
    let motion = ui::Motion::get(window);
    let time = |milliseconds: i64| Duration::from_millis(milliseconds.unsigned_abs());
    Timings {
        sheet: time(motion.get_sheet()),
        menu: time(motion.get_menu()),
        toast: time(motion.get_toast()),
        toast_stay: time(motion.get_toast_stay()),
        tooltip_delay: time(motion.get_tooltip_delay()),
    }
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
    global.set_menu_manage_library(text("menu-manage-library"));
    global.set_menu_edit_home(text("menu-edit-home"));
    global.set_menu_add_files(text("menu-add-files"));
    global.set_menu_keyboard_shortcuts(text("menu-keyboard-shortcuts"));
    global.set_menu_about(text("menu-about"));
    global.set_window_minimise(text("window-minimise"));
    global.set_window_maximise(text("window-maximise"));
    global.set_window_restore(text("window-restore"));
    global.set_window_close(text("window-close"));
    global.set_sheet_close(text("sheet-close"));
    global.set_toast_undo(text("toast-undo"));
}

#[cfg(test)]
mod tests;
