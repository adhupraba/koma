//! The shell and the components in a window without a screen: Slint's testing backend with a mock clock.

use super::*;
use crate::shell::SheetView;
use i_slint_backend_testing::{
    AccessibleRole, ElementHandle, ElementQuery, init_no_event_loop, mock_elapsed_time,
};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{LogicalPosition, SharedPixelBuffer};
use std::cell::Cell;

#[path = "tests/files.rs"]
mod files;
#[path = "tests/player.rs"]
mod player;
#[path = "tests/pointer.rs"]
mod pointer;
#[path = "tests/sheets.rs"]
mod sheets;
#[path = "tests/shelf.rs"]
mod shelf;
#[path = "tests/shell.rs"]
mod shell;
#[path = "tests/titles.rs"]
mod titles;
#[path = "tests/window.rs"]
mod window;

const BAR: Scope = Scope(1);
const PAGE: Scope = Scope(2);
const CONTROLS: Scope = Scope(3);

/// A window with a bar and a page.
struct Stage {
    window: ui::AppWindow,
    bridge: Bridge,
    clock: Rc<Cell<Duration>>,
    events: Rc<RefCell<Vec<Event>>>,
    /// What the elements of the page did.
    used: Rc<RefCell<Vec<String>>>,
    /// What the grids of folder pages said is near the visible part: the scope, the first place and the end.
    spans: Rc<RefCell<Vec<(i32, i32, i32)>>>,
}

impl Stage {
    fn new() -> Self {
        init_no_event_loop();
        let window = ui::AppWindow::new().unwrap();
        let clock = Rc::new(Cell::new(Duration::from_secs(9)));
        let events = Rc::new(RefCell::new(Vec::new()));
        let (time, log) = (clock.clone(), events.clone());
        let bridge = Bridge::new(
            &window,
            move || time.get(),
            move |event| log.borrow_mut().push(event),
        );
        show_strings(&window, &Strings::english());
        let used = Rc::new(RefCell::new(Vec::new()));
        let log = used.clone();
        window.on_used(move |name| log.borrow_mut().push(name.into()));
        let spans = Rc::new(RefCell::new(Vec::new()));
        let log = spans.clone();
        ui::FilesBridge::get(&window).on_titles_visible(move |scope, first, end| {
            log.borrow_mut().push((scope, first, end));
        });
        window.show().unwrap();
        ui::PageBridge::get(&window).set_drawn(true);
        let stage = Self {
            window,
            bridge,
            clock,
            events,
            used,
            spans,
        };
        stage.bridge.update(|shell, _| shell.set_base(&[BAR, PAGE]));
        stage.settle();
        stage
    }

    fn controls() -> Self {
        let stage = Self::new();
        stage.window.set_controls(true);
        stage
            .bridge
            .update(|shell, _| shell.set_base(&[BAR, CONTROLS]));
        stage.settle();
        stage
    }

    fn pass(&self, milliseconds: u64) {
        let time = Duration::from_millis(milliseconds);
        self.clock.set(self.clock.get() + time);
        mock_elapsed_time(time);
    }

    /// Lets a few turns pass, for all that follows from an event.
    fn settle(&self) {
        for _ in 0..8 {
            self.pass(1);
        }
    }

    /// Presses and releases a key without waiting.
    fn type_key(&self, key: impl Into<SharedString>) {
        let text = key.into();
        let window = self.window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn press(&self, key: impl Into<SharedString>) {
        self.type_key(key);
        self.settle();
    }

    fn find(&self, label: &str) -> ElementHandle {
        let all = ElementHandle::find_by_accessible_label(&self.window, label);
        let mut all = all.filter(|element| element.accessible_role() != Some(AccessibleRole::None));
        all.next().unwrap_or_else(|| panic!("no element {label}"))
    }

    /// The key repeats while it is held down.
    fn repeat_key(&self, key: impl Into<SharedString>) {
        let text = key.into();
        let window = self.window.window();
        window.dispatch_event(WindowEvent::KeyPressRepeated { text });
        self.settle();
    }

    fn exists(&self, label: &str) -> bool {
        let mut all = ElementHandle::find_by_accessible_label(&self.window, label);
        all.next().is_some()
    }

    fn by_id(&self, id: &str) -> ElementHandle {
        let mut all = ElementHandle::find_by_element_id(&self.window, id);
        all.next().unwrap_or_else(|| panic!("no element {id}"))
    }

    fn click(&self, label: &str) {
        self.find(label).mock_single_click(PointerEventButton::Left);
        self.settle();
    }

    fn move_pointer(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerMoved { position });
        self.settle();
    }

    fn click_at(&self, x: f32, y: f32) {
        self.click_with(PointerEventButton::Left, x, y);
    }

    fn click_with(&self, button: PointerEventButton, x: f32, y: f32) {
        self.move_pointer(x, y);
        let position = LogicalPosition::new(x, y);
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        self.settle();
    }

    /// Presses the left button at a place, moves it down by `way` and releases it.
    fn drag(&self, x: f32, y: f32, way: f32) {
        self.move_pointer(x, y);
        let button = PointerEventButton::Left;
        let window = self.window.window();
        let position = LogicalPosition::new(x, y);
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        self.move_pointer(x, y + way / 2.0);
        self.move_pointer(x, y + way);
        let position = LogicalPosition::new(x, y + way);
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        self.settle();
    }

    /// The middle of an element.
    fn middle(element: &ElementHandle) -> (f32, f32) {
        let (place, size) = (element.absolute_position(), element.size());
        (place.x + size.width / 2.0, place.y + size.height / 2.0)
    }

    /// Clicks the mouse's back button over an element.
    fn go_back_over(&self, element: &ElementHandle) {
        let (x, y) = Self::middle(element);
        self.click_with(PointerEventButton::Back, x, y);
    }

    /// Clicks twice at the middle of an element, also when the first click makes it go.
    fn double_click(&self, label: &str) {
        let element = self.find(label);
        let (place, size) = (element.absolute_position(), element.size());
        for _ in 0..2 {
            self.click_at(place.x + size.width / 2.0, place.y + size.height / 2.0);
        }
    }

    /// Turns the wheel at a place and waits until the scrolling ends.
    fn wheel(&self, x: f32, y: f32, delta_y: f32) {
        self.move_pointer(x, y);
        let position = LogicalPosition::new(x, y);
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y,
        });
        for _ in 0..100 {
            self.pass(10);
        }
    }

    /// The upper and the lower edge of an element.
    fn edges(element: &ElementHandle) -> (f32, f32) {
        let top = element.absolute_position().y;
        (top, top + element.size().height)
    }

    /// Whether an element lies between the upper and the lower edge of another. One that is clipped away is not found.
    fn shows_whole(&self, label: &str, area: &ElementHandle) -> bool {
        if !self.exists(label) {
            return false;
        }
        let (inner, outer) = (Self::edges(&self.find(label)), Self::edges(area));
        inner.0 > outer.0 - 0.51 && inner.1 < outer.1 + 0.51
    }

    /// The scope and id of the element that the shell believes to have the focus.
    fn focus(&self) -> (i32, String) {
        let state = self.bridge.0.shell.borrow().focus_state();
        let target = state.target.expect("an element has the focus");
        (target.scope.0, target.id)
    }

    fn focused(&self) -> String {
        self.focus().1
    }

    fn ring(&self) -> bool {
        ui::FocusBridge::get(&self.window).get_ring()
    }

    fn used(&self) -> Vec<String> {
        self.used.take()
    }

    fn events(&self) -> Vec<Event> {
        self.events.take()
    }

    fn open_sheet(&self, name: &str) -> Scope {
        let scope = self.bridge.update(|shell, now| shell.open_sheet(name, now));
        self.settle();
        scope
    }

    fn sheets(&self) -> Vec<SheetView> {
        self.bridge.0.shell.borrow().sheets()
    }

    fn open_menu(&self, items: Vec<Item>) -> Scope {
        let bar = self.find("Bar");
        let (place, size) = (bar.absolute_position(), bar.size());
        let anchor = Anchor {
            rect: Rect {
                x: place.x,
                y: place.y,
                width: size.width,
                height: size.height,
            },
            at_right: false,
        };
        let open = |shell: &mut Shell, now| shell.open_menu(items, anchor, now);
        let scope = self.bridge.update(open);
        self.settle();
        scope
    }

    fn sheet_phases(&self) -> Vec<Phase> {
        self.sheets().iter().map(|sheet| sheet.phase).collect()
    }

    /// Asks this element to take the focus, as the shell does, also when the shell would not.
    fn target(&self, scope: Scope, id: &str) {
        let focus = ui::FocusBridge::get(&self.window);
        focus.set_target_scope(scope.0);
        focus.set_target_id(id.into());
        focus.set_target_serial(focus.get_target_serial() + 1);
        self.settle();
    }

    fn toast(&self, text: &str, undo: Option<i32>) {
        self.bridge
            .update(|shell, now| shell.show_toast(text, undo, now));
        self.settle();
    }
}

/// Whether two lengths or shares are the same but for rounding.
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.51
}

fn items() -> Vec<Item> {
    let deep = vec![Item::action("Deep", 20), Item::action("Deeper", 21)];
    vec![
        Item {
            icon: "plus".to_owned(),
            hint: "Ctrl+N".to_owned(),
            ..Item::action("New", 10)
        },
        Item::separator(),
        Item::opening("More items", deep),
        Item {
            danger: true,
            ..Item::action("Delete", 30)
        },
    ]
}

/// A button of 40 by 40 at this place, under which a menu opens.
fn anchor(x: f32, y: f32) -> Anchor {
    Anchor {
        rect: Rect {
            x,
            y,
            width: 40.0,
            height: 40.0,
        },
        at_right: false,
    }
}

fn picture() -> slint::Image {
    slint::Image::from_rgba8(SharedPixelBuffer::new(8, 8))
}

// ----- The focus

#[test]
fn an_arrow_key_moves_the_focus() {
    let stage = Stage::new();
    assert_eq!(stage.focus(), (PAGE.0, "One".to_owned()));
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "Two");
    stage.press(SlintKey::RightArrow);
    assert_ne!(stage.focused(), "Two");
    stage.press(SlintKey::LeftArrow);
    stage.press(SlintKey::UpArrow);
    stage.press(SlintKey::UpArrow);
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focus().0, BAR.0);
}

#[test]
fn keys_pressed_in_one_turn_all_count() {
    let stage = Stage::new();
    stage.type_key(SlintKey::DownArrow);
    stage.type_key(SlintKey::DownArrow);
    stage.settle();
    assert_eq!(stage.focused(), "Three");
}

#[test]
fn a_moved_and_scrolled_node_reports_its_place() {
    let stage = Stage::new();
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "Moving");
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "Scrolled");
    // Now one is below Three and the other at the height of Two.
    let place = |name: &str| stage.find(name).absolute_position().y;
    let far = 1.5 * (place("Three") - place("One"));
    stage.window.set_scrolled(place("Three") - place("Two"));
    stage.window.set_moved(far);
    stage.click("Two");
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "Scrolled");
    stage.click("Three");
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "Moving");
}

#[test]
fn tab_stays_inside_the_active_scope() {
    let stage = Stage::new();
    let sheet = stage.open_sheet("A sheet");
    let mut seen = Vec::new();
    for _ in 0..4 {
        seen.push(stage.focus());
        stage.press(SlintKey::Tab);
    }
    assert!(seen.iter().all(|(scope, _)| *scope == sheet.0), "{seen:?}");
    assert_eq!(seen[0], seen[3], "three elements take turns");
    assert_ne!(seen[0], seen[1]);
    assert_ne!(seen[1], seen[2]);
    // And backwards, past the first.
    let window = stage.window.window();
    let shift: SharedString = SlintKey::Shift.into();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    for expected in [&seen[0], &seen[2], &seen[1], &seen[0]] {
        stage.press(SlintKey::Backtab);
        assert_eq!(&stage.focus(), expected);
    }
    window.dispatch_event(WindowEvent::KeyReleased { text: shift });
}

#[test]
fn a_node_created_as_the_target_takes_the_focus() {
    let stage = Stage::new();
    stage.open_menu(items());
    assert_eq!(stage.focused(), "0/0");
    stage.press(SlintKey::Return);
    assert_eq!(stage.events().len(), 1, "the line itself got Enter");
}

#[test]
fn enter_activates_and_space_does_not() {
    let stage = Stage::new();
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["One"]);
    stage.press(SlintKey::Space);
    assert_eq!(stage.used(), [""; 0]);
}

#[test]
fn a_click_takes_the_focus_and_hides_the_ring() {
    let stage = Stage::new();
    stage.press(SlintKey::DownArrow);
    assert!(stage.ring());
    stage.click("Three");
    assert!(!stage.ring());
    assert_eq!(stage.focused(), "Three");
    assert_eq!(stage.used(), ["Three"]);
    stage.press(SlintKey::UpArrow);
    assert!(stage.ring());
    assert_eq!(stage.focused(), "Two");
}

#[test]
fn a_press_on_empty_space_hides_the_ring_and_keeps_the_focus() {
    let stage = Stage::new();
    stage.press(SlintKey::DownArrow);
    stage.click_at(900.0, 590.0);
    assert!(!stage.ring());
    assert_eq!(stage.focused(), "Two");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["Two"]);
}

#[test]
fn a_disabled_element_takes_no_part() {
    let stage = Stage::new();
    let disabled = stage.find("Disabled");
    assert_eq!(disabled.accessible_enabled(), Some(false));
    stage.click("Disabled");
    assert_eq!(stage.used(), [""; 0]);
    stage.click("Three");
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "Three");
}

#[test]
fn a_page_that_is_replaced_gives_the_focus_to_the_next() {
    let stage = Stage::controls();
    assert_eq!(stage.focus(), (CONTROLS.0, "switch".to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["switch on"]);
}

#[test]
fn keys_without_an_element_still_arrive() {
    let stage = Stage::new();
    stage.bridge.update(|shell, _| shell.set_base(&[Scope(77)]));
    stage.settle();
    stage.press(SlintKey::Escape);
    assert_eq!(stage.events(), [Event::Back]);
}

#[test]
fn a_shortcut_gives_its_event() {
    let stage = Stage::new();
    stage.press('/');
    assert_eq!(stage.events(), [Event::Search]);
    stage.press(SlintKey::Backspace);
    assert_eq!(stage.events(), [Event::Back]);
    let window = stage.window.window();
    let control: SharedString = SlintKey::Control.into();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    stage.press(',');
    window.dispatch_event(WindowEvent::KeyReleased { text: control });
    assert_eq!(stage.events(), [Event::Settings]);
    stage.press(SlintKey::Menu);
    let element = target(PAGE.0, "One");
    assert_eq!(stage.events(), [Event::ItemMenu(element.clone())]);
    let shift: SharedString = SlintKey::Shift.into();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    stage.press(SlintKey::F10);
    window.dispatch_event(WindowEvent::KeyReleased { text: shift });
    assert_eq!(stage.events(), [Event::ItemMenu(element)]);
}

#[test]
fn a_key_with_alt_is_not_a_shortcut() {
    let stage = Stage::new();
    let window = stage.window.window();
    let alt: SharedString = SlintKey::Alt.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    stage.press('/');
    window.dispatch_event(WindowEvent::KeyReleased { text: alt });
    assert_eq!(stage.events(), []);
}

#[test]
fn the_keys_of_slint_have_their_names() {
    assert_eq!(key(""), None);
    assert_eq!(key("x"), Some(Key::Character('x')));
    let names = [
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
    for (slint, name) in names {
        assert_eq!(key(&SharedString::from(slint)), Some(name));
    }
}

#[test]
fn a_key_event_without_text_is_left_alone() {
    let stage = Stage::new();
    let focus = ui::FocusBridge::get(&stage.window);
    assert!(!focus.invoke_key(SharedString::new(), false, false, false, false));
}

#[test]
fn a_held_enter_acts_once() {
    let stage = Stage::new();
    stage.press(SlintKey::Return);
    stage.repeat_key(SlintKey::Return);
    assert_eq!(stage.used(), ["One"]);
    // Nor does it go on in what the first press opened.
    stage.open_menu(items());
    stage.repeat_key(SlintKey::Return);
    assert_eq!(stage.events(), []);
}

#[test]
fn a_held_enter_accepts_a_field_once() {
    let stage = Stage::controls();
    stage.click("A field");
    stage.press(SlintKey::Return);
    stage.repeat_key(SlintKey::Return);
    assert_eq!(stage.used(), ["accepted "]);
}

#[test]
fn a_covered_element_does_not_take_the_focus() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.pass(300);
    stage.click("Fine");
    stage.used();
    stage.target(PAGE, "Two");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["A sheet"]);
}

#[test]
fn an_element_created_below_a_layer_does_not_take_the_focus() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.pass(300);
    stage.click("Fine");
    stage.used();
    stage.target(CONTROLS, "switch");
    stage.window.set_controls(true);
    stage.settle();
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["A sheet"]);
}

// ----- Buttons

#[test]
fn buttons_have_role_and_label() {
    let stage = Stage::new();
    for name in ["One", "Bar", "More", "Like"] {
        let button = stage.find(name);
        assert_eq!(button.accessible_role(), Some(AccessibleRole::Button));
        assert_eq!(button.accessible_enabled(), Some(true));
    }
    stage.find("Two").invoke_accessible_default_action();
    stage.settle();
    assert_eq!(stage.used(), ["Two"]);
    assert_eq!(stage.focused(), "Two");
}

#[test]
fn buttons_have_the_sizes_of_the_design() {
    let stage = Stage::new();
    assert!(near(stage.find("One").size().height, 48.0));
    assert!(near(stage.find("Bar").size().height, 38.0));
    let square = |name: &str, side| {
        let size = stage.find(name).size();
        near(size.width, side) && near(size.height, side)
    };
    assert!(square("More", 40.0) && square("Like", 48.0));
    // A small button with an icon: insets, icon, gap and text.
    assert!(stage.find("Bar").size().width > 18.0 + 16.0 + 8.0 + 18.0);
}

#[test]
fn the_icon_of_a_small_button_is_smaller() {
    let stage = Stage::new();
    let bar = stage.find("Bar");
    let icons = bar.query_descendants().match_type_name("Icon").find_all();
    let [icon] = icons.as_slice() else {
        panic!("not one icon");
    };
    assert!(near(icon.size().width, 14.0), "{:?}", icon.size());
}

#[test]
fn a_screen_reader_cannot_use_a_disabled_or_covered_control() {
    let stage = Stage::new();
    stage.find("Disabled").invoke_accessible_default_action();
    stage.settle();
    assert_eq!(stage.used(), [""; 0]);
    assert_eq!(stage.focused(), "One");
    let sheet = stage.open_sheet("A sheet");
    stage.find("Two").invoke_accessible_default_action();
    stage.settle();
    assert_eq!(stage.used(), [""; 0]);
    assert_eq!(stage.focus().0, sheet.0);
    stage.find("Fine").invoke_accessible_default_action();
    stage.settle();
    assert_eq!(stage.used(), ["A sheet"]);
}

// ----- Controls

#[test]
fn a_screen_reader_cannot_change_a_disabled_or_covered_value() {
    let stage = Stage::controls();
    let slider = stage.find("A slider");
    let field = stage.find("A field");
    let try_all = || {
        slider.invoke_accessible_increment_action();
        slider.invoke_accessible_decrement_action();
        slider.set_accessible_value("4");
        stage.settle();
    };
    stage.window.set_disabled(true);
    try_all();
    assert_eq!(stage.used(), [""; 0]);
    stage.window.set_disabled(false);
    try_all();
    assert_eq!(stage.used(), ["slider 6", "slider 5", "slider 4"]);
    field.set_accessible_value("dune");
    assert_eq!(stage.used(), ["edited dune"]);
    stage.open_sheet("A sheet");
    try_all();
    field.set_accessible_value("other");
    assert_eq!(stage.used(), [""; 0]);
    assert_eq!(slider.accessible_value().as_deref(), Some("4"));
    assert_eq!(field.accessible_value().as_deref(), Some("dune"));
}

#[test]
fn only_the_left_button_drags_a_slider() {
    let stage = Stage::controls();
    let slider = stage.find("A slider");
    let (place, size) = (slider.absolute_position(), slider.size());
    let end = LogicalPosition::new(place.x + size.width, place.y + size.height / 2.0);
    for button in [PointerEventButton::Right, PointerEventButton::Middle] {
        slider.mock_drag(end, button);
        stage.settle();
        assert_eq!(stage.used(), [""; 0], "{button:?}");
        assert_eq!(slider.accessible_value().as_deref(), Some("5"));
    }
    assert_eq!(stage.focused(), "slider", "it still takes the focus");
    slider.mock_drag(end, PointerEventButton::Left);
    assert_eq!(slider.accessible_value().as_deref(), Some("10"));
}

#[test]
fn a_switch_toggles_by_click_and_key() {
    let stage = Stage::controls();
    let switch = stage.find("A switch");
    assert_eq!(switch.accessible_role(), Some(AccessibleRole::Switch));
    assert_eq!(switch.accessible_checked(), Some(false));
    let knob = stage.by_id("Switch::knob");
    let left = knob.absolute_position().x;
    assert!(near(left, switch.absolute_position().x + 3.0));
    stage.click("A switch");
    assert_eq!(stage.used(), ["switch on"]);
    assert_eq!(switch.accessible_checked(), Some(true));
    let moving = knob.absolute_position().x;
    assert!(moving > left && moving < left + 18.0, "{moving}");
    stage.pass(200);
    assert!(near(knob.absolute_position().x, left + 18.0));
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["switch off"]);
}

#[test]
fn a_check_box_toggles_by_click_and_key() {
    let stage = Stage::controls();
    let check = stage.find("A check box");
    assert_eq!(check.accessible_role(), Some(AccessibleRole::Checkbox));
    assert_eq!(check.accessible_checkable(), Some(true));
    stage.click("A check box");
    assert_eq!(check.accessible_checked(), Some(true));
    stage.press(SlintKey::Return);
    assert_eq!(check.accessible_checked(), Some(false));
    assert_eq!(stage.used(), ["check on", "check off"]);
}

#[test]
fn the_thumb_follows_the_chosen_segment() {
    let stage = Stage::controls();
    let group = stage.find("Segments");
    assert_eq!(group.accessible_role(), Some(AccessibleRole::RadioGroup));
    assert!(near(group.size().height, 38.0));
    let thumb = stage.by_id("Segmented::thumb");
    let lies_under = |name: &str| {
        let segment = stage.find(name);
        let (thumb_x, segment_x) = (thumb.absolute_position().x, segment.absolute_position().x);
        near(thumb_x, segment_x) && near(thumb.size().width, segment.size().width)
    };
    stage.pass(300);
    assert!(lies_under("All"));
    stage.click("Neither of them");
    assert_eq!(stage.used(), ["segment 2"]);
    assert!(!lies_under("Neither of them"), "it slides");
    stage.pass(300);
    assert!(lies_under("Neither of them"));
    let checked = |name: &str| stage.find(name).accessible_checked();
    assert_eq!(checked("All"), Some(false));
    assert_eq!(checked("Neither of them"), Some(true));
    stage.press(SlintKey::LeftArrow);
    assert_eq!(stage.focused(), "segments-1");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["segment 1"]);
}

#[test]
fn a_slider_follows_the_pointer_and_the_keys() {
    let stage = Stage::controls();
    let slider = stage.find("A slider");
    assert_eq!(slider.accessible_role(), Some(AccessibleRole::Slider));
    let value = || slider.accessible_value().unwrap().parse::<f32>().unwrap();
    assert!(near(value(), 5.0));
    assert_eq!(slider.accessible_value_minimum(), Some(0.0));
    assert_eq!(slider.accessible_value_maximum(), Some(10.0));
    assert_eq!(slider.accessible_value_step(), Some(1.0));
    let (place, size) = (slider.absolute_position(), slider.size());
    let middle = place.y + size.height / 2.0;
    stage.click_at(place.x + size.width * 0.8, middle);
    assert!((value() - 8.0).abs() < 0.1);
    let knob = stage.by_id("Slider::knob");
    let knob_middle = knob.absolute_position().x + knob.size().width / 2.0;
    assert!((knob_middle - place.x - size.width * 0.8).abs() < 1.5);
    // Dragging past the end stops there.
    let beyond = LogicalPosition::new(place.x + size.width + 50.0, middle);
    slider.mock_drag(beyond, PointerEventButton::Left);
    stage.settle();
    assert!((value() - 10.0).abs() < 1e-3);
    stage.press(SlintKey::RightArrow);
    assert!((value() - 10.0).abs() < 1e-3);
    stage.press(SlintKey::LeftArrow);
    assert!((value() - 9.0).abs() < 1e-3);
    slider.invoke_accessible_decrement_action();
    assert!((value() - 8.0).abs() < 1e-3);
    slider.invoke_accessible_increment_action();
    assert!((value() - 9.0).abs() < 1e-3);
    slider.set_accessible_value("4");
    assert!((value() - 4.0).abs() < 1e-3);
    slider.set_accessible_value("four");
    assert!((value() - 4.0).abs() < 1e-3);
    stage.press(SlintKey::UpArrow);
    assert_ne!(stage.focused(), "slider", "the others leave it");
}

#[test]
fn the_rail_of_a_slider_lies_on_whole_pixels() {
    let stage = Stage::controls();
    let top = stage.find("A slider").absolute_position().y;
    for part in ["Slider::rail", "Slider::filled"] {
        let place = stage.by_id(part).absolute_position().y - top;
        assert!(near(place, 10.0), "{part}: {place}");
    }
}

#[test]
fn a_field_takes_text_and_keeps_its_keys() {
    let stage = Stage::controls();
    let input = stage.find("A field");
    assert_eq!(input.accessible_role(), Some(AccessibleRole::TextInput));
    assert_eq!(
        input.accessible_placeholder_text().as_deref(),
        Some("Type here")
    );
    stage.click("A field");
    assert_eq!(stage.focused(), "field");
    for key in ['a', '/'] {
        stage.press(key);
    }
    stage.press(SlintKey::Backspace);
    assert_eq!(stage.used(), ["edited a", "edited a/", "edited a"]);
    assert_eq!(stage.events(), []);
    stage.press(SlintKey::LeftArrow);
    assert_eq!(stage.focused(), "field");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["accepted a"]);
    assert_eq!(input.accessible_value().as_deref(), Some("a"));
    // Down leaves it, up comes back by the engine's own request.
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "select");
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), "field");
    stage.press('b');
    assert_eq!(stage.used().len(), 1);
}

#[test]
fn a_field_reached_by_tab_keeps_its_keys_too() {
    let stage = Stage::controls();
    stage.click("A slider");
    stage.used();
    stage.press(SlintKey::Tab);
    assert_eq!(stage.focused(), "field");
    stage.press('/');
    assert_eq!(stage.events(), []);
    assert_eq!(stage.used(), ["edited /"]);
}

#[test]
fn artwork_fades_in_over_its_placeholder() {
    let stage = Stage::controls();
    let label = stage.find("A picture");
    assert_eq!(label.accessible_role(), Some(AccessibleRole::Image));
    let picture_element = stage.by_id("Artwork::picture");
    assert!(near(picture_element.computed_opacity() * 100.0, 0.0));
    stage.window.set_artwork(picture());
    stage.pass(1);
    stage.pass(80);
    let opacity = picture_element.computed_opacity();
    assert!(opacity > 0.0 && opacity < 1.0, "{opacity}");
    stage.pass(400);
    assert!((picture_element.computed_opacity() - 1.0).abs() < 1e-3);
}

#[test]
fn bulbs_say_their_value() {
    let stage = Stage::controls();
    let bulbs = stage.find("Some bulbs");
    assert_eq!(
        bulbs.accessible_role(),
        Some(AccessibleRole::ProgressIndicator)
    );
    assert_eq!(bulbs.accessible_label().as_deref(), Some("Some bulbs"));
    assert_eq!(bulbs.accessible_value().as_deref(), Some("4"));
    assert_eq!(bulbs.accessible_value_minimum(), Some(0.0));
    assert_eq!(bulbs.accessible_value_maximum(), Some(12.0));
    // One progress indicator for the row, not one for each of its bulbs.
    let indicators = ElementQuery::from_root(&stage.window)
        .match_accessible_role(AccessibleRole::ProgressIndicator)
        .find_all();
    let labels: Vec<String> = indicators
        .iter()
        .filter_map(ElementHandle::accessible_label)
        .map(|label| label.to_string())
        .collect();
    assert_eq!(
        labels
            .iter()
            .filter(|label| label.as_str() == "Some bulbs")
            .count(),
        1
    );
    assert!(labels.iter().any(|label| label == "Working"));
    assert_eq!(indicators.len(), 2);
    // Twelve bulbs of 7 px and the gaps between them.
    let lit = ElementQuery::from_root(&stage.window)
        .match_id("Bulb::light")
        .find_all();
    let lit: Vec<bool> = lit
        .iter()
        .map(|bulb| bulb.computed_opacity() > 0.5)
        .collect();
    assert_eq!(lit.len(), 12 + 5, "with those of the spinner");
    assert_eq!(lit[..12].iter().filter(|lit| **lit).count(), 4);
    assert!(lit[..4].iter().all(|lit| *lit));
}

/// Which bulb of the spinner is the brightest; `None` when all are dark.
fn spinner(stage: &Stage) -> Option<usize> {
    let bulbs = ElementQuery::from_root(&stage.window)
        .match_id("Bulb::light")
        .find_all();
    let brightness: Vec<f32> = bulbs[12..]
        .iter()
        .map(ElementHandle::computed_opacity)
        .collect();
    let brightest = brightness.iter().copied().fold(0.0, f32::max);
    let position = brightness.iter().position(|bulb| *bulb >= brightest);
    position.filter(|_| brightest > 0.05)
}

#[test]
fn the_spinner_lights_one_bulb_after_the_other() {
    let stage = Stage::controls();
    let mut seen = Vec::new();
    for _ in 0..200 {
        stage.pass(10);
        let bulb = spinner(&stage);
        if seen.last() != Some(&bulb) {
            seen.push(bulb);
        }
    }
    let lit: Vec<usize> = seen.into_iter().flatten().collect();
    assert!(
        lit.windows(2).all(|pair| pair[1] == (pair[0] + 1) % 5),
        "{lit:?}"
    );
    assert!(lit.len() > 5, "{lit:?}");
}

#[test]
fn a_bulb_of_the_spinner_lights_faster_than_it_goes_out() {
    let stage = Stage::controls();
    let bulb = || {
        let bulbs = ElementQuery::from_root(&stage.window)
            .match_id("Bulb::light")
            .find_all();
        bulbs[12 + 1].computed_opacity()
    };
    for _ in 0..900 {
        if bulb() > 0.0 {
            break;
        }
        stage.pass(1);
    }
    // At an even speed: 135 ms from dark to lit, and from the next bulb's turn on, after 150 ms, 225 ms back.
    let mut seen = Vec::new();
    for _ in 0..15 {
        for _ in 0..9 {
            stage.pass(3);
        }
        seen.push(bulb());
    }
    let expected = [
        0.2, 0.4, 0.6, 0.8, 1.0, 0.95, 0.83, 0.71, 0.59, 0.47, 0.35, 0.23, 0.11, 0.0, 0.0,
    ];
    for (seen, expected) in seen.iter().zip(expected) {
        assert!((seen - expected).abs() < 0.03, "{seen} {expected}");
    }
}

#[test]
fn the_spinner_rests_with_reduced_motion() {
    let stage = Stage::controls();
    stage.bridge.set_reduced_motion(true);
    for _ in 0..50 {
        stage.pass(20);
        assert_eq!(spinner(&stage), Some(0));
    }
}

#[test]
fn a_select_opens_its_options_and_takes_the_choice() {
    let stage = Stage::controls();
    let select = stage.find("A select");
    assert_eq!(select.accessible_role(), Some(AccessibleRole::Combobox));
    assert_eq!(select.accessible_value().as_deref(), Some("Medium"));
    stage.click("A select");
    assert_eq!(stage.focused(), "0/1", "the option that is chosen");
    assert_eq!(stage.find("Medium").accessible_checked(), Some(true));
    assert_eq!(stage.find("Large").accessible_checked(), Some(false));
    stage.press(SlintKey::DownArrow);
    stage.press(SlintKey::Return);
    assert_eq!(select.accessible_value().as_deref(), Some("Large"));
    assert_eq!(stage.used(), ["select 2"]);
    assert_eq!(stage.events(), []);
    stage.pass(200);
    assert!(!stage.exists("Small"));
    assert_eq!(stage.focus(), (CONTROLS.0, "select".to_owned()));
    // The same option again is a choice too.
    stage.press(SlintKey::Return);
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["select 2"]);
}

// ----- Glass

#[test]
fn glass_shows_a_supplied_picture_at_its_place_in_the_window() {
    let stage = Stage::new();
    let pictures = || ElementHandle::find_by_element_id(&stage.window, "Glass::picture").count();
    assert_eq!(pictures(), 0);
    stage.window.set_artwork(picture());
    stage.settle();
    assert_eq!(pictures(), 1);
    let picture = stage.by_id("Glass::picture");
    let place = picture.absolute_position();
    assert!(near(place.x, 0.0) && near(place.y, 0.0));
    assert!(near(picture.size().width, 960.0));
}

#[test]
fn a_sheet_has_no_hairline() {
    let stage = Stage::new();
    let lines = || ElementHandle::find_by_element_id(&stage.window, "Glass::hairline").count();
    let before = lines();
    assert_eq!(before, 1, "the pane of the window");
    stage.open_sheet("A sheet");
    assert_eq!(lines(), before);
    stage.open_sheet("Glass sheet");
    assert_eq!(lines(), before);
    stage.open_menu(items());
    assert_eq!(lines(), before + 1, "that of the menu");
}

// ----- Sheets

#[test]
fn a_tall_sheet_scrolls_below_its_title() {
    let stage = Stage::new();
    stage.window.set_tall(true);
    stage.open_sheet("A sheet");
    stage.pass(300);
    let (panel, area) = (stage.by_id("Sheet::panel"), stage.by_id("Sheet::body"));
    assert!(near(panel.size().height, 0.86 * 600.0));
    assert!(near(Stage::edges(&area).1, Stage::edges(&panel).1));
    let close = stage.find("Close").absolute_position().y;
    assert!(Stage::edges(&area).0 > close + 36.0, "below the button");
    assert!(near(stage.find("Close").size().height, 36.0));
    let bar = stage.by_id("ScrollArea::bar");
    let start = Stage::edges(&bar).0;
    assert!(!stage.shows_whole("Row 19", &area));
    stage.wheel(480.0, 300.0, -5000.0);
    assert!(stage.shows_whole("Row 19", &area));
    // The space below the last element is that beside it.
    let last = Stage::edges(&stage.find("Row 19")).1;
    assert!(near(Stage::edges(&area).1 - last, 24.0), "{last}");
    assert!(near(stage.find("Close").absolute_position().y, close));
    assert!(Stage::edges(&bar).0 > start + 50.0);
    assert!(near(Stage::edges(&bar).1, Stage::edges(&panel).1 - 18.0));
    stage.wheel(480.0, 300.0, 5000.0);
    assert!(stage.shows_whole("Fine", &area));
    assert!(near(Stage::edges(&bar).0, start));
}

#[test]
fn the_actions_of_a_sheet_stay_below_what_scrolls() {
    let stage = Stage::new();
    stage.window.set_tall(true);
    stage.open_sheet("Sheet with actions");
    stage.pass(300);
    let (panel, area) = (stage.by_id("Sheet::panel"), stage.by_id("Sheet::body"));
    let (cancel, remove) = (stage.find("Cancel"), stage.find("Take away"));
    assert!(near(remove.size().height, 38.0));
    let end = remove.absolute_position().x + remove.size().width;
    let panel_end = panel.absolute_position().x + panel.size().width;
    assert!(near(panel_end - end, 24.0), "{end}");
    let gap = remove.absolute_position().x - cancel.absolute_position().x - cancel.size().width;
    assert!(near(gap, 10.0), "{gap}");
    let (top, bottom) = Stage::edges(&remove);
    assert!(near(Stage::edges(&panel).1 - bottom, 22.0), "{bottom}");
    // The line above the space of 14 px.
    assert!(near(top - Stage::edges(&area).1, 15.0), "{top}");
    stage.click("Take away");
    assert_eq!(stage.used(), ["action 1"]);
}

#[test]
fn a_sheet_that_fits_has_no_scroll_bar_and_one_without_actions_no_foot() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    for part in ["ScrollArea::bar", "Sheet::foot"] {
        let parts = ElementHandle::find_by_element_id(&stage.window, part).count();
        assert_eq!(parts, 0, "{part}");
    }
}

#[test]
fn a_tall_sheet_shows_the_element_with_the_focus() {
    let stage = Stage::new();
    stage.window.set_tall(true);
    let sheet = stage.open_sheet("A sheet");
    stage.pass(300);
    let area = stage.by_id("Sheet::body");
    stage.click("Fine");
    for (key, end) in [
        (SlintKey::DownArrow, "Row 19"),
        (SlintKey::UpArrow, "Fine"),
        (SlintKey::Tab, "Row 19"),
    ] {
        for _ in 0..30 {
            if stage.focused() != end {
                stage.press(key);
            }
            let (scope, id) = stage.focus();
            assert_eq!(scope, sheet.0);
            let label = if id == "close" { "Close" } else { &id };
            assert!(id == "close" || stage.shows_whole(label, &area), "{id}");
        }
        assert_eq!(stage.focused(), end);
    }
}

#[test]
fn the_wheel_over_a_sheet_or_menu_leaves_the_page() {
    let stage = Stage::new();
    let place = || stage.find("Scrolled").absolute_position().y;
    let start = place();
    let sheet = stage.open_sheet("A sheet");
    stage.pass(300);
    // On the scrim, then on the panel, both over the list of the page.
    stage.wheel(700.0, 300.0, -60.0);
    stage.wheel(600.0, 300.0, -60.0);
    assert!(near(place(), start));
    stage
        .bridge
        .update(|shell, now| shell.close_sheet(sheet, now));
    stage.pass(300);
    assert!(!stage.bridge.0.shell.borrow().is_active(sheet));

    let open = |shell: &mut Shell, now| shell.open_menu(items(), anchor(600.0, 200.0), now);
    stage.bridge.update(open);
    stage.pass(300);
    stage.settle();
    // Beside the menu, then on it.
    stage.wheel(700.0, 100.0, -60.0);
    stage.wheel(700.0, 270.0, -60.0);
    assert!(near(place(), start));
    stage.press(SlintKey::Escape);
    stage.pass(300);
    stage.wheel(700.0, 300.0, -60.0);
    assert!(place() < start - 10.0, "the page scrolls again");
}

#[test]
fn a_sheet_grows_in_and_gives_the_focus_back() {
    let stage = Stage::new();
    stage.press(SlintKey::DownArrow);
    let sheet = stage
        .bridge
        .update(|shell, now| shell.open_sheet("A sheet", now));
    stage.settle();
    assert_eq!(stage.sheets()[0].phase, Phase::Open);
    let panel = stage.by_id("Sheet::panel");
    let opacity = panel.computed_opacity();
    assert!(opacity > 0.0 && opacity < 1.0, "{opacity}");
    stage.pass(300);
    assert!((panel.computed_opacity() - 1.0).abs() < 1e-3);
    // In the middle of the window, as wide as asked for.
    let (place, size) = (panel.absolute_position(), panel.size());
    assert!(near(size.width, 336.0), "{size:?}");
    assert!(near(place.x + size.width / 2.0, 480.0), "{place:?}");
    assert!(near(place.y + size.height / 2.0, 300.0), "{place:?}");
    assert_eq!(stage.focus().0, sheet.0);

    stage.press(SlintKey::Escape);
    assert_eq!(stage.focused(), "Two");
    assert_eq!(stage.sheets()[0].phase, Phase::Leaving);
    stage.pass(300);
    assert_eq!(stage.sheets(), []);
    assert!(!stage.exists("A sheet"));
    assert_eq!(stage.events(), [Event::SheetClosed("A sheet".to_owned())]);
}

#[test]
fn a_sheet_scales_from_its_start_to_its_full_size() {
    let stage = Stage::new();
    stage
        .bridge
        .update(|shell, now| shell.open_sheet("A sheet", now));
    // How far the left edge of an element inside is from the middle of the window.
    let reach = || 480.0 - stage.find("Fine").absolute_position().x;
    stage.pass(0);
    let start = reach();
    stage.pass(1);
    stage.pass(130);
    let half = reach();
    stage.pass(300);
    let full = reach();
    assert!((start / full - 0.92).abs() < 0.005, "{start} {full}");
    assert!(half > start && half < full, "{start} {half} {full}");
}

#[test]
fn the_scrim_and_the_close_button_close_a_sheet_and_its_panel_does_not() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.pass(300);
    // On the title, then beside the panel.
    let panel = stage.by_id("Sheet::panel").absolute_position();
    stage.click_at(panel.x + 30.0, panel.y + 10.0);
    assert_eq!(stage.sheets()[0].phase, Phase::Open);
    stage.click_at(20.0, 580.0);
    assert_eq!(stage.sheets()[0].phase, Phase::Leaving);
    stage.pass(300);

    stage.open_sheet("Glass sheet");
    stage.pass(300);
    stage.click("Close");
    assert_eq!(stage.sheets()[0].phase, Phase::Leaving);
}

#[test]
fn a_sheet_below_another_keeps_its_elements() {
    let stage = Stage::new();
    stage.open_sheet("Below");
    stage.pass(300);
    let below = stage.by_id("Sheet::panel");
    stage.open_sheet("Above");
    stage.pass(300);
    stage.press(SlintKey::Escape);
    stage.pass(300);
    assert_eq!(stage.sheets().len(), 1);
    assert!(below.is_valid() && stage.exists("Below"));
    assert!(!stage.exists("Above"));
}

#[test]
fn a_double_click_on_close_closes_one_sheet() {
    let stage = Stage::new();
    stage.open_sheet("Below");
    stage.open_sheet("Above");
    stage.pass(300);
    stage.double_click("Close");
    assert_eq!(stage.sheet_phases(), [Phase::Open, Phase::Leaving]);
    stage.pass(300);
    stage.click("Close");
    assert_eq!(stage.sheets()[0].phase, Phase::Leaving);
}

#[test]
fn a_double_click_on_the_scrim_closes_one_sheet() {
    let stage = Stage::new();
    stage.open_sheet("Below");
    stage.open_sheet("Above");
    stage.pass(300);
    for _ in 0..2 {
        stage.click_at(20.0, 580.0);
        assert_eq!(stage.sheet_phases(), [Phase::Open, Phase::Leaving]);
    }
    stage.pass(300);
    stage.click_at(20.0, 580.0);
    assert_eq!(stage.sheet_phases(), [Phase::Leaving]);
}

#[test]
fn a_press_on_a_leaving_scrim_does_nothing() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.pass(300);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.sheet_phases(), [Phase::Leaving]);
    assert!(stage.ring());
    stage.click("Three");
    assert_eq!(stage.used(), [""; 0]);
    assert_eq!(stage.focused(), "One");
    assert!(stage.ring(), "the page does not notice the press");
    stage.pass(300);
    stage.click("Three");
    assert_eq!(stage.used(), ["Three"]);
}

#[test]
fn a_slider_in_a_leaving_sheet_stays() {
    let stage = Stage::new();
    stage.open_sheet("Sheet of controls");
    stage.pass(300);
    let slider = stage.find("Sheet slider");
    let value = || slider.accessible_value().unwrap().parse::<f32>().unwrap();
    let (place, size) = (slider.absolute_position(), slider.size());
    let at = |share: f32| {
        LogicalPosition::new(place.x + size.width * share, place.y + size.height / 2.0)
    };
    let button = PointerEventButton::Left;
    let window = stage.window.window();
    let position = at(0.2);
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    stage.move_pointer(at(0.3).x, at(0.3).y);
    assert!((value() - 3.0).abs() < 0.1, "{}", value());
    stage.press(SlintKey::Escape);
    assert_eq!(stage.sheet_phases(), [Phase::Leaving]);
    let before = value();
    stage.move_pointer(at(0.6).x, at(0.6).y);
    assert!((value() - before).abs() < 1e-3, "moved to {}", value());
    let position = at(0.6);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    stage.click_at(at(0.8).x, at(0.8).y);
    assert!((value() - before).abs() < 1e-3, "pressed to {}", value());
    assert_eq!(stage.sheet_phases(), [Phase::Leaving]);
}

#[test]
fn a_field_in_a_leaving_sheet_leaves_the_focus() {
    let stage = Stage::new();
    stage.press(SlintKey::DownArrow);
    stage.open_sheet("Sheet of controls");
    stage.pass(300);
    stage.click("Sheet field");
    assert_eq!(stage.focused(), "sheet field");
    stage.press(SlintKey::Escape);
    assert_eq!(stage.focused(), "Two");
    stage.click("Sheet field");
    assert_eq!(stage.focused(), "Two");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["Two"], "it still has the keys");
}

#[test]
fn an_action_of_a_leaving_sheet_does_not_run_again() {
    let stage = Stage::new();
    stage.open_sheet("Below");
    stage.open_sheet("Above");
    stage.pass(300);
    let fine = stage.find("Fine").absolute_position();
    stage.click_at(fine.x + 20.0, fine.y + 20.0);
    assert_eq!(stage.used(), ["Above"]);
    stage.press(SlintKey::Escape);
    stage.click_at(fine.x + 20.0, fine.y + 20.0);
    assert_eq!(stage.used(), [""; 0], "nor that of the sheet below");
    stage.pass(300);
    stage.click_at(fine.x + 20.0, fine.y + 20.0);
    assert_eq!(stage.used(), ["Below"]);
}

// ----- Menus

#[test]
fn a_menu_opens_under_its_element_and_works_by_keys() {
    let stage = Stage::new();
    stage.click("Bar");
    let menu = stage.open_menu(items());
    stage.pass(200);
    let (panel, bar) = (stage.by_id("Menu::panel"), stage.find("Bar"));
    let (place, opener) = (panel.absolute_position(), bar.absolute_position());
    assert!(near(place.x, opener.x), "{place:?} {opener:?}");
    assert!(near(place.y, opener.y + bar.size().height + 8.0));
    assert!(panel.size().width >= 240.0 && panel.size().width <= 340.0);
    assert!(near(stage.find("New").size().height, 40.0));
    assert_eq!(
        stage.find("New").accessible_description().as_deref(),
        Some("Ctrl+N")
    );
    assert_eq!(stage.focus(), (menu.0, "0/0".to_owned()));
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "0/2", "past the line");
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "1/0");
    assert!(stage.exists("Deep") && !stage.exists("New"));
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "1/1");
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 21 }]);
    stage.pass(200);
    assert_eq!(stage.focus(), (BAR.0, "Bar".to_owned()));
    assert!(!stage.exists("Deep"));
}

#[test]
fn a_level_slides_in_from_its_side() {
    let stage = Stage::new();
    stage.open_menu(items());
    stage.pass(300);
    let rest = stage.find("New").absolute_position().x;
    stage.press(SlintKey::DownArrow);
    stage.press(SlintKey::RightArrow);
    let deep = stage.find("Deep");
    assert!(deep.absolute_position().x > rest + 1.0);
    stage.pass(200);
    assert!(near(deep.absolute_position().x, rest));
    stage.press(SlintKey::LeftArrow);
    let new = stage.find("New");
    assert!(new.absolute_position().x < rest - 1.0);
    stage.pass(200);
    assert!(near(new.absolute_position().x, rest));
    assert_eq!(stage.focused(), "0/2");
}

#[test]
fn a_menu_works_by_pointer() {
    let stage = Stage::new();
    let menu = stage.open_menu(items());
    stage.pass(200);
    let delete = stage.find("Delete").absolute_position();
    stage.move_pointer(delete.x + 40.0, delete.y + 20.0);
    assert_eq!(stage.focused(), "0/3");
    stage.click("More items");
    stage.pass(200);
    stage.click("More items");
    // Longer than a double click: the line lies where the back line was.
    stage.pass(500);
    assert!(stage.exists("New"), "the back line has the submenu's name");
    stage.click("New");
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 10 }]);
}

#[test]
fn a_double_click_on_a_menu_line_acts_once() {
    let stage = Stage::new();
    for reduced in [false, true] {
        stage.bridge.set_reduced_motion(reduced);
        let deep = vec![Item::action("Deep", 20), Item::action("Deeper", 21)];
        let more = Item::opening("More items", deep);
        // The submenu's back line comes where its opener was, or its first item does.
        for before in [vec![], vec![Item::action("First", 1)]] {
            let place = before.len();
            let items = before.into_iter().chain([more.clone()]);
            let menu = stage.open_menu(items.chain([Item::action("Last", 3)]).collect());
            stage.pass(1000);
            stage.double_click("More items");
            assert!(stage.exists("Deep"), "line {place}, reduced: {reduced}");
            assert_eq!(stage.events(), []);
            // Back, where the first level has a line at that place too.
            stage.pass(1000);
            stage.double_click("More items");
            assert!(stage.exists("Last"), "line {place}, reduced: {reduced}");
            assert_eq!(stage.events(), []);
            stage.pass(1000);
            stage.click("Last");
            assert_eq!(stage.events(), [Event::Chosen { menu, token: 3 }]);
            stage.pass(1000);
        }
    }
}

#[test]
fn a_choice_right_after_a_submenu_opened_counts() {
    let stage = Stage::new();
    let submenu = || {
        let menu = stage.open_menu(items());
        stage.pass(1000);
        stage.click("More items");
        menu
    };
    // The pointer goes to another line.
    let menu = submenu();
    stage.click("Deeper");
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 21 }]);
    // Enter, and what a screen reader does, while the pointer stays.
    stage.pass(1000);
    let menu = submenu();
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 20 }]);
    stage.pass(1000);
    let menu = submenu();
    stage.find("Deep").invoke_accessible_default_action();
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 20 }]);
}

#[test]
fn a_double_click_on_a_select_under_its_own_menu_chooses_nothing() {
    let stage = Stage::controls();
    let options = (0..30).map(|index| format!("Line {index}").into());
    let options: Vec<SharedString> = options.collect();
    let options = ModelRc::new(VecModel::from(options));
    stage.window.set_select_options(options);
    stage.settle();
    let select = stage.find("A select");
    let middle = select.absolute_position().y + select.size().height / 2.0;
    stage.double_click("A select");
    let (top, bottom) = Stage::edges(&stage.by_id("Menu::panel"));
    assert!(top < middle && middle < bottom, "the menu covers it");
    assert_eq!(stage.used(), [""; 0]);
    stage.click("Line 2");
    assert_eq!(stage.used(), ["select 2"]);
}

/// The labels of the filled lines of the menu.
fn filled(stage: &Stage) -> Vec<String> {
    let rows = ElementHandle::find_by_element_type_name(&stage.window, "Row");
    let fills = |row: &ElementHandle| {
        row.query_descendants()
            .match_id("Row::fill")
            .find_all()
            .len()
    };
    rows.filter(|row| fills(row) == 1)
        .map(|row| row.accessible_label().unwrap().into())
        .collect()
}

#[test]
fn a_menu_fills_the_line_under_the_pointer_or_the_one_that_a_key_chose() {
    let stage = Stage::new();
    // The press that opens the menu.
    stage.click("Bar");
    stage.open_menu(items());
    stage.pass(200);
    assert_eq!(stage.focused(), "0/0");
    assert_eq!(filled(&stage), [""; 0], "as long as only the press was");
    let line = stage.find("More items").absolute_position();
    stage.move_pointer(line.x + 40.0, line.y + 20.0);
    assert_eq!(filled(&stage), ["More items"]);
    stage.press(SlintKey::DownArrow);
    assert_eq!(filled(&stage), ["Delete"], "not the one below the pointer");
    stage.move_pointer(line.x + 41.0, line.y - 30.0);
    assert_eq!(filled(&stage), ["New"]);
}

#[test]
fn a_menu_opened_by_key_fills_its_first_line() {
    let stage = Stage::new();
    stage.press(SlintKey::DownArrow);
    stage.open_menu(items());
    stage.pass(200);
    assert_eq!(filled(&stage), ["New"]);
}

#[test]
fn a_press_beside_a_menu_only_closes_it() {
    let stage = Stage::new();
    stage.open_menu(items());
    stage.pass(200);
    stage.click("Three");
    assert_eq!(stage.used(), [""; 0]);
    stage.pass(200);
    assert!(!stage.exists("New"));
    stage.click("Three");
    assert_eq!(stage.used(), ["Three"]);
}

#[test]
fn a_double_click_beside_a_menu_leaves_the_sheet_below() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.open_menu(items());
    stage.pass(300);
    for _ in 0..2 {
        stage.click_at(20.0, 580.0);
        assert!(stage.exists("New"), "the menu is still leaving");
        assert_eq!(stage.sheet_phases(), [Phase::Open]);
    }
    stage.pass(200);
    stage.click_at(20.0, 580.0);
    assert_eq!(stage.sheet_phases(), [Phase::Leaving]);
}

#[test]
fn a_click_on_a_line_of_a_leaving_menu_chooses_nothing() {
    let stage = Stage::new();
    stage.open_menu(items());
    stage.pass(200);
    stage.press(SlintKey::Escape);
    stage.click("New");
    assert_eq!(stage.events(), []);
    assert_eq!(stage.focused(), "One");
}

#[test]
fn a_press_beside_a_leaving_menu_does_nothing() {
    let stage = Stage::new();
    stage.open_menu(items());
    stage.pass(200);
    stage.press(SlintKey::Escape);
    assert!(stage.ring());
    stage.click("Three");
    assert!(stage.exists("New"), "it is still leaving");
    assert_eq!(stage.used(), [""; 0]);
    assert_eq!(stage.focused(), "One");
    assert!(stage.ring(), "the page does not notice the press");
}

#[test]
fn the_labels_of_a_menu_start_behind_a_column_of_icons() {
    let stage = Stage::new();
    let item = Item {
        icon: "info".to_owned(),
        ..Item::action("With an icon", 1)
    };
    stage.open_menu(vec![item, Item::action("Without", 2)]);
    stage.pass(200);
    let start = stage.by_id("Menu::panel").absolute_position().x;
    let texts = ElementHandle::find_by_element_type_name(&stage.window, "RowText");
    let places: Vec<_> = texts
        .map(|text| text.absolute_position().x - start)
        .collect();
    assert_eq!(places, [50.0, 18.0]);
}

#[test]
fn a_close_button_keeps_its_fill_under_the_pointer() {
    let stage = Stage::new();
    let fills = || {
        let window = &stage.window;
        (window.get_bar_button_fill(), window.get_close_button_fill())
    };
    let hover = |label| {
        let place = stage.find(label).absolute_position();
        stage.move_pointer(place.x + 9.0, place.y + 9.0);
    };
    let resting = fills();
    hover("More");
    stage.pass(500);
    assert_ne!(fills().0, resting.0);
    hover("Dismiss");
    stage.pass(500);
    assert_eq!(fills(), resting);
}

#[test]
fn the_ring_of_a_square_element_is_square() {
    let window = Stage::new().window;
    assert!(near(window.get_square_ring(), 0.0));
    let round = window.get_round_ring_reach() + window.global::<ui::Radius>().get_field();
    assert!(near(window.get_round_ring(), round));
}

/// Slint cuts a text off at its box unless it may be elided. The box of a title is lower than its letters.
#[test]
fn only_titles_show_what_leaves_their_line() {
    let window = Stage::new().window;
    assert!(!window.get_cuts_title());
    assert!(window.get_cuts_text());
}

#[test]
fn a_separator_is_a_whole_number_of_display_pixels_high() {
    let stage = Stage::new();
    stage.open_menu(items());
    stage.open_sheet("Sheet with actions");
    for (scale_factor, pixels) in [(1.0, 1.0), (1.33, 1.0), (1.5, 1.0), (2.0, 2.0), (0.75, 1.0)] {
        let scale = WindowEvent::ScaleFactorChanged { scale_factor };
        stage.window.window().dispatch_event(scale);
        let lines = ElementHandle::find_by_element_type_name(&stage.window, "Hairline");
        let heights: Vec<f32> = lines
            .map(|line| line.size().height * scale_factor)
            .collect();
        assert!(!heights.is_empty());
        for height in heights {
            assert!((height - pixels).abs() < 0.01, "{height} at {scale_factor}");
        }
    }
}

#[test]
fn a_tick_is_at_the_left_of_its_column() {
    let stage = Stage::new();
    let ticked = |on| Item {
        tick: Some(on),
        ..Item::action("Choice", 1)
    };
    stage.open_menu(vec![ticked(false), ticked(true)]);
    stage.pass(200);
    let start = stage.by_id("Menu::panel").absolute_position().x;
    let tick = stage.by_id("Level::tick").absolute_position().x;
    assert!(near(tick - start, 6.0 + 12.0), "{}", tick - start);
}

/// Lines "Line 0" to "Line 29", more than the window has room for.
fn many() -> Vec<Item> {
    let lines = (0..30).map(|index| Item::action(&format!("Line {index}"), index));
    lines.collect()
}

#[test]
fn a_long_menu_stays_in_the_window_and_follows_the_focus() {
    let stage = Stage::new();
    stage.open_menu(many());
    stage.pass(200);
    let panel = stage.by_id("Menu::panel");
    let edges = Stage::edges(&panel);
    assert!(near(edges.0, 8.0) && near(edges.1, 592.0), "{edges:?}");
    assert!(stage.shows_whole("Line 0", &panel));
    assert!(!stage.shows_whole("Line 29", &panel));
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), "0/29");
    assert!(stage.shows_whole("Line 29", &panel));
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "0/0");
    assert!(stage.shows_whole("Line 0", &panel));
    for index in 1..30 {
        stage.press(SlintKey::DownArrow);
        assert!(stage.shows_whole(&format!("Line {index}"), &panel));
    }
    stage.wheel(200.0, 300.0, 5000.0);
    assert!(stage.shows_whole("Line 0", &panel));
}

#[test]
fn a_long_select_opens_at_its_option() {
    let stage = Stage::new();
    let options: Vec<String> = (0..30).map(|index| format!("Line {index}")).collect();
    let anchor = anchor(48.0, 0.0);
    stage.bridge.update(|shell, now| {
        shell.open_select(target(PAGE.0, "One"), &options, 25, anchor, now);
    });
    stage.settle();
    let panel = stage.by_id("Menu::panel");
    assert_eq!(stage.focused(), "0/25");
    assert!(stage.shows_whole("Line 25", &panel));
}

#[test]
fn a_long_submenu_starts_at_its_top_and_gives_the_place_back() {
    let stage = Stage::new();
    let mut lines = many();
    lines.push(Item::opening("More items", many()));
    stage.open_menu(lines);
    stage.pass(200);
    let panel = stage.by_id("Menu::panel");
    stage.press(SlintKey::UpArrow);
    assert!(stage.shows_whole("More items", &panel));
    stage.press(SlintKey::RightArrow);
    stage.pass(200);
    assert_eq!(stage.focused(), "1/0");
    assert!(stage.shows_whole("More items", &panel), "the back line");
    assert!(stage.shows_whole("Line 0", &panel));
    stage.press(SlintKey::LeftArrow);
    stage.pass(200);
    assert_eq!(stage.focused(), "0/30");
    assert!(stage.shows_whole("More items", &panel));
}

/// So many lines, "Line 0" and so on, and then "More items" with the lines "Deep 0" and so on.
fn levels(first: i32, deep: i32) -> Vec<Item> {
    let lines = |name: &str, count| -> Vec<Item> {
        let lines = (0..count).map(|index| Item::action(&format!("{name} {index}"), index));
        lines.collect()
    };
    let mut items = lines("Line", first);
    items.push(Item::opening("More items", lines("Deep", deep)));
    items
}

/// The upper and the lower edge of a menu opened at this height, on its first level and in its submenu.
fn menu_edges(items: Vec<Item>, anchor_y: f32) -> [(f32, f32); 2] {
    let stage = Stage::new();
    let open = |shell: &mut Shell, now| shell.open_menu(items, anchor(400.0, anchor_y), now);
    stage.bridge.update(open);
    stage.settle();
    stage.pass(200);
    let edges = || Stage::edges(&stage.by_id("Menu::panel"));
    let first = edges();
    stage.press(SlintKey::UpArrow);
    stage.press(SlintKey::RightArrow);
    stage.pass(200);
    assert!(stage.exists("Deep 0"));
    let deep = edges();
    stage.press(SlintKey::LeftArrow);
    stage.pass(200);
    assert_eq!(edges(), first);
    [first, deep]
}

#[test]
fn a_menu_below_its_element_stays_there_for_a_taller_submenu() {
    // Taller: 260 px below the element are not enough, and there are 300 above.
    let [first, deep] = menu_edges(levels(1, 8), 300.0);
    assert!(near(first.0, 348.0), "{first:?}");
    assert!(near(deep.1, 592.0), "{deep:?}");
}

#[test]
fn a_menu_below_its_element_stays_there_for_a_shorter_submenu() {
    let [first, deep] = menu_edges(levels(4, 1), 300.0);
    assert!(near(first.0, 348.0) && near(deep.0, 348.0), "{deep:?}");
}

#[test]
fn a_menu_above_its_element_stays_there_for_a_taller_submenu() {
    let [first, deep] = menu_edges(levels(1, 8), 500.0);
    assert!(near(first.1, 492.0) && near(deep.1, 492.0), "{deep:?}");
}

#[test]
fn a_menu_above_its_element_stays_there_for_a_shorter_submenu() {
    // The submenu would fit below.
    let [first, deep] = menu_edges(levels(4, 1), 400.0);
    assert!(near(first.1, 392.0) && near(deep.1, 392.0), "{deep:?}");
}

#[test]
fn only_a_line_with_a_tick_is_checkable() {
    let stage = Stage::new();
    let mut lines = orders(0);
    lines.extend(items());
    stage.open_menu(lines);
    for (label, checkable, checked) in [
        ("Title", true, true),
        ("Year", true, false),
        ("New", false, false),
    ] {
        let line = stage.find(label);
        assert_eq!(line.accessible_checkable(), Some(checkable), "{label}");
        assert_eq!(line.accessible_checked(), Some(checked), "{label}");
    }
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

/// Chooses "Year" in a menu that stays open, gives it new items and goes on by keys.
fn refresh_after(choose: impl Fn(&Stage)) {
    let stage = Stage::new();
    let menu = stage.open_menu(orders(0));
    stage.pass(200);
    let (title, year) = (stage.find("Title"), stage.find("Year"));
    choose(&stage);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 1 }]);
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, orders(1)));
    stage.settle();
    assert!(title.is_valid() && year.is_valid(), "the same elements");
    assert_eq!(title.accessible_checked(), Some(false));
    assert_eq!(year.accessible_checked(), Some(true));
    assert_eq!(stage.focus(), (menu.0, "0/1".to_owned()));
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), "0/0");
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 0 }]);
}

#[test]
fn a_menu_that_stays_open_by_key_is_refreshed_in_place() {
    refresh_after(|stage| {
        stage.press(SlintKey::DownArrow);
        stage.press(SlintKey::Return);
    });
}

#[test]
fn a_menu_that_stays_open_by_click_is_refreshed_in_place() {
    refresh_after(|stage| stage.click("Year"));
}

#[test]
fn a_refresh_shows_new_lines_and_takes_old_ones_away() {
    let stage = Stage::new();
    let menu = stage.open_menu(orders(0));
    let mut more = orders(0);
    more.push(Item::action("Added", 2));
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, more));
    stage.settle();
    assert!(stage.exists("Added"));
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), "0/2");
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, orders(0)));
    stage.settle();
    assert!(!stage.exists("Added"));
    assert_eq!(stage.focused(), "0/0");
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 0 }]);
}

#[test]
fn a_refresh_without_the_open_level_goes_back_to_its_line() {
    let stage = Stage::new();
    let menu = stage.open_menu(items());
    stage.press(SlintKey::DownArrow);
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "1/0");
    let mut without = items();
    without[2] = Item::action("No more items", 40);
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, without));
    stage.settle();
    assert!(!stage.exists("Deep"));
    assert_eq!(stage.focus(), (menu.0, "0/2".to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 40 }]);
}

#[test]
fn a_refresh_that_closes_two_levels_slides_back() {
    let stage = Stage::new();
    let nested = Item::opening("Nested", vec![Item::action("Deepest", 1)]);
    let menu = stage.open_menu(vec![Item::opening("Outer", vec![nested])]);
    stage.pass(300);
    let rest = stage.find("Outer").absolute_position().x;
    stage.press(SlintKey::RightArrow);
    stage.press(SlintKey::RightArrow);
    stage.pass(200);
    assert_eq!(stage.focused(), "2/0");
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, items()));
    stage.settle();
    assert_eq!(stage.focused(), "0/0");
    let new = stage.find("New");
    assert!(new.absolute_position().x < rest - 1.0);
    stage.pass(200);
    assert!(near(new.absolute_position().x, rest));
}

#[test]
fn the_window_takes_the_keys_of_a_menu_without_lines() {
    let stage = Stage::new();
    let menu = stage.open_menu(orders(0));
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, Vec::new()));
    stage.settle();
    assert!(!stage.exists("Title"));
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), []);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.focused(), "One", "the menu closed");
    assert_eq!(stage.events(), []);
}

#[test]
fn a_menu_does_not_start_at_a_ticked_toggle() {
    let stage = Stage::new();
    let looping = Item {
        tick: Some(true),
        toggle: true,
        ..Item::action("Loop", 2)
    };
    let menu = stage.open_menu(vec![Item::action("Play", 1), looping]);
    assert_eq!(stage.find("Loop").accessible_checked(), Some(true));
    assert_eq!(stage.focused(), "0/0");
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Chosen { menu, token: 1 }]);
}

#[test]
fn a_refresh_keeps_the_place_of_a_long_menu() {
    let long = |ticked| -> Vec<Item> {
        let lines = many().into_iter().zip(0..);
        let lines = lines.map(|(line, index)| Item {
            tick: Some(index == ticked),
            keep_open: true,
            ..line
        });
        lines.collect()
    };
    let stage = Stage::new();
    let menu = stage.open_menu(long(0));
    stage.pass(200);
    for _ in 0..10 {
        stage.press(SlintKey::UpArrow);
    }
    assert_eq!(stage.focused(), "0/20");
    let line = stage.find("Line 20");
    let place = Stage::edges(&line);
    stage.press(SlintKey::Return);
    stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, long(20)));
    stage.settle();
    assert!(line.is_valid());
    assert_eq!(line.accessible_checked(), Some(true));
    assert_eq!(Stage::edges(&line), place);
}

#[test]
fn a_menu_at_the_right_ends_at_its_element() {
    let stage = Stage::new();
    let overlays = ui::OverlayBridge::get(&stage.window);
    let anchor = ui::Place {
        x: 500.0,
        y: 10.0,
        width: 40.0,
        height: 40.0,
    };
    let place = |at_right| {
        overlays.invoke_place_menu(anchor.clone(), at_right, false, 240.0, 300.0, 960.0, 600.0)
    };
    assert_eq!(place(false), ui::Corner { x: 500.0, y: 58.0 });
    assert_eq!(place(true), ui::Corner { x: 300.0, y: 58.0 });
}

// ----- Toasts and tooltips

#[test]
fn a_toast_stays_and_leaves() {
    let stage = Stage::new();
    stage.toast("Saved", None);
    assert_eq!(stage.focused(), "One");
    let panel = stage.by_id("Toast::panel");
    assert!(panel.computed_opacity() < 1.0);
    stage.pass(300);
    assert!((panel.computed_opacity() - 1.0).abs() < 1e-3);
    let (place, size) = (panel.absolute_position(), panel.size());
    assert!(near(size.height, 52.0));
    assert!(near(place.y, 600.0 - 36.0 - 52.0), "{place:?}");
    assert!(near(place.x + size.width / 2.0, 480.0), "{place:?}");
    assert!(!stage.exists("Undo"));
    stage.pass(3600);
    assert!(stage.exists("Saved"));
    stage.pass(100);
    stage.settle();
    assert!(panel.computed_opacity() < 1.0);
    stage.pass(300);
    stage.settle();
    assert!(!stage.exists("Saved"));
}

#[test]
fn a_toast_ends_behind_its_text_as_in_the_design() {
    let stage = Stage::new();
    for (undo, space) in [(None, 16.0 + 10.0), (Some(7), 10.0)] {
        stage.toast("Saved", undo);
        stage.pass(300);
        let last = match undo {
            Some(_) => stage.find("Undo"),
            None => stage.by_id("Toast::message"),
        };
        let end = |element: &ElementHandle| element.absolute_position().x + element.size().width;
        let panel = stage.by_id("Toast::panel");
        assert!(near(end(&panel) - end(&last), space), "{undo:?}");
    }
}

#[test]
fn undo_works_by_key_and_click() {
    let stage = Stage::new();
    stage.click("Three");
    stage.used();
    stage.toast("Removed", Some(7));
    stage.click("Undo");
    assert_eq!(stage.events(), [Event::Undo(7)]);
    stage.pass(300);
    assert_eq!(stage.focused(), "Three");

    stage.toast("Removed", Some(8));
    for _ in 0..6 {
        if stage.focused() != "undo" {
            stage.press(SlintKey::Tab);
        }
    }
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [Event::Undo(8)]);
}

#[test]
fn a_toast_keeps_its_shape_while_it_leaves_after_undo() {
    let stage = Stage::new();
    stage.toast("Removed", Some(7));
    stage.pass(300);
    let panel = stage.by_id("Toast::panel");
    let before = (panel.absolute_position().x, panel.size());
    stage.double_click("Undo");
    assert_eq!(stage.events(), [Event::Undo(7)]);
    assert!(panel.computed_opacity() < 1.0);
    assert!(stage.exists("Undo"));
    assert_eq!((panel.absolute_position().x, panel.size()), before);
    stage.pass(300);
    stage.settle();
    assert!(!stage.exists("Removed"));
}

#[test]
fn undo_works_while_the_toast_fades() {
    let stage = Stage::new();
    stage.press(SlintKey::DownArrow);
    stage.toast("Removed", Some(7));
    stage.pass(4000);
    stage.settle();
    let phase = || {
        let shell = stage.bridge.0.shell.borrow();
        shell.overlays().toast().unwrap().layer.phase
    };
    assert_eq!(phase(), Phase::Leaving);
    stage.click("Undo");
    assert_eq!(stage.events(), [Event::Undo(7)]);
    assert_eq!(stage.focused(), "Two");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["Two"], "it still has the keys");
}

#[test]
fn a_tooltip_comes_after_its_delay_and_goes_with_the_pointer() {
    let stage = Stage::new();
    let tips = || ElementHandle::find_by_element_id(&stage.window, "Tooltip::panel").count();
    let more = stage.find("More").absolute_position();
    stage.move_pointer(more.x + 20.0, more.y + 20.0);
    stage.pass(500);
    assert_eq!(tips(), 0);
    stage.pass(100);
    stage.settle();
    assert_eq!(tips(), 1);
    stage.pass(200);
    let panel = stage.by_id("Tooltip::panel");
    assert!((panel.computed_opacity() - 1.0).abs() < 1e-3);
    assert!(near(panel.absolute_position().y, more.y + 40.0 + 8.0));
    stage.bridge.update(|_, _| ());
    stage.settle();
    assert!(panel.is_valid(), "it is not created anew");
    stage.move_pointer(more.x + 20.0, 400.0);
    assert_eq!(tips(), 0);
}

#[test]
fn a_tooltip_goes_with_the_sheet_of_its_button() {
    let stage = Stage::new();
    let tips = || ElementHandle::find_by_element_id(&stage.window, "Tooltip::panel").count();
    stage.open_sheet("A sheet");
    stage.pass(300);
    let close = stage.find("Close").absolute_position();
    stage.move_pointer(close.x + 18.0, close.y + 18.0);
    stage.pass(600);
    stage.settle();
    assert_eq!(tips(), 1);
    stage.press(SlintKey::Escape);
    assert_eq!(tips(), 0);
    // The button is there until the sheet has left, and the pointer moves on it.
    stage.move_pointer(200.0, 100.0);
    stage.move_pointer(close.x + 18.0, close.y + 18.0);
    stage.pass(300);
    stage.settle();
    assert_eq!(stage.sheets(), []);
    stage.pass(700);
    stage.settle();
    assert_eq!(tips(), 0);
}

// ----- Reduced motion and time

#[test]
fn reducing_motion_finishes_an_exit() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.pass(300);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.sheets().len(), 1);
    stage.bridge.set_reduced_motion(true);
    stage.settle();
    assert_eq!(stage.sheets(), []);
    stage.open_sheet("Another");
    let panel = stage.by_id("Sheet::panel");
    assert!((panel.computed_opacity() - 1.0).abs() < 1e-3);
    stage.bridge.set_reduced_motion(false);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.sheets().len(), 1, "it takes its time again");
}

#[test]
fn a_window_that_is_gone_ends_quietly() {
    let stage = Stage::new();
    let sheet = stage.open_sheet("A sheet");
    let Stage { window, bridge, .. } = stage;
    // A window that shows keeps itself alive.
    window.hide().unwrap();
    let weak = window.as_weak();
    drop(window);
    assert!(weak.upgrade().is_none());
    bridge.0.is_back();
    bridge.set_reduced_motion(true);
    bridge.update(|shell, now| shell.close_sheet(sheet, now));
    assert_eq!(bridge.0.shell.borrow().sheets()[0].phase, Phase::Leaving);
    advance(&Weak::new());
}

#[test]
fn the_window_has_its_texts() {
    let stage = Stage::new();
    let strings = ui::Strings::get(&stage.window);
    assert_eq!(strings.get_wordmark(), "KOMA");
    assert_eq!(strings.get_sheet_close(), "Close");
    assert_eq!(strings.get_menu_about(), "About Koma");
    assert_eq!(strings.get_app_title(), "Koma");
    assert_eq!(
        strings.get_restore_damaged_title(),
        "Your Koma data is damaged"
    );
    assert_eq!(
        strings.get_restore_missing_title(),
        "Your Koma data is missing"
    );
    assert_eq!(strings.get_restore_action_restore(), "Restore backup");
    assert_eq!(strings.get_restore_action_empty(), "Start empty");
    assert_eq!(strings.get_restore_action_quit(), "Quit");
    assert_eq!(
        strings.get_toast_cannot_refresh(),
        "Can’t refresh metadata right now."
    );
    assert_eq!(strings.get_pick_folder_title(), "Choose a folder");
    assert_eq!(
        strings.get_toast_cannot_play(),
        "This video cannot be played"
    );
}

#[test]
fn show_restore_and_sheet_close_events_work_through_the_bridge() {
    let stage = Stage::new();
    let strings = Strings::english();
    let prompt = crate::restore::RestorePrompt {
        cause: crate::restore::RestoreCause::Damaged,
        can_restore: true,
    };
    let view = prompt.view(&strings);
    show_restore(&stage.window, &view);
    let restore = ui::RestoreBridge::get(&stage.window);
    assert_eq!(restore.get_title(), "Your Koma data is damaged");
    assert_eq!(restore.get_body(), view.body.as_str());
    assert_eq!(restore.get_actions().row_count(), 3);
    assert_eq!(
        restore.get_actions().row_data(2).unwrap().kind,
        ui::ButtonKind::Primary
    );

    let scope = stage.open_sheet(crate::restore::RESTORE_SHEET);
    ui::OverlayBridge::get(&stage.window).invoke_close_sheet(scope.0);
    assert_eq!(
        stage.events(),
        [Event::SheetClosed(crate::restore::RESTORE_SHEET.to_owned())]
    );
}
