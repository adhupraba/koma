//! What the shell does with keys, presses and the focus: it joins the focus engine, the overlays and the key map.
//!
//! Slint reports events, `bind` passes them on and then shows what this module says. Times are passed in, as the time
//! since any fixed moment.
#![forbid(unsafe_code)]

use crate::focus::{Direction, FocusEngine, Node, Rect, Scope, Target};
use crate::input::{self, Command, Key, Modifiers};
use crate::overlay::{Item, Menu, Overlays, Phase, Row, Timings};
use std::time::Duration;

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
    /// Go back a page: no layer was open.
    Back,
    /// Open Search.
    Search,
    /// Open Settings.
    Settings,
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

/// A select whose menu is open.
#[derive(Debug)]
struct OpenSelect {
    menu: Scope,
    owner: Target,
}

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
    /// The scopes below all overlays, the main one last.
    base: Vec<Scope>,
    scopes: Vec<Scope>,
    state: FocusState,
    keys: KeyUse,
    /// How many layers were opened.
    layers: i32,
    sheets: Vec<(Scope, String)>,
    anchors: Vec<(Scope, Anchor)>,
    /// The element with the tooltip.
    hovered: Option<Target>,
    select: Option<OpenSelect>,
    choice: Option<Choice>,
}

impl Shell {
    /// A window without pages or overlays.
    #[must_use]
    pub fn new(timings: Timings) -> Self {
        Self {
            focus: FocusEngine::new(),
            overlays: Overlays::new(timings),
            base: Vec::new(),
            scopes: Vec::new(),
            state: FocusState::default(),
            keys: KeyUse::Plain,
            layers: 0,
            sheets: Vec::new(),
            anchors: Vec::new(),
            hovered: None,
            select: None,
            choice: None,
        }
    }

    /// Changes how long overlays take, as when motion is reduced.
    pub fn set_timings(&mut self, timings: Timings) {
        self.overlays.set_timings(timings);
    }

    /// Sets the scopes below all overlays, such as the top bar and the page, the main one last. Layers have scopes
    /// below zero; these must not.
    pub fn set_base(&mut self, scopes: &[Scope]) {
        self.base = scopes.to_vec();
        self.update_scopes();
    }

    // ----- Keys and commands

    /// A key was pressed. Says whether it is used up; if not, it is for the focused element. The event is for the owner.
    pub fn key(&mut self, key: Key, modifiers: Modifiers, now: Duration) -> (bool, Option<Event>) {
        self.focus.key_pressed();
        let sideways = matches!(key, Key::Arrow(Direction::Left | Direction::Right));
        if sideways && self.keys == KeyUse::Sideways {
            return (false, None);
        }
        let command = input::command(key, modifiers, self.keys == KeyUse::Text);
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
                if self.overlays.back(now) {
                    self.update_scopes();
                    self.follow_menu();
                    None
                } else {
                    Some(Event::Back)
                }
            }
            // A sheet or menu keeps what is below it as it is.
            _ if self.overlays.is_modal() => None,
            Command::Search => Some(Event::Search),
            Command::Settings => Some(Event::Settings),
            Command::ItemMenu => self.focus.focus().cloned().map(Event::ItemMenu),
        };
        (true, event)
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

    /// All elements have reported.
    pub fn resolve(&mut self) {
        let resolution = self.focus.resolve();
        if resolution.target.is_some() {
            self.aim();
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
        self.focus.gained(scope, id);
        self.keys = keys;
        self.state.target = self.focus.focus().cloned();
        let menu = self.overlays.current_menu();
        let menu = menu.filter(|menu| menu.layer.scope == scope);
        if let Some(row) = menu.and_then(|menu| row_of(menu, id)) {
            self.overlays.select_in_menu(row);
        }
    }

    /// The pointer was pressed anywhere: the ring and the tooltip hide.
    pub fn pointer_pressed(&mut self) {
        self.focus.pointer_pressed();
        self.overlays.hide_tooltip();
    }

    /// A page or an overlay exists since the last turn, in its closed form: it opens, and its elements can take the
    /// focus.
    pub fn inserted(&mut self, scope: Scope) {
        self.overlays.opened(scope);
        if self.focus.created(scope) {
            self.state.census += 1;
        }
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
    pub fn close_sheet(&mut self, sheet: Scope, now: Duration) {
        self.overlays.close_sheet(sheet, now);
        self.update_scopes();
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

    /// Does what is due.
    pub fn advance(&mut self, now: Duration) {
        for gone in self.overlays.advance(now) {
            self.focus.forget(gone);
            self.sheets.retain(|(scope, _)| *scope != gone);
            self.anchors.retain(|(scope, _)| *scope != gone);
        }
        self.update_scopes();
    }

    /// When [`advance`](Self::advance) has something to do next.
    #[must_use]
    pub fn next_wake(&self) -> Option<Duration> {
        self.overlays.next_wake()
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

    const BAR: Scope = Scope(1);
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
        let mut shell = Shell::new(TIMINGS);
        shell.set_base(&[BAR, PAGE]);
        shell.inserted(BAR);
        shell.inserted(PAGE);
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
        shell.key(key, PLAIN, ms(0))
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
        let mut shell = Shell::new(TIMINGS);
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
        shell.inserted(Scope(3));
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
        assert_eq!(press(&mut shell, Key::Backspace), (true, None));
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
        assert_eq!(command(Command::Back), (true, None));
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
            (true, None),
            "not a text"
        );
    }

    #[test]
    fn a_sheet_opens_and_closes() {
        let mut shell = shell();
        let first = shell.open_sheet("first", ms(0));
        let second = shell.open_sheet("second", ms(0));
        assert_ne!(first, second);
        shell.inserted(first);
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
        shell.close_sheet(first, ms(100));
        assert!(shell.is_active(second), "it is not the top one");
        shell.close_sheet(second, ms(100));
        assert!(shell.is_active(first));
        assert_eq!(shell.next_wake(), Some(ms(360)));
        shell.advance(ms(360));
        assert_eq!(shell.sheets(), [view(first, "first", Phase::Open)]);
        shell.close_sheet(first, ms(400));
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
        shell.inserted(first);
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
        shell.set_timings(Timings {
            sheet: ms(0),
            ..TIMINGS
        });
        assert_eq!(shell.next_wake(), Some(ms(100)));
    }
}
