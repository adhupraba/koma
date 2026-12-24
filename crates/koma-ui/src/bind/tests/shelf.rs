//! What scrolls a shelf with the pointer: its buttons, the wheel with Shift and a trackpad.

use super::*;
use i_slint_core::input::{BackendMouseEvent, TouchPhase};
use i_slint_core::lengths::LogicalPoint;

const LEFT: &str = "Scroll left";
const RIGHT: &str = "Scroll right";
/// A page of the first shelf: five of its items show whole.
const PAGE_OF_ITEMS: f32 = 5.0 * 172.0;
const START: f32 = 48.0;

impl Stage {
    fn home() -> Self {
        let stage = Self::new();
        stage
            .bridge
            .update(|shell, now| shell.open_tab(Tab::Home, now));
        stage.settle();
        stage
    }

    /// Lets the row and the buttons come to rest.
    fn wait(&self) {
        for _ in 0..100 {
            self.pass(10);
        }
    }

    fn item(&self, index: usize) -> LogicalPosition {
        let item = self.find(&format!("first/{index}"));
        item.absolute_position()
    }

    /// How far the first shelf is scrolled, by the place of an item that exists.
    fn scrolled(&self) -> f32 {
        let all = ElementHandle::find_by_element_type_name(&self.window, "Item");
        let items = all.filter_map(|item| {
            let label = item.accessible_label()?;
            let index: u16 = label.strip_prefix("first/")?.parse().ok()?;
            Some(START + f32::from(index) * 172.0 - item.absolute_position().x)
        });
        items.last().expect("the shelf has an item")
    }

    fn enter_shelf(&self) {
        let place = self.item(1);
        self.move_pointer(place.x + 40.0, place.y + 200.0);
        self.wait();
    }

    /// Clicks a button of a shelf without waiting for the row.
    fn turn(&self, label: &str) {
        let (x, y) = Self::middle(&self.find(label));
        self.click_at(x, y);
    }

    fn scroll(&self, x: f32, y: f32, delta: (f32, f32)) {
        self.move_pointer(x, y);
        let position = LogicalPosition::new(x, y);
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: delta.0,
            delta_y: delta.1,
        });
        self.wait();
    }

    /// Turns the wheel with Shift held. macOS swaps the two directions itself.
    fn scroll_with_shift(&self, x: f32, y: f32, delta: (f32, f32)) {
        let delta = if cfg!(target_os = "macos") {
            (delta.1, delta.0)
        } else {
            delta
        };
        let window = self.window.window();
        let text = SharedString::from(SlintKey::Shift);
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.scroll(x, y, delta);
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// Ten steps of a swipe with two fingers, as winit reports them on Wayland.
    fn swipe(&self, x: f32, y: f32, step: (f32, f32)) {
        self.move_pointer(x, y);
        let send = |(delta_x, delta_y), phase| {
            let event = BackendMouseEvent::Wheel {
                position: LogicalPoint::new(x, y),
                delta_x,
                delta_y,
                phase,
            };
            let window = self.window.window();
            window.dispatch_event(WindowEvent::internal(event));
            self.pass(8);
        };
        send(step, TouchPhase::Started);
        for _ in 0..10 {
            send(step, TouchPhase::Moved);
        }
        send((0.0, 0.0), TouchPhase::Ended);
        self.wait();
    }

    fn page_place(&self) -> f32 {
        self.by_id("Page::content").absolute_position().y
    }
}

#[test]
fn a_shelf_shows_its_buttons_while_the_pointer_is_over_it() {
    let stage = Stage::home();
    assert!(!stage.exists(RIGHT));
    stage.enter_shelf();
    assert!(!stage.exists(LEFT), "it is at its start");
    let button = stage.find(RIGHT);
    assert!(near(button.computed_opacity(), 1.0));
    // On the margin, at the middle of the picture.
    let (x, y) = Stage::middle(&button);
    assert!(near(x, 960.0 - START) && near(y, stage.item(0).y + 112.5));

    // It stays while the pointer is on it, also between the items, and fades when the pointer leaves the row.
    stage.move_pointer(x, y);
    stage.wait();
    assert!(near(stage.find(RIGHT).computed_opacity(), 1.0));
    stage.move_pointer(START + 160.0, y);
    assert!(near(stage.find(RIGHT).computed_opacity(), 1.0));
    stage.move_pointer(500.0, 90.0);
    stage.pass(75);
    let fading = stage.find(RIGHT).computed_opacity();
    assert!(fading > 0.1 && fading < 0.9, "{fading}");
    stage.wait();
    assert!(!stage.exists(RIGHT));
}

#[test]
fn a_click_on_a_button_turns_a_shelf_by_a_page() {
    let stage = Stage::home();
    stage.enter_shelf();
    stage.turn(RIGHT);
    assert!(stage.scrolled() < PAGE_OF_ITEMS / 2.0, "it glides");
    stage.wait();
    assert!(near(stage.scrolled(), PAGE_OF_ITEMS));
    assert_eq!(stage.used(), [""; 0], "the item below was not clicked");
    stage.turn(RIGHT);
    stage.wait();
    assert!(near(stage.scrolled(), 2.0 * PAGE_OF_ITEMS));
    stage.turn(LEFT);
    stage.wait();
    assert!(near(stage.scrolled(), PAGE_OF_ITEMS));
    stage.turn(LEFT);
    stage.wait();
    assert!(near(stage.scrolled(), 0.0));
    assert!(!stage.exists(LEFT) && stage.exists(RIGHT));
    assert_eq!(stage.used(), [""; 0]);
}

#[test]
fn quick_clicks_on_a_button_add_up() {
    let stage = Stage::home();
    stage.enter_shelf();
    for _ in 0..3 {
        stage.turn(RIGHT);
    }
    stage.wait();
    assert!(near(stage.scrolled(), 3.0 * PAGE_OF_ITEMS));
}

#[test]
fn after_another_scroll_a_button_starts_from_there() {
    let stage = Stage::home();
    stage.enter_shelf();
    stage.turn(RIGHT);
    stage.wait();
    let y = stage.item(5).y + 112.5;
    stage.scroll(500.0, y, (-344.0, 0.0));
    assert!(near(stage.scrolled(), 7.0 * 172.0));
    stage.turn(LEFT);
    stage.wait();
    assert!(near(stage.scrolled(), 2.0 * 172.0));

    // The same after a key.
    stage.press(SlintKey::DownArrow);
    stage.wait();
    assert_eq!(stage.focused(), "first/2");
    for _ in 0..8 {
        stage.press(SlintKey::RightArrow);
    }
    stage.wait();
    let place = stage.scrolled();
    assert!(near(place, 48.0 + 10.0 * 172.0 + 150.0 + 5.0 - 960.0));
    stage.move_pointer(500.0, y);
    stage.turn(RIGHT);
    stage.wait();
    // From the last click it would be item 7.
    assert!(near(stage.scrolled(), 10.0 * 172.0));
}

/// The offset that the right button leads to from this one.
fn next_page(offset: f32) -> f32 {
    let row = list::Row {
        viewport: 960.0,
        inset: START,
        item: 150.0,
        gap: 22.0,
        count: 10_000,
    };
    row.turned(offset, true)
}

/// Stops the first glide with `stop` and checks that the next click goes on from where the row is.
fn assert_a_click_starts_where_the_glide_stopped(stop: impl Fn(&Stage, f32, f32)) {
    let stage = Stage::home();
    stage.enter_shelf();
    let y = stage.item(0).y + 100.0;
    stage.turn(RIGHT);
    stage.pass(30);
    stop(&stage, 500.0, y);
    let stopped = stage.scrolled();
    assert!(stopped > 1.0 && stopped < PAGE_OF_ITEMS - 1.0, "{stopped}");
    stage.move_pointer(500.0, y);
    stage.wait();
    stage.turn(RIGHT);
    stage.wait();
    let place = stage.scrolled();
    assert!(near(place, next_page(stopped)), "{stopped}: {place}");
}

#[test]
fn a_wheel_that_stops_the_glide_is_where_the_next_click_starts() {
    assert_a_click_starts_where_the_glide_stopped(|stage, x, y| {
        stage.scroll(x, y, (0.0, -30.0));
    });
}

#[test]
fn a_swipe_that_stops_the_glide_is_where_the_next_click_starts() {
    assert_a_click_starts_where_the_glide_stopped(|stage, x, y| {
        stage.swipe(x, y, (0.0, -2.0));
    });
}

#[test]
fn a_wheel_that_drifts_during_the_glide_stops_it_where_it_is() {
    assert_a_click_starts_where_the_glide_stopped(|stage, x, y| {
        stage.scroll(x, y, (-3.0, -30.0));
    });
}

#[test]
fn a_wheel_that_drifts_during_the_glide_does_not_take_the_row_to_its_start() {
    let stage = Stage::home();
    stage.enter_shelf();
    let y = stage.item(0).y + 100.0;
    for _ in 0..3 {
        stage.turn(RIGHT);
        stage.wait();
    }
    let page = stage.page_place();
    stage.turn(RIGHT);
    stage.pass(30);
    stage.scroll(500.0, y, (3.0, -30.0));
    let place = stage.scrolled();
    assert!(
        place > 3.0 * PAGE_OF_ITEMS && place < 4.0 * PAGE_OF_ITEMS,
        "{place}"
    );
    assert!(near(stage.page_place(), page - 30.0));
}

#[test]
fn a_drifting_wheel_does_not_make_the_glide_of_a_key_jump() {
    let stage = Stage::home();
    let y = stage.item(0).y + 100.0;
    stage.press(SlintKey::DownArrow);
    for _ in 0..12 {
        stage.press(SlintKey::RightArrow);
        stage.wait();
    }
    let before = stage.scrolled();
    stage.type_key(SlintKey::RightArrow);
    stage.pass(30);
    stage.scroll(500.0, y, (3.0, -30.0));
    let place = stage.scrolled();
    assert!(
        place >= before - 0.5 && place < before + 172.5,
        "{before}: {place}"
    );
}

#[test]
fn a_click_starts_where_the_row_is_after_its_items_change() {
    let stage = Stage::home();
    stage.enter_shelf();
    stage.turn(RIGHT);
    stage.wait();
    stage.window.set_count(6);
    stage.wait();
    let end = 6.0 * 172.0 - 22.0 - 864.0;
    assert!(near(stage.scrolled(), end), "{}", stage.scrolled());
    stage.window.set_count(10_000);
    stage.wait();
    stage.turn(RIGHT);
    stage.wait();
    assert!(near(stage.scrolled(), next_page(end)));
}

#[test]
fn a_click_starts_where_the_row_is_after_its_width_changes() {
    let stage = Stage::home();
    stage.window.set_count(8);
    stage.enter_shelf();
    stage.turn(RIGHT);
    stage.wait();
    let end = 8.0 * 172.0 - 22.0 - 864.0;
    assert!(near(stage.scrolled(), end));
    stage.window.set_wider(300.0);
    stage.wait();
    assert!(near(stage.scrolled(), end - 300.0), "{}", stage.scrolled());
    stage.window.set_wider(0.0);
    stage.wait();
    stage.turn(RIGHT);
    stage.wait();
    assert!(near(stage.scrolled(), end));
}

fn assert_clicks_at_the_end_open_nothing(stage: &Stage) {
    stage.window.set_count(7);
    stage.enter_shelf();
    let (x, y) = Stage::middle(&stage.find(RIGHT));
    // Inside the last item, whose edge is under the button's middle.
    let x = x - 10.0;
    let focused = stage.focused();
    for _ in 0..4 {
        stage.click_at(x, y);
        stage.pass(150);
    }
    assert!(near(stage.scrolled(), 7.0 * 172.0 - 22.0 - 864.0));
    assert!(!stage.exists(RIGHT));
    assert_eq!(stage.used(), [""; 0]);
    assert_eq!(stage.focused(), focused, "nor does the focus move");
    // After a pause the place belongs to the item.
    stage.wait();
    stage.click_at(x, y);
    assert_eq!(stage.used(), ["first/6"]);
    assert_eq!(stage.focused(), "first/6");
}

#[test]
fn a_double_click_at_the_end_of_a_shelf_opens_nothing() {
    assert_clicks_at_the_end_open_nothing(&Stage::home());
}

#[test]
fn a_double_click_at_the_end_opens_nothing_with_reduced_motion_either() {
    let stage = Stage::home();
    ui::Motion::get(&stage.window).set_reduced(true);
    assert_clicks_at_the_end_open_nothing(&stage);
}

#[test]
fn with_reduced_motion_the_buttons_and_the_shelf_do_not_glide() {
    let stage = Stage::home();
    ui::Motion::get(&stage.window).set_reduced(true);
    let place = stage.item(1);
    stage.move_pointer(place.x, place.y);
    assert!(near(stage.find(RIGHT).computed_opacity(), 1.0));
    stage.turn(RIGHT);
    assert!(near(stage.scrolled(), PAGE_OF_ITEMS));
}

#[test]
fn a_shelf_that_fits_has_no_buttons() {
    let stage = Stage::home();
    stage.window.set_count(5);
    stage.enter_shelf();
    assert!(!stage.exists(LEFT) && !stage.exists(RIGHT));
    stage.window.set_count(6);
    stage.wait();
    assert!(!stage.exists(LEFT) && stage.exists(RIGHT));
}

#[test]
fn no_key_goes_to_the_buttons_of_a_shelf() {
    let stage = Stage::home();
    stage.enter_shelf();
    stage.turn(RIGHT);
    stage.wait();
    assert!(stage.exists(LEFT) && stage.exists(RIGHT));
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "first/5", "a click gives them no focus");
    stage.press(SlintKey::LeftArrow);
    assert_eq!(stage.focused(), "first/4");
    stage.press(SlintKey::Tab);
    assert_eq!(stage.focused(), "first/5");
    for _ in 0..12 {
        stage.press(SlintKey::RightArrow);
        assert!(stage.focused().starts_with("first/"));
    }
    stage.press(SlintKey::DownArrow);
    assert!(stage.focused().starts_with("second/"));
}

#[test]
fn a_screen_reader_can_use_the_buttons_of_a_shelf() {
    let stage = Stage::home();
    stage.enter_shelf();
    stage.find(RIGHT).invoke_accessible_default_action();
    stage.wait();
    assert!(near(stage.scrolled(), PAGE_OF_ITEMS));
}

#[test]
fn a_screen_reader_cannot_use_the_buttons_of_a_covered_shelf() {
    let stage = Stage::home();
    stage.enter_shelf();
    let button = stage.find(RIGHT);
    stage
        .bridge
        .update(|shell, now| shell.open_sheet("Sheet", now));
    stage.settle();
    button.invoke_accessible_default_action();
    stage.wait();
    assert!(near(stage.scrolled(), 0.0));
}

#[test]
fn a_button_of_a_shelf_has_a_tooltip() {
    let stage = Stage::home();
    stage.enter_shelf();
    let (x, y) = Stage::middle(&stage.find(RIGHT));
    stage.move_pointer(x, y);
    stage.pass(700);
    stage.settle();
    let tooltips = ui::OverlayBridge::get(&stage.window).get_tooltips();
    let texts: Vec<_> = tooltips.iter().map(|tooltip| tooltip.text).collect();
    assert_eq!(texts, [RIGHT]);
}

#[test]
fn the_mouses_back_button_works_over_a_button_of_a_shelf() {
    let stage = Stage::home();
    stage.enter_shelf();
    stage.go_back_over(&stage.find(RIGHT));
    stage.wait();
    assert_eq!(stage.events(), [Event::Back], "there is no page to close");
    assert!(near(stage.scrolled(), 0.0));
    assert_eq!(stage.used(), [""; 0]);
}

#[test]
fn the_wheel_over_a_button_scrolls_the_shelf_or_the_page() {
    let stage = Stage::home();
    stage.enter_shelf();
    let (x, y) = Stage::middle(&stage.find(RIGHT));
    stage.scroll(x, y, (-40.0, 0.0));
    assert!(near(stage.scrolled(), 40.0));
    let place = stage.page_place();
    stage.scroll(x, y, (0.0, -30.0));
    assert!(near(stage.scrolled(), 40.0));
    assert!(near(stage.page_place(), place - 30.0));
}

#[test]
fn the_wheel_with_shift_scrolls_a_shelf() {
    let stage = Stage::home();
    let y = stage.item(0).y + 100.0;
    let place = stage.page_place();
    stage.scroll_with_shift(500.0, y, (0.0, -60.0));
    assert!(near(stage.scrolled(), 60.0));
    // A wheel that can be tilted may turn a little sideways too.
    stage.scroll_with_shift(500.0, y, (3.0, -30.0));
    assert!(near(stage.scrolled(), 90.0));
    stage.scroll_with_shift(500.0, y, (0.0, 90.0));
    assert!(near(stage.scrolled(), 0.0));
    assert!(near(stage.page_place(), place), "the page stays");
}

#[test]
fn a_swipe_on_a_trackpad_scrolls_the_shelf_or_the_page() {
    let stage = Stage::home();
    let y = stage.item(0).y + 100.0;
    let place = stage.page_place();
    stage.swipe(500.0, y, (-5.0, 0.5));
    let across = stage.scrolled();
    assert!(across > 30.0, "{across}");
    assert!(near(stage.page_place(), place), "the page stays");
    stage.swipe(500.0, y, (5.0, -0.5));
    assert!(stage.scrolled() < across - 30.0);

    let across = stage.scrolled();
    stage.swipe(500.0, y, (0.5, -5.0));
    assert!(near(stage.scrolled(), across), "the shelf stays");
    let down = stage.page_place();
    assert!(down < place - 30.0, "{down}");
}
