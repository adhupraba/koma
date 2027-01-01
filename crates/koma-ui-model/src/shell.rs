//! What the shell does with keys, presses and the focus: it joins the focus engine, the overlays and the key map.
//!
//! Slint reports events, `bind` passes them on and then shows what this module says. Times are passed in, as the time
//! since any fixed moment.
#![forbid(unsafe_code)]

use crate::focus::{
    Direction, FocusEngine, List, Node, PLAYER, Point, Rect, Scope, Target, WINDOW, list,
};
use crate::input::{self, Command, Key, Modifiers, PlayerKey, Press};
use crate::nav::{Route, Tab};
use crate::overlay::{Item, Menu, Overlays, Phase, Row, Timings};
use crate::pages::{self, Pages};
use crate::player::{BACK_NODE, PLAY_NODE};
use std::ops::Range;
use std::time::Duration;

/// The focus scope of the top bar.
pub const BAR: Scope = Scope(1);

/// The keys that the focused element keeps for itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyUse {
    /// None but Enter.
    #[default]
    Plain,
    /// Left and Right, as a slider does.
    Sideways,
    /// All that edit a text.
    Text,
}

/// What the shell leaves to its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Back, with no layer open and no page to close.
    Back,
    /// A key of the player, while it is open and nothing lies over it.
    Player(PlayerKey),
    /// Back on the player: the owner closes it, with [`Shell::close_player`].
    ClosePlayer,
    /// Open Search.
    Search,
    /// Open Settings.
    Settings,
    /// Open Manage library.
    Library,
    /// Edit the rows of Home.
    EditHome,
    /// Add files to the library.
    AddFiles,
    /// Show the keyboard shortcuts.
    Shortcuts,
    /// Show what Koma is.
    About,
    /// Open the menu of this element.
    ItemMenu(Target),
    /// An item of a menu was chosen. The menu may still be open, for [`Shell::refresh_menu`] to show what changed: see
    /// [`Item::keep_open`].
    Chosen {
        /// What [`Shell::open_menu`] returned.
        menu: Scope,
        /// The item's token.
        token: i32,
    },
    /// Undo was chosen in the toast with this token.
    Undo(i32),
    /// A sheet with this name started closing (Esc, Backspace, scrim press, or close button).
    SheetClosed(String),
    /// The active page changed (a page was popped or a tab was opened).
    PageChanged,
    /// The last animation of a page that left has ended: the page and its elements are gone.
    PageGone,
}

/// What Slint needs to know about the focus. The numbers only count up: a change starts something.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusState {
    /// Every element reports its place.
    pub census: i32,
    /// The active scopes have changed.
    pub revision: i32,
    /// The window itself takes the focus, so that it goes on receiving keys.
    pub park: i32,
    /// The target takes the focus.
    pub serial: i32,
    /// Another number than before when the target is to scroll into view; 0 when it stays where it is.
    pub show: i32,
    /// The element that has the focus or is to take it.
    pub target: Option<Target>,
    /// Whether the focused element shows its ring.
    pub ring: bool,
}

/// A sheet as Slint draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetView {
    /// Its focus scope.
    pub scope: Scope,
    /// Which sheet it is.
    pub name: String,
    /// Where it is in its life.
    pub phase: Phase,
}

/// Where a menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// The place of the element that opened it.
    pub rect: Rect,
    /// Whether the menu ends at the element's right edge instead of starting at its left one.
    pub at_right: bool,
}

/// A choice in a select.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The select.
    pub owner: Target,
    /// The index of the option.
    pub index: i32,
    /// Counts the choices.
    pub serial: i32,
}

/// The texts of the top bar's menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MainMenu {
    /// Settings.
    pub settings: String,
    /// The key that opens Settings.
    pub settings_hint: String,
    /// Manage library.
    pub library: String,
    /// Edit Home.
    pub edit_home: String,
    /// Add files.
    pub add_files: String,
    /// Keyboard shortcuts.
    pub shortcuts: String,
    /// About Koma.
    pub about: String,
}

/// What a shelf or grid said last.
#[derive(Debug)]
struct ShownList {
    scope: Scope,
    id: String,
    /// The items that have an element.
    shown: Range<usize>,
    /// The number of all items.
    count: usize,
}

/// A select whose menu is open.
#[derive(Debug)]
struct OpenSelect {
    menu: Scope,
    owner: Target,
}

/// Clicks that follow each other like those of a double click.
#[derive(Debug)]
struct ClickRun {
    last: Press,
    /// What was open when the first of them began: the level of the menu, and the page or the player.
    level: Option<MenuLevel>,
    page: Option<Scope>,
    /// Whether the first of them was on a control for the pointer only.
    is_on_aid: bool,
}

/// A menu and its [`turns`](Menu::turns), which together name one level that it showed.
type MenuLevel = (Scope, i32);

/// Whether motion is reduced: when the setting or the system asks for it. The setting cannot override the system.
#[must_use]
pub fn reduced(setting: bool, system: bool) -> bool {
    setting || system
}

/// The focus, the overlays and the keys of a window.
#[derive(Debug)]
pub struct Shell {
    focus: FocusEngine,
    overlays: Overlays,
    page_timings: pages::Timings,
    /// `None` until the first tab opens.
    pages: Option<Pages>,
    /// The scopes below all overlays, the main one last.
    base: Vec<Scope>,
    /// `Some` while the player is open, with the scopes it took the place of.
    player: Option<Vec<Scope>>,
    /// Whether the last key that was pressed, and may still be held, was pressed while the player was open.
    pressed_on_player: bool,
    scopes: Vec<Scope>,
    state: FocusState,
    keys: KeyUse,
    /// How often a target was to scroll into view.
    shown: i32,
    /// How many layers were opened.
    layers: i32,
    /// The shelves and grids of the pages.
    lists: Vec<ShownList>,
    sheets: Vec<(Scope, String)>,
    anchors: Vec<(Scope, Anchor)>,
    /// The element with the tooltip.
    hovered: Option<Target>,
    select: Option<OpenSelect>,
    /// The menu of the top bar, the last time it was opened.
    main_menu: Option<Scope>,
    choice: Option<Choice>,
    clicks: Option<ClickRun>,
    /// Tab was left to Slint, or with Shift, which is `true`; the element that takes the focus next does so by it.
    tabbed: Option<bool>,
}

impl Shell {
    /// A window without pages or overlays.
    #[must_use]
    pub fn new(timings: Timings, page_timings: pages::Timings) -> Self {
        Self {
            focus: FocusEngine::new(),
            overlays: Overlays::new(timings),
            page_timings,
            pages: None,
            base: Vec::new(),
            player: None,
            pressed_on_player: false,
            scopes: Vec::new(),
            state: FocusState::default(),
            keys: KeyUse::Plain,
            shown: 0,
            layers: 0,
            lists: Vec::new(),
            sheets: Vec::new(),
            anchors: Vec::new(),
            hovered: None,
            select: None,
            main_menu: None,
            choice: None,
            clicks: None,
            tabbed: None,
        }
    }

    /// Changes how long overlays and pages take, as when motion is reduced.
    pub fn set_timings(&mut self, timings: Timings, page_timings: pages::Timings) {
        self.overlays.set_timings(timings);
        self.page_timings = page_timings;
        if let Some(pages) = &mut self.pages {
            pages.set_timings(page_timings);
        }
    }

    /// Sets the scopes below all overlays, the main one last, in a window without pages; with pages the shell does it.
    /// Layers have scopes below zero; these must not.
    pub fn set_base(&mut self, scopes: &[Scope]) {
        self.base = scopes.to_vec();
        self.update_scopes();
    }

    // ----- Keys and commands

    /// A key was pressed, or, with `repeat`, is held down and the system presses it again. Says whether it is used up; if
    /// not, it is for the focused element. The event is for the owner. Tab is used up only inside a shelf or grid, where
    /// it goes to the next item by number. A held key plays or pauses once, and a held Back goes back once from the
    /// player, not on through the pages below.
    pub fn key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
        now: Duration,
    ) -> (bool, Option<Event>) {
        self.focus.key_pressed();
        self.tabbed = None;
        if !repeat {
            self.pressed_on_player = self.player_open();
        }
        let sideways = matches!(key, Key::Arrow(Direction::Left | Direction::Right));
        if sideways && self.keys == KeyUse::Sideways {
            return (false, None);
        }
        if !modifiers.control && !modifiers.other {
            match key {
                Key::Tab => return (self.tab(modifiers.shift), None),
                Key::Backtab => return (self.tab(true), None),
                _ => {}
            }
        }
        if self.player_open()
            && !self.overlays.is_modal()
            && let Some(key) = input::player_key(key, modifiers)
        {
            // The skips go on while their key is held.
            let acts = !repeat || key != PlayerKey::Toggle;
            return (true, acts.then_some(Event::Player(key)));
        }
        let command = input::command(key, modifiers, self.keys == KeyUse::Text);
        let from_player = self.player_open() || self.pressed_on_player;
        if repeat && from_player && command == Some(Command::Back) {
            return (true, None);
        }
        command.map_or((false, None), |command| self.command(command, now))
    }

    /// Does what a key or a gamepad asks for; the result is that of [`key`](Self::key). Activating is always left to
    /// the focused element, which knows what it does.
    pub fn command(&mut self, command: Command, now: Duration) -> (bool, Option<Event>) {
        let event = match command {
            Command::Activate => return (false, None),
            Command::Move(direction) => {
                self.move_focus(direction);
                None
            }
            Command::Back => {
                let top_sheet = self
                    .overlays
                    .current_menu()
                    .is_none()
                    .then(|| self.overlays.top_sheet())
                    .flatten();
                if self.overlays.back(now) {
                    self.update_scopes();
                    self.follow_menu();
                    top_sheet.and_then(|scope| self.sheet_name(scope).map(Event::SheetClosed))
                } else if self.player_open() {
                    Some(Event::ClosePlayer)
                } else if self.pop_page(now) {
                    Some(Event::PageChanged)
                } else {
                    Some(Event::Back)
                }
            }
            // A sheet, a menu or the player keeps what is below it as it is.
            _ if self.overlays.is_modal() || self.player_open() => None,
            Command::Search => Some(Event::Search),
            Command::Settings => Some(Event::Settings),
            Command::ItemMenu => self.focus.focus().cloned().map(Event::ItemMenu),
        };
        (true, event)
    }

    /// Tab, or with Shift `back`, in a shelf or grid. Slint knows only the items that have an element, so while a held key
    /// is faster than the scrolling it would leave the list in the middle. False leaves the key to Slint.
    fn tab(&mut self, back: bool) -> bool {
        let used = self.tab_in_list(back);
        self.tabbed = (!used).then_some(back);
        used
    }

    fn tab_in_list(&mut self, back: bool) -> bool {
        let focus = self.focus.focus();
        let cell = focus.and_then(|focus| Some((focus.scope, list::cell_of(&focus.id)?)));
        let Some((scope, (id, index))) = cell else {
            return false;
        };
        let mut lists = self.lists.iter();
        let Some(list) = lists.find(|list| list.scope == scope && list.id == id) else {
            return false;
        };
        let next = if back {
            index.min(list.count).checked_sub(1)
        } else {
            Some(index + 1).filter(|next| *next < list.count)
        };
        if let Some(next) = next {
            let missing = !list.shown.contains(&next);
            let id = list::cell_id(id, next);
            self.go_to_item(scope, &id, missing);
            return true;
        }
        // The first or last item. Slint goes on from its element, which is there after the scrolling.
        let waits = index < list.count && !list.shown.contains(&index);
        if waits {
            self.show_target();
        }
        waits
    }

    /// Gives the focus to an item of a list, which scrolls there. While it is `missing`, the window takes the keys.
    fn go_to_item(&mut self, scope: Scope, id: &str, missing: bool) {
        self.focus.gained(scope, id);
        self.keys = KeyUse::Plain;
        self.aim();
        self.show_target();
        if missing {
            self.state.park += 1;
        }
    }

    /// Where Tab, or with Shift `back`, enters the list of this item: at its first or last item. Slint came to the first or
    /// last one that has an element, which in a scrolled list is another one. `None` when that is right.
    fn list_end(&self, scope: Scope, id: &str, back: bool) -> Option<String> {
        let (name, index) = list::cell_of(id)?;
        let mut lists = self.lists.iter();
        let list = lists.find(|list| list.scope == scope && list.id == name)?;
        let end = if back {
            list.count.saturating_sub(1)
        } else {
            0
        };
        (index != end).then(|| list::cell_id(name, end))
    }

    fn move_focus(&mut self, direction: Direction) {
        if self.overlays.move_in_menu(direction) {
            self.follow_menu();
        } else if self.focus.request(direction) {
            self.state.census += 1;
        }
    }

    // ----- Focus

    /// What Slint needs to know about the focus.
    #[must_use]
    pub fn focus_state(&self) -> FocusState {
        FocusState {
            ring: self.focus.ring(),
            ..self.state.clone()
        }
    }

    /// Whether the elements of a scope can take the focus.
    #[must_use]
    pub fn is_active(&self, scope: Scope) -> bool {
        self.scopes.contains(&scope)
    }

    /// An element reports its place in a census.
    pub fn report(&mut self, node: Node) {
        self.focus.report(node);
    }

    /// A shelf or grid reports itself in a census.
    pub fn report_list(&mut self, list: List) {
        self.focus.report_list(list);
    }

    /// All elements have reported.
    pub fn resolve(&mut self) {
        let resolution = self.focus.resolve();
        if resolution.target.is_some() {
            self.aim();
        }
        if resolution.moved {
            self.show_target();
        }
        if resolution.missing {
            // Until the item is there, Enter must not reach the element before.
            self.state.park += 1;
        }
        if resolution.again {
            self.state.census += 1;
        }
    }

    /// An element took the focus: after Tab, a click or our own request.
    pub fn gained(&mut self, scope: Scope, id: &str, keys: KeyUse) {
        if !self.is_active(scope) {
            return;
        }
        let tabbed = self.tabbed.take();
        if let Some(end) = tabbed.and_then(|back| self.list_end(scope, id, back)) {
            // Whether it has an element or not: the window has the keys until it takes the focus.
            self.go_to_item(scope, &end, true);
            return;
        }
        self.focus.gained(scope, id);
        self.keys = keys;
        let target = self.focus.focus().cloned();
        // An item that comes back into view while its list is scrolled has the focus already: it must not scroll back.
        if target != self.state.target {
            self.state.target = target;
            if self.focus.ring() {
                self.show_target();
            } else {
                self.state.show = 0;
            }
        }
        let menu = self.overlays.current_menu();
        let menu = menu.filter(|menu| menu.layer.scope == scope);
        if let Some(row) = menu.and_then(|menu| row_of(menu, id)) {
            self.overlays.select_in_menu(row);
        }
    }

    /// The pointer was pressed anywhere: the ring and the tooltip hide.
    pub fn pointer_pressed(&mut self) {
        self.focus.pointer_pressed();
        self.tabbed = None;
        self.overlays.hide_tooltip();
    }

    /// The left button went down on a control, at this place in the window. An `aid` is a control for the pointer only, as
    /// the buttons of a shelf. Returns whether the press may give the control the focus: not when it goes on with clicks that
    /// began on an aid, as in [`takes_click`](Self::takes_click).
    pub fn click_begins(&mut self, place: Point, aid: bool, now: Duration) -> bool {
        let last = Press { place, at: now };
        let run = self.clicks.take().filter(|run| last.repeats(&run.last));
        self.clicks = Some(match run {
            Some(run) => ClickRun { last, ..run },
            None => ClickRun {
                last,
                level: self.menu_level(),
                page: self.current_page(),
                is_on_aid: aid,
            },
        });
        !self.is_below_aid(aid)
    }

    /// Whether the clicks began on a control for the pointer only and this one is not such a control.
    fn is_below_aid(&self, aid: bool) -> bool {
        !aid && self.clicks.as_ref().is_some_and(|run| run.is_on_aid)
    }

    /// Whether a click of the pointer on a control of this scope counts. It does not in a layer on its way out, nor in a
    /// menu that got to this level, or a page that became the current one, only after the clicks began: the second click of
    /// a double click that opened it was not meant for what is there now. The top bar takes every click, so Back can be
    /// clicked quickly. An `aid`, a control for the pointer only, goes when it has nothing left to do, so clicks that began
    /// on one count only for such controls and not for what was below it. Keys and screen readers do not ask.
    #[must_use]
    pub fn takes_click(&self, scope: Scope, aid: bool) -> bool {
        let level = self.menu_level();
        let is_in_menu = level.is_some_and(|(menu, _)| menu == scope);
        let clicks = self.clicks.as_ref();
        let is_stray = is_in_menu && clicks.is_some_and(|run| run.level != level);
        let page = self.current_page();
        let is_on_new_page = page == Some(scope) && clicks.is_some_and(|run| run.page != page);
        let is_below_aid = self.is_below_aid(aid);
        !is_stray && !is_on_new_page && !is_below_aid && !self.overlays.is_leaving(scope)
    }

    /// The screen that is on top: the player, else the current page.
    fn current_page(&self) -> Option<Scope> {
        let page = || self.pages.as_ref().map(Pages::current);
        self.player_open().then_some(PLAYER).or_else(page)
    }

    fn menu_level(&self) -> Option<MenuLevel> {
        let menu = self.overlays.current_menu();
        menu.map(|menu| (menu.layer.scope, menu.turns()))
    }

    /// A list of `count` items has elements for these only. If the focus was on another one, the window takes the keys
    /// until that item is back.
    pub fn list_shows(&mut self, scope: Scope, id: &str, shown: Range<usize>, count: usize) {
        let focus = self.focus.focus().filter(|focus| focus.scope == scope);
        let cell = focus.and_then(|focus| list::cell_of(&focus.id));
        if cell.is_some_and(|(list, index)| list == id && !shown.contains(&index)) {
            self.state.park += 1;
        }
        self.lists
            .retain(|list| list.scope != scope || list.id != id);
        self.lists.push(ShownList {
            scope,
            id: id.to_owned(),
            shown,
            count,
        });
    }

    /// The items of a list that have an element, as the screen last told with [`list_shows`](Self::list_shows); none for
    /// a list it has not told of. For the owner's tests: an element out of the window is not found by them.
    #[must_use]
    pub fn with_elements(&self, scope: Scope, id: &str) -> Range<usize> {
        let mut lists = self.lists.iter();
        let list = lists.find(|list| list.scope == scope && list.id == id);
        list.map_or(0..0, |list| list.shown.clone())
    }

    /// Where a page that is opening puts its focus, when the focus has no place in it to go back to. Call it before the
    /// page has the focus; later it changes nothing.
    pub fn prefer(&mut self, scope: Scope, id: &str) {
        self.focus.prefer(scope, id);
    }

    /// The element of `scope` that has the focus, or had it last, also in a page that is covered.
    #[must_use]
    pub fn focused_in(&self, scope: Scope) -> Option<&str> {
        self.focus.held(scope)
    }

    /// The element of `scope` that was called `from` is now called `to`, as when the rows of a list move. The focus
    /// stays with it, and nothing scrolls.
    pub fn renamed(&mut self, scope: Scope, from: &str, to: &str) {
        let focus = self.focus.focus();
        let focused = focus.is_some_and(|focus| focus.scope == scope && focus.id == from);
        self.focus.rename(scope, from, to);
        if !focused {
            return;
        }
        self.aim();
        // An item without an element takes the focus when it has one; until then the window takes the keys.
        let missing = list::cell_of(to).is_some_and(|(name, index)| {
            let mut lists = self.lists.iter();
            lists.any(|list| list.scope == scope && list.id == name && !list.shown.contains(&index))
        });
        if missing {
            self.state.park += 1;
        }
    }

    /// A page or an overlay exists since the last turn, in its closed form: it opens, and its elements can take the
    /// focus.
    pub fn inserted(&mut self, scope: Scope, now: Duration) {
        self.overlays.opened(scope);
        if let Some(pages) = &mut self.pages {
            pages.inserted(scope, now);
        }
        if self.focus.created(scope) {
            self.state.census += 1;
        }
    }

    // ----- Pages

    /// Opens a tab at its first page: the first one at once, later ones over the pages before.
    pub fn open_tab(&mut self, tab: Tab, now: Duration) {
        if let Some(pages) = &mut self.pages {
            for gone in pages.switch_tab(tab, now) {
                self.focus.forget(gone);
                self.lists.retain(|list| list.scope != gone);
            }
        } else {
            self.pages = Some(Pages::new(tab, self.page_timings));
        }
        self.follow_pages();
    }

    /// Opens a page above the current one.
    pub fn open_page(&mut self, route: Route, now: Duration) {
        if let Some(pages) = &mut self.pages {
            pages.push(route, now);
        }
        self.follow_pages();
    }

    /// Pops the current page without touching open overlays. Returns `false` at the first page of a tab.
    pub fn pop_page(&mut self, now: Duration) -> bool {
        let popped = self.pages.as_mut().is_some_and(|pages| pages.pop(now));
        if popped {
            self.follow_pages();
        }
        popped
    }

    /// Whether a page is scrolled so far that it lies under the top bar.
    pub fn page_scrolled(&mut self, scope: Scope, scrolled: bool) {
        if let Some(pages) = &mut self.pages {
            pages.set_scrolled(scope, scrolled);
        }
    }

    /// The pages, to draw them; `None` until the first tab opens.
    #[must_use]
    pub fn pages(&self) -> Option<&Pages> {
        self.pages.as_ref()
    }

    /// The window buttons, the bar and the current page take the keys, or the window buttons and the player.
    fn follow_pages(&mut self) {
        if self.player_open() {
            self.set_base(&[WINDOW, PLAYER]);
        } else if let Some(pages) = &self.pages {
            self.set_base(&[WINDOW, BAR, pages.current()]);
        }
    }

    // ----- The player

    /// Opens the player over the bar and the pages. Play/pause gets the focus.
    pub fn open_player(&mut self) {
        if self.player_open() {
            return;
        }
        self.player = Some(self.base.clone());
        self.follow_pages();
        self.focus.prefer(PLAYER, PLAY_NODE);
    }

    /// Closes the player; the focus goes back to where it was on the page. False when it was not open.
    pub fn close_player(&mut self) -> bool {
        let Some(below) = self.player.take() else {
            return false;
        };
        if self.pages.is_some() {
            self.follow_pages();
        } else {
            self.set_base(&below);
        }
        self.focus.forget(PLAYER);
        true
    }

    /// The controls of the player hid: their tooltip goes with them, also one that is still to show. Slint tells only
    /// with the next pointer event that the pointer is no longer on them. The focus goes from Back to play/pause, so that
    /// Enter does not close the player by a button that is not there to see.
    pub fn player_controls_hid(&mut self) {
        self.overlays.hide_tooltip();
        let focus = self.focus.focus();
        if focus.is_some_and(|focus| focus.scope == PLAYER && focus.id == BACK_NODE) {
            self.focus.gained(PLAYER, PLAY_NODE);
            self.aim();
        }
    }

    /// Whether the player is open.
    #[must_use]
    pub fn player_open(&self) -> bool {
        self.player.is_some()
    }

    // ----- Overlays

    /// Opens a sheet above the others; the name tells Slint which.
    pub fn open_sheet(&mut self, name: &str, now: Duration) -> Scope {
        let scope = self.new_layer();
        self.sheets.push((scope, name.to_owned()));
        self.overlays.open_sheet(scope, now);
        self.update_scopes();
        scope
    }

    /// Closes the sheet with this scope, as [`Overlays::close_sheet`] does: only the top one that is open.
    /// Returns [`Event::SheetClosed`] when this call starts closing the sheet.
    pub fn close_sheet(&mut self, sheet: Scope, now: Duration) -> Option<Event> {
        let closes = self.overlays.top_sheet() == Some(sheet);
        self.overlays.close_sheet(sheet, now);
        self.update_scopes();
        closes
            .then_some(sheet)
            .and_then(|scope| self.sheet_name(scope).map(Event::SheetClosed))
    }

    /// Whether this sheet is there and not on its way out, for an owner that may have missed that it closed.
    #[must_use]
    pub fn sheet_is_open(&self, sheet: Scope) -> bool {
        let mut layers = self.overlays.sheets().iter();
        layers.any(|layer| layer.scope == sheet && layer.phase != Phase::Leaving)
    }

    fn sheet_name(&self, scope: Scope) -> Option<String> {
        self.sheets
            .iter()
            .find(|(sheet, _)| *sheet == scope)
            .map(|(_, name)| name.clone())
    }

    /// Opens a menu in place of the one that is open.
    pub fn open_menu(&mut self, items: Vec<Item>, anchor: Anchor, now: Duration) -> Scope {
        let scope = self.new_layer();
        self.anchors.push((scope, anchor));
        self.overlays.open_menu(scope, items, now);
        let parked = self.state.park;
        self.update_scopes();
        if self.follow_menu() {
            // The line takes the focus when it is created, which may be before the window would take it.
            self.state.park = parked;
        }
        scope
    }

    /// Gives the open menu with this scope new items, as [`Overlays::refresh_menu`] does. The focus goes to the selected
    /// line, whose id is another one when a level closed, but stays on Undo in a toast. Ignored when the menu is no
    /// longer open.
    pub fn refresh_menu(&mut self, menu: Scope, items: Vec<Item>) {
        let open = self.overlays.current_menu();
        if open.is_none_or(|open| open.layer.scope != menu) {
            return;
        }
        self.overlays.refresh_menu(menu, items);
        // Without a focus, as in a menu that had no lines, the menu is where it belongs.
        let focus = self.focus.focus();
        let is_elsewhere = focus.is_some_and(|focus| focus.scope != menu);
        if !is_elsewhere && !self.follow_menu() {
            self.state.park += 1;
            self.state.target = None;
        }
    }

    /// Opens the menu of the top bar. A choice in it is an event of its own.
    pub fn open_main_menu(&mut self, texts: &MainMenu, anchor: Anchor, now: Duration) {
        let item = |label: &str, icon: &str, token| Item {
            icon: icon.to_owned(),
            ..Item::action(label, token)
        };
        let items = vec![
            Item {
                hint: texts.settings_hint.clone(),
                ..item(&texts.settings, "gear-six", 0)
            },
            item(&texts.library, "books", 1),
            item(&texts.edit_home, "sliders-horizontal", 2),
            item(&texts.add_files, "plus", 3),
            Item::separator(),
            item(&texts.shortcuts, "keyboard", 4),
            item(&texts.about, "info", 5),
        ];
        self.main_menu = Some(self.open_menu(items, anchor, now));
    }

    /// Opens the menu of a select. The choice comes back in [`choice`](Self::choice).
    pub fn open_select(
        &mut self,
        owner: Target,
        options: &[String],
        current: i32,
        anchor: Anchor,
        now: Duration,
    ) {
        let items = (0..).zip(options).map(|(index, option)| Item {
            tick: Some(index == current),
            ..Item::action(option, index)
        });
        let menu = self.open_menu(items.collect(), anchor, now);
        self.select = Some(OpenSelect { menu, owner });
    }

    /// Closes the menu, for a press outside it.
    pub fn close_menu(&mut self, now: Duration) {
        self.overlays.close_menu(now);
        self.update_scopes();
    }

    /// The pointer moved to a line of the open menu.
    pub fn point_in_menu(&mut self, id: &str) {
        let menu = self.overlays.current_menu();
        if let Some(row) = menu.and_then(|menu| row_of(menu, id)) {
            self.overlays.select_in_menu(row);
            self.follow_menu();
        }
    }

    /// Enter or a click on a line of the open menu.
    pub fn choose_in_menu(&mut self, id: &str, now: Duration) -> Option<Event> {
        let open = self.overlays.current_menu()?;
        let (menu, row) = (open.layer.scope, row_of(open, id)?);
        self.overlays.select_in_menu(row);
        let token = self.overlays.activate_in_menu(now);
        self.update_scopes();
        self.follow_menu();
        let token = token?;
        if self.main_menu == Some(menu) {
            return main_event(token);
        }
        let Some(select) = self.select.take_if(|select| select.menu == menu) else {
            return Some(Event::Chosen { menu, token });
        };
        let before = self.choice.as_ref().map_or(0, |choice| choice.serial);
        self.choice = Some(Choice {
            owner: select.owner,
            index: token,
            serial: before + 1,
        });
        None
    }

    /// The latest choice in a select.
    #[must_use]
    pub fn choice(&self) -> Option<&Choice> {
        self.choice.as_ref()
    }

    /// Shows a toast in place of the one before; with a token it has Undo.
    pub fn show_toast(&mut self, text: &str, undo: Option<i32>, now: Duration) {
        let scope = self.new_layer();
        let replaced = self.overlays.show_toast(scope, text, undo, now);
        self.update_scopes();
        if let Some(replaced) = replaced {
            self.focus.forget(replaced);
        }
    }

    /// Undo in the toast.
    pub fn undo(&mut self, now: Duration) -> Option<Event> {
        let token = self.overlays.undo(now);
        self.update_scopes();
        token.map(Event::Undo)
    }

    /// The pointer came to an element that has a tooltip. One on a layer or page that is leaving shows none.
    pub fn hover(&mut self, element: Target, text: &str, anchor: Rect, now: Duration) {
        if !self.stays(element.scope) {
            return;
        }
        self.hovered = Some(element);
        self.overlays.hover(text, anchor, now);
    }

    /// The pointer left an element. The pointer may have come to the next one before.
    pub fn unhover(&mut self, element: &Target) {
        if self.hovered.as_ref() == Some(element) {
            self.overlays.hide_tooltip();
        }
    }

    /// Does what is due. Returns [`Event::PageGone`] when pages that left are gone now.
    pub fn advance(&mut self, now: Duration) -> Option<Event> {
        for gone in self.overlays.advance(now) {
            self.focus.forget(gone);
            self.sheets.retain(|(scope, _)| *scope != gone);
            self.anchors.retain(|(scope, _)| *scope != gone);
        }
        let mut page_gone = None;
        if let Some(pages) = &mut self.pages {
            for gone in pages.advance(now) {
                self.focus.forget(gone);
                self.lists.retain(|list| list.scope != gone);
                page_gone = Some(Event::PageGone);
            }
        }
        self.update_scopes();
        page_gone
    }

    /// When [`advance`](Self::advance) has something to do next.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        let pages = self.pages.as_ref().and_then(Pages::next_wake);
        self.overlays.next_wake().into_iter().chain(pages).min()
    }

    /// The overlays, to draw them.
    #[must_use]
    pub fn overlays(&self) -> &Overlays {
        &self.overlays
    }

    /// The sheets from the bottom to the top.
    #[must_use]
    pub fn sheets(&self) -> Vec<SheetView> {
        let layers = self.overlays.sheets().iter().zip(&self.sheets);
        let sheets = layers.map(|(layer, (_, name))| SheetView {
            scope: layer.scope,
            name: name.clone(),
            phase: layer.phase,
        });
        sheets.collect()
    }

    /// The menus, the open one last, each with the place where it opens.
    pub fn menus(&self) -> impl Iterator<Item = (&Menu, Anchor)> {
        let anchors = self.anchors.iter().map(|(_, anchor)| *anchor);
        self.overlays.menus().iter().zip(anchors)
    }

    fn new_layer(&mut self) -> Scope {
        self.layers += 1;
        Scope(-self.layers)
    }

    /// The target takes the focus.
    fn aim(&mut self) {
        self.state.target = self.focus.focus().cloned();
        self.state.serial += 1;
        self.state.show = 0;
    }

    /// The target scrolls into view.
    fn show_target(&mut self) {
        self.shown += 1;
        self.state.show = self.shown;
    }

    /// The selected line of the open menu takes the focus, if there is one.
    fn follow_menu(&mut self) -> bool {
        let menu = self.overlays.current_menu();
        let Some((menu, row)) = menu.and_then(|menu| Some((menu, menu.selected()?))) else {
            return false;
        };
        let id = row_id(menu.depth(), row);
        self.focus.gained(menu.layer.scope, &id);
        self.aim();
        true
    }

    /// Whether a scope is there and not on its way out. Those of the base stay while a layer covers them: the window
    /// buttons lie above the sheets.
    fn stays(&self, scope: Scope) -> bool {
        self.is_active(scope) || self.base.contains(&scope)
    }

    fn update_scopes(&mut self) {
        let scopes = self.overlays.scopes(&self.base);
        if self.focus.set_scopes(&scopes) {
            self.state.census += 1;
            self.state.park += 1;
            self.state.target = None;
            self.keys = KeyUse::Plain;
        }
        if scopes != self.scopes {
            self.state.revision += 1;
            self.scopes = scopes;
        }
        // An element that leaves with its layer or page does not report that the pointer left it.
        let hovered = self.hovered.as_ref();
        if hovered.is_some_and(|element| !self.stays(element.scope)) {
            self.hovered = None;
            self.overlays.hide_tooltip();
        }
    }
}

/// What an item of the top bar's menu asks for.
fn main_event(token: i32) -> Option<Event> {
    let events = [
        Event::Settings,
        Event::Library,
        Event::EditHome,
        Event::AddFiles,
        Event::Shortcuts,
        Event::About,
    ];
    events.into_iter().nth(usize::try_from(token).ok()?)
}

/// The id of a line in the menu's focus scope. The level is part of it: the elements of the level before live a moment
/// longer and must not take the focus.
#[must_use]
pub fn row_id(depth: usize, row: Row) -> String {
    match row {
        Row::Back => format!("{depth}/back"),
        Row::Item(index) => format!("{depth}/{index}"),
    }
}

/// The line with that id, if it is one of the level that shows.
fn row_of(menu: &Menu, id: &str) -> Option<Row> {
    let mut rows = menu.rows().into_iter();
    rows.find(|row| row_id(menu.depth(), *row) == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Scope = Scope(2);
    const PLAIN: Modifiers = Modifiers {
        control: false,
        shift: false,
        other: false,
    };

    const TIMINGS: Timings = Timings {
        sheet: ms(260),
        menu: ms(140),
        toast: ms(200),
        toast_stay: ms(4000),
        tooltip_delay: ms(600),
    };

    const PAGE_TIMINGS: pages::Timings = pages::Timings {
        nav: ms(240),
        tab: ms(300),
    };

    const fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }

    fn rect(x: f32, y: f32) -> Rect {
        Rect {
            x,
            y,
            width: 10.0,
            height: 10.0,
        }
    }

    fn anchor() -> Anchor {
        Anchor {
            rect: rect(5.0, 6.0),
            at_right: true,
        }
    }

    fn target(scope: Scope, id: &str) -> Target {
        Target {
            scope,
            id: id.to_owned(),
        }
    }

    /// Reports a button of the bar and two of the page, or those given, and resolves.
    fn census(shell: &mut Shell, nodes: &[(Scope, &str, f32, f32)]) {
        for (scope, id, x, y) in nodes {
            shell.report(Node {
                scope: *scope,
                id: (*id).to_owned(),
                rect: rect(*x, *y),
            });
        }
        shell.resolve();
    }

    const WINDOW: [(Scope, &str, f32, f32); 3] = [
        (BAR, "menu", 0.0, 0.0),
        (PAGE, "a", 0.0, 50.0),
        (PAGE, "b", 0.0, 100.0),
    ];

    /// A window with a bar and a page whose first element has the focus.
    fn shell() -> Shell {
        let mut shell = Shell::new(TIMINGS, PAGE_TIMINGS);
        shell.set_base(&[BAR, PAGE]);
        shell.inserted(BAR, ms(0));
        shell.inserted(PAGE, ms(0));
        census(&mut shell, &WINDOW);
        shell.gained(PAGE, "a", KeyUse::Plain);
        shell
    }

    fn items() -> Vec<Item> {
        vec![
            Item::action("One", 10),
            Item::opening("More", vec![Item::action("Deep", 20)]),
        ]
    }

    fn press(shell: &mut Shell, key: Key) -> (bool, Option<Event>) {
        shell.key(key, PLAIN, false, ms(0))
    }

    /// The system presses a key again while it is held.
    fn held(shell: &mut Shell, key: Key) -> (bool, Option<Event>) {
        shell.key(key, PLAIN, true, ms(0))
    }

    fn selected(shell: &Shell) -> Option<Row> {
        shell.overlays().current_menu().unwrap().selected()
    }

    #[test]
    fn motion_is_reduced_when_the_setting_or_the_system_asks() {
        assert!(!reduced(false, false));
        assert!(reduced(true, false));
        assert!(reduced(false, true));
        assert!(reduced(true, true));
    }

    #[test]
    fn the_first_census_gives_the_page_the_focus() {
        let mut shell = Shell::new(TIMINGS, PAGE_TIMINGS);
        assert_eq!(shell.focus_state(), FocusState::default());
        shell.set_base(&[BAR, PAGE]);
        let state = shell.focus_state();
        assert_eq!((state.census, state.revision, state.park), (1, 1, 1));
        assert!(shell.is_active(BAR) && shell.is_active(PAGE));
        assert!(!shell.is_active(Scope(3)));
        census(&mut shell, &WINDOW);
        let state = shell.focus_state();
        assert_eq!(state.target, Some(target(PAGE, "a")));
        assert_eq!((state.serial, state.census), (1, 1));
    }

    #[test]
    fn the_same_base_changes_nothing() {
        let mut shell = shell();
        let before = shell.focus_state();
        shell.set_base(&[BAR, PAGE]);
        assert_eq!(shell.focus_state(), before);
        shell.set_base(&[Scope(3), PAGE]);
        let after = shell.focus_state();
        assert_eq!(after.revision, before.revision + 1);
        assert_eq!(after.census, before.census, "the main scope is the same");
        assert_eq!(after.target, before.target);
    }

    #[test]
    fn an_arrow_key_counts_the_elements_and_moves() {
        let mut shell = shell();
        let before = shell.focus_state();
        assert_eq!(press(&mut shell, Key::Arrow(Direction::Down)), (true, None));
        assert_eq!(shell.focus_state().census, before.census + 1);
        assert!(shell.focus_state().ring);
        // A second key waits for the census that runs.
        press(&mut shell, Key::Arrow(Direction::Up));
        assert_eq!(shell.focus_state().census, before.census + 1);
        census(&mut shell, &WINDOW);
        let state = shell.focus_state();
        assert_eq!(state.target, Some(target(PAGE, "b")));
        assert_eq!(state.serial, before.serial + 1);
        assert_eq!(state.census, before.census + 2, "for the second key");
        census(&mut shell, &WINDOW);
        assert_eq!(shell.focus_state().target, Some(target(PAGE, "a")));
        assert_eq!(shell.focus_state().census, before.census + 2);
    }

    #[test]
    fn a_census_that_moves_nothing_starts_nothing() {
        let mut shell = shell();
        press(&mut shell, Key::Arrow(Direction::Left));
        let before = shell.focus_state();
        census(&mut shell, &WINDOW);
        assert_eq!(shell.focus_state(), before);
    }

    #[test]
    fn a_page_that_comes_later_gets_the_move_that_waited() {
        let mut shell = shell();
        shell.set_base(&[BAR, Scope(3)]);
        census(&mut shell, &[(BAR, "menu", 0.0, 0.0)]);
        press(&mut shell, Key::Arrow(Direction::Down));
        census(&mut shell, &[(BAR, "menu", 0.0, 0.0)]);
        let before = shell.focus_state();
        assert_eq!(before.target, None);
        shell.inserted(Scope(3), ms(0));
        assert_eq!(shell.focus_state().census, before.census + 1);
        let page = [(Scope(3), "x", 0.0, 50.0), (Scope(3), "y", 0.0, 100.0)];
        census(&mut shell, &page);
        census(&mut shell, &page);
        assert_eq!(shell.focus_state().target, Some(target(Scope(3), "y")));
    }

    #[test]
    fn a_slider_keeps_left_and_right_and_a_field_what_edits() {
        let mut shell = shell();
        shell.gained(PAGE, "b", KeyUse::Sideways);
        for key in [Key::Arrow(Direction::Left), Key::Arrow(Direction::Right)] {
            assert_eq!(press(&mut shell, key), (false, None));
        }
        assert!(press(&mut shell, Key::Arrow(Direction::Up)).0);
        assert_eq!(press(&mut shell, Key::Backspace), (true, Some(Event::Back)));

        shell.gained(PAGE, "b", KeyUse::Text);
        assert_eq!(press(&mut shell, Key::Backspace), (false, None));
        assert_eq!(press(&mut shell, Key::Character('/')), (false, None));
        assert_eq!(
            press(&mut shell, Key::Arrow(Direction::Left)),
            (false, None)
        );

        shell.gained(PAGE, "a", KeyUse::Plain);
        assert!(press(&mut shell, Key::Arrow(Direction::Left)).0);
    }

    #[test]
    fn the_key_use_ends_with_the_layer() {
        let mut shell = shell();
        shell.gained(PAGE, "b", KeyUse::Text);
        shell.open_sheet("s", ms(0));
        assert_eq!(
            press(&mut shell, Key::Backspace),
            (true, Some(Event::SheetClosed("s".to_owned())))
        );
    }

    #[test]
    fn commands_give_events_unless_a_layer_is_open() {
        let mut shell = shell();
        let mut command = |command| shell.command(command, ms(0));
        assert_eq!(command(Command::Activate), (false, None));
        assert_eq!(command(Command::Back), (true, Some(Event::Back)));
        assert_eq!(command(Command::Search), (true, Some(Event::Search)));
        assert_eq!(command(Command::Settings), (true, Some(Event::Settings)));
        let menu = Event::ItemMenu(target(PAGE, "a"));
        assert_eq!(command(Command::ItemMenu), (true, Some(menu)));

        shell.open_sheet("s", ms(0));
        let mut command = |command| shell.command(command, ms(0));
        for ignored in [Command::Search, Command::Settings, Command::ItemMenu] {
            assert_eq!(command(ignored), (true, None));
        }
        assert_eq!(command(Command::Activate), (false, None));
        assert_eq!(
            command(Command::Back),
            (true, Some(Event::SheetClosed("s".to_owned())))
        );
        assert_eq!(command(Command::Back), (true, Some(Event::Back)));
    }

    #[test]
    fn a_key_without_a_command_is_for_the_element() {
        assert_eq!(press(&mut shell(), Key::Character('x')), (false, None));
    }

    #[test]
    fn an_element_of_a_covered_page_cannot_take_the_focus() {
        let mut shell = shell();
        shell.open_sheet("s", ms(0));
        let before = shell.focus_state();
        shell.gained(PAGE, "b", KeyUse::Text);
        assert_eq!(shell.focus_state(), before);
        assert_eq!(
            press(&mut shell, Key::Backspace),
            (true, Some(Event::SheetClosed("s".to_owned()))),
            "not a text"
        );
    }

    #[test]
    fn a_sheet_opens_and_closes() {
        let mut shell = shell();
        let first = shell.open_sheet("first", ms(0));
        let second = shell.open_sheet("second", ms(0));
        assert_ne!(first, second);
        shell.inserted(first, ms(0));
        let view = |scope, name: &str, phase| SheetView {
            scope,
            name: name.to_owned(),
            phase,
        };
        assert_eq!(
            shell.sheets(),
            [
                view(first, "first", Phase::Open),
                view(second, "second", Phase::Entering)
            ]
        );
        assert!(shell.is_active(second) && !shell.is_active(first));
        assert_eq!(shell.close_sheet(first, ms(100)), None);
        assert!(shell.is_active(second), "it is not the top one");
        assert_eq!(
            shell.close_sheet(second, ms(100)),
            Some(Event::SheetClosed("second".to_owned()))
        );
        assert!(shell.is_active(first));
        assert_eq!(shell.next_wake(), Some(ms(360)));
        shell.advance(ms(360));
        assert_eq!(shell.sheets(), [view(first, "first", Phase::Open)]);
        assert_eq!(
            press(&mut shell, Key::Escape),
            (true, Some(Event::SheetClosed("first".to_owned())))
        );
        assert_eq!(shell.sheets(), [view(first, "first", Phase::Leaving)]);
        shell.advance(ms(660));
        assert_eq!(shell.sheets(), []);
        census(&mut shell, &WINDOW);
        assert_eq!(shell.focus_state().target, Some(target(PAGE, "a")));
    }

    #[test]
    fn a_menu_takes_the_focus_with_its_first_line() {
        let mut shell = shell();
        let before = shell.focus_state();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        let (shown, place) = shell.menus().next().unwrap();
        assert_eq!((shown.layer.scope, place), (menu, anchor()));
        let state = shell.focus_state();
        assert_eq!(state.target, Some(target(menu, "0/0")));
        assert_eq!(state.serial, before.serial + 1);
        assert_eq!(state.park, before.park, "the line takes the focus itself");
    }

    #[test]
    fn the_window_keeps_the_keys_while_a_menu_has_no_lines() {
        let mut shell = shell();
        let before = shell.focus_state();
        shell.open_menu(Vec::new(), anchor(), ms(0));
        let state = shell.focus_state();
        assert_eq!((state.park, state.serial), (before.park + 1, before.serial));
    }

    #[test]
    fn the_focus_follows_the_keys_in_a_menu() {
        let mut shell = shell();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        let line = |shell: &Shell| shell.focus_state().target.unwrap();
        press(&mut shell, Key::Arrow(Direction::Down));
        assert_eq!(line(&shell), target(menu, "0/1"));
        press(&mut shell, Key::Arrow(Direction::Right));
        assert_eq!(line(&shell), target(menu, "1/0"));
        press(&mut shell, Key::Arrow(Direction::Up));
        assert_eq!(line(&shell), target(menu, "1/back"));
        let serial = shell.focus_state().serial;
        assert_eq!(press(&mut shell, Key::Escape), (true, None));
        assert_eq!(line(&shell), target(menu, "0/1"));
        assert_eq!(shell.focus_state().serial, serial + 1);
        press(&mut shell, Key::Escape);
        assert!(shell.is_active(PAGE));
        // The next menu keeps its own place while the first leaves and after.
        let next = Anchor {
            rect: rect(70.0, 80.0),
            at_right: false,
        };
        let second = shell.open_menu(items(), next, ms(0));
        let places = |shell: &Shell| -> Vec<_> {
            let menus = shell.menus();
            menus
                .map(|(menu, anchor)| (menu.layer.scope, anchor))
                .collect()
        };
        assert_eq!(places(&shell), [(menu, anchor()), (second, next)]);
        shell.advance(ms(140));
        assert_eq!(places(&shell), [(second, next)]);
    }

    #[test]
    fn a_line_with_the_focus_is_the_selected_one() {
        let mut shell = shell();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        shell.gained(menu, "0/1", KeyUse::Plain);
        assert_eq!(selected(&shell), Some(Row::Item(1)));
        shell.gained(menu, "no line", KeyUse::Plain);
        assert_eq!(selected(&shell), Some(Row::Item(1)));
    }

    #[test]
    fn an_element_elsewhere_does_not_select_a_line() {
        let mut shell = shell();
        shell.open_menu(items(), anchor(), ms(0));
        shell.show_toast("Gone", Some(7), ms(0));
        let toast = shell.overlays().toast().unwrap().layer.scope;
        shell.gained(toast, "0/1", KeyUse::Plain);
        assert_eq!(selected(&shell), Some(Row::Item(0)));
    }

    #[test]
    fn the_pointer_moves_the_focus_in_a_menu() {
        let mut shell = shell();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        shell.point_in_menu("0/1");
        assert_eq!(shell.focus_state().target, Some(target(menu, "0/1")));
        let before = shell.focus_state();
        shell.point_in_menu("no line");
        assert_eq!(shell.focus_state(), before);
    }

    #[test]
    fn choosing_an_action_closes_the_menu_and_gives_the_event() {
        let mut shell = shell();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        let chosen = Event::Chosen { menu, token: 10 };
        assert_eq!(shell.choose_in_menu("0/0", ms(5)), Some(chosen));
        assert!(shell.is_active(PAGE));
        assert_eq!(shell.choose_in_menu("0/0", ms(6)), None, "it is closing");
    }

    /// Two orders that keep the menu open, with the tick on one of them.
    fn orders(ticked: i32) -> Vec<Item> {
        let order = |label: &str, token| Item {
            tick: Some(token == ticked),
            keep_open: true,
            ..Item::action(label, token)
        };
        vec![order("Title", 0), order("Year", 1)]
    }

    #[test]
    fn an_item_that_keeps_the_menu_open_gives_the_event_and_the_tick_moves() {
        let mut shell = shell();
        let menu = shell.open_menu(orders(0), anchor(), ms(0));
        let chosen = Event::Chosen { menu, token: 1 };
        assert_eq!(shell.choose_in_menu("0/1", ms(5)), Some(chosen));
        assert!(shell.is_active(menu) && !shell.is_active(PAGE));
        assert_eq!(shell.focus_state().target, Some(target(menu, "0/1")));
        let ticks = |shell: &Shell| -> Vec<_> {
            let menu = shell.overlays().current_menu().unwrap();
            menu.items().iter().map(|item| item.tick).collect()
        };
        assert_eq!(ticks(&shell), [Some(true), Some(false)]);
        let park = shell.focus_state().park;
        shell.refresh_menu(menu, orders(1));
        assert_eq!(ticks(&shell), [Some(false), Some(true)]);
        let state = shell.focus_state();
        assert_eq!(state.target, Some(target(menu, "0/1")));
        assert_eq!(state.park, park);
        assert_eq!(selected(&shell), Some(Row::Item(1)));
    }

    #[test]
    fn a_refresh_that_closes_a_level_moves_the_focus_to_the_line_there() {
        let mut shell = shell();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        shell.choose_in_menu("0/1", ms(0));
        let before = shell.focus_state();
        assert_eq!(before.target, Some(target(menu, "1/0")));
        shell.refresh_menu(menu, orders(0));
        let state = shell.focus_state();
        assert_eq!(state.target, Some(target(menu, "0/1")));
        assert_eq!(state.serial, before.serial + 1);
    }

    #[test]
    fn a_refresh_leaves_the_focus_on_undo() {
        let mut shell = shell();
        let menu = shell.open_menu(orders(0), anchor(), ms(0));
        shell.show_toast("Removed", Some(7), ms(0));
        let toast = shell.overlays().toast().unwrap().layer.scope;
        shell.gained(toast, "undo", KeyUse::Plain);
        let before = shell.focus_state();
        shell.refresh_menu(menu, orders(1));
        assert_eq!(shell.focus_state(), before);
        shell.refresh_menu(menu, Vec::new());
        assert_eq!(shell.focus_state(), before);
    }

    #[test]
    fn the_window_keeps_the_keys_while_a_refreshed_menu_has_no_lines() {
        let mut shell = shell();
        let menu = shell.open_menu(orders(0), anchor(), ms(0));
        let before = shell.focus_state();
        shell.refresh_menu(menu, Vec::new());
        let state = shell.focus_state();
        assert_eq!(state.target, None);
        assert_eq!((state.park, state.serial), (before.park + 1, before.serial));
        shell.refresh_menu(menu, orders(1));
        assert_eq!(shell.focus_state().target, Some(target(menu, "0/1")));
    }

    #[test]
    fn a_menu_opened_without_lines_gets_the_focus_with_them() {
        let mut shell = shell();
        let menu = shell.open_menu(Vec::new(), anchor(), ms(0));
        shell.refresh_menu(menu, orders(0));
        assert_eq!(shell.focus_state().target, Some(target(menu, "0/0")));
    }

    #[test]
    fn a_refresh_of_a_menu_that_is_not_open_changes_nothing() {
        let mut shell = shell();
        let first = shell.open_menu(orders(0), anchor(), ms(0));
        shell.open_menu(items(), anchor(), ms(0));
        let before = shell.focus_state();
        shell.refresh_menu(first, orders(1));
        assert_eq!(shell.focus_state(), before);
        shell.close_menu(ms(0));
        let before = shell.focus_state();
        shell.refresh_menu(first, orders(1));
        assert_eq!(shell.focus_state(), before);
    }

    #[test]
    fn choosing_a_submenu_opens_it_and_a_line_that_is_gone_does_nothing() {
        let mut shell = shell();
        let menu = shell.open_menu(items(), anchor(), ms(0));
        assert_eq!(shell.choose_in_menu("0/1", ms(0)), None);
        assert_eq!(shell.focus_state().target, Some(target(menu, "1/0")));
        assert_eq!(shell.choose_in_menu("0/0", ms(0)), None);
        assert_eq!(shell.choose_in_menu("no line", ms(0)), None);
        assert!(shell.is_active(menu));
        let deep = Event::Chosen { menu, token: 20 };
        assert_eq!(shell.choose_in_menu("1/0", ms(0)), Some(deep));
    }

    #[test]
    fn a_press_beside_the_menu_closes_it() {
        let mut shell = shell();
        shell.open_menu(items(), anchor(), ms(0));
        shell.close_menu(ms(0));
        assert!(shell.is_active(PAGE));
    }

    #[test]
    fn a_click_that_began_before_the_level_does_not_count_in_it() {
        let place = |x| Point { x, y: 20.0 };
        let mut shell = shell();
        // The first click opens the menu, or a level of it, and the others of the run fall on the new one.
        shell.click_begins(place(0.0), false, ms(0));
        assert!(shell.takes_click(PAGE, false));
        let menu = shell.open_menu(items(), anchor(), ms(10));
        for time in [300, 600, 900] {
            shell.click_begins(place(0.0), false, ms(time));
            assert!(!shell.takes_click(menu, false), "{time}");
            assert!(shell.takes_click(PAGE, false), "only the menu is new");
        }
        // After a pause, and at once at another place.
        shell.click_begins(place(0.0), false, ms(1400));
        assert!(shell.takes_click(menu, false));
        shell.choose_in_menu("0/1", ms(1410));
        shell.click_begins(place(0.0), false, ms(1500));
        assert!(!shell.takes_click(menu, false));
        shell.click_begins(place(40.0), false, ms(1510));
        assert!(shell.takes_click(menu, false));
        shell.choose_in_menu("1/back", ms(1520));
        shell.click_begins(place(40.0), false, ms(1600));
        assert!(!shell.takes_click(menu, false));
        shell.click_begins(place(0.0), false, ms(1610));
        assert!(shell.takes_click(menu, false));
        shell.close_menu(ms(1620));
        assert!(!shell.takes_click(menu, false), "it leaves");
    }

    #[test]
    fn a_click_that_began_on_another_page_does_not_count_on_the_new_one() {
        let place = Point { x: 9.0, y: 9.0 };
        let mut shell = home();
        let (first, second) = (Scope(10), Scope(11));
        shell.click_begins(place, false, ms(0));
        assert!(shell.takes_click(first, false));
        shell.open_page(film("a"), ms(10));
        for time in [300, 600] {
            shell.click_begins(place, false, ms(time));
            assert!(!shell.takes_click(second, false), "{time}");
            assert!(shell.takes_click(BAR, false), "Back can be clicked quickly");
        }
        shell.click_begins(place, false, ms(1200));
        assert!(shell.takes_click(second, false), "after a pause");
        shell.command(Command::Back, ms(1210));
        shell.click_begins(place, false, ms(1300));
        assert!(!shell.takes_click(first, false), "the way back is the same");
        let elsewhere = Point { x: 90.0, y: 9.0 };
        shell.click_begins(elsewhere, false, ms(1310));
        assert!(shell.takes_click(first, false));
    }

    #[test]
    fn clicks_that_began_on_a_pointer_aid_do_not_reach_what_is_below_it() {
        let place = Point { x: 9.0, y: 9.0 };
        let mut shell = home();
        let page = Scope(10);
        assert!(shell.click_begins(place, true, ms(0)));
        assert!(shell.takes_click(page, true));
        // The aid has gone.
        for time in [300, 600] {
            assert!(!shell.click_begins(place, false, ms(time)), "no focus");
            assert!(!shell.takes_click(page, false), "{time}");
        }
        shell.click_begins(place, true, ms(700));
        assert!(shell.takes_click(page, true), "it is back");
        assert!(shell.click_begins(place, false, ms(1300)));
        assert!(shell.takes_click(page, false), "after a pause");
        shell.click_begins(place, true, ms(1400));
        assert!(shell.takes_click(page, true), "clicks from elsewhere");
    }

    #[test]
    fn clicks_that_stay_on_a_level_all_count() {
        let mut shell = shell();
        let menu = shell.open_menu(orders(0), anchor(), ms(0));
        for time in [100, 200, 300] {
            shell.click_begins(Point { x: 9.0, y: 9.0 }, false, ms(time));
            assert!(shell.takes_click(menu, false));
            assert!(shell.choose_in_menu("0/1", ms(time)).is_some());
            shell.refresh_menu(menu, orders(1));
        }
    }

    #[test]
    fn a_select_ticks_the_current_option_and_gets_the_choice() {
        let mut shell = shell();
        let options = ["Small".to_owned(), "Large".to_owned()];
        let owner = target(PAGE, "b");
        shell.open_select(owner.clone(), &options, 1, anchor(), ms(0));
        assert_eq!(selected(&shell), Some(Row::Item(1)));
        let menu = shell.overlays().current_menu().unwrap();
        let ticks = menu.items().iter().map(|item| item.tick);
        assert_eq!(ticks.collect::<Vec<_>>(), [Some(false), Some(true)]);
        assert_eq!(shell.choice(), None);
        assert_eq!(shell.choose_in_menu("0/0", ms(0)), None);
        let choice = |index, serial| Choice {
            owner: owner.clone(),
            index,
            serial,
        };
        assert_eq!(shell.choice(), Some(&choice(0, 1)));

        shell.open_select(owner.clone(), &options, 0, anchor(), ms(500));
        shell.choose_in_menu("0/1", ms(500));
        assert_eq!(shell.choice(), Some(&choice(1, 2)));
    }

    #[test]
    fn a_menu_after_a_select_that_was_left_gives_its_event() {
        let mut shell = shell();
        shell.open_select(target(PAGE, "b"), &[], 0, anchor(), ms(0));
        press(&mut shell, Key::Escape);
        let menu = shell.open_menu(items(), anchor(), ms(0));
        let chosen = Event::Chosen { menu, token: 10 };
        assert_eq!(shell.choose_in_menu("0/0", ms(0)), Some(chosen));
        assert_eq!(shell.choice(), None);
    }

    #[test]
    fn undo_works_while_the_toast_stays() {
        let mut shell = shell();
        shell.show_toast("Removed", Some(7), ms(0));
        let toast = shell.overlays().toast().unwrap().layer.scope;
        assert!(shell.is_active(toast) && shell.is_active(PAGE));
        assert_eq!(shell.undo(ms(10)), Some(Event::Undo(7)));
        assert!(!shell.is_active(toast));
        assert_eq!(shell.undo(ms(10)), None);
    }

    #[test]
    fn a_toast_in_place_of_one_with_the_focus_gives_it_back_to_the_page() {
        let mut shell = shell();
        shell.show_toast("Removed", Some(7), ms(0));
        let first = shell.overlays().toast().unwrap().layer.scope;
        shell.inserted(first, ms(0));
        shell.gained(first, "undo", KeyUse::Plain);
        let before = shell.focus_state();
        shell.show_toast("Marked as watched", Some(8), ms(10));
        let second = shell.overlays().toast().unwrap().layer.scope;
        assert!(shell.is_active(second) && !shell.is_active(first));
        let state = shell.focus_state();
        assert_eq!(state.target, None);
        assert_eq!(
            (state.census, state.park),
            (before.census + 1, before.park + 1)
        );
        census(&mut shell, &WINDOW);
        assert_eq!(shell.focus_state().target, Some(target(PAGE, "a")));
        // Nothing of the first toast is left to pile up.
        assert!(!format!("{:?}", shell.focus).contains(&format!("{first:?}")));
    }

    #[test]
    fn a_toast_that_leaves_is_no_longer_active() {
        let mut shell = shell();
        shell.show_toast("Removed", Some(7), ms(0));
        let toast = shell.overlays().toast().unwrap().layer.scope;
        shell.advance(ms(4000));
        assert!(!shell.is_active(toast));
    }

    #[test]
    fn the_tooltip_belongs_to_the_element_under_the_pointer() {
        let mut shell = shell();
        let (one, two) = (target(BAR, "one"), target(BAR, "two"));
        shell.hover(one.clone(), "One", rect(1.0, 2.0), ms(0));
        shell.hover(two.clone(), "Two", rect(3.0, 4.0), ms(10));
        shell.unhover(&one);
        assert_eq!(shell.next_wake(), Some(ms(610)));
        shell.advance(ms(610));
        let tooltip = shell.overlays().tooltip().unwrap();
        assert_eq!(tooltip.text, "Two");
        assert_eq!(tooltip.anchor, rect(3.0, 4.0));
        shell.unhover(&two);
        assert_eq!(shell.overlays().tooltip(), None);
    }

    /// Hovers an element long enough for its tooltip, and says whether it shows.
    fn tip(shell: &mut Shell, scope: Scope) -> bool {
        shell.hover(target(scope, "x"), "X", rect(1.0, 2.0), ms(0));
        shell.advance(ms(600));
        shell.overlays().tooltip().is_some()
    }

    #[test]
    fn a_tooltip_goes_with_its_layer() {
        let mut shell = shell();
        let sheet = shell.open_sheet("s", ms(0));
        assert!(tip(&mut shell, sheet));
        shell.close_sheet(sheet, ms(600));
        assert_eq!(shell.overlays().tooltip(), None);
        assert!(!tip(&mut shell, sheet), "it is leaving");
        // One that has not shown yet does not show either.
        let sheet = shell.open_sheet("s", ms(700));
        shell.hover(target(sheet, "x"), "X", rect(1.0, 2.0), ms(700));
        shell.command(Command::Back, ms(800));
        shell.advance(ms(5000));
        assert_eq!(shell.overlays().tooltip(), None);
    }

    #[test]
    fn a_tooltip_goes_with_its_page() {
        let mut shell = shell();
        assert!(tip(&mut shell, PAGE));
        shell.set_base(&[BAR, Scope(3)]);
        assert_eq!(shell.overlays().tooltip(), None);
        assert!(!tip(&mut shell, PAGE), "the page is leaving");
        assert!(tip(&mut shell, BAR));
        shell.set_base(&[BAR, PAGE]);
        assert!(shell.overlays().tooltip().is_some(), "the bar stays");
    }

    #[test]
    fn a_button_above_the_sheets_keeps_its_tooltip() {
        let mut shell = shell();
        shell.open_sheet("s", ms(0));
        // Like the window buttons: of the base, and not active now.
        assert!(tip(&mut shell, BAR));
        shell.show_toast("Saved", None, ms(600));
        assert!(shell.overlays().tooltip().is_some());
    }

    #[test]
    fn a_press_hides_the_ring_and_the_tooltip() {
        let mut shell = shell();
        press(&mut shell, Key::Arrow(Direction::Down));
        shell.hover(target(BAR, "one"), "One", rect(1.0, 2.0), ms(0));
        shell.pointer_pressed();
        assert!(!shell.focus_state().ring);
        assert_eq!(shell.next_wake(), None);
    }

    #[test]
    fn new_timings_hold_for_what_is_open() {
        let mut shell = shell();
        let sheet = shell.open_sheet("s", ms(0));
        shell.close_sheet(sheet, ms(100));
        let timings = Timings {
            sheet: ms(0),
            ..TIMINGS
        };
        shell.set_timings(timings, PAGE_TIMINGS);
        assert_eq!(shell.next_wake(), Some(ms(100)));
    }

    fn film(key: &str) -> Route {
        Route::Film(key.to_owned())
    }

    /// Home with its first element focused, after the bar has reported too.
    fn home() -> Shell {
        let mut shell = Shell::new(TIMINGS, PAGE_TIMINGS);
        assert!(shell.pages().is_none());
        shell.open_page(film("early"), ms(0));
        shell.page_scrolled(Scope(10), true);
        assert!(shell.pages().is_none(), "no tab is open");
        shell.open_tab(Tab::Home, ms(0));
        shell.inserted(Scope(10), ms(0));
        census(&mut shell, &[(Scope(10), "a", 0.0, 50.0)]);
        shell
    }

    #[test]
    fn back_closes_a_page_when_no_layer_is_open() {
        let mut shell = home();
        shell.open_page(film("a"), ms(0));
        shell.inserted(Scope(11), ms(0));
        assert!(shell.is_active(BAR) && shell.is_active(Scope(11)));
        assert!(!shell.is_active(Scope(10)));
        assert!(shell.is_active(crate::focus::WINDOW));
        shell.open_sheet("s", ms(0));
        assert!(!shell.is_active(crate::focus::WINDOW));
        assert_eq!(
            press(&mut shell, Key::Escape),
            (true, Some(Event::SheetClosed("s".to_owned())))
        );
        assert!(shell.is_active(Scope(11)), "it closed the sheet");
        assert_eq!(
            press(&mut shell, Key::Escape),
            (true, Some(Event::PageChanged))
        );
        assert!(shell.is_active(Scope(10)));
        assert_eq!(press(&mut shell, Key::Escape), (true, Some(Event::Back)));
        assert_eq!(shell.next_wake(), Some(ms(240)), "before the sheet's end");
        shell.advance(ms(240));
        assert_eq!(shell.pages().unwrap().views().len(), 1);
        assert_eq!(shell.next_wake(), Some(ms(260)));
    }

    #[test]
    fn a_page_that_has_left_is_told_when_its_animation_ends() {
        let mut shell = home();
        assert_eq!(shell.advance(ms(0)), None);
        shell.open_page(film("a"), ms(0));
        shell.inserted(Scope(11), ms(0));
        assert_eq!(shell.advance(ms(240)), None, "no page left");
        assert!(shell.pop_page(ms(300)));
        assert_eq!(shell.advance(ms(539)), None, "it still moves");
        assert_eq!(shell.pages().unwrap().views().len(), 2);
        assert_eq!(shell.advance(ms(540)), Some(Event::PageGone));
        assert_eq!(shell.pages().unwrap().views().len(), 1);
        assert_eq!(shell.advance(ms(600)), None, "it is told once");

        shell.open_tab(Tab::Films, ms(700));
        let films = shell.pages().unwrap().current();
        shell.inserted(films, ms(700));
        assert_eq!(shell.advance(ms(999)), None);
        assert_eq!(shell.advance(ms(1000)), Some(Event::PageGone), "a tab");
    }

    #[test]
    fn pop_page_closes_top_page_without_touching_overlays() {
        let mut shell = home();
        assert!(!shell.pop_page(ms(0)));
        shell.open_page(film("a"), ms(0));
        shell.inserted(Scope(11), ms(0));
        let sheet = shell.open_sheet("confirm", ms(0));
        assert!(shell.pop_page(ms(0)));
        assert!(shell.sheet_is_open(sheet));
        assert_eq!(shell.pages().unwrap().current(), Scope(10));
        assert!(!shell.pop_page(ms(0)));
    }

    // ----- The player

    /// Home with the player over it: its back button and play/pause have reported.
    fn playing() -> Shell {
        let mut shell = home();
        shell.open_player();
        shell.inserted(PLAYER, ms(0));
        census(&mut shell, &SCREEN);
        shell
    }

    const SCREEN: [(Scope, &str, f32, f32); 2] = [
        (PLAYER, BACK_NODE, 0.0, 0.0),
        (PLAYER, PLAY_NODE, 0.0, 100.0),
    ];

    #[test]
    fn player_keys_come_before_the_page() {
        let mut shell = playing();
        assert!(shell.player_open());
        assert_eq!(shell.focus_state().target, Some(target(PLAYER, PLAY_NODE)));
        let toggle = (true, Some(Event::Player(PlayerKey::Toggle)));
        assert_eq!(press(&mut shell, Key::Character(' ')), toggle);
        assert_eq!(press(&mut shell, Key::Character('k')), toggle);
        let back = (true, Some(Event::Player(PlayerKey::Back10)));
        assert_eq!(press(&mut shell, Key::Arrow(Direction::Left)), back);
        let forward = (true, Some(Event::Player(PlayerKey::Forward10)));
        assert_eq!(press(&mut shell, Key::Arrow(Direction::Right)), forward);
        assert_eq!(press(&mut shell, Key::Enter), (false, None), "the button's");
        // Up and down move the focus.
        assert_eq!(press(&mut shell, Key::Arrow(Direction::Up)), (true, None));
        census(&mut shell, &SCREEN);
        assert_eq!(shell.focus_state().target, Some(target(PLAYER, BACK_NODE)));
        shell.close_player();
        assert_eq!(press(&mut shell, Key::Character(' ')), (false, None));
    }

    #[test]
    fn back_closes_a_sheet_before_the_player() {
        let mut shell = playing();
        shell.open_sheet("s", ms(0));
        assert_eq!(
            press(&mut shell, Key::Character(' ')),
            (false, None),
            "the sheet has the keys"
        );
        assert_eq!(
            press(&mut shell, Key::Escape),
            (true, Some(Event::SheetClosed("s".to_owned())))
        );
        assert!(shell.player_open() && shell.is_active(PLAYER));
        assert_eq!(
            press(&mut shell, Key::Escape),
            (true, Some(Event::ClosePlayer))
        );
    }

    #[test]
    fn back_closes_the_player_before_a_page() {
        let mut shell = home();
        shell.open_page(film("a"), ms(0));
        shell.open_player();
        for key in [Key::Escape, Key::Backspace] {
            assert_eq!(press(&mut shell, key), (true, Some(Event::ClosePlayer)));
        }
        // The owner closes it; the page is still there.
        assert_eq!(shell.pages().unwrap().current(), Scope(11));
        assert!(shell.close_player());
        assert_eq!(
            press(&mut shell, Key::Escape),
            (true, Some(Event::PageChanged))
        );
    }

    #[test]
    fn no_search_or_settings_over_the_player() {
        let mut shell = playing();
        for command in [Command::Search, Command::Settings, Command::ItemMenu] {
            assert_eq!(shell.command(command, ms(0)), (true, None), "{command:?}");
        }
        shell.close_player();
        let search = (true, Some(Event::Search));
        assert_eq!(shell.command(Command::Search, ms(0)), search);
    }

    #[test]
    fn the_bar_and_the_page_take_no_focus_under_the_player() {
        let mut shell = playing();
        assert!(shell.is_active(PLAYER) && shell.is_active(crate::focus::WINDOW));
        assert!(!shell.is_active(BAR) && !shell.is_active(Scope(10)));
        shell.gained(Scope(10), "a", KeyUse::Plain);
        assert_eq!(shell.focus_state().target, Some(target(PLAYER, PLAY_NODE)));
    }

    #[test]
    fn closing_gives_the_focus_back() {
        let mut shell = home();
        census(
            &mut shell,
            &[(Scope(10), "a", 0.0, 50.0), (Scope(10), "b", 0.0, 100.0)],
        );
        shell.gained(Scope(10), "b", KeyUse::Plain);
        shell.open_player();
        shell.inserted(PLAYER, ms(0));
        census(&mut shell, &SCREEN);
        shell.gained(PLAYER, BACK_NODE, KeyUse::Plain);
        assert!(shell.close_player());
        assert!(!shell.player_open() && shell.is_active(Scope(10)));
        census(
            &mut shell,
            &[(Scope(10), "a", 0.0, 50.0), (Scope(10), "b", 0.0, 100.0)],
        );
        assert_eq!(shell.focus_state().target, Some(target(Scope(10), "b")));
        // The next time the player opens, play/pause has the focus again.
        shell.open_player();
        shell.inserted(PLAYER, ms(0));
        census(&mut shell, &SCREEN);
        assert_eq!(shell.focus_state().target, Some(target(PLAYER, PLAY_NODE)));
    }

    #[test]
    fn a_window_without_pages_gets_its_scopes_back() {
        let mut shell = shell();
        shell.open_player();
        assert!(!shell.is_active(PAGE));
        shell.open_player();
        assert!(shell.close_player());
        assert!(shell.is_active(PAGE) && shell.is_active(BAR));
        assert!(!shell.is_active(PLAYER));
    }

    #[test]
    fn a_page_opened_under_the_player_keeps_it_on_top() {
        let mut shell = playing();
        shell.open_page(film("a"), ms(0));
        assert!(shell.is_active(PLAYER) && !shell.is_active(Scope(11)));
        shell.open_tab(Tab::Films, ms(300));
        assert!(shell.is_active(PLAYER));
        shell.close_player();
        assert!(shell.is_active(shell.pages().unwrap().current()));
    }

    #[test]
    fn close_player_twice_says_false() {
        let mut shell = home();
        assert!(!shell.close_player());
        shell.open_player();
        assert!(shell.close_player());
        assert!(!shell.close_player());
    }

    #[test]
    fn a_held_key_toggles_once_but_moves_and_skips_again() {
        let mut shell = playing();
        assert_eq!(held(&mut shell, Key::Character(' ')), (true, None));
        assert_eq!(held(&mut shell, Key::Character('k')), (true, None));
        let forward = (true, Some(Event::Player(PlayerKey::Forward10)));
        assert_eq!(held(&mut shell, Key::Arrow(Direction::Right)), forward);
        held(&mut shell, Key::Arrow(Direction::Up));
        census(&mut shell, &SCREEN);
        assert_eq!(shell.focus_state().target, Some(target(PLAYER, BACK_NODE)));
    }

    #[test]
    fn a_held_back_goes_back_once_from_the_player() {
        let mut shell = home();
        shell.open_page(film("a"), ms(0));
        shell.inserted(Scope(11), ms(0));
        press(&mut shell, Key::Character('x'));
        shell.open_player();
        assert_eq!(held(&mut shell, Key::Escape), (true, None), "it is open");

        let close = (true, Some(Event::ClosePlayer));
        assert_eq!(press(&mut shell, Key::Escape), close);
        shell.close_player();
        assert_eq!(held(&mut shell, Key::Escape), (true, None));
        assert_eq!(held(&mut shell, Key::Backspace), (true, None));

        let popped = (true, Some(Event::PageChanged));
        assert_eq!(press(&mut shell, Key::Escape), popped);
        // Away from the player a held Back goes on as before.
        let back = (true, Some(Event::Back));
        assert_eq!(held(&mut shell, Key::Escape), back);
    }

    #[test]
    fn hidden_controls_take_their_tooltip_with_them() {
        let mut shell = playing();
        let play = target(PLAYER, PLAY_NODE);
        shell.hover(play.clone(), "Pause", rect(0.0, 0.0), ms(0));
        shell.advance(ms(600));
        assert!(shell.overlays().tooltip().is_some());
        shell.player_controls_hid();
        assert_eq!(shell.overlays().tooltip(), None);

        shell.hover(play, "Pause", rect(0.0, 0.0), ms(1000));
        shell.player_controls_hid();
        shell.advance(ms(2000));
        assert_eq!(shell.overlays().tooltip(), None, "it was still to show");
    }

    #[test]
    fn hidden_controls_move_the_focus_from_back_to_play() {
        let mut shell = playing();
        let play = Some(target(PLAYER, PLAY_NODE));
        let before = shell.focus_state().serial;
        shell.player_controls_hid();
        assert_eq!(shell.focus_state().serial, before, "it was there");

        press(&mut shell, Key::Arrow(Direction::Up));
        census(&mut shell, &SCREEN);
        assert_eq!(shell.focus_state().target, Some(target(PLAYER, BACK_NODE)));
        let before = shell.focus_state().serial;
        shell.player_controls_hid();
        assert_eq!(shell.focus_state().target, play);
        assert_eq!(shell.focus_state().serial, before + 1);
    }

    #[test]
    fn a_double_click_does_not_reach_through_the_player() {
        let mut shell = home();
        let place = Point { x: 5.0, y: 5.0 };
        shell.click_begins(place, false, ms(1000));
        shell.open_player();
        shell.click_begins(place, false, ms(1100));
        assert!(!shell.takes_click(PLAYER, false), "it opened the player");
        shell.click_begins(place, false, ms(2000));
        assert!(shell.takes_click(PLAYER, false));
        shell.close_player();
        shell.click_begins(place, false, ms(2100));
        assert!(!shell.takes_click(Scope(10), false), "it closed the player");
    }

    #[test]
    fn a_tab_replaces_the_pages() {
        let mut shell = home();
        shell.open_page(film("a"), ms(0));
        shell.inserted(Scope(11), ms(0));
        shell.command(Command::Back, ms(0));
        shell.advance(ms(240));
        shell.open_page(film("b"), ms(300));
        shell.inserted(Scope(12), ms(300));
        shell.advance(ms(540));
        shell.open_tab(Tab::Films, ms(600));
        assert_eq!(shell.pages().unwrap().tab(), Tab::Films);
        shell.page_scrolled(shell.pages().unwrap().current(), true);
        assert!(shell.pages().unwrap().is_scrolled());
    }

    #[test]
    fn new_timings_hold_for_the_pages_too() {
        let now = pages::Timings {
            nav: ms(0),
            tab: ms(0),
        };
        let mut shell = Shell::new(TIMINGS, PAGE_TIMINGS);
        shell.set_timings(TIMINGS, now);
        shell.open_tab(Tab::Home, ms(0));
        shell.open_page(film("a"), ms(5));
        assert_eq!(shell.next_wake(), Some(ms(5)));
        shell.set_timings(TIMINGS, PAGE_TIMINGS);
        assert_eq!(shell.next_wake(), Some(ms(245)));
    }

    #[test]
    fn the_target_scrolls_into_view_when_a_key_moved_the_focus() {
        let mut shell = home();
        assert_eq!(shell.focus_state().show, 0, "a new page stays as it is");
        shell.gained(Scope(10), "a", KeyUse::Plain);
        // Tab.
        press(&mut shell, Key::Tab);
        shell.gained(Scope(10), "b", KeyUse::Plain);
        let tab = shell.focus_state().show;
        assert_eq!(tab, 1);
        shell.gained(Scope(10), "b", KeyUse::Plain);
        assert_eq!(shell.focus_state().show, tab, "it had the focus");
        // An arrow key.
        press(&mut shell, Key::Arrow(Direction::Down));
        let nodes = [(Scope(10), "b", 0.0, 50.0), (Scope(10), "c", 0.0, 100.0)];
        census(&mut shell, &nodes);
        let arrow = shell.focus_state().show;
        assert_eq!(arrow, 2);
        // A click.
        shell.pointer_pressed();
        shell.gained(Scope(10), "b", KeyUse::Plain);
        assert_eq!(shell.focus_state().show, 0);
    }

    #[test]
    fn the_window_takes_the_keys_while_an_item_has_no_element() {
        let mut shell = home();
        let list = || List {
            scope: Scope(10),
            id: "films".to_owned(),
            rect: rect(0.0, 0.0),
            columns: 9,
            count: 9,
        };
        shell.gained(Scope(10), "films/2", KeyUse::Plain);
        let parks = |shell: &Shell| shell.focus_state().park;
        let before = parks(&shell);
        press(&mut shell, Key::Arrow(Direction::Right));
        shell.report_list(list());
        census(&mut shell, &[(Scope(10), "films/3", 0.0, 0.0)]);
        assert_eq!(parks(&shell), before);
        press(&mut shell, Key::Arrow(Direction::Right));
        shell.report_list(list());
        census(&mut shell, &[]);
        assert_eq!(
            shell.focus_state().target,
            Some(target(Scope(10), "films/4"))
        );
        assert_eq!(parks(&shell), before + 1);
        // The list scrolls: only the one with the focus matters.
        shell.list_shows(Scope(10), "films", 2..5, 9);
        shell.list_shows(Scope(10), "shows", 5..9, 9);
        shell.list_shows(Scope(11), "films", 5..9, 9);
        assert_eq!(parks(&shell), before + 1);
        shell.list_shows(Scope(10), "films", 5..9, 9);
        assert_eq!(parks(&shell), before + 2);
    }

    #[test]
    fn tab_enters_a_list_at_its_end() {
        let page = Scope(10);
        let enter = |key: Option<Key>, id: &str| {
            let mut shell = home();
            shell.list_shows(Scope(11), "films", 0..2, 2);
            shell.list_shows(page, "shows", 0..3, 3);
            shell.list_shows(page, "films", 4..8, 30);
            shell.gained(page, "a", KeyUse::Plain);
            if let Some(key) = key {
                assert_eq!(press(&mut shell, key), (false, None));
            }
            let before = shell.focus_state();
            shell.gained(page, id, KeyUse::Plain);
            let state = shell.focus_state();
            let asked = (state.serial - before.serial, state.park - before.park);
            // What takes the focus later came by something else.
            shell.gained(page, "b", KeyUse::Plain);
            shell.gained(page, "films/5", KeyUse::Plain);
            assert_eq!(shell.focus_state().target, Some(target(page, "films/5")));
            (state.target.unwrap().id, asked)
        };
        let is = |id: &str, asked| (id.to_owned(), asked);
        assert_eq!(enter(Some(Key::Tab), "films/4"), is("films/0", (1, 1)));
        assert_eq!(enter(Some(Key::Backtab), "films/7"), is("films/29", (1, 1)));
        assert_eq!(enter(Some(Key::Tab), "shows/0"), is("shows/0", (0, 0)));
        assert_eq!(enter(Some(Key::Backtab), "shows/2"), is("shows/2", (0, 0)));
        assert_eq!(enter(Some(Key::Tab), "others/4"), is("others/4", (0, 0)));
        // A click, or an arrow key.
        assert_eq!(enter(None, "films/4"), is("films/4", (0, 0)));

        let mut shell = home();
        shell.list_shows(page, "films", 4..8, 30);
        shell.gained(page, "a", KeyUse::Plain);
        for other in [true, false] {
            press(&mut shell, Key::Tab);
            if other {
                shell.pointer_pressed();
            } else {
                press(&mut shell, Key::Character('x'));
            }
            shell.gained(page, "films/6", KeyUse::Plain);
            assert_eq!(shell.focus_state().target, Some(target(page, "films/6")));
            shell.gained(page, "a", KeyUse::Plain);
        }
    }

    #[test]
    fn tab_moves_inside_a_list_by_number() {
        let mut shell = home();
        let page = Scope(10);
        shell.list_shows(page, "shows", 0..4, 4);
        shell.list_shows(Scope(11), "films", 0..4, 4);
        shell.list_shows(page, "films", 0..5, 9);
        shell.list_shows(page, "films", 0..4, 6);
        // What is no item is left to Slint.
        assert_eq!(press(&mut shell, Key::Tab), (false, None));
        shell.gained(page, "others/1", KeyUse::Plain);
        assert_eq!(press(&mut shell, Key::Tab), (false, None));

        // Each list of the page counts for itself.
        shell.gained(page, "shows/0", KeyUse::Plain);
        assert_eq!(press(&mut shell, Key::Tab), (true, None));

        shell.gained(page, "films/2", KeyUse::Sideways);
        let before = shell.focus_state();
        assert_eq!(press(&mut shell, Key::Tab), (true, None));
        let there = shell.focus_state();
        assert_eq!(there.target, Some(target(page, "films/3")));
        assert_eq!((there.serial, there.park), (before.serial + 1, before.park));
        assert_eq!(there.show, before.show + 1);
        // Not Sideways any more.
        let sideways = Key::Arrow(Direction::Right);
        assert_eq!(press(&mut shell, sideways), (true, None));
        // The next one has no element yet.
        assert_eq!(press(&mut shell, Key::Tab), (true, None));
        let there = shell.focus_state();
        assert_eq!(there.target, Some(target(page, "films/4")));
        assert_eq!(there.park, before.park + 1);
        assert_eq!(press(&mut shell, Key::Backtab), (true, None));
        let there = shell.focus_state();
        assert_eq!(there.target, Some(target(page, "films/3")));
        assert_eq!(there.park, before.park + 1);
        // The winit backend sends Tab with Shift, not Backtab.
        let shift = Modifiers {
            control: false,
            shift: true,
            other: false,
        };
        assert_eq!(shell.key(Key::Tab, shift, false, ms(0)), (true, None));
        assert_eq!(shell.focus_state().target, Some(target(page, "films/2")));
        // Other shortcuts are not for the list.
        for (control, other) in [(true, false), (false, true)] {
            let modifiers = Modifiers {
                control,
                shift: false,
                other,
            };
            assert_eq!(shell.key(Key::Tab, modifiers, false, ms(0)), (false, None));
        }
    }

    #[test]
    fn tab_leaves_a_list_from_an_end_that_is_there() {
        let mut shell = home();
        let page = Scope(10);
        for (key, end, there, away) in [
            (Key::Tab, "films/8", 5..9, 0..4),
            (Key::Backtab, "films/0", 0..4, 5..9),
        ] {
            shell.list_shows(page, "films", there, 9);
            shell.gained(page, end, KeyUse::Plain);
            assert_eq!(press(&mut shell, key), (false, None));
            // Scrolled away, it comes back first.
            shell.list_shows(page, "films", away, 9);
            let before = shell.focus_state();
            assert_eq!(press(&mut shell, key), (true, None));
            let after = shell.focus_state();
            assert_eq!(after.target, before.target);
            assert_ne!(after.show, before.show);
        }
        // Items were removed since: 5 is the last one now, and 8 will not come back.
        shell.list_shows(page, "films", 0..4, 6);
        shell.gained(page, "films/8", KeyUse::Plain);
        assert_eq!(press(&mut shell, Key::Tab), (false, None));
        assert_eq!(press(&mut shell, Key::Backtab), (true, None));
        let target_now = shell.focus_state().target;
        assert_eq!(target_now, Some(target(page, "films/5")));
        // As many as the number of the item.
        shell.list_shows(page, "films", 0..4, 5);
        assert_eq!(press(&mut shell, Key::Tab), (false, None));
    }

    #[test]
    fn the_lists_of_a_page_go_with_it() {
        let mut shell = home();
        shell.list_shows(Scope(10), "films", 0..4, 9);
        shell.open_page(film("a"), ms(0));
        shell.inserted(Scope(11), ms(0));
        shell.list_shows(Scope(11), "cast", 0..4, 9);
        shell.command(Command::Back, ms(0));
        shell.advance(ms(240));
        let scopes =
            |shell: &Shell| -> Vec<Scope> { shell.lists.iter().map(|list| list.scope).collect() };
        assert_eq!(scopes(&shell), [Scope(10)]);
        // A page that a tab removes at once, before it was inserted, and one that fades out.
        shell.open_page(film("b"), ms(300));
        shell.inserted(Scope(12), ms(300));
        shell.advance(ms(600));
        shell.list_shows(Scope(12), "cast", 0..4, 9);
        shell.open_tab(Tab::Films, ms(600));
        assert_eq!(scopes(&shell), [Scope(12)]);
    }

    #[test]
    fn the_main_menu_gives_the_event_of_each_item() {
        let texts = MainMenu {
            settings: "Settings".to_owned(),
            settings_hint: "Ctrl+,".to_owned(),
            about: "About".to_owned(),
            ..MainMenu::default()
        };
        let mut shell = home();
        let events = [
            ("0/0", Event::Settings),
            ("0/1", Event::Library),
            ("0/2", Event::EditHome),
            ("0/3", Event::AddFiles),
            ("0/5", Event::Shortcuts),
            ("0/6", Event::About),
        ];
        for (line, event) in events {
            shell.open_main_menu(&texts, anchor(), ms(0));
            assert_eq!(shell.choose_in_menu(line, ms(0)), Some(event));
        }
        assert_eq!((main_event(6), main_event(-1)), (None, None));
        shell.open_main_menu(&texts, anchor(), ms(0));
        let lines = shell.overlays().current_menu().unwrap().items();
        assert_eq!((&*lines[0].label, &*lines[0].hint), ("Settings", "Ctrl+,"));
        assert_eq!((&*lines[6].label, &*lines[6].icon), ("About", "info"));
        // Another menu gives its own event.
        let menu = shell.open_menu(items(), anchor(), ms(0));
        let chosen = Event::Chosen { menu, token: 10 };
        assert_eq!(shell.choose_in_menu("0/0", ms(0)), Some(chosen));
    }

    #[test]
    fn a_new_page_has_the_focus_where_the_owner_prefers_it() {
        let mut shell = shell();
        shell.set_base(&[BAR, Scope(3)]);
        shell.prefer(Scope(3), "y");
        shell.inserted(Scope(3), ms(0));
        let page = [(Scope(3), "x", 0.0, 50.0), (Scope(3), "y", 0.0, 100.0)];
        census(&mut shell, &page);
        assert_eq!(shell.focus_state().target, Some(target(Scope(3), "y")));
    }

    #[test]
    fn the_elements_of_a_list_are_those_the_screen_told_last() {
        let mut shell = shell();
        assert_eq!(shell.with_elements(PAGE, "films"), 0..0);
        shell.list_shows(PAGE, "films", 2..5, 9);
        shell.list_shows(PAGE, "shows", 1..4, 9);
        shell.list_shows(Scope(3), "films", 6..8, 9);
        assert_eq!(shell.with_elements(PAGE, "films"), 2..5);
        assert_eq!(shell.with_elements(PAGE, "shows"), 1..4);
        assert_eq!(shell.with_elements(Scope(3), "films"), 6..8);
        shell.list_shows(PAGE, "films", 5..9, 9);
        assert_eq!(shell.with_elements(PAGE, "films"), 5..9);
    }

    #[test]
    fn a_renamed_element_takes_the_focus_without_a_scroll() {
        let mut shell = shell();
        let before = shell.focus_state();
        assert_eq!(shell.focused_in(PAGE), Some("a"));
        shell.renamed(PAGE, "a", "b");
        let after = shell.focus_state();
        assert_eq!(after.target, Some(target(PAGE, "b")));
        assert_eq!(
            (after.serial, after.show, after.park),
            (before.serial + 1, 0, before.park)
        );
        // One that does not have the focus changes nothing, nor the same name in another scope.
        shell.renamed(PAGE, "a", "x");
        shell.renamed(BAR, "b", "x");
        assert_eq!(shell.focus_state(), after);
    }

    #[test]
    fn a_renamed_item_without_an_element_leaves_the_keys_to_the_window() {
        let mut shell = shell();
        shell.list_shows(PAGE, "rows", 0..3, 10);
        shell.list_shows(PAGE, "other", 5..9, 10);
        shell.gained(PAGE, "rows/1", KeyUse::Plain);
        let park = shell.focus_state().park;
        shell.renamed(PAGE, "rows/1", "rows/7");
        assert_eq!(shell.focus_state().park, park + 1);
        assert_eq!(shell.focus_state().target, Some(target(PAGE, "rows/7")));
        // It has an element.
        shell.renamed(PAGE, "rows/7", "rows/2");
        assert_eq!(shell.focus_state().park, park + 1);
    }
}
