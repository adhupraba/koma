//! The scroll bars, the mouse's back button and the cards.

use super::*;

/// How far the thumb of a page's bar can go: the window without the top bar and the inset at the lower edge.
const WAY: f32 = 600.0 - 68.0 - 2.0;

/// Finds a place to click.
type PlaceIn = fn(&Stage) -> (f32, f32);

impl Stage {
    fn page_tab(tab: Tab) -> Self {
        let stage = Self::new();
        stage.bridge.update(|shell, now| shell.open_tab(tab, now));
        stage.settle();
        stage
    }

    fn page_top(&self) -> f32 {
        self.by_id("Page::content").absolute_position().y
    }

    fn page_height(&self) -> f32 {
        self.by_id("Page::content").size().height
    }

    fn thumb(&self) -> ElementHandle {
        self.by_id("ScrollArea::bar")
    }

    fn page_count(&self) -> usize {
        let shell = self.bridge.0.shell.borrow();
        shell.pages().unwrap().views().len()
    }

    fn push_film(&self, key: &str) {
        let route = Route::Film(key.to_owned());
        self.bridge.update(|shell, now| shell.open_page(route, now));
        self.settle();
        self.pass(300);
        self.settle();
    }
}

// ----- Scroll bars

#[test]
fn dragging_the_thumb_scrolls_the_page() {
    let stage = Stage::page_tab(Tab::Home);
    let (x, y) = Stage::middle(&stage.thumb());
    let length = stage.thumb().size().height;
    stage.drag(x, y, 60.0);
    let scrolled = 60.0 / (WAY - length) * (stage.page_height() - 600.0);
    assert!(near(stage.page_top(), -scrolled), "{}", stage.page_top());
    assert!(near(Stage::middle(&stage.thumb()).1, y + 60.0));
    stage.move_pointer(x, y + 200.0);
    assert!(near(stage.page_top(), -scrolled), "it is released");
    assert_eq!(stage.used(), [""; 0]);
    // Beyond both ends it stops there.
    stage.drag(x, y + 60.0, 900.0);
    assert!(near(stage.page_top(), 600.0 - stage.page_height()));
    stage.drag(x, Stage::middle(&stage.thumb()).1, -900.0);
    assert!(near(stage.page_top(), 0.0));
}

#[test]
fn a_press_on_the_track_brings_the_thumb_there() {
    let stage = Stage::page_tab(Tab::Home);
    let (x, _) = Stage::middle(&stage.thumb());
    stage.drag(x, 400.0, 0.0);
    assert!(near(Stage::middle(&stage.thumb()).1, 400.0));
    stage.drag(x, 300.0, 40.0);
    assert!(near(Stage::middle(&stage.thumb()).1, 340.0));
}

#[test]
fn a_press_on_the_bar_does_not_reach_the_card_below() {
    let stage = Stage::page_tab(Tab::Home);
    let card = stage.find("first/5");
    let (left, y) = (card.absolute_position().x, Stage::middle(&card).1);
    assert!(left < 940.0, "the card reaches below the bar");
    for x in [947.0, 953.0, 959.0] {
        stage.click_at(x, y);
        assert_eq!(stage.used(), [""; 0], "{x}");
        assert_eq!(stage.focused(), "Top");
        stage.wheel(300.0, 500.0, 5000.0);
    }
    stage.click_at(944.0, y);
    assert_eq!(stage.used(), ["first/5"], "beside the bar");
}

#[test]
fn only_the_left_button_moves_the_thumb() {
    let stage = Stage::page_tab(Tab::Home);
    let (x, _) = Stage::middle(&stage.thumb());
    for button in [PointerEventButton::Right, PointerEventButton::Middle] {
        stage.click_with(button, x, 500.0);
        assert!(near(stage.page_top(), 0.0));
        let window = stage.window.window();
        let position = LogicalPosition::new(x, 300.0);
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        stage.move_pointer(x, 500.0);
        assert!(near(stage.page_top(), 0.0), "{button:?} drags");
        let position = LogicalPosition::new(x, 500.0);
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
    }
}

#[test]
fn the_wheel_over_the_bar_scrolls_the_page() {
    let stage = Stage::page_tab(Tab::Home);
    let (x, y) = Stage::middle(&stage.thumb());
    stage.wheel(x, y, -30.0);
    assert!(near(stage.page_top(), -30.0));
}

#[test]
fn the_bar_stays_thin_under_the_pointer() {
    let stage = Stage::page_tab(Tab::Home);
    for x in [500.0, 950.0] {
        stage.move_pointer(x, 300.0);
        stage.pass(200);
        let bar = stage.thumb();
        assert!(near(bar.absolute_position().x, 954.0));
        assert!(near(bar.size().width, 4.0));
    }
}

/// The edge that resizes the window lies over the bar.
#[test]
fn the_edge_leaves_the_bar_free_while_the_pointer_is_on_it() {
    let stage = Stage::page_tab(Tab::Home);
    let border = || stage.window.get_shown_resize_border();
    let is = |expected: f32| near(border(), expected);
    assert!(is(6.0));
    stage.move_pointer(950.0, 300.0);
    assert!(is(2.0), "{}", border());
    stage.move_pointer(500.0, 300.0);
    assert!(is(6.0), "{}", border());
    // A drag may leave the bar.
    let button = PointerEventButton::Left;
    let window = stage.window.window();
    stage.move_pointer(950.0, 300.0);
    let position = LogicalPosition::new(950.0, 300.0);
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    stage.move_pointer(500.0, 320.0);
    assert!(is(2.0), "{}", border());
    let position = LogicalPosition::new(500.0, 320.0);
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    stage.move_pointer(500.0, 321.0);
    assert!(is(6.0), "{}", border());
    stage.move_pointer(950.0, 300.0);
    ui::WindowBridge::get(&stage.window).set_maximised(true);
    stage.settle();
    assert!(is(0.0), "{}", border());
}

#[test]
fn the_edge_comes_back_when_the_bar_goes_under_a_resting_pointer() {
    let stage = Stage::page_tab(Tab::Home);
    let is = |expected: f32| near(stage.window.get_shown_resize_border(), expected);
    // The page is popped.
    stage.push_film("a");
    stage.move_pointer(950.0, 300.0);
    assert!(is(2.0));
    stage.press(SlintKey::Escape);
    assert!(is(6.0), "on its way out");
    stage.pass(300);
    stage.settle();
    assert_eq!(stage.page_count(), 1);
    assert!(is(6.0), "gone");
    // A sheet covers it.
    stage.move_pointer(951.0, 300.0);
    assert!(is(2.0));
    stage.open_sheet("A sheet");
    assert!(is(6.0));
    stage.press(SlintKey::Escape);
    stage.pass(300);
    stage.settle();
    // A page covers it, and the pointer goes elsewhere meanwhile.
    stage.move_pointer(950.0, 300.0);
    stage.push_film("b");
    stage.move_pointer(500.0, 300.0);
    stage.press(SlintKey::Escape);
    stage.pass(300);
    stage.settle();
    assert!(is(6.0), "not on the bar any more");
}

#[test]
fn the_edge_comes_back_when_the_page_no_longer_scrolls() {
    let stage = Stage::page_tab(Tab::Shows);
    let is = |expected: f32| near(stage.window.get_shown_resize_border(), expected);
    stage.move_pointer(950.0, 300.0);
    assert!(is(2.0));
    stage.window.set_count(0);
    stage.settle();
    let bars = ElementHandle::find_by_element_id(&stage.window, "ScrollArea::bar");
    assert_eq!(bars.count(), 0);
    assert!(is(6.0));
}

#[test]
fn the_thumb_of_a_very_long_page_can_be_held() {
    let stage = Stage::page_tab(Tab::Films);
    assert!(near(stage.thumb().size().height, 32.0));
    let (x, y) = Stage::middle(&stage.thumb());
    stage.drag(x, y, 900.0);
    assert!(near(stage.page_top(), 600.0 - stage.page_height()));
    assert!(near(Stage::edges(&stage.thumb()).1, 598.0));
    assert!(stage.exists("End"));
}

#[test]
fn the_bar_of_a_sheet_scrolls_the_sheet_alone() {
    let stage = Stage::new();
    stage.window.set_tall(true);
    stage.open_sheet("A sheet");
    stage.pass(300);
    let area = stage.by_id("Sheet::body");
    let (x, y) = Stage::middle(&stage.thumb());
    stage.drag(x, y, 900.0);
    assert!(stage.shows_whole("Row 19", &area));
    assert_eq!(stage.sheet_phases(), [Phase::Open]);
    assert_eq!(stage.used(), [""; 0]);
}

#[test]
fn the_bar_of_a_menu_scrolls_and_chooses_nothing() {
    let stage = Stage::new();
    let lines = (0..30).map(|line| Item::action(&format!("Line {line}"), line));
    stage.open_menu(lines.collect());
    stage.pass(200);
    let panel = stage.by_id("Menu::panel");
    assert!(!stage.shows_whole("Line 29", &panel));
    let (x, y) = Stage::middle(&stage.thumb());
    stage.drag(x, y, 900.0);
    assert!(stage.shows_whole("Line 29", &panel));
    assert_eq!(stage.events(), []);
    let level = || stage.bridge.0.shell.borrow().menus().count();
    stage.pass(200);
    assert_eq!(level(), 1, "it stays open");
}

// ----- The mouse's back button

#[test]
fn the_back_button_closes_the_page_wherever_the_pointer_is() {
    let stage = Stage::page_tab(Tab::Home);
    let places: [(&str, PlaceIn); 6] = [
        ("an element", |stage| Stage::middle(&stage.find("Play a"))),
        ("the page", |_| (700.0, 300.0)),
        ("the scroll bar", |_| (955.0, 300.0)),
        ("the top bar", |_| (600.0, 34.0)),
        ("a tab", |stage| Stage::middle(&stage.find("Films"))),
        ("the back button", |stage| {
            Stage::middle(&stage.find("Back"))
        }),
    ];
    for (name, place) in places {
        stage.push_film("a");
        assert_eq!(stage.page_count(), 2, "{name}");
        let (x, y) = place(&stage);
        stage.click_with(PointerEventButton::Back, x, y);
        stage.pass(300);
        stage.settle();
        assert_eq!(stage.page_count(), 1, "{name}");
        // Once only: at the first page the owner would get Back.
        assert_eq!(
            (stage.used(), stage.events()),
            (vec![], vec![Event::PageChanged, Event::PageGone]),
            "{name}"
        );
    }
}

#[test]
fn the_back_button_works_over_a_shelf_and_leaves_the_focus() {
    let stage = Stage::page_tab(Tab::Home);
    let card = stage.find("first/1");
    stage.go_back_over(&card);
    assert_eq!(stage.events(), [Event::Back], "there is no page to close");
    let (x, y) = Stage::middle(&card);
    // Between two cards.
    stage.click_with(PointerEventButton::Back, x + 86.0, y);
    assert_eq!(stage.events(), [Event::Back]);
    assert_eq!(stage.focused(), "Top");
    assert_eq!(stage.used(), [""; 0]);
}

#[test]
fn the_back_button_counts_while_a_page_still_leaves() {
    let stage = Stage::page_tab(Tab::Home);
    stage.push_film("a");
    stage.push_film("b");
    for _ in 0..2 {
        stage.click_with(PointerEventButton::Back, 900.0, 300.0);
    }
    stage.pass(300);
    stage.settle();
    assert_eq!(stage.page_count(), 1);
    assert_eq!(
        stage.events(),
        [Event::PageChanged, Event::PageChanged, Event::PageGone]
    );
}

#[test]
fn the_back_button_closes_one_sheet_at_a_time() {
    let stage = Stage::new();
    stage.open_sheet("A sheet");
    stage.open_sheet("Sheet of controls");
    stage.pass(300);
    // Its own field, a control and the space beside them, then the scrim.
    let over = |place: (f32, f32), open: usize| {
        stage.click_with(PointerEventButton::Back, place.0, place.1);
        let phases = stage.sheet_phases();
        let left = phases.iter().filter(|phase| **phase == Phase::Open).count();
        assert_eq!(left, open, "{place:?}");
        stage.pass(300);
        stage.settle();
    };
    over(Stage::middle(&stage.find("Sheet field")), 1);
    let panel = stage.by_id("Sheet::panel");
    let place = (panel.absolute_position().x + 8.0, Stage::middle(&panel).1);
    stage.open_sheet("Another sheet");
    stage.pass(300);
    over(place, 1);
    over((20.0, 580.0), 0);
    assert_eq!(
        (stage.used(), stage.events()),
        (
            vec![],
            vec![
                Event::SheetClosed("Sheet of controls".to_owned()),
                Event::SheetClosed("Another sheet".to_owned()),
                Event::SheetClosed("A sheet".to_owned()),
            ]
        )
    );
}

/// Opens a menu and its submenu and goes back twice, with the pointer at `place`, given a line that shows.
fn go_back_in_a_menu(place: fn(&Stage, &str) -> (f32, f32)) {
    let stage = Stage::new();
    let depth = || {
        let shell = stage.bridge.0.shell.borrow();
        let menu = shell.overlays().current_menu();
        menu.map(crate::overlay::Menu::depth)
    };
    stage.open_menu(items());
    stage.pass(200);
    stage.click("More items");
    stage.pass(600);
    stage.settle();
    assert_eq!(depth(), Some(1));
    for (line, left) in [("Deep", Some(0)), ("New", None)] {
        let (x, y) = place(&stage, line);
        stage.click_with(PointerEventButton::Back, x, y);
        assert_eq!(depth(), left);
        stage.pass(300);
        stage.settle();
    }
    assert_eq!(stage.events(), []);
}

#[test]
fn the_back_button_on_a_line_goes_back_one_level_of_a_menu() {
    go_back_in_a_menu(|stage, line| Stage::middle(&stage.find(line)));
}

#[test]
fn the_back_button_beside_a_menu_goes_back_one_level_too() {
    go_back_in_a_menu(|_, _| (900.0, 580.0));
}

#[test]
fn the_back_button_works_over_a_toast_and_the_window_buttons() {
    let stage = Stage::page_tab(Tab::Home);
    ui::WindowBridge::get(&stage.window).set_style(ui::CaptionStyle::Round);
    stage.toast("Marked as watched", Some(1));
    stage.pass(300);
    let message = stage.by_id("Toast::message");
    stage.go_back_over(&message);
    assert_eq!(stage.events(), [Event::Back]);
    let button = ElementHandle::find_by_element_type_name(&stage.window, "WindowButton");
    stage.go_back_over(&button.last().unwrap());
    assert_eq!(stage.events(), [Event::Back]);
}

#[test]
fn the_splash_keeps_the_back_button_too() {
    let stage = Stage::page_tab(Tab::Home);
    ui::PageBridge::get(&stage.window).set_splash(true);
    stage.settle();
    stage.click_with(PointerEventButton::Back, 480.0, 300.0);
    assert_eq!(stage.events(), []);
}

#[test]
fn no_other_button_goes_back() {
    let stage = Stage::page_tab(Tab::Home);
    for button in [
        PointerEventButton::Left,
        PointerEventButton::Right,
        PointerEventButton::Middle,
        PointerEventButton::Forward,
        PointerEventButton::Other,
    ] {
        stage.click_with(button, 700.0, 560.0);
        assert_eq!(stage.events(), [], "{button:?}");
    }
}

// ----- Cards

#[test]
fn a_card_is_a_button_from_its_picture_to_its_last_line() {
    let stage = Stage::new();
    stage.window.set_cards(true);
    stage.settle();
    for part in ["Card::art", "Card::title-text", "Card::line-text"] {
        let (x, y) = Stage::middle(&stage.by_id(part));
        stage.click_at(x, y);
        assert_eq!(stage.used(), ["Poster"], "{part}");
        assert_eq!(stage.focused(), "Poster");
        stage.pass(1000);
    }
    let card = stage.find("Poster");
    assert_eq!(card.accessible_role(), Some(AccessibleRole::Button));
    assert_eq!(card.accessible_description().unwrap(), "Poster line");
}

#[test]
fn the_ring_of_a_card_is_around_its_picture_and_rises_with_it() {
    let stage = Stage::new();
    stage.window.set_cards(true);
    stage.settle();
    let art = stage.by_id("Card::art");
    let top = Stage::edges(&art).0;
    let ring = || {
        let left = art.absolute_position().x;
        let mut rings = ElementHandle::find_by_element_id(&stage.window, "Control::ring");
        Stage::edges(
            &rings
                .find(|ring| near(ring.absolute_position().x, left))
                .unwrap(),
        )
    };
    let (x, y) = Stage::middle(&stage.by_id("Card::title-text"));
    stage.click_at(x, y);
    // A key that does nothing shows the ring.
    stage.press("x");
    assert!(stage.ring());
    stage.pass(200);
    assert!(near(Stage::edges(&art).0, top - 3.0), "over its title too");
    assert_eq!(ring(), Stage::edges(&art));
    stage.move_pointer(20.0, 580.0);
    stage.pass(200);
    assert!(near(Stage::edges(&art).0, top));
    assert_eq!(ring(), Stage::edges(&art));
}

#[test]
fn only_a_poster_rises_under_the_pointer() {
    let stage = Stage::new();
    stage.window.set_cards(true);
    stage.settle();
    let still = ElementHandle::find_by_element_id(&stage.window, "Card::art").last();
    let still = still.unwrap();
    let top = Stage::edges(&still).0;
    let (x, y) = Stage::middle(&still);
    stage.move_pointer(x, y);
    stage.pass(200);
    assert!(near(Stage::edges(&still).0, top));
}

#[test]
fn the_second_click_of_a_double_click_does_nothing_on_the_new_page() {
    let stage = Stage::page_tab(Tab::Home);
    stage.push_film("a");
    let play = Stage::middle(&stage.find("Play a"));
    stage.press(SlintKey::Escape);
    stage.pass(300);
    stage.settle();
    // The first click opens a page, whose button then lies below the pointer.
    let window = stage.window.window();
    let position = LogicalPosition::new(play.0, play.1);
    let button = PointerEventButton::Left;
    stage.click_at(play.0, play.1);
    stage.used();
    stage.push_film("b");
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    stage.settle();
    assert_eq!(stage.used(), [""; 0]);
    stage.pass(600);
    stage.click_at(play.0, play.1);
    assert_eq!(stage.used(), ["Play"], "after a pause it counts");
}
