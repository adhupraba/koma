//! Sheets, menus, the toast and the tooltip: what is open, and what a key does to it.
//!
//! Times are passed in, as the time since any fixed moment; the module reads no clock. The caller calls
//! [`Overlays::advance`] at the time that [`Overlays::next_wake`] gives.
//!
//! The scope that the caller gives to a sheet, menu or toast is its name: each needs its own, also while another one is
//! still on its way out.
#![forbid(unsafe_code)]

pub mod place;

use crate::focus::{Direction, Rect, Scope};
use std::time::Duration;

/// How long overlays take, from the `Motion` tokens: exits are zero with reduced motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timings {
    /// The exit of a sheet.
    pub sheet: Duration,
    /// The exit of a menu.
    pub menu: Duration,
    /// The exit of a toast.
    pub toast: Duration,
    /// How long a toast stays before it leaves.
    pub toast_stay: Duration,
    /// How long the pointer rests on a button before its tooltip shows.
    pub tooltip_delay: Duration,
}

/// Where an overlay is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Inserted in its closed form: Slint animates only a later change.
    Entering,
    /// Open, or on its way there.
    Open,
    /// On its way out. It has no focus and takes no keys; only [`Overlays::undo`] still works on a toast.
    Leaving,
}

/// What sheets, menus and toasts have in common.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// The focus scope of the overlay's elements, which is also its name: no other overlay has the same.
    pub scope: Scope,
    /// Where the overlay is in its life.
    pub phase: Phase,
    /// When it was inserted, or when it began to leave.
    since: Duration,
}

impl Layer {
    fn new(scope: Scope, now: Duration) -> Self {
        Self {
            scope,
            phase: Phase::Entering,
            since: now,
        }
    }

    fn stays(&self) -> bool {
        self.phase != Phase::Leaving
    }

    fn leave(&mut self, now: Duration) {
        if self.stays() {
            self.phase = Phase::Leaving;
            self.since = now;
        }
    }

    /// When a leaving overlay is to be removed.
    fn end(&self, exit: Duration) -> Option<Duration> {
        (!self.stays()).then(|| self.since + exit)
    }

    fn is_over(&self, exit: Duration, now: Duration) -> bool {
        self.end(exit).is_some_and(|end| now >= end)
    }
}

/// A line of a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// The text; empty for a separator.
    pub label: String,
    /// What choosing the item does.
    pub kind: ItemKind,
    /// The name of the icon in the `Icons` global; empty for none.
    pub icon: String,
    /// A shortcut or the present value, shown at the end of the line; empty for none.
    pub hint: String,
    /// Whether the item is the chosen one of its level or, for a [`toggle`](Self::toggle), on; `None` for all others.
    pub tick: Option<bool>,
    /// The tick says on or off, instead of which item is chosen. A menu does not open with its focus on a toggle just
    /// because it is on.
    pub toggle: bool,
    /// The action leaves the menu open, for [`Overlays::refresh_menu`] to show what changed.
    pub keep_open: bool,
    /// The item removes something.
    pub danger: bool,
}

/// What choosing a menu item does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// Gives this token to whoever opened the menu, and closes it unless the item has [`keep_open`](Item::keep_open).
    Action(i32),
    /// Shows these items in place of the list.
    Submenu(Vec<Item>),
    /// Nothing: a line between items, never selected.
    Separator,
}

impl Item {
    fn new(label: &str, kind: ItemKind) -> Self {
        Self {
            label: label.to_owned(),
            kind,
            icon: String::new(),
            hint: String::new(),
            tick: None,
            toggle: false,
            keep_open: false,
            danger: false,
        }
    }

    /// An item that gives the token and closes the menu, unless [`keep_open`](Self::keep_open) is set.
    #[must_use]
    pub fn action(label: &str, token: i32) -> Self {
        Self::new(label, ItemKind::Action(token))
    }

    /// An item that opens a submenu.
    #[must_use]
    pub fn opening(label: &str, items: Vec<Item>) -> Self {
        Self::new(label, ItemKind::Submenu(items))
    }

    /// A line between items.
    #[must_use]
    pub fn separator() -> Self {
        Self::new("", ItemKind::Separator)
    }

    /// The items of a submenu; empty for all other items.
    fn submenu(&self) -> &[Item] {
        match &self.kind {
            ItemKind::Submenu(items) => items,
            _ => &[],
        }
    }
}

/// A line of the level that a menu shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// The line at the top of a submenu that goes back.
    Back,
    /// The item with this index in [`Menu::items`].
    Item(usize),
}

/// A menu with the level it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    /// The menu's scope and phase.
    pub layer: Layer,
    root: Vec<Item>,
    /// The item that was opened on each level above the present one.
    path: Vec<usize>,
    selected: Option<Row>,
    slide: i32,
    turns: i32,
}

impl Menu {
    fn new(layer: Layer, root: Vec<Item>) -> Self {
        let mut menu = Self {
            layer,
            root,
            path: Vec::new(),
            selected: None,
            slide: 0,
            turns: 0,
        };
        menu.select_first();
        menu
    }

    /// The items of the level that shows.
    #[must_use]
    pub fn items(&self) -> &[Item] {
        self.level(self.path.len())
    }

    /// The name of the submenu that shows, for its back line; `None` on the first level.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        let (opened, above) = self.path.split_last()?;
        Some(&self.level(above.len())[*opened].label)
    }

    /// How many submenus are open.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.path.len()
    }

    /// Where the level that shows came from: 1 after a submenu opened, -1 after going back, 0 before either.
    #[must_use]
    pub fn slide(&self) -> i32 {
        self.slide
    }

    /// Counts the changes of the level, by which a new level differs from one that got new items.
    #[must_use]
    pub fn turns(&self) -> i32 {
        self.turns
    }

    /// The line that has the focus; `None` only in a menu without items.
    #[must_use]
    pub fn selected(&self) -> Option<Row> {
        self.selected
    }

    fn level(&self, depth: usize) -> &[Item] {
        let opened = self.path[..depth].iter();
        opened.fold(&self.root, |items, index| items[*index].submenu())
    }

    /// The lines that can be selected.
    pub(crate) fn rows(&self) -> Vec<Row> {
        let items = self.items().iter().enumerate();
        let items = items
            .filter(|(_, item)| item.kind != ItemKind::Separator)
            .map(|(index, _)| Row::Item(index));
        let back = (!self.path.is_empty()).then_some(Row::Back);
        back.into_iter().chain(items).collect()
    }

    /// Selects the chosen item, else the first; not the back line.
    fn select_first(&mut self) {
        let items = self.items();
        let is_chosen = |item: &Item| item.tick == Some(true) && !item.toggle;
        let chosen = items.iter().position(is_chosen);
        let first = || self.rows().into_iter().find(|row| *row != Row::Back);
        self.selected = chosen.map(Row::Item).or_else(first);
    }

    /// Replaces the items. The level and the selected line stay where they still exist.
    fn refresh(&mut self, root: Vec<Item>) {
        let mut items = root.as_slice();
        let still_there = self.path.iter().take_while(|index| {
            items = items.get(**index).map_or(&[], Item::submenu);
            !items.is_empty()
        });
        let depth = still_there.count();
        self.root = root;
        let opened = self.path.drain(depth..).next();
        if let Some(opened) = opened {
            self.selected = Some(Row::Item(opened));
            self.turn(-1);
        }
        if !self.selected.is_some_and(|row| self.rows().contains(&row)) {
            self.select_first();
        }
    }

    /// Selects the next line, from the last on to the first.
    fn select_next(&mut self) {
        self.select_after(&self.rows());
    }

    /// Selects the line before, from the first on to the last.
    fn select_previous(&mut self) {
        let mut rows = self.rows();
        rows.reverse();
        self.select_after(&rows);
    }

    fn select_after(&mut self, rows: &[Row]) {
        let after = rows
            .iter()
            .skip_while(|row| Some(**row) != self.selected)
            .nth(1);
        self.selected = after.or(rows.first()).copied();
    }

    /// Opens the selected submenu; does nothing on any other line.
    fn enter(&mut self) {
        if let Some(Row::Item(index)) = self.selected
            && !self.items()[index].submenu().is_empty()
        {
            self.path.push(index);
            self.turn(1);
            self.select_first();
        }
    }

    /// Goes back to the level above, where the submenu is selected again. `false` on the first level.
    fn go_back(&mut self) -> bool {
        let Some(opened) = self.path.pop() else {
            return false;
        };
        self.selected = Some(Row::Item(opened));
        self.turn(-1);
        true
    }

    /// Another level shows, from this side.
    fn turn(&mut self, slide: i32) {
        self.slide = slide;
        self.turns += 1;
    }
}

/// A short message at the bottom of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    /// The toast's scope and phase.
    pub layer: Layer,
    /// The message.
    pub text: String,
    /// The token of Undo until it is used.
    undo: Option<i32>,
    has_undo: bool,
}

impl Toast {
    /// Whether the toast has an Undo button. It keeps the button while it leaves, also after a use.
    #[must_use]
    pub fn has_undo(&self) -> bool {
        self.has_undo
    }
}

/// The name of an icon-only button.
#[derive(Clone, Debug, PartialEq)]
pub struct Tooltip {
    /// The name.
    pub text: String,
    /// The button's place in the window.
    pub anchor: Rect,
    since: Duration,
    shown: bool,
}

/// All overlays of the window.
#[derive(Debug)]
pub struct Overlays {
    timings: Timings,
    sheets: Vec<Layer>,
    /// At most one that stays; the others are on their way out.
    menus: Vec<Menu>,
    toast: Option<Toast>,
    tooltip: Option<Tooltip>,
}

impl Overlays {
    /// No overlay is open.
    #[must_use]
    pub fn new(timings: Timings) -> Self {
        Self {
            timings,
            sheets: Vec::new(),
            menus: Vec::new(),
            toast: None,
            tooltip: None,
        }
    }

    /// Changes the times, also for what is on its way out: with reduced motion it is gone at the next
    /// [`advance`](Self::advance).
    pub fn set_timings(&mut self, timings: Timings) {
        self.timings = timings;
    }

    /// Opens a sheet above the others.
    pub fn open_sheet(&mut self, scope: Scope, now: Duration) {
        self.tooltip = None;
        self.sheets.push(Layer::new(scope, now));
    }

    /// Opens a menu with its chosen item selected, else the first. A menu that is open closes.
    pub fn open_menu(&mut self, scope: Scope, items: Vec<Item>, now: Duration) {
        self.tooltip = None;
        self.close_menu(now);
        self.menus.push(Menu::new(Layer::new(scope, now), items));
    }

    /// Gives the open menu with this scope new items, such as after an action that keeps it open. The level and the
    /// selected line stay where they still exist; both are matched by position, not by label or token.
    /// [`Menu::slide`] keeps its value unless a level closes. Ignored when the menu is no longer open.
    pub fn refresh_menu(&mut self, scope: Scope, items: Vec<Item>) {
        if let Some(menu) = self.open_menu_mut()
            && menu.layer.scope == scope
        {
            menu.refresh(items);
        }
    }

    /// Shows a toast in place of the one before. `undo` is the token that [`undo`](Self::undo) returns; without one the
    /// toast has no Undo button. Returns the scope of the toast that was replaced, for the focus engine to forget:
    /// [`advance`](Self::advance) does not report it.
    #[must_use = "the focus engine must forget the replaced toast"]
    pub fn show_toast(
        &mut self,
        scope: Scope,
        text: &str,
        undo: Option<i32>,
        now: Duration,
    ) -> Option<Scope> {
        let replaced = self.toast.replace(Toast {
            layer: Layer::new(scope, now),
            text: text.to_owned(),
            undo,
            has_undo: undo.is_some(),
        });
        replaced.map(|toast| toast.layer.scope)
    }

    /// The overlay exists in its closed form since the last turn: now it can animate to its open one.
    pub fn opened(&mut self, scope: Scope) {
        let menus = self.menus.iter_mut().map(|menu| &mut menu.layer);
        let toast = self.toast.iter_mut().map(|toast| &mut toast.layer);
        for layer in self.sheets.iter_mut().chain(menus).chain(toast) {
            if layer.scope == scope && layer.phase == Phase::Entering {
                layer.phase = Phase::Open;
            }
        }
    }

    /// Esc: goes back in the menu or closes it, else closes the top sheet. `false` when neither is open and the page
    /// is to go back.
    pub fn back(&mut self, now: Duration) -> bool {
        if let Some(menu) = self.open_menu_mut() {
            if !menu.go_back() {
                menu.layer.leave(now);
            }
            return true;
        }
        let top = self.top_sheet_mut();
        top.map(|sheet| sheet.leave(now)).is_some()
    }

    /// Closes the sheet with this scope, for its close button and a press on the scrim. Ignored unless it is the top
    /// one that is open: a second click on a sheet that leaves must not close the one below.
    pub fn close_sheet(&mut self, scope: Scope, now: Duration) {
        if let Some(sheet) = self.top_sheet_mut()
            && sheet.scope == scope
        {
            sheet.leave(now);
        }
    }

    /// The scope of the top open sheet; those on their way out are not included.
    #[must_use]
    pub fn top_sheet(&self) -> Option<Scope> {
        self.sheets
            .iter()
            .rfind(|sheet| sheet.stays())
            .map(|sheet| sheet.scope)
    }

    /// Whether this is the scope of a sheet or menu on its way out, whose controls do nothing. A toast is none of
    /// them: its Undo works until it is gone.
    #[must_use]
    pub fn is_leaving(&self, scope: Scope) -> bool {
        let menus = self.menus.iter().map(|menu| &menu.layer);
        let mut layers = self.sheets.iter().chain(menus);
        layers.any(|layer| layer.scope == scope && !layer.stays())
    }

    /// The menu that is open; those on their way out are not.
    #[must_use]
    pub fn current_menu(&self) -> Option<&Menu> {
        self.menus.iter().find(|menu| menu.layer.stays())
    }

    /// Closes the menu, for a press outside it.
    pub fn close_menu(&mut self, now: Duration) {
        if let Some(menu) = self.open_menu_mut() {
            menu.layer.leave(now);
        }
    }

    /// An arrow key while a menu is open: up and down select, right opens a submenu and left goes back. `false` when no
    /// menu is open and the focus is to move.
    pub fn move_in_menu(&mut self, direction: Direction) -> bool {
        let Some(menu) = self.open_menu_mut() else {
            return false;
        };
        match direction {
            Direction::Up => menu.select_previous(),
            Direction::Down => menu.select_next(),
            Direction::Right => menu.enter(),
            Direction::Left => {
                menu.go_back();
            }
        }
        true
    }

    /// Selects a line of the open menu, as when the pointer moves over it. A line that is not there is ignored.
    pub fn select_in_menu(&mut self, row: Row) {
        if let Some(menu) = self.open_menu_mut()
            && menu.rows().contains(&row)
        {
            menu.selected = Some(row);
        }
    }

    /// Enter or a click on the selected line of the open menu: opens a submenu, goes back, or returns the token of
    /// the action and closes the menu, unless the item keeps it open.
    pub fn activate_in_menu(&mut self, now: Duration) -> Option<i32> {
        let menu = self.open_menu_mut()?;
        let Row::Item(index) = menu.selected? else {
            menu.go_back();
            return None;
        };
        let item = &menu.items()[index];
        let ItemKind::Action(token) = item.kind else {
            menu.enter();
            return None;
        };
        if !item.keep_open {
            menu.layer.leave(now);
        }
        Some(token)
    }

    /// Undo in the toast: returns its token once and closes the toast.
    pub fn undo(&mut self, now: Duration) -> Option<i32> {
        let toast = self.toast.as_mut()?;
        let token = toast.undo.take()?;
        toast.layer.leave(now);
        Some(token)
    }

    /// The pointer came to rest on a button that has a tooltip. The caller must call
    /// [`hide_tooltip`](Self::hide_tooltip) when the layer or page of the button ends: the button goes without a report
    /// that the pointer left it, and only an opening sheet or menu hides the tooltip by itself.
    pub fn hover(&mut self, text: &str, anchor: Rect, now: Duration) {
        self.tooltip = Some(Tooltip {
            text: text.to_owned(),
            anchor,
            since: now,
            shown: false,
        });
    }

    /// The pointer left the button or was pressed, or the button's layer or page ends: the tooltip hides, or does not
    /// show.
    pub fn hide_tooltip(&mut self) {
        self.tooltip = None;
    }

    /// Does what is due: removes overlays whose exit is over, lets the toast leave and shows the tooltip. Returns the
    /// scopes of the removed overlays, for the focus engine to forget.
    pub fn advance(&mut self, now: Duration) -> Vec<Scope> {
        let Timings {
            sheet,
            menu,
            toast,
            toast_stay,
            tooltip_delay,
        } = self.timings;
        if let Some(toast) = &mut self.toast
            && now >= toast.layer.since + toast_stay
        {
            toast.layer.leave(now);
        }
        if let Some(tooltip) = &mut self.tooltip {
            tooltip.shown = now >= tooltip.since + tooltip_delay;
        }
        let sheets = self
            .sheets
            .extract_if(.., |layer| layer.is_over(sheet, now));
        let menus = self
            .menus
            .extract_if(.., |open| open.layer.is_over(menu, now));
        let toast = self.toast.take_if(|shown| shown.layer.is_over(toast, now));
        sheets
            .chain(menus.map(|menu| menu.layer))
            .chain(toast.map(|toast| toast.layer))
            .map(|layer| layer.scope)
            .collect()
    }

    /// When [`advance`](Self::advance) has something to do next; `None` while nothing is due.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        let times = &self.timings;
        let sheets = self
            .sheets
            .iter()
            .filter_map(|sheet| sheet.end(times.sheet));
        let menus = self
            .menus
            .iter()
            .filter_map(|menu| menu.layer.end(times.menu));
        let toast = self.toast.iter().map(|toast| {
            let layer = &toast.layer;
            layer
                .end(times.toast)
                .unwrap_or(layer.since + times.toast_stay)
        });
        let tooltip = self.tooltip.iter().filter(|tooltip| !tooltip.shown);
        let tooltip = tooltip.map(|tooltip| tooltip.since + times.tooltip_delay);
        sheets.chain(menus).chain(toast).chain(tooltip).min()
    }

    /// The scopes that take the focus, the main one last, for
    /// [`FocusEngine::set_scopes`](crate::focus::FocusEngine::set_scopes): the menu, else the top sheet, else those in
    /// `base` (the player, or the top bar and the page). A toast with Undo adds its own, so that Undo works without a
    /// mouse.
    #[must_use]
    pub fn scopes(&self, base: &[Scope]) -> Vec<Scope> {
        let toast = self.toast.iter();
        let toast = toast.filter(|toast| toast.has_undo() && toast.layer.stays());
        let mut scopes: Vec<Scope> = toast.map(|toast| toast.layer.scope).collect();
        match self.top() {
            Some(layer) => scopes.push(layer.scope),
            None => scopes.extend_from_slice(base),
        }
        scopes
    }

    /// Whether a menu or a sheet is open; Tab does not reach the window buttons then.
    #[must_use]
    pub fn is_modal(&self) -> bool {
        self.top().is_some()
    }

    /// Whether a sheet or menu lies over the page, also while it comes or goes.
    #[must_use]
    pub fn covers(&self) -> bool {
        !self.sheets.is_empty() || !self.menus.is_empty()
    }

    /// The sheets from the bottom to the top, with those on their way out.
    #[must_use]
    pub fn sheets(&self) -> &[Layer] {
        &self.sheets
    }

    /// The menus: at most one that is open, and those on their way out.
    #[must_use]
    pub fn menus(&self) -> &[Menu] {
        &self.menus
    }

    /// The toast.
    #[must_use]
    pub fn toast(&self) -> Option<&Toast> {
        self.toast.as_ref()
    }

    /// The tooltip, once its delay is over.
    #[must_use]
    pub fn tooltip(&self) -> Option<&Tooltip> {
        self.tooltip.as_ref().filter(|tooltip| tooltip.shown)
    }

    fn top_sheet_mut(&mut self) -> Option<&mut Layer> {
        self.sheets.iter_mut().rfind(|sheet| sheet.stays())
    }

    fn open_menu_mut(&mut self) -> Option<&mut Menu> {
        self.menus.iter_mut().find(|menu| menu.layer.stays())
    }

    /// The open menu, else the top sheet.
    fn top(&self) -> Option<&Layer> {
        let menus = self.menus.iter().map(|menu| &menu.layer);
        self.sheets.iter().chain(menus).rfind(|layer| layer.stays())
    }
}

#[cfg(test)]
mod tests {
    use super::Direction::{Down, Left, Right, Up};
    use super::Phase::{Entering, Leaving, Open};
    use super::*;

    const PAGE: [Scope; 2] = [Scope(1), Scope(2)];
    const SHEET: Scope = Scope(3);
    const SECOND: Scope = Scope(4);
    const MENU: Scope = Scope(5);
    const TOAST: Scope = Scope(6);
    const NOWHERE: Rect = Rect {
        x: 1.0,
        y: 2.0,
        width: 3.0,
        height: 4.0,
    };

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn overlays() -> Overlays {
        Overlays::new(Timings {
            sheet: ms(260),
            menu: ms(100),
            toast: ms(200),
            toast_stay: ms(4000),
            tooltip_delay: ms(600),
        })
    }

    fn action(label: &str, token: i32) -> Item {
        Item::action(label, token)
    }

    fn submenu(label: &str, items: Vec<Item>) -> Item {
        Item::opening(label, items)
    }

    /// Play, a line, Rate › (Five, Best › (Ever)), Remove.
    fn items() -> Vec<Item> {
        let line = Item::separator();
        let best = submenu("Best", vec![action("Ever", 30)]);
        let rate = submenu("Rate", vec![action("Five", 20), best]);
        vec![action("Play", 10), line, rate, action("Remove", 11)]
    }

    fn with_menu() -> Overlays {
        let mut overlays = overlays();
        overlays.open_menu(MENU, items(), ms(0));
        overlays
    }

    fn menu(overlays: &Overlays) -> &Menu {
        overlays.menus().last().unwrap()
    }

    fn selected(overlays: &Overlays) -> Option<Row> {
        menu(overlays).selected()
    }

    fn sheet_phases(overlays: &Overlays) -> Vec<Phase> {
        overlays.sheets().iter().map(|sheet| sheet.phase).collect()
    }

    #[test]
    fn a_sheet_enters_opens_leaves_and_is_removed() {
        let mut overlays = overlays();
        overlays.open_sheet(SHEET, ms(0));
        assert_eq!(sheet_phases(&overlays), [Entering]);
        overlays.opened(SECOND);
        assert_eq!(sheet_phases(&overlays), [Entering], "another overlay");
        overlays.opened(SHEET);
        assert_eq!(sheet_phases(&overlays), [Open]);
        assert_eq!(overlays.next_wake(), None);

        overlays.close_sheet(SHEET, ms(1000));
        assert_eq!(sheet_phases(&overlays), [Leaving]);
        overlays.opened(SHEET);
        assert_eq!(sheet_phases(&overlays), [Leaving], "a late event");
        assert_eq!(overlays.next_wake(), Some(ms(1260)));
        assert_eq!(overlays.advance(ms(1259)), []);
        assert_eq!(overlays.advance(ms(1260)), [SHEET]);
        assert!(overlays.sheets().is_empty());
        assert!(!overlays.back(ms(1300)));
    }

    #[test]
    fn only_the_top_open_sheet_closes_by_its_scope() {
        let mut overlays = overlays();
        overlays.open_sheet(SHEET, ms(0));
        overlays.open_sheet(SECOND, ms(0));
        overlays.close_sheet(SHEET, ms(10));
        assert_eq!(sheet_phases(&overlays), [Entering, Entering]);
        for time in [ms(20), ms(30)] {
            overlays.close_sheet(SECOND, time);
            assert_eq!(sheet_phases(&overlays), [Entering, Leaving]);
        }
        assert_eq!(overlays.next_wake(), Some(ms(280)), "not started again");
        overlays.close_sheet(SHEET, ms(40));
        assert_eq!(sheet_phases(&overlays), [Leaving, Leaving]);
    }

    #[test]
    fn a_sheet_or_a_menu_covers_the_page_until_it_is_gone() {
        let mut toast = overlays();
        assert!(!toast.covers(), "nothing open");
        let _ = toast.show_toast(TOAST, "Done", None, ms(0));
        assert!(!toast.covers(), "a toast covers nothing");

        let mut sheet = overlays();
        sheet.open_sheet(SHEET, ms(0));
        assert!(sheet.covers());
        sheet.close_sheet(SHEET, ms(10));
        assert!(sheet.covers(), "while it goes");
        sheet.advance(ms(270));
        assert!(!sheet.covers());

        let mut menu = with_menu();
        assert!(menu.covers());
        menu.close_menu(ms(10));
        assert!(menu.covers(), "while it goes");
        menu.advance(ms(110));
        assert!(!menu.covers());
    }

    #[test]
    fn sheets_and_menus_are_leaving_from_close_to_removal() {
        let mut overlays = with_menu();
        overlays.open_sheet(SHEET, ms(0));
        let _ = overlays.show_toast(TOAST, "Done", Some(1), ms(0));
        let leaving = |overlays: &Overlays| [MENU, SHEET, TOAST].map(|it| overlays.is_leaving(it));
        assert_eq!(leaving(&overlays), [false; 3]);
        overlays.close_menu(ms(0));
        assert_eq!(leaving(&overlays), [true, false, false]);
        overlays.close_sheet(SHEET, ms(0));
        assert_eq!(leaving(&overlays), [true, true, false]);
        overlays.undo(ms(0));
        assert_eq!(leaving(&overlays), [true, true, false], "never a toast");
        overlays.advance(ms(260));
        assert_eq!(leaving(&overlays), [false; 3]);
    }

    #[test]
    fn sheets_stack_and_close_from_the_top() {
        let mut overlays = overlays();
        overlays.open_sheet(SHEET, ms(0));
        overlays.open_sheet(SECOND, ms(0));
        assert_eq!(overlays.scopes(&PAGE), [SECOND]);
        assert!(overlays.back(ms(10)));
        assert_eq!(sheet_phases(&overlays), [Entering, Leaving]);
        assert_eq!(overlays.scopes(&PAGE), [SHEET]);
    }

    #[test]
    fn back_during_exit_acts_on_the_next_layer() {
        let mut overlays = overlays();
        overlays.open_sheet(SHEET, ms(0));
        overlays.open_sheet(SECOND, ms(0));
        overlays.open_menu(MENU, items(), ms(0));
        for scopes in [vec![SECOND], vec![SHEET], PAGE.to_vec()] {
            assert!(overlays.is_modal());
            assert!(overlays.back(ms(10)));
            assert_eq!(overlays.scopes(&PAGE), scopes);
        }
        assert!(!overlays.is_modal());
        assert!(!overlays.back(ms(20)), "the page goes back");
        // The second key did not start the exits again.
        assert_eq!(overlays.advance(ms(270)), [SHEET, SECOND, MENU]);
    }

    #[test]
    fn a_second_menu_closes_the_first() {
        let mut overlays = with_menu();
        overlays.opened(MENU);
        overlays.open_menu(SECOND, vec![action("Other", 1)], ms(50));
        let phases = |overlays: &Overlays| -> Vec<(Scope, Phase)> {
            let menus = overlays.menus().iter();
            menus
                .map(|menu| (menu.layer.scope, menu.layer.phase))
                .collect()
        };
        assert_eq!(phases(&overlays), [(MENU, Leaving), (SECOND, Entering)]);
        assert_eq!(overlays.scopes(&PAGE), [SECOND]);
        overlays.opened(SECOND);
        assert_eq!(overlays.next_wake(), Some(ms(150)));
        assert_eq!(overlays.advance(ms(150)), [MENU]);
        assert_eq!(phases(&overlays), [(SECOND, Open)]);
        assert_eq!(overlays.activate_in_menu(ms(160)), Some(1));
    }

    #[test]
    fn up_and_down_wrap_and_skip_the_line() {
        let mut overlays = with_menu();
        assert_eq!(selected(&overlays), Some(Row::Item(0)));
        for index in [2, 3, 0] {
            assert!(overlays.move_in_menu(Down));
            assert_eq!(selected(&overlays), Some(Row::Item(index)));
        }
        for index in [3, 2, 0] {
            assert!(overlays.move_in_menu(Up));
            assert_eq!(selected(&overlays), Some(Row::Item(index)));
        }
    }

    #[test]
    fn the_ticked_item_is_selected_first_on_every_level() {
        let ticked = |label, token| Item {
            tick: Some(true),
            ..action(label, token)
        };
        let unticked = Item {
            tick: Some(false),
            ..action("Off", 1)
        };
        let tracks = vec![unticked.clone(), ticked("English", 2)];
        let mut overlays = overlays();
        let items = vec![unticked, ticked("Slow", 3), submenu("Audio", tracks)];
        overlays.open_menu(MENU, items, ms(0));
        assert_eq!(selected(&overlays), Some(Row::Item(1)));
        overlays.move_in_menu(Down);
        overlays.move_in_menu(Right);
        assert_eq!(selected(&overlays), Some(Row::Item(1)));
    }

    #[test]
    fn a_ticked_toggle_is_not_selected_first() {
        let looping = Item {
            tick: Some(true),
            toggle: true,
            ..action("Loop", 1)
        };
        let normal = Item {
            tick: Some(true),
            ..action("Normal", 2)
        };
        let mut overlays = overlays();
        overlays.open_menu(MENU, vec![action("Play", 0), looping.clone()], ms(0));
        assert_eq!(selected(&overlays), Some(Row::Item(0)));
        overlays.open_menu(SECOND, vec![action("Play", 0), looping, normal], ms(0));
        assert_eq!(selected(&overlays), Some(Row::Item(2)), "the choice");
    }

    /// Title and Year, of which one is ticked and both keep the menu open, and Show › (All).
    fn sorts(ticked: i32) -> Vec<Item> {
        let sort = |label, token| Item {
            tick: Some(token == ticked),
            keep_open: true,
            ..action(label, token)
        };
        let show = submenu("Show", vec![action("All", 20)]);
        vec![sort("Title", 0), sort("Year", 1), show]
    }

    #[test]
    fn an_item_can_keep_the_menu_open_while_its_tick_moves() {
        let mut overlays = overlays();
        overlays.open_menu(MENU, sorts(0), ms(0));
        overlays.opened(MENU);
        overlays.move_in_menu(Down);
        assert_eq!(overlays.activate_in_menu(ms(10)), Some(1));
        assert_eq!(menu(&overlays).layer.phase, Open);
        overlays.move_in_menu(Up);
        overlays.refresh_menu(MENU, sorts(1));
        assert_eq!(menu(&overlays).items(), sorts(1));
        assert_eq!(selected(&overlays), Some(Row::Item(0)), "not the tick");
    }

    #[test]
    fn a_refresh_keeps_the_level_while_it_exists() {
        let mut overlays = overlays();
        overlays.open_menu(MENU, sorts(0), ms(0));
        overlays.select_in_menu(Row::Item(2));
        overlays.move_in_menu(Right);
        overlays.move_in_menu(Up);
        overlays.refresh_menu(MENU, sorts(1));
        assert_eq!(menu(&overlays).title(), Some("Show"));
        assert_eq!(menu(&overlays).slide(), 1, "as before");
        assert_eq!(menu(&overlays).turns(), 1, "the same level");
        assert_eq!(selected(&overlays), Some(Row::Back));

        let mut without = sorts(1);
        without[2] = action("Reset", 3);
        overlays.refresh_menu(MENU, without);
        assert_eq!(menu(&overlays).title(), None);
        assert_eq!((menu(&overlays).slide(), menu(&overlays).turns()), (-1, 2));
        assert_eq!(selected(&overlays), Some(Row::Item(2)));

        overlays.refresh_menu(MENU, vec![action("Play", 0)]);
        assert_eq!(selected(&overlays), Some(Row::Item(0)), "the line is gone");
    }

    #[test]
    fn a_refresh_goes_back_when_the_opened_item_is_gone() {
        let mut overlays = with_menu();
        overlays.move_in_menu(Down);
        overlays.move_in_menu(Right);
        overlays.move_in_menu(Down);
        overlays.move_in_menu(Right);
        assert_eq!(menu(&overlays).title(), Some("Best"));
        overlays.refresh_menu(MENU, vec![action("Play", 10)]);
        assert_eq!((menu(&overlays).depth(), menu(&overlays).turns()), (0, 3));
        assert_eq!(selected(&overlays), Some(Row::Item(0)));
    }

    #[test]
    fn a_refresh_closes_only_the_levels_that_are_gone() {
        let mut overlays = with_menu();
        for direction in [Down, Right, Down, Right] {
            overlays.move_in_menu(direction);
        }
        assert_eq!(menu(&overlays).title(), Some("Best"));
        let mut without = items();
        without[2] = submenu("Rate", vec![action("Five", 20), action("Four", 21)]);
        overlays.refresh_menu(MENU, without);
        assert_eq!((menu(&overlays).depth(), menu(&overlays).slide()), (1, -1));
        assert_eq!(menu(&overlays).title(), Some("Rate"));
        assert_eq!(selected(&overlays), Some(Row::Item(1)));
    }

    #[test]
    fn a_refresh_is_for_the_open_menu_only() {
        let mut overlays = with_menu();
        overlays.refresh_menu(SECOND, sorts(0));
        assert_eq!(menu(&overlays).items(), items(), "another menu");
        overlays.close_menu(ms(10));
        overlays.refresh_menu(MENU, sorts(0));
        assert_eq!(menu(&overlays).items(), items(), "it closes");
    }

    #[test]
    fn a_level_knows_its_depth_and_where_it_came_from() {
        let mut overlays = with_menu();
        let level = |overlays: &Overlays| {
            let menu = menu(overlays);
            (menu.depth(), menu.slide(), menu.turns())
        };
        assert_eq!(level(&overlays), (0, 0, 0));
        overlays.move_in_menu(Left);
        assert_eq!(level(&overlays), (0, 0, 0), "nowhere to go back to");
        overlays.move_in_menu(Down);
        overlays.move_in_menu(Right);
        assert_eq!(level(&overlays), (1, 1, 1));
        overlays.move_in_menu(Left);
        assert_eq!(level(&overlays), (0, -1, 2));
    }

    #[test]
    fn the_current_menu_is_the_one_that_stays() {
        let mut overlays = with_menu();
        assert_eq!(overlays.current_menu().unwrap().layer.scope, MENU);
        overlays.open_menu(SECOND, items(), ms(10));
        assert_eq!(overlays.current_menu().unwrap().layer.scope, SECOND);
        overlays.close_menu(ms(20));
        assert_eq!(overlays.current_menu(), None);
    }

    #[test]
    fn a_submenu_opens_in_place_and_left_goes_back() {
        let mut overlays = with_menu();
        assert_eq!(menu(&overlays).title(), None);
        overlays.move_in_menu(Right);
        assert_eq!(menu(&overlays).title(), None, "Play has no submenu");
        overlays.move_in_menu(Down);
        assert!(overlays.move_in_menu(Right));
        assert_eq!(menu(&overlays).title(), Some("Rate"));
        assert_eq!(menu(&overlays).items()[0], action("Five", 20));
        assert_eq!(selected(&overlays), Some(Row::Item(0)));
        // The back line is part of the round.
        overlays.move_in_menu(Up);
        assert_eq!(selected(&overlays), Some(Row::Back));
        overlays.move_in_menu(Right);
        assert_eq!(selected(&overlays), Some(Row::Back));
        overlays.move_in_menu(Up);
        assert_eq!(selected(&overlays), Some(Row::Item(1)));

        overlays.move_in_menu(Right);
        assert_eq!(menu(&overlays).title(), Some("Best"));
        assert_eq!(menu(&overlays).items(), [action("Ever", 30)]);
        assert!(overlays.move_in_menu(Left));
        assert_eq!(menu(&overlays).title(), Some("Rate"));
        assert_eq!(selected(&overlays), Some(Row::Item(1)));
        overlays.move_in_menu(Left);
        assert_eq!(selected(&overlays), Some(Row::Item(2)));
        assert!(overlays.move_in_menu(Left), "the menu takes the key");
        assert_eq!(selected(&overlays), Some(Row::Item(2)));
        assert_eq!(menu(&overlays).layer.phase, Entering, "and stays open");
    }

    #[test]
    fn esc_goes_back_a_level_and_closes_on_the_first() {
        let mut overlays = with_menu();
        overlays.move_in_menu(Down);
        overlays.move_in_menu(Right);
        assert!(overlays.back(ms(10)));
        assert_eq!(menu(&overlays).title(), None);
        assert!(overlays.is_modal());
        assert!(overlays.back(ms(20)));
        assert!(!overlays.is_modal());
        assert!(!overlays.move_in_menu(Down), "a closing menu takes no keys");
        assert_eq!(overlays.activate_in_menu(ms(30)), None);
    }

    #[test]
    fn enter_opens_goes_back_or_acts() {
        let mut overlays = with_menu();
        overlays.move_in_menu(Down);
        assert_eq!(overlays.activate_in_menu(ms(10)), None);
        assert_eq!(menu(&overlays).title(), Some("Rate"));
        overlays.move_in_menu(Up);
        assert_eq!(overlays.activate_in_menu(ms(10)), None);
        assert_eq!(menu(&overlays).title(), None);
        overlays.move_in_menu(Down);
        assert_eq!(overlays.activate_in_menu(ms(10)), Some(11));
        assert_eq!(menu(&overlays).layer.phase, Leaving);
    }

    #[test]
    fn the_pointer_selects_a_line_that_exists() {
        let mut overlays = with_menu();
        overlays.select_in_menu(Row::Item(3));
        assert_eq!(selected(&overlays), Some(Row::Item(3)));
        for row in [Row::Item(1), Row::Item(9), Row::Back] {
            overlays.select_in_menu(row);
            assert_eq!(selected(&overlays), Some(Row::Item(3)), "{row:?}");
        }
        overlays.close_menu(ms(10));
        overlays.select_in_menu(Row::Item(0));
        assert_eq!(selected(&overlays), Some(Row::Item(3)));
    }

    #[test]
    fn a_menu_without_items_does_nothing() {
        let mut overlays = overlays();
        overlays.open_menu(MENU, vec![submenu("Empty", Vec::new())], ms(0));
        overlays.move_in_menu(Right);
        assert_eq!(menu(&overlays).title(), None);
        overlays.open_menu(SECOND, Vec::new(), ms(0));
        for direction in [Up, Down, Left, Right] {
            assert!(overlays.move_in_menu(direction));
        }
        assert_eq!(selected(&overlays), None);
        assert_eq!(overlays.activate_in_menu(ms(10)), None);
        assert!(overlays.is_modal());
    }

    #[test]
    fn a_new_toast_replaces_the_old_and_restarts_its_time() {
        let mut overlays = overlays();
        assert_eq!(overlays.show_toast(TOAST, "First", None, ms(0)), None);
        overlays.opened(TOAST);
        assert_eq!(overlays.toast().unwrap().layer.phase, Open);
        assert_eq!(overlays.next_wake(), Some(ms(4000)));
        let replaced = overlays.show_toast(SECOND, "Second", None, ms(3000));
        assert_eq!(replaced, Some(TOAST), "for the focus engine to forget");
        assert_eq!(overlays.next_wake(), Some(ms(7000)));
        assert_eq!(overlays.advance(ms(6999)), []);
        let toast = overlays.toast().unwrap();
        assert_eq!(
            (toast.text.as_str(), toast.layer.phase),
            ("Second", Entering)
        );
        assert_eq!(overlays.advance(ms(7000)), []);
        assert_eq!(overlays.toast().unwrap().layer.phase, Leaving);
        assert_eq!(overlays.next_wake(), Some(ms(7200)));
        assert_eq!(overlays.advance(ms(7199)), []);
        assert_eq!(overlays.advance(ms(7200)), [SECOND]);
        assert_eq!(overlays.toast(), None);
        assert_eq!(overlays.next_wake(), None);
        let _ = overlays.show_toast(TOAST, "Third", None, ms(8000));
        assert!(!overlays.toast().unwrap().has_undo());
    }

    #[test]
    fn undo_returns_the_token_once() {
        let mut overlays = overlays();
        assert_eq!(overlays.undo(ms(0)), None);
        let _ = overlays.show_toast(TOAST, "Marked as watched", Some(7), ms(0));
        assert!(overlays.toast().unwrap().has_undo());
        assert_eq!(overlays.undo(ms(100)), Some(7));
        assert!(overlays.toast().unwrap().has_undo(), "it is still drawn");
        assert_eq!(overlays.undo(ms(150)), None);
        assert_eq!(overlays.next_wake(), Some(ms(300)));
    }

    #[test]
    fn undo_in_a_fading_toast_does_not_hold_it_up() {
        let mut overlays = overlays();
        let _ = overlays.show_toast(TOAST, "Marked as watched", Some(7), ms(0));
        overlays.advance(ms(4000));
        assert_eq!(overlays.undo(ms(4100)), Some(7));
        assert_eq!(overlays.next_wake(), Some(ms(4200)));
    }

    #[test]
    fn the_scopes_follow_what_is_open() {
        let mut overlays = overlays();
        assert_eq!(overlays.scopes(&PAGE), PAGE);
        let _ = overlays.show_toast(SECOND, "Done", None, ms(0));
        assert_eq!(overlays.scopes(&PAGE), PAGE, "nothing to focus in it");
        let _ = overlays.show_toast(TOAST, "Done", Some(1), ms(0));
        assert_eq!(overlays.scopes(&PAGE), [TOAST, PAGE[0], PAGE[1]]);
        overlays.open_sheet(SHEET, ms(0));
        assert_eq!(overlays.scopes(&PAGE), [TOAST, SHEET]);
        overlays.open_menu(MENU, items(), ms(0));
        assert_eq!(overlays.scopes(&PAGE), [TOAST, MENU]);
        overlays.advance(ms(4000));
        assert_eq!(overlays.scopes(&PAGE), [MENU], "the toast leaves");
        overlays.close_menu(ms(4000));
        assert_eq!(overlays.scopes(&PAGE), [SHEET]);
        overlays.close_sheet(SHEET, ms(4000));
        assert_eq!(overlays.scopes(&PAGE), PAGE);
    }

    #[test]
    fn a_tooltip_needs_its_delay_and_a_press_cancels_it() {
        let mut overlays = overlays();
        overlays.hover("Search", NOWHERE, ms(100));
        assert_eq!(overlays.next_wake(), Some(ms(700)));
        overlays.advance(ms(699));
        assert_eq!(overlays.tooltip(), None);
        overlays.advance(ms(700));
        let tooltip = overlays.tooltip().unwrap();
        assert_eq!((tooltip.text.as_str(), tooltip.anchor), ("Search", NOWHERE));
        assert_eq!(overlays.next_wake(), None);
        overlays.hide_tooltip();
        assert_eq!(overlays.tooltip(), None);

        overlays.hover("Search", NOWHERE, ms(1000));
        overlays.hide_tooltip();
        overlays.advance(ms(2000));
        assert_eq!(overlays.tooltip(), None);
    }

    #[test]
    fn an_opening_layer_hides_the_tooltip() {
        for open in [
            (|overlays| overlays.open_sheet(SHEET, ms(700))) as fn(&mut Overlays),
            |overlays| overlays.open_menu(MENU, items(), ms(700)),
        ] {
            let mut overlays = overlays();
            overlays.hover("Search", NOWHERE, ms(0));
            overlays.advance(ms(700));
            open(&mut overlays);
            assert_eq!(overlays.tooltip(), None);
        }
    }

    #[test]
    fn the_earliest_time_is_the_next_to_wake_at() {
        let mut overlays = with_menu();
        overlays.open_sheet(SHEET, ms(0));
        let _ = overlays.show_toast(TOAST, "Done", None, ms(0));
        overlays.close_menu(ms(50));
        overlays.close_sheet(SHEET, ms(0));
        assert_eq!(overlays.next_wake(), Some(ms(150)));
        overlays.advance(ms(150));
        assert_eq!(overlays.next_wake(), Some(ms(260)));
    }

    #[test]
    fn reduced_motion_ends_an_exit_at_once() {
        let mut overlays = overlays();
        overlays.open_sheet(SHEET, ms(0));
        overlays.close_sheet(SHEET, ms(100));
        overlays.set_timings(Timings {
            sheet: ms(0),
            menu: ms(0),
            toast: ms(0),
            toast_stay: ms(4000),
            tooltip_delay: ms(600),
        });
        assert_eq!(overlays.advance(ms(100)), [SHEET]);
        let _ = overlays.show_toast(TOAST, "Done", None, ms(100));
        assert_eq!(overlays.advance(ms(4099)), []);
        assert_eq!(overlays.advance(ms(4100)), [TOAST]);
    }
}
