//! The player screen in a window.

use super::*;
use crate::focus::PLAYER;
use crate::input::PlayerKey;
use crate::nav::Tab;
use crate::player::{BACK_NODE, PLAY_NODE, PlayerView};

const TOGGLE: Event = Event::Player(PlayerKey::Toggle);

/// A window at Home with the player open over it.
struct Screen {
    stage: Stage,
    /// How often the screen said that it was used.
    moved: Rc<Cell<u32>>,
}

fn view() -> PlayerView {
    PlayerView {
        title: "Tide".into(),
        line: "2024, Drama".into(),
        paused: false,
        controls: true,
        busy: false,
    }
}

impl Screen {
    /// The page below: not the player yet.
    fn closed() -> Self {
        let stage = Stage::new();
        stage
            .bridge
            .update(|shell, now| shell.open_tab(Tab::Home, now));
        stage.settle();
        let moved = Rc::new(Cell::new(0));
        let count = moved.clone();
        ui::PlayerBridge::get(&stage.window).on_moved(move || count.set(count.get() + 1));
        Self { stage, moved }
    }

    fn open() -> Self {
        let screen = Self::closed();
        screen.show(&view());
        screen
    }

    /// Shows the view and lets the slide end.
    fn show(&self, view: &PlayerView) {
        self.stage.bridge.show_player(Some(view));
        self.stage.settle();
        self.stage.pass(500);
        self.stage.settle();
    }

    fn close(&self) {
        self.stage.bridge.show_player(None);
        self.stage.settle();
        self.stage.pass(500);
        self.stage.settle();
    }

    fn back_button(&self) -> Option<ElementHandle> {
        ElementHandle::find_by_element_id(&self.stage.window, "PlayerContent::back-button").next()
    }

    /// The middle of the window, which is the picture.
    fn click_picture(&self) {
        self.stage.click_at(300.0, 250.0);
    }
}

#[test]
fn the_player_covers_the_page_and_its_bar() {
    let screen = Screen::closed();
    let stage = &screen.stage;
    assert!(
        screen.back_button().is_none(),
        "nothing of it before it opens"
    );
    let tab = Stage::middle(&stage.find("Films"));
    screen.show(&view());
    assert_eq!(stage.focus(), (PLAYER.0, PLAY_NODE.to_owned()));
    stage.click_at(tab.0, tab.1);
    let page = ui::PageBridge::get(&stage.window);
    assert_eq!(
        page.get_tab(),
        ui::TabName::Home,
        "the tab below is not reached"
    );
    assert!(stage.exists("TIDE") && stage.exists("2024, Drama"));
}

#[test]
fn play_and_pause_have_their_labels() {
    let screen = Screen::open();
    let stage = &screen.stage;
    assert!(stage.exists("Pause") && !stage.exists("Play"));
    assert!(!stage.exists("Loading"));
    stage.click("Pause");
    assert_eq!(stage.events(), [TOGGLE]);

    screen.show(&PlayerView {
        paused: true,
        ..view()
    });
    assert!(stage.exists("Play") && !stage.exists("Pause"));

    screen.show(&PlayerView {
        busy: true,
        ..view()
    });
    assert!(stage.exists("Loading"));
    stage.press(' ');
    assert_eq!(stage.events(), [TOGGLE], "keys arrive while it loads");
    screen.show(&view());
    assert_eq!(stage.focus(), (PLAYER.0, PLAY_NODE.to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [TOGGLE], "the button has the focus again");
}

#[test]
fn hidden_controls_hide_the_window_buttons_too() {
    let screen = Screen::open();
    let stage = &screen.stage;
    let window = ui::WindowBridge::get(&stage.window);
    assert!(!window.get_buttons_hidden());
    let close = Stage::middle(&stage.find("Close"));
    let back = Stage::middle(&screen.back_button().unwrap());

    screen.show(&PlayerView {
        controls: false,
        ..view()
    });
    assert!(window.get_buttons_hidden());
    // Both lie on the strip, where a click does nothing.
    for (x, y) in [close, back] {
        stage.click_at(x, y);
        assert_eq!(stage.events(), [], "hidden controls take no click");
        stage.pass(1000);
    }

    screen.show(&view());
    stage.click_at(back.0, back.1);
    assert_eq!(stage.events(), [Event::ClosePlayer]);
    screen.show(&PlayerView {
        controls: false,
        ..view()
    });
    screen.close();
    assert!(!window.get_buttons_hidden());
}

#[test]
fn keys_still_arrive_after_a_focused_window_button_hid() {
    let screen = Screen::open();
    let stage = &screen.stage;
    for _ in 0..3 {
        stage.press(SlintKey::Tab);
        if stage.focus().0 == WINDOW.0 {
            break;
        }
    }
    assert_eq!(stage.focus().0, WINDOW.0, "Tab reaches them");
    screen.show(&PlayerView {
        controls: false,
        ..view()
    });
    stage.press(' ');
    assert_eq!(stage.events(), [TOGGLE]);
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [], "a hidden button does not act");
}

#[test]
fn a_click_on_the_picture_toggles() {
    let screen = Screen::open();
    let stage = &screen.stage;
    screen.click_picture();
    assert_eq!(stage.events(), [TOGGLE]);
    stage.click_with(PointerEventButton::Back, 300.0, 250.0);
    assert_eq!(stage.events(), [Event::ClosePlayer]);
    stage.click_with(PointerEventButton::Right, 300.0, 250.0);
    assert_eq!(stage.events(), []);
}

#[test]
fn a_click_on_the_strip_does_not_pause() {
    let screen = Screen::open();
    let stage = &screen.stage;
    for controls in [true, false] {
        screen.show(&PlayerView { controls, ..view() });
        // Over the title too, and down to the last row of the strip.
        for (x, y) in [(300.0, 1.0), (140.0, 46.0), (300.0, 67.0)] {
            stage.click_at(x, y);
            assert_eq!(stage.events(), [], "controls {controls}, at {x}, {y}");
            stage.pass(1000);
        }
        // The other buttons of the pointer do what they do on the picture.
        stage.click_with(PointerEventButton::Back, 300.0, 30.0);
        assert_eq!(stage.events(), [Event::ClosePlayer], "controls {controls}");
    }
}

#[test]
fn a_click_below_the_strip_pauses() {
    let screen = Screen::open();
    let stage = &screen.stage;
    for controls in [true, false] {
        screen.show(&PlayerView { controls, ..view() });
        stage.click_at(300.0, 69.0);
        assert_eq!(stage.events(), [TOGGLE], "controls {controls}");
        stage.pass(1000);
    }
}

#[test]
fn the_back_button_works_on_the_strip() {
    let screen = Screen::open();
    let stage = &screen.stage;
    let (x, y) = Stage::middle(&screen.back_button().unwrap());
    assert!(y < 68.0, "it lies on the strip: {y}");
    stage.click_at(x, y);
    assert_eq!(stage.events(), [Event::ClosePlayer]);

    // Hidden, it takes nothing: the strip is there.
    screen.show(&PlayerView {
        controls: false,
        ..view()
    });
    stage.pass(1000);
    stage.click_at(x, y);
    assert_eq!(stage.events(), []);
}

// As on the top bar: the window move area takes the press once it has moved. The backend counts no window moves.
#[test]
fn a_drag_from_the_back_button_is_no_click() {
    let screen = Screen::open();
    let stage = &screen.stage;
    let (x, y) = Stage::middle(&screen.back_button().unwrap());
    // Both ends lie on the button.
    stage.drag(x, y - 12.0, 20.0);
    assert_eq!(stage.events(), [], "it moves the window");
    stage.pass(1000);
    stage.drag(x, y, 4.0);
    assert_eq!(stage.events(), [Event::ClosePlayer], "a shaky click counts");
}

#[test]
fn a_double_click_on_the_strip_maximises_and_restores() {
    let screen = Screen::open();
    let stage = &screen.stage;
    let window = stage.window.window();
    let double_click = || {
        stage.pass(1000);
        stage.click_at(300.0, 30.0);
        stage.click_at(300.0, 30.0);
        assert_eq!(stage.events(), [], "neither plays nor pauses");
    };
    for controls in [true, false] {
        screen.show(&PlayerView { controls, ..view() });
        double_click();
        assert!(window.is_maximized(), "controls {controls}");
        double_click();
        assert!(!window.is_maximized(), "controls {controls}");
    }
    window.set_fullscreen(true);
    stage.settle();
    double_click();
    assert!(!window.is_maximized(), "not in full screen");
}

#[test]
fn the_clicks_that_opened_the_player_do_not_maximise() {
    let screen = Screen::closed();
    let stage = &screen.stage;
    stage.bridge.set_reduced_motion(true);
    // The tab lies where the strip will be.
    let tab = Stage::middle(&stage.find("Films"));
    assert!(tab.1 < 68.0);
    stage.click_at(tab.0, tab.1);
    stage.bridge.show_player(Some(&view()));
    stage.settle();
    // The rest of a triple click: Slint counts the last two as a double click on the strip.
    stage.click_at(tab.0, tab.1);
    stage.click_at(tab.0, tab.1);
    assert!(!stage.window.window().is_maximized());
    stage.pass(1000);
    stage.click_at(tab.0, tab.1);
    stage.click_at(tab.0, tab.1);
    assert!(stage.window.window().is_maximized(), "the next ones count");
}

#[test]
fn a_click_counts_after_a_click_opened_the_player() {
    let screen = Screen::closed();
    let stage = &screen.stage;
    let tab = Stage::middle(&stage.find("Films"));
    stage.click_at(tab.0, tab.1);
    stage.pass(2000);
    screen.show(&view());
    stage.pass(5000);
    stage.settle();
    stage.events();
    screen.click_picture();
    assert_eq!(stage.events(), [TOGGLE]);
}

#[test]
fn the_second_click_of_the_opening_double_click_does_not_toggle() {
    let screen = Screen::closed();
    let stage = &screen.stage;
    // No slide, so that the picture is under the pointer at once.
    stage.bridge.set_reduced_motion(true);
    // A control of the page below the strip was clicked: it opens the player.
    let (x, y) = (300.0, 250.0);
    ui::FocusBridge::get(&stage.window).invoke_click_begins(x, y, false);
    stage.bridge.show_player(Some(&view()));
    stage.settle();
    stage.click_at(x, y);
    assert_eq!(stage.events(), [], "it is the rest of the double click");
    stage.pass(1000);
    stage.click_at(x, y);
    assert_eq!(stage.events(), [TOGGLE], "the next click counts");
}

#[test]
fn a_held_key_acts_once_but_the_skips_go_on() {
    let screen = Screen::open();
    let stage = &screen.stage;
    stage.press(' ');
    stage.repeat_key(' ');
    stage.repeat_key(' ');
    assert_eq!(stage.events(), [TOGGLE]);

    let forward = Event::Player(PlayerKey::Forward10);
    stage.press(SlintKey::RightArrow);
    stage.repeat_key(SlintKey::RightArrow);
    assert_eq!(stage.events(), [forward.clone(), forward]);

    // Held on after it closed the player, Esc does not go on back through what is below.
    stage.press(SlintKey::Escape);
    assert_eq!(stage.events(), [Event::ClosePlayer]);
    stage.repeat_key(SlintKey::Escape);
    assert_eq!(stage.events(), []);
    screen.close();
    stage.repeat_key(SlintKey::Escape);
    assert_eq!(stage.events(), []);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.events(), [Event::Back]);
}

#[test]
fn a_tooltip_goes_when_the_controls_hide() {
    let screen = Screen::open();
    let stage = &screen.stage;
    let tooltip = || stage.bridge.0.shell.borrow().overlays().tooltip().is_some();
    let play = Stage::middle(&stage.find("Pause"));
    let back = Stage::middle(&screen.back_button().unwrap());
    let hidden = PlayerView {
        controls: false,
        ..view()
    };

    // One that shows.
    stage.move_pointer(play.0, play.1);
    stage.pass(700);
    stage.settle();
    assert!(tooltip());
    stage.bridge.show_player(Some(&view()));
    stage.settle();
    assert!(tooltip(), "another view with controls leaves it");
    stage.bridge.show_player(Some(&hidden));
    stage.settle();
    assert!(!tooltip(), "the pointer rests, the controls are gone");

    // One that is still waiting.
    stage.bridge.show_player(Some(&view()));
    stage.move_pointer(300.0, 250.0);
    stage.move_pointer(back.0, back.1);
    stage.pass(100);
    stage.bridge.show_player(Some(&hidden));
    stage.pass(1000);
    stage.settle();
    assert!(!tooltip());
}

#[test]
fn enter_does_not_close_by_a_back_button_that_hid() {
    let screen = Screen::open();
    let stage = &screen.stage;
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), BACK_NODE);
    screen.show(&PlayerView {
        controls: false,
        ..view()
    });
    assert_eq!(stage.focus(), (PLAYER.0, PLAY_NODE.to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.events(), [TOGGLE]);
}

/// Opens the player over a page with a focused element, and closes it again.
fn cover_a_page_and_uncover_it(reduced: bool) {
    let screen = Screen::closed();
    let stage = &screen.stage;
    stage.bridge.set_reduced_motion(reduced);
    stage.press(SlintKey::DownArrow);
    let before = stage.focus();

    stage.bridge.show_player(Some(&view()));
    stage.settle();
    assert_eq!(stage.exists("Top"), !reduced, "drawn only while it slides");
    screen.show(&view());
    assert!(!stage.exists("Top"), "nothing below is drawn");
    stage.press(' ');
    assert_eq!(stage.events(), [TOGGLE]);

    screen.close();
    assert!(stage.exists("Top"));
    assert_eq!(stage.focus(), before);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.events(), [Event::Back]);
}

#[test]
fn a_covered_page_is_not_drawn_and_keeps_its_focus() {
    cover_a_page_and_uncover_it(false);
}

#[test]
fn a_page_covered_at_once_keeps_its_focus() {
    cover_a_page_and_uncover_it(true);
}

// A report of the player can arrive while the app is closing.
#[test]
fn the_player_can_be_shown_after_the_window_is_gone() {
    let Screen { stage, .. } = Screen::open();
    let bridge = stage.bridge.clone();
    stage.window.hide().unwrap();
    drop(stage);
    bridge.show_player(Some(&view()));
    bridge.show_video(Some(picture()));
}

#[test]
fn a_moved_pointer_and_other_keys_wake_the_player() {
    let screen = Screen::open();
    let stage = &screen.stage;
    stage.move_pointer(300.0, 250.0);
    let before = screen.moved.get();
    stage.move_pointer(310.0, 250.0);
    assert!(screen.moved.get() > before, "sideways");
    let before = screen.moved.get();
    stage.move_pointer(310.0, 260.0);
    assert!(screen.moved.get() > before, "down");

    // A key of the player reaches its owner as an event; the others only wake.
    let before = screen.moved.get();
    stage.press(' ');
    assert_eq!(stage.events(), [TOGGLE]);
    assert_eq!(screen.moved.get(), before);
    stage.press(SlintKey::UpArrow);
    assert_eq!(screen.moved.get(), before + 1);
    assert_eq!(stage.events(), []);

    let before = screen.moved.get();
    stage.move_pointer(300.0, 30.0);
    assert!(screen.moved.get() > before, "over the strip");

    // Hidden controls must not keep the pointer from waking them, over the picture or over where they were.
    let back = Stage::middle(&screen.back_button().unwrap());
    screen.show(&PlayerView {
        controls: false,
        ..view()
    });
    for (x, y) in [(300.0, 250.0), back] {
        let before = screen.moved.get();
        stage.move_pointer(x, y);
        stage.move_pointer(x + 1.0, y);
        assert!(screen.moved.get() > before, "hidden, at {x}, {y}");
    }

    screen.close();
    let before = screen.moved.get();
    stage.press(SlintKey::UpArrow);
    assert_eq!(screen.moved.get(), before);
}

#[test]
fn the_back_button_asks_to_close() {
    let screen = Screen::open();
    let stage = &screen.stage;
    screen
        .back_button()
        .unwrap()
        .mock_single_click(PointerEventButton::Left);
    stage.settle();
    assert_eq!(stage.events(), [Event::ClosePlayer]);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.events(), [Event::ClosePlayer]);

    // Closed, it slides out, takes nothing, and then its elements are gone.
    stage.bridge.show_player(None);
    stage.pass(100);
    stage.settle();
    assert!(screen.back_button().is_some(), "it still slides");
    assert!(!ui::PlayerBridge::get(&stage.window).get_open());
    stage.pass(500);
    stage.settle();
    assert!(screen.back_button().is_none());
    assert_ne!(stage.focus().0, PLAYER.0);
    stage.press(' ');
    assert_eq!(stage.events(), []);
}

#[test]
fn reduced_motion_opens_without_a_slide() {
    let inset = |screen: &Screen| screen.back_button().unwrap().absolute_position().x;
    let screen = Screen::closed();
    screen.stage.bridge.show_player(Some(&view()));
    screen.stage.settle();
    screen.stage.pass(50);
    assert!(
        inset(&screen) > 100.0,
        "still on its way: {}",
        inset(&screen)
    );
    screen.close();

    screen.stage.bridge.set_reduced_motion(true);
    screen.stage.bridge.show_player(Some(&view()));
    screen.stage.settle();
    let space = ui::Space::get(&screen.stage.window).get_player_inset();
    assert!(near(inset(&screen), space), "{}", inset(&screen));
    screen.stage.bridge.show_player(None);
    screen.stage.settle();
    assert!(screen.back_button().is_none());
}

#[test]
fn a_sheet_lies_over_the_player() {
    let screen = Screen::open();
    let stage = &screen.stage;
    stage.open_sheet("Glass sheet");
    stage.settle();
    stage.pass(300);
    stage.click("Fine");
    assert_eq!(stage.used(), ["Glass sheet"]);
    assert_eq!(stage.events(), []);
    stage.press(SlintKey::Escape);
    assert_eq!(
        stage.events(),
        [Event::SheetClosed("Glass sheet".to_owned())]
    );
}

#[test]
fn the_picture_is_shown_until_it_is_taken_away() {
    let screen = Screen::open();
    let bridge = ui::PlayerBridge::get(&screen.stage.window);
    assert!(!bridge.get_has_picture());
    screen.stage.bridge.show_video(Some(picture()));
    assert!(bridge.get_has_picture());
    assert_eq!(bridge.get_picture().size().width, picture().size().width);
    // It stays while the screen slides out.
    screen.stage.bridge.show_player(None);
    assert!(bridge.get_has_picture());
    screen.stage.bridge.show_video(None);
    assert!(!bridge.get_has_picture());
    assert_eq!(bridge.get_picture().size().width, 0);
}
