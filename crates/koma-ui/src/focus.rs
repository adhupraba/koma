//! The focus engine (ADR-0013): which element gets the focus after an arrow key, or when a layer opens or closes.
//!
//! Slint cannot list the focusable elements, so the engine asks for them when it needs them. A *census* is one round of
//! [`FocusEngine::report`] calls, one for each element of the active scopes, and then [`FocusEngine::resolve`].
#![forbid(unsafe_code)]

pub mod list;
pub mod spatial;

use std::collections::VecDeque;

/// A direction of an arrow key, a D-pad or a stick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Towards the top of the window.
    Up,
    /// Towards the bottom of the window.
    Down,
    /// Towards the left edge of the window.
    Left,
    /// Towards the right edge of the window.
    Right,
}

/// A rectangle in the window, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// The left edge.
    pub x: f32,
    /// The top edge.
    pub y: f32,
    /// The width.
    pub width: f32,
    /// The height.
    pub height: f32,
}

impl Rect {
    /// The right edge.
    #[must_use]
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    /// The bottom edge.
    #[must_use]
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    /// The point in the middle.
    #[must_use]
    pub fn centre(self) -> Point {
        Point {
            x: self.x + self.width / 2.0,
            y: self.y + self.height / 2.0,
        }
    }
}

/// A size in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    /// The width.
    pub width: f32,
    /// The height.
    pub height: f32,
}

/// A point in the window, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// The distance from the left edge.
    pub x: f32,
    /// The distance from the top edge.
    pub y: f32,
}

/// A layer or page whose elements take the focus together: the top bar, a page, a sheet, a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope(pub i32);

/// An element that can take the focus, as a census reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// The scope the element is in.
    pub scope: Scope,
    /// The element's name, unique in its scope.
    pub id: String,
    /// Where the element is now.
    pub rect: Rect,
}

/// A shelf or grid, as a census reports it. Only the items near the visible part exist, as elements whose ids
/// [`list::cell_id`] gives.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    /// The scope the list is in.
    pub scope: Scope,
    /// The list's name, unique in its scope.
    pub id: String,
    /// Where the list is now.
    pub rect: Rect,
    /// The items in a row; a shelf has one row.
    pub columns: usize,
    /// The number of all items.
    pub count: usize,
}

/// The name of an element: its scope and its id there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The scope the element is in.
    pub scope: Scope,
    /// The element's id in the scope.
    pub id: String,
}

/// What a census decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// The element to give the focus to; `None` leaves the focus where it is.
    pub target: Option<Target>,
    /// Whether the target is an item of a list that has no element yet: the list must scroll there first.
    pub missing: bool,
    /// Whether an arrow key moved the focus there, so that it scrolls into view. A page that gets its focus back stays as
    /// it was scrolled.
    pub moved: bool,
    /// Whether another census must start for a move that waits.
    pub again: bool,
}

/// Knows where the focus is and decides where it goes next.
///
/// The last of the active scopes is the *main* one, such as the page, a sheet or a menu. When another scope becomes
/// the main one, the focus goes there: back to the element it was on, if that scope was the main one before, else to
/// its first element.
#[derive(Debug, Default)]
pub struct FocusEngine {
    active: Vec<Scope>,
    focus: Option<Target>,
    /// The focus before it last changed scope, for when the scope it is in now goes away.
    before: Option<Target>,
    /// Where the focus was when each covered scope stopped being the main one. It may be in another scope that was
    /// active then, such as a button of the top bar that opened a menu. After it comes the focus before that one, for
    /// when the element is gone, such as Undo in a toast.
    saved: Vec<(Scope, Vec<Target>)>,
    /// The main scope still has to get the focus.
    entering: bool,
    /// The elements to give the focus to on entering: the first of them that still exists.
    wishes: Vec<Target>,
    /// The scopes whose elements are known to exist, with none of them perhaps.
    created: Vec<Scope>,
    queue: VecDeque<Direction>,
    /// A census runs.
    counting: bool,
    nodes: Vec<Node>,
    lists: Vec<List>,
    ring: bool,
}

impl FocusEngine {
    /// An engine without active scopes or focus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the active scopes, the main one last, and says whether a census must start now. It must when the focus
    /// has to move: the main scope changed, or the focus was in a scope that is gone.
    ///
    /// A click or key that opens a layer must be reported with [`gained`](Self::gained) before, so that the opener
    /// gets the focus back.
    pub fn set_scopes(&mut self, scopes: &[Scope]) -> bool {
        let old = self.active.last().copied();
        let main = scopes.last().copied();
        self.active.clear();
        self.active.extend_from_slice(scopes);
        if main != old {
            let mut current = std::mem::take(&mut self.wishes);
            current.extend(self.focus.take());
            current.extend(self.before.take());
            self.saved.extend(old.map(|old| (old, current)));
            let saved = self
                .saved
                .iter()
                .position(|(scope, _)| Some(*scope) == main);
            let saved = saved.map(|index| self.saved.swap_remove(index).1);
            self.wishes = saved.unwrap_or_default();
        } else if self
            .focus
            .as_ref()
            .is_some_and(|focus| !self.is_active(focus.scope))
        {
            self.focus = None;
            self.wishes = self.before.take().into_iter().collect();
        } else {
            return false;
        }
        // Moves and reports from before the change do not belong to the new main scope.
        self.queue.clear();
        self.nodes.clear();
        self.lists.clear();
        self.entering = true;
        self.counting = true;
        true
    }

    /// Forgets what was saved for a scope that does not come back, such as a closed page.
    pub fn forget(&mut self, scope: Scope) {
        self.saved.retain(|(saved, _)| *saved != scope);
        self.created.retain(|created| *created != scope);
    }

    /// The elements of a new scope exist now, if it has any. Says whether a census must start now, to give the scope the
    /// focus. Until then moves wait, so that a key pressed early does not send the focus to another scope.
    pub fn created(&mut self, scope: Scope) -> bool {
        if !self.created.contains(&scope) {
            self.created.push(scope);
        }
        let due = self.entering && self.active.last() == Some(&scope);
        due && !std::mem::replace(&mut self.counting, true)
    }

    /// Queues a move and says whether a census must start now; it need not while one runs.
    pub fn request(&mut self, direction: Direction) -> bool {
        self.ring = true;
        self.queue.push_back(direction);
        !std::mem::replace(&mut self.counting, true)
    }

    /// Reports an element during a census. Elements of scopes that are not active are left out: they may be about to
    /// disappear.
    pub fn report(&mut self, node: Node) {
        if self.is_active(node.scope) {
            self.nodes.push(node);
        }
    }

    /// Reports a list during a census, as [`report`](Self::report) does an element. The arrow keys move inside it by
    /// the numbers of its items.
    pub fn report_list(&mut self, list: List) {
        if self.is_active(list.scope) {
            self.lists.push(list);
        }
    }

    /// Ends a census: the new target, if any, and whether another census must start.
    ///
    /// When the main scope reported nothing, because its elements do not exist yet, the focus still goes there with the
    /// next census that finds one; moves wait until the scope is [`created`](Self::created).
    pub fn resolve(&mut self) -> Resolution {
        let entry = self.entry();
        let waits = entry.is_none() && self.awaits_elements();
        let entered = entry.is_some();
        let target = entry.or_else(|| if waits { None } else { self.next_move() });
        let moved = !entered && target.is_some();
        let missing = target
            .as_ref()
            .is_some_and(|target| self.find(target).is_none());
        self.nodes.clear();
        self.lists.clear();
        if let Some(target) = &target {
            self.entering = false;
            self.wishes.clear();
            self.focus_on(target.clone());
        }
        self.counting = !waits && !self.queue.is_empty();
        Resolution {
            target,
            missing,
            moved,
            again: self.counting,
        }
    }

    /// Slint gave an element the focus, after Tab, a click or our own request.
    pub fn gained(&mut self, scope: Scope, id: &str) {
        if !self.is_active(scope) {
            return;
        }
        if self.active.last() == Some(&scope) {
            self.entering = false;
            self.wishes.clear();
        }
        self.focus_on(Target {
            scope,
            id: id.to_owned(),
        });
    }

    /// The element that has the focus.
    #[must_use]
    pub fn focus(&self) -> Option<&Target> {
        self.focus.as_ref()
    }

    /// A key was pressed, also one that moves nothing: the ring shows.
    pub fn key_pressed(&mut self) {
        self.ring = true;
    }

    /// The pointer was pressed: the ring hides.
    pub fn pointer_pressed(&mut self) {
        self.ring = false;
    }

    /// Whether the focused element shows its ring.
    #[must_use]
    pub fn ring(&self) -> bool {
        self.ring
    }

    fn is_active(&self, scope: Scope) -> bool {
        self.active.contains(&scope)
    }

    fn focus_on(&mut self, target: Target) {
        if self
            .focus
            .as_ref()
            .is_some_and(|focus| focus.scope != target.scope)
        {
            self.before = self.focus.take();
        }
        self.focus = Some(target);
    }

    /// Whether the main scope still has to get the focus and its elements may not exist yet.
    fn awaits_elements(&self) -> bool {
        let main = self.active.last();
        self.entering && main.is_some_and(|main| !self.created.contains(main))
    }

    /// The place of the reported element with that name.
    fn find(&self, target: &Target) -> Option<Rect> {
        let mut nodes = self.nodes.iter();
        nodes
            .find(|node| node.scope == target.scope && node.id == target.id)
            .map(|node| node.rect)
    }

    /// The reported list that the target is an item of, and the item's number.
    fn list_of(&self, target: &Target) -> Option<(&List, usize)> {
        let (id, index) = list::cell_of(&target.id)?;
        let mut lists = self.lists.iter();
        let list = lists.find(|list| list.scope == target.scope && list.id == id)?;
        Some((list, index))
    }

    /// Whether the target is there, as an element or as an item of a list that can scroll to it.
    fn exists(&self, target: &Target) -> bool {
        let in_list = || {
            let list = self.list_of(target);
            list.is_some_and(|(list, index)| index < list.count)
        };
        self.find(target).is_some() || in_list()
    }

    /// Where the focus goes in a scope that has just become the main one.
    fn entry(&self) -> Option<Target> {
        if !self.entering {
            return None;
        }
        let main = *self.active.last()?;
        if let Some(wish) = self.wishes.iter().find(|wish| self.exists(wish)) {
            return Some(wish.clone());
        }
        // A list stands for its first item, which may be scrolled away or not exist yet.
        let lists = self.lists.iter().filter(|list| list.count > 0);
        let lists = lists.map(|list| (list.scope, list.rect, list::cell_id(&list.id, 0)));
        let nodes = self.nodes.iter();
        let nodes = nodes.map(|node| (node.scope, node.rect, node.id.clone()));
        lists
            .chain(nodes)
            .filter(|(scope, ..)| *scope == main)
            .min_by(|a, b| spatial::reading_order(&a.1, &b.1))
            .map(|(scope, _, id)| Target { scope, id })
    }

    /// Where the oldest queued move goes: inside a list to the next item, else to the nearest element, one of the same
    /// scope if there is any.
    fn next_move(&mut self) -> Option<Target> {
        let direction = self.queue.pop_front()?;
        let focus = self.focus.as_ref();
        let cell = focus.and_then(|focus| self.list_of(focus));
        if let Some((list, index)) = cell
            && let Some(next) = list::step(index, list.columns, list.count, direction)
        {
            return Some(Target {
                scope: list.scope,
                id: list::cell_id(&list.id, next),
            });
        }
        // The list itself when the item is scrolled away.
        let from = focus.and_then(|focus| self.find(focus));
        let from = from.or(cell.map(|(list, _)| list.rect));
        // The top bar lies over the page, so it may be nearer than what the page has scrolled away above it. It is the
        // next one only when the page has nothing more there.
        let nodes = self.nodes.iter();
        let (own, others): (Vec<_>, Vec<_>) = nodes.partition(|node| {
            from.is_some() && focus.is_some_and(|focus| focus.scope == node.scope)
        });
        let node = [own, others].into_iter().find_map(|nodes| {
            let rects: Vec<Rect> = nodes.iter().map(|node| node.rect).collect();
            Some(nodes[spatial::nearest(from, direction, &rects)?])
        })?;
        Some(Target {
            scope: node.scope,
            id: node.id.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Scope = Scope(1);
    const PAGE: Scope = Scope(2);
    const SHEET: Scope = Scope(3);
    const MENU: Scope = Scope(4);
    const TOAST: Scope = Scope(5);

    /// An element of 20 by 20 with its place in a grid of 100 px steps.
    fn node(scope: Scope, id: &str, column: u8, row: u8) -> Node {
        Node {
            scope,
            id: id.to_owned(),
            rect: Rect {
                x: f32::from(column) * 100.0,
                y: f32::from(row) * 100.0,
                width: 20.0,
                height: 20.0,
            },
        }
    }

    /// A top bar with one button and a page with three elements in a column, reported out of order.
    fn window() -> Vec<Node> {
        vec![
            node(PAGE, "c", 0, 3),
            node(PAGE, "b", 0, 2),
            node(PAGE, "a", 0, 1),
            node(BAR, "menu", 0, 0),
        ]
    }

    #[allow(clippy::unnecessary_wraps)] // every use compares with an optional target
    fn target(scope: Scope, id: &str) -> Option<Target> {
        Some(Target {
            scope,
            id: id.to_owned(),
        })
    }

    fn census(engine: &mut FocusEngine, nodes: &[Node]) -> Resolution {
        for node in nodes {
            engine.report(node.clone());
        }
        engine.resolve()
    }

    /// An engine with the window's bar and page, and the focus on the page's first element.
    fn engine() -> FocusEngine {
        let mut engine = FocusEngine::new();
        assert!(engine.set_scopes(&[BAR, PAGE]));
        assert_eq!(
            census(&mut engine, &window()),
            Resolution {
                target: target(PAGE, "a"),
                missing: false,
                moved: false,
                again: false
            }
        );
        engine
    }

    #[test]
    fn a_rect_has_edges_and_a_centre() {
        let rect = Rect {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 50.0,
        };
        assert!((rect.right() - 40.0).abs() < 1e-3);
        assert!((rect.bottom() - 70.0).abs() < 1e-3);
        assert_eq!(rect.centre(), Point { x: 25.0, y: 45.0 });
    }

    #[test]
    fn a_new_page_focuses_its_first_element() {
        let engine = engine();
        assert_eq!(engine.focus(), target(PAGE, "a").as_ref());
    }

    #[test]
    fn a_new_page_takes_the_focus_from_the_top_bar() {
        let mut engine = engine();
        engine.gained(BAR, "menu");
        assert!(engine.set_scopes(&[BAR, Scope(9)]));
        let nodes = [node(BAR, "menu", 0, 0), node(Scope(9), "x", 0, 1)];
        assert_eq!(census(&mut engine, &nodes).target, target(Scope(9), "x"));
    }

    #[test]
    fn a_move_goes_to_the_nearest_element_also_in_another_scope() {
        let mut engine = engine();
        assert!(engine.request(Direction::Up));
        assert_eq!(census(&mut engine, &window()).target, target(BAR, "menu"));
        assert!(engine.request(Direction::Down));
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "a"));
    }

    #[test]
    fn a_move_at_the_edge_changes_nothing() {
        let mut engine = engine();
        assert!(engine.request(Direction::Left));
        assert_eq!(
            census(&mut engine, &window()),
            Resolution {
                target: None,
                missing: false,
                moved: false,
                again: false
            }
        );
        assert_eq!(engine.focus(), target(PAGE, "a").as_ref());
    }

    #[test]
    fn queued_moves_run_in_order() {
        let mut engine = engine();
        assert!(engine.request(Direction::Down));
        assert!(!engine.request(Direction::Down), "a census runs already");
        assert!(!engine.request(Direction::Up));
        let step = |id, again| Resolution {
            target: target(PAGE, id),
            missing: false,
            moved: true,
            again,
        };
        assert_eq!(census(&mut engine, &window()), step("b", true));
        assert!(!engine.request(Direction::Up), "the next census is due");
        assert_eq!(census(&mut engine, &window()), step("c", true));
        assert_eq!(census(&mut engine, &window()), step("b", true));
        assert_eq!(census(&mut engine, &window()), step("a", false));
        assert!(engine.request(Direction::Down));
    }

    #[test]
    fn reports_of_inactive_scopes_are_dropped() {
        let mut engine = engine();
        assert!(engine.request(Direction::Right));
        let mut nodes = window();
        nodes.push(node(SHEET, "gone", 1, 1));
        assert_eq!(census(&mut engine, &nodes).target, None);
    }

    #[test]
    fn a_report_counts_for_one_census() {
        let mut engine = engine();
        engine.request(Direction::Right);
        census(&mut engine, &[node(PAGE, "a", 0, 1), node(PAGE, "x", 0, 2)]);
        engine.request(Direction::Down);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "b"));
    }

    #[test]
    fn a_move_without_a_current_element_takes_the_first() {
        let mut engine = engine();
        engine.gained(PAGE, "scrolled away");
        assert!(engine.request(Direction::Down));
        assert_eq!(census(&mut engine, &window()).target, target(BAR, "menu"));
    }

    #[test]
    fn elements_of_two_scopes_may_share_an_id() {
        let mut engine = engine();
        engine.gained(PAGE, "same");
        engine.request(Direction::Down);
        let nodes = [
            node(BAR, "same", 0, 0),
            node(PAGE, "x", 0, 1),
            node(PAGE, "same", 0, 2),
            node(PAGE, "y", 0, 3),
        ];
        assert_eq!(census(&mut engine, &nodes).target, target(PAGE, "y"));
    }

    #[test]
    fn closing_returns_focus() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        assert!(engine.set_scopes(&[SHEET]));
        let sheet = [node(SHEET, "ok", 1, 0), node(SHEET, "close", 0, 0)];
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "close"));
        assert!(engine.set_scopes(&[BAR, PAGE]));
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "b"));
    }

    #[test]
    fn closing_returns_focus_to_an_opener_in_the_top_bar() {
        let mut engine = engine();
        engine.gained(BAR, "menu");
        engine.set_scopes(&[MENU]);
        census(&mut engine, &[node(MENU, "item", 0, 0)]);
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(BAR, "menu"));
    }

    #[test]
    fn stacked_layers_return_the_focus_one_by_one() {
        let mut engine = engine();
        engine.gained(PAGE, "c");
        engine.set_scopes(&[SHEET]);
        let sheet = [node(SHEET, "close", 0, 0), node(SHEET, "select", 0, 1)];
        census(&mut engine, &sheet);
        engine.gained(SHEET, "select");
        engine.set_scopes(&[MENU]);
        census(&mut engine, &[node(MENU, "item", 0, 0)]);
        engine.set_scopes(&[SHEET]);
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "select"));
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "c"));
    }

    #[test]
    fn a_layer_that_closes_before_its_census_returns_the_focus_too() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        engine.set_scopes(&[SHEET]);
        engine.set_scopes(&[BAR, PAGE]);
        // And one that opens before the focus is back.
        engine.set_scopes(&[MENU]);
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "b"));
    }

    #[test]
    fn a_vanished_opener_gives_the_first_node() {
        let mut engine = engine();
        engine.gained(PAGE, "removed");
        engine.set_scopes(&[SHEET]);
        census(&mut engine, &[node(SHEET, "close", 0, 0)]);
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "a"));
    }

    #[test]
    fn a_forgotten_scope_starts_at_its_first_element() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        engine.set_scopes(&[SHEET]);
        engine.gained(SHEET, "ok");
        engine.set_scopes(&[MENU]);
        engine.forget(PAGE);
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "a"));
        engine.set_scopes(&[SHEET]);
        let sheet = [node(SHEET, "close", 0, 0), node(SHEET, "ok", 0, 1)];
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "ok"));
    }

    #[test]
    fn a_toast_leaves_the_focus_alone_and_gives_it_back() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        assert!(!engine.set_scopes(&[TOAST, BAR, PAGE]));
        assert_eq!(engine.focus(), target(PAGE, "b").as_ref());
        engine.gained(TOAST, "undo");
        assert!(engine.set_scopes(&[BAR, PAGE]));
        assert_eq!(engine.focus(), None);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "b"));
        assert!(!engine.set_scopes(&[BAR, PAGE]), "nothing changed");
    }

    #[test]
    fn a_move_inside_the_toast_keeps_the_way_back() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        engine.set_scopes(&[TOAST, BAR, PAGE]);
        engine.gained(TOAST, "undo");
        engine.gained(TOAST, "other");
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "b"));
    }

    #[test]
    fn a_toast_that_leaves_below_a_sheet_does_not_lose_the_way_back() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        engine.set_scopes(&[TOAST, BAR, PAGE]);
        engine.gained(TOAST, "undo");
        engine.set_scopes(&[TOAST, SHEET]);
        census(&mut engine, &[node(SHEET, "close", 0, 0)]);
        engine.set_scopes(&[SHEET]);
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "b"));
    }

    #[test]
    fn a_toast_that_is_still_there_gets_the_focus_back() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        engine.set_scopes(&[TOAST, BAR, PAGE]);
        engine.gained(TOAST, "undo");
        engine.set_scopes(&[TOAST, SHEET]);
        engine.set_scopes(&[TOAST, BAR, PAGE]);
        let mut nodes = window();
        nodes.push(node(TOAST, "undo", 0, 5));
        assert_eq!(census(&mut engine, &nodes).target, target(TOAST, "undo"));
    }

    #[test]
    fn the_way_back_does_not_outlive_its_layer() {
        let mut engine = engine();
        engine.gained(BAR, "menu");
        engine.set_scopes(&[SHEET]);
        census(&mut engine, &[node(SHEET, "close", 0, 0)]);
        engine.set_scopes(&[MENU]);
        engine.set_scopes(&[BAR, SHEET]);
        // The sheet's own element is gone. The page's, from before the sheet opened, is not what to go back to.
        let nodes = [node(BAR, "menu", 0, 0), node(SHEET, "ok", 0, 1)];
        assert_eq!(census(&mut engine, &nodes).target, target(SHEET, "ok"));
    }

    #[test]
    fn a_change_of_layer_drops_the_moves_and_reports_before_it() {
        let mut engine = engine();
        engine.request(Direction::Down);
        engine.report(node(BAR, "early", 0, 0));
        assert!(engine.set_scopes(&[BAR, SHEET]));
        let nodes = [node(SHEET, "close", 0, 1), node(SHEET, "ok", 0, 2)];
        assert_eq!(
            census(&mut engine, &nodes),
            Resolution {
                target: target(SHEET, "close"),
                missing: false,
                moved: false,
                again: false
            }
        );
    }

    #[test]
    fn reports_before_a_change_of_layer_are_dropped() {
        let mut engine = engine();
        engine.request(Direction::Down);
        engine.report(node(PAGE, "early", 0, 0));
        engine.set_scopes(&[SHEET]);
        engine.set_scopes(&[BAR, PAGE]);
        engine.forget(PAGE);
        engine.gained(PAGE, "nowhere");
        engine.request(Direction::Down);
        assert_eq!(
            census(&mut engine, &[node(PAGE, "a", 0, 1)]).target,
            target(PAGE, "a")
        );
    }

    #[test]
    fn a_census_without_nodes_changes_nothing() {
        let mut engine = engine();
        engine.request(Direction::Down);
        let nothing = Resolution {
            target: None,
            missing: false,
            moved: false,
            again: false,
        };
        assert_eq!(census(&mut engine, &[]), nothing);
        assert_eq!(engine.focus(), target(PAGE, "a").as_ref());
        assert!(engine.request(Direction::Down));
    }

    #[test]
    fn a_layer_whose_elements_come_later_still_gets_the_focus() {
        let mut engine = engine();
        engine.set_scopes(&[BAR, SHEET]);
        // Only the top bar exists yet: it does not get the focus instead.
        assert_eq!(census(&mut engine, &window()).target, None);
        assert_eq!(engine.focus(), None);
        assert!(engine.request(Direction::Down));
        let sheet = [
            node(BAR, "menu", 0, 0),
            node(SHEET, "close", 0, 1),
            node(SHEET, "ok", 0, 2),
        ];
        assert_eq!(
            census(&mut engine, &sheet),
            Resolution {
                target: target(SHEET, "close"),
                missing: false,
                moved: false,
                again: true
            }
        );
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "ok"));
    }

    #[test]
    fn a_move_before_the_elements_exist_waits_for_them() {
        let mut engine = engine();
        engine.set_scopes(&[BAR, SHEET]);
        let nothing = Resolution {
            target: None,
            missing: false,
            moved: false,
            again: false,
        };
        assert!(!engine.request(Direction::Down), "a census runs");
        assert_eq!(census(&mut engine, &window()), nothing);
        assert!(engine.request(Direction::Down));
        assert_eq!(census(&mut engine, &window()), nothing, "not the top bar");
        assert!(!engine.created(PAGE), "another scope");
        assert!(engine.created(SHEET));
        assert!(!engine.created(SHEET), "a census runs");
        let sheet = [
            node(BAR, "menu", 0, 0),
            node(SHEET, "close", 0, 1),
            node(SHEET, "ok", 0, 2),
            node(SHEET, "more", 0, 3),
        ];
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "close"));
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "ok"));
        let last = Resolution {
            target: target(SHEET, "more"),
            missing: false,
            moved: true,
            again: false,
        };
        assert_eq!(census(&mut engine, &sheet), last);
        assert!(!engine.created(SHEET), "it has the focus");
    }

    #[test]
    fn a_page_without_elements_lets_the_moves_through() {
        let mut engine = engine();
        engine.set_scopes(&[BAR, SHEET]);
        engine.created(SHEET);
        assert_eq!(census(&mut engine, &window()).target, None);
        engine.request(Direction::Up);
        assert_eq!(census(&mut engine, &window()).target, target(BAR, "menu"));
    }

    #[test]
    fn a_forgotten_scope_has_to_be_created_again() {
        let mut engine = engine();
        engine.created(SHEET);
        engine.forget(PAGE);
        engine.set_scopes(&[BAR, SHEET]);
        engine.request(Direction::Up);
        assert_eq!(census(&mut engine, &window()).target, target(BAR, "menu"));
        engine.set_scopes(&[BAR, PAGE]);
        engine.forget(SHEET);
        engine.gained(PAGE, "a");
        engine.set_scopes(&[BAR, SHEET]);
        engine.request(Direction::Up);
        assert_eq!(census(&mut engine, &window()).target, None);
    }

    #[test]
    fn a_click_in_the_new_layer_settles_the_focus_and_one_beside_it_does_not() {
        let sheet = [
            node(BAR, "menu", 0, 0),
            node(SHEET, "close", 0, 1),
            node(SHEET, "ok", 0, 2),
        ];
        let mut engine = engine();
        engine.set_scopes(&[BAR, SHEET]);
        engine.gained(BAR, "menu");
        assert_eq!(census(&mut engine, &sheet).target, target(SHEET, "close"));

        engine.set_scopes(&[BAR, PAGE]);
        engine.gained(PAGE, "c");
        assert_eq!(census(&mut engine, &window()).target, None);
        assert_eq!(engine.focus(), target(PAGE, "c").as_ref());
        // What was wished for is gone as well: the click is what comes back.
        engine.set_scopes(&[MENU]);
        engine.set_scopes(&[BAR, PAGE]);
        assert_eq!(census(&mut engine, &window()).target, target(PAGE, "c"));
    }

    #[test]
    fn a_late_focus_event_of_an_inactive_scope_is_ignored() {
        let mut engine = engine();
        engine.gained(SHEET, "gone");
        assert_eq!(engine.focus(), target(PAGE, "a").as_ref());
    }

    #[test]
    fn without_scopes_there_is_nothing_to_focus() {
        let mut engine = FocusEngine::new();
        assert!(!engine.set_scopes(&[]));
        let mut engine = self::engine();
        assert!(engine.set_scopes(&[]));
        assert_eq!(census(&mut engine, &window()).target, None);
    }

    #[test]
    fn the_ring_shows_after_a_key_and_hides_after_a_press() {
        let mut engine = engine();
        assert!(!engine.ring());
        engine.request(Direction::Down);
        assert!(engine.ring());
        engine.pointer_pressed();
        assert!(!engine.ring());
        engine.key_pressed();
        assert!(engine.ring());
    }

    /// A list below the window's bar with its first item at the height of row 1.
    fn list(scope: Scope, id: &str, columns: usize, count: usize) -> List {
        List {
            scope,
            id: id.to_owned(),
            rect: Rect {
                x: 0.0,
                y: 100.0,
                width: 500.0,
                height: 120.0,
            },
            columns,
            count,
        }
    }

    /// A page with a button, a list whose items 4 to 6 exist and a button below, with the focus on item 5.
    fn in_list(columns: usize, count: usize) -> (FocusEngine, Vec<Node>) {
        let mut engine = engine();
        engine.gained(PAGE, "films/5");
        let nodes = vec![
            node(PAGE, "above", 0, 0),
            node(PAGE, "films/4", 1, 1),
            node(PAGE, "films/5", 2, 1),
            node(PAGE, "films/6", 3, 1),
            node(PAGE, "below", 0, 3),
        ];
        engine.report_list(list(PAGE, "films", columns, count));
        (engine, nodes)
    }

    #[test]
    fn a_move_inside_a_list_goes_by_number() {
        let (mut engine, nodes) = in_list(3, 100);
        engine.request(Direction::Down);
        let below = Resolution {
            target: target(PAGE, "films/8"),
            missing: true,
            moved: true,
            again: false,
        };
        assert_eq!(census(&mut engine, &nodes), below);
        engine.request(Direction::Left);
        engine.report_list(list(PAGE, "films", 3, 100));
        let left = census(&mut engine, &nodes);
        assert_eq!(left.target, target(PAGE, "films/7"));
        engine.request(Direction::Left);
        engine.report_list(list(PAGE, "films", 3, 100));
        let left = census(&mut engine, &nodes);
        assert_eq!(
            (left.target, left.missing),
            (target(PAGE, "films/6"), false)
        );
    }

    #[test]
    fn a_move_leaves_the_scope_only_when_nothing_more_is_there() {
        let mut engine = engine();
        engine.gained(PAGE, "b");
        // The page is scrolled: `a` is far above the window, and the bar lies between.
        let mut nodes = window();
        nodes[2].rect.y = -900.0;
        engine.request(Direction::Up);
        assert_eq!(census(&mut engine, &nodes).target, target(PAGE, "a"));
        nodes[3].rect.y = -1000.0;
        engine.request(Direction::Up);
        assert_eq!(census(&mut engine, &nodes).target, target(BAR, "menu"));
    }

    #[test]
    fn a_move_past_the_edge_of_a_list_goes_to_the_nearest_element() {
        let (mut engine, nodes) = in_list(7, 7);
        engine.request(Direction::Down);
        let below = census(&mut engine, &nodes);
        assert_eq!(
            (below.target, below.missing),
            (target(PAGE, "below"), false)
        );
        // From the list itself when the item has no element.
        let (mut engine, mut nodes) = in_list(7, 7);
        nodes.remove(2);
        engine.request(Direction::Up);
        assert_eq!(census(&mut engine, &nodes).target, target(PAGE, "above"));
    }

    #[test]
    fn only_the_list_with_the_focus_moves_by_number() {
        let mut engine = engine();
        engine.gained(PAGE, "films/6");
        let nodes = [node(PAGE, "films/6", 3, 1)];
        // The focus is on the last item of its own list; the others would go on.
        engine.report_list(list(PAGE, "shows", 9, 9));
        engine.report_list(list(BAR, "films", 9, 9));
        engine.report_list(list(PAGE, "films", 7, 7));
        engine.request(Direction::Right);
        assert_eq!(census(&mut engine, &nodes).target, None);
        // The lists of a census are gone after it, and those of other scopes do not count.
        engine.report_list(list(SHEET, "films", 9, 9));
        engine.request(Direction::Right);
        assert_eq!(census(&mut engine, &nodes).target, None);
    }

    #[test]
    fn a_new_page_focuses_the_first_item_of_its_list() {
        let mut engine = engine();
        engine.set_scopes(&[BAR, SHEET]);
        engine.report_list(list(SHEET, "empty", 1, 0));
        engine.report_list(list(BAR, "other", 1, 9));
        let mut films = list(SHEET, "films", 3, 9);
        films.rect.y = 150.0;
        engine.report_list(films);
        let nodes = [node(SHEET, "films/3", 0, 2), node(SHEET, "ok", 0, 3)];
        let first = Resolution {
            target: target(SHEET, "films/0"),
            missing: true,
            moved: false,
            again: false,
        };
        assert_eq!(census(&mut engine, &nodes), first);
    }

    #[test]
    fn an_item_that_is_scrolled_away_gets_the_focus_back() {
        for (count, expected) in [(6, "films/5"), (5, "a")] {
            let mut engine = engine();
            engine.gained(PAGE, "films/5");
            engine.set_scopes(&[BAR, SHEET]);
            census(&mut engine, &[node(SHEET, "ok", 0, 1)]);
            // A report from before the change does not count.
            engine.report_list(list(BAR, "early", 1, 1));
            engine.set_scopes(&[BAR, PAGE]);
            assert_eq!(engine.lists, []);
            let mut films = list(PAGE, "films", 1, count);
            films.rect.y = 400.0;
            engine.report_list(films);
            let back = census(&mut engine, &window()).target;
            assert_eq!(back, target(PAGE, expected), "of {count}");
        }
    }
}
