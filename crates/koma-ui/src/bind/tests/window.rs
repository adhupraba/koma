//! The window buttons and the top bar as the title bar.

use super::*;
use crate::chrome::{CaptionStyle, WindowButton, button_order};
use crate::focus::WINDOW;

impl Stage {
    fn set_style(&self, style: ui::CaptionStyle) {
        ui::WindowBridge::get(&self.window).set_style(style);
        self.settle();
    }

    /// A window with a page, a top bar and round window buttons.
    fn round() -> Self {
        let stage = Self::new();
        stage.set_style(ui::CaptionStyle::Round);
        stage
            .bridge
            .update(|shell, now| shell.open_tab(Tab::Home, now));
        stage.settle();
        stage
    }

    fn buttons(&self) -> Vec<ElementHandle> {
        ElementHandle::find_by_element_type_name(&self.window, "WindowButton").collect()
    }

    fn labels(&self) -> Vec<String> {
        let labels = self.buttons().into_iter();
        let labels = labels.map(|button| button.accessible_label().unwrap().into());
        labels.collect()
    }

    /// The left edge, the upper edge, the width and the height of each window button.
    fn places(&self) -> Vec<[f32; 4]> {
        let buttons = self.buttons().into_iter();
        let places = buttons.map(|button| {
            let (place, size) = (button.absolute_position(), button.size());
            [place.x, place.y, size.width, size.height]
        });
        places.collect()
    }

    /// Clicks the window button with this number from the left.
    fn click_window(&self, index: usize) {
        let [x, y, width, height] = self.places()[index];
        self.click_at(x + width / 2.0, y + height / 2.0);
    }

    /// How far the last button of the top bar ends from the window's right edge.
    fn bar_end(&self) -> f32 {
        let menu = self.find("Menu");
        960.0 - menu.absolute_position().x - menu.size().width
    }

    fn is_maximised(&self) -> bool {
        self.window.window().is_maximized()
    }
}

fn assert_places(stage: &Stage, expected: &[[f32; 4]]) {
    let places = stage.places();
    let same = |(a, b): (&[f32; 4], &[f32; 4])| a.iter().zip(b).all(|(a, b)| near(*a, *b));
    assert_eq!(places.len(), expected.len());
    assert!(places.iter().zip(expected).all(same), "{places:?}");
}

#[test]
fn the_window_buttons_stand_in_the_order_of_the_desktop() {
    let stage = Stage::round();
    let all = ["Minimise", "Maximise", "Close"];
    assert_eq!(stage.labels(), all, "before the desktop said anything");
    for (layout, expected) in [
        (None, &all[..]),
        (Some("close,minimize:"), &["Close", "Minimise"]),
        (Some("appmenu:close"), &["Close"]),
        (Some("appmenu:"), &[]),
        (Some(":maximize,minimize"), &["Maximise", "Minimise"]),
    ] {
        show_window_buttons(&stage.window, &button_order(layout));
        stage.settle();
        assert_eq!(stage.labels(), expected, "{layout:?}");
    }
    for button in stage.buttons() {
        assert_eq!(button.accessible_role(), Some(AccessibleRole::Button));
    }
}

#[test]
fn a_new_window_has_the_buttons_of_its_system() {
    let stage = Stage::new();
    let expected = shown_style(chrome::caption_style(std::env::consts::OS));
    let style = ui::WindowBridge::get(&stage.window).get_style();
    assert_eq!(style, expected);
    for (style, shown) in [
        (CaptionStyle::Round, ui::CaptionStyle::Round),
        (CaptionStyle::Flat, ui::CaptionStyle::Flat),
        (CaptionStyle::System, ui::CaptionStyle::System),
    ] {
        assert_eq!(shown_style(style), shown);
        assert_eq!(caption_style(shown), style);
    }
}

#[test]
fn round_buttons_stand_as_in_the_design() {
    let stage = Stage::round();
    let round = |x| [x, 22.0, 24.0, 24.0];
    assert_places(&stage, &[round(852.0), round(886.0), round(920.0)]);
    assert!(near(stage.bar_end(), 130.0));
    show_window_buttons(&stage.window, &[WindowButton::Close]);
    stage.settle();
    assert_places(&stage, &[round(920.0)]);
    assert!(near(stage.bar_end(), 62.0));
    show_window_buttons(&stage.window, &[]);
    stage.settle();
    assert!(near(stage.bar_end(), 48.0));
}

#[test]
fn flat_buttons_are_as_high_as_the_bar_and_reach_the_edge() {
    let stage = Stage::round();
    stage.set_style(ui::CaptionStyle::Flat);
    let flat = |x| [x, 0.0, 46.0, 68.0];
    assert_places(&stage, &[flat(822.0), flat(868.0), flat(914.0)]);
    assert!(near(stage.bar_end(), 152.0));
}

#[test]
fn with_the_buttons_of_the_system_the_bar_starts_behind_them() {
    let stage = Stage::round();
    let start = || stage.find("KOMA").absolute_position().x;
    assert!(near(start(), 48.0));
    stage.set_style(ui::CaptionStyle::System);
    assert!(near(start(), 100.0));
    assert!(near(stage.bar_end(), 48.0));
    stage.click_at(932.0, 34.0);
    assert!(stage.window.window().is_visible(), "no button is there");
}

#[test]
fn the_middle_button_maximises_and_restores() {
    let stage = Stage::round();
    stage.click_window(1);
    assert!(stage.is_maximised());
    assert_eq!(stage.labels(), ["Minimise", "Restore", "Close"]);
    stage.click_window(1);
    assert!(!stage.is_maximised());
    // The desktop does it too.
    stage.window.window().set_maximized(true);
    stage.settle();
    assert_eq!(stage.labels()[1], "Restore");
}

#[test]
fn the_other_buttons_minimise_and_ask_to_close() {
    let stage = Stage::round();
    let asked = Rc::new(Cell::new(0));
    let count = asked.clone();
    stage.window.window().on_close_requested(move || {
        count.set(count.get() + 1);
        slint::CloseRequestResponse::KeepWindowShown
    });
    stage.click_window(0);
    assert!(stage.window.window().is_minimized());
    assert_eq!(asked.get(), 0);
    stage.click_window(2);
    assert_eq!(asked.get(), 1);
    assert!(stage.window.window().is_visible(), "the owner said no");
}

#[test]
fn the_close_button_closes_a_window_whose_owner_agrees() {
    let stage = Stage::round();
    stage.click_window(2);
    assert!(!stage.window.window().is_visible());
}

impl Stage {
    fn set_active(&self, active: bool) {
        let window = self.window.window();
        window.dispatch_event(WindowEvent::WindowActiveChanged(active));
        self.settle();
    }

    fn is_minimised(&self) -> bool {
        self.window.window().is_minimized()
    }
}

/// On Wayland nobody tells a window that it is no longer minimised.
#[test]
fn a_window_that_becomes_active_again_is_not_minimised() {
    let stage = Stage::round();
    let returns = |from: &str| {
        stage.set_active(true);
        stage.click_window(0);
        assert!(stage.is_minimised(), "{from}");
        stage.set_active(false);
        assert!(stage.is_minimised(), "{from}: it is only gone");
        stage.set_active(true);
        assert!(!stage.is_minimised(), "{from}");
    };
    returns("a button has the focus");
    returns("a second time");
    stage.open_sheet("Sheet of controls");
    stage.pass(300);
    stage.click("Sheet field");
    returns("a field has the focus");
    let focus = ui::FocusBridge::get(&stage.window);
    focus.set_park(focus.get_park() + 1);
    stage.settle();
    returns("the window itself has the focus");
}

#[test]
fn a_press_shows_that_the_window_is_not_minimised() {
    let stage = Stage::round();
    stage.click_window(0);
    stage.move_pointer(600.0, 34.0);
    assert!(
        stage.is_minimised(),
        "the pointer may have moved before it went"
    );
    stage.click_at(600.0, 34.0);
    assert!(!stage.is_minimised());
    for _ in 0..2 {
        stage.click_window(0);
        assert!(stage.is_minimised(), "it works each time");
    }
}

#[test]
fn a_screen_reader_uses_the_window_buttons_and_leaves_the_focus() {
    let stage = Stage::round();
    let use_button = |index: usize| {
        stage.buttons()[index].invoke_accessible_default_action();
        stage.settle();
    };
    let before = stage.focus();
    use_button(1);
    assert!(stage.is_maximised());
    assert_eq!(stage.focus(), before);
    let sheet = stage.open_sheet("A sheet");
    stage.pass(300);
    stage.click("Fine");
    use_button(1);
    assert!(!stage.is_maximised(), "also above a sheet");
    assert_eq!(stage.focus(), (sheet.0, "Fine".to_owned()));
    stage.open_menu(items());
    use_button(0);
    assert!(stage.is_minimised(), "and with a menu open");
    let maximise = stage.buttons().remove(1);
    stage.window.window().set_fullscreen(true);
    stage.settle();
    assert!(stage.buttons().is_empty());
    maximise.invoke_accessible_default_action();
    stage.settle();
    assert!(!stage.is_maximised(), "but not in full screen");
}

#[test]
fn a_window_button_leaves_the_focus_where_it_is() {
    let stage = Stage::round();
    let before = stage.focus();
    stage.click_window(1);
    assert_eq!(stage.focus(), before);
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["Top"], "it still has the keys");
}

#[test]
fn window_buttons_work_above_a_sheet_and_leave_its_focus() {
    let stage = Stage::round();
    let sheet = stage.open_sheet("A sheet");
    stage.pass(300);
    stage.click("Fine");
    stage.used();
    stage.click_window(1);
    assert!(stage.is_maximised());
    assert_eq!(stage.sheet_phases(), [Phase::Open]);
    assert_eq!(stage.focus(), (sheet.0, "Fine".to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["A sheet"], "it still has the keys");
}

#[test]
fn tab_reaches_the_window_buttons_only_without_a_sheet_or_menu() {
    let stage = Stage::round();
    let tabs = || {
        let mut seen = Vec::new();
        for _ in 0..40 {
            stage.press(SlintKey::Tab);
            let (scope, id) = stage.focus();
            if scope == WINDOW.0 && !seen.contains(&id) {
                seen.push(id);
            }
        }
        seen
    };
    stage.window.set_count(1);
    stage.settle();
    assert_eq!(tabs(), ["minimise", "maximise", "close"]);
    stage.open_sheet("A sheet");
    assert_eq!(tabs(), [""; 0]);
    stage.press(SlintKey::Escape);
    stage.pass(300);
    stage.open_menu(items());
    assert_eq!(tabs(), [""; 0]);
}

#[test]
fn enter_uses_a_window_button_and_an_arrow_key_leaves_it() {
    let stage = Stage::round();
    stage.target(WINDOW, "minimise");
    assert_eq!(stage.focus(), (WINDOW.0, "minimise".to_owned()));
    stage.press(SlintKey::Return);
    assert!(stage.window.window().is_minimized());
    stage.press(SlintKey::LeftArrow);
    assert_eq!(stage.focus(), (BAR.0, "menu".to_owned()));
    stage.press(SlintKey::RightArrow);
    assert_ne!(stage.focus().0, WINDOW.0);
}

#[test]
fn in_full_screen_there_are_no_window_buttons() {
    let stage = Stage::round();
    let [close_x, close_y, ..] = stage.places()[2];
    stage.target(WINDOW, "maximise");
    stage.window.window().set_fullscreen(true);
    stage.settle();
    stage.press(SlintKey::Return);
    assert!(!stage.is_maximised(), "the focused button is gone too");
    stage.click_at(close_x + 12.0, close_y + 12.0);
    stage.double_click("KOMA");
    assert!(stage.window.window().is_visible());
    assert!(!stage.is_maximised(), "nor does the bar maximise");
    stage.window.window().set_fullscreen(false);
    stage.settle();
    stage.click_window(1);
    assert!(stage.is_maximised());
}

#[test]
fn a_window_button_has_a_tooltip() {
    let stage = Stage::round();
    let [x, y, ..] = stage.places()[1];
    stage.move_pointer(x + 12.0, y + 12.0);
    stage.pass(600);
    stage.settle();
    let tips = ui::OverlayBridge::get(&stage.window).get_tooltips();
    let texts: Vec<_> = tips.iter().map(|tip| tip.text).collect();
    assert_eq!(texts, ["Maximise"]);
}

#[test]
fn a_double_click_on_the_bar_maximises_and_one_on_a_tab_does_not() {
    let stage = Stage::round();
    stage.double_click("Films");
    assert!(!stage.is_maximised());
    stage.pass(1000);
    stage.double_click("KOMA");
    assert!(stage.is_maximised());
    stage.pass(1000);
    stage.click_at(600.0, 34.0);
    assert!(stage.is_maximised(), "one click does nothing");
    stage.pass(1000);
    for _ in 0..2 {
        stage.click_at(600.0, 34.0);
    }
    assert!(!stage.is_maximised());
}

#[test]
fn a_drag_that_starts_on_a_tab_is_not_a_click() {
    let stage = Stage::round();
    let films = stage.find("Films");
    let (place, size) = (films.absolute_position(), films.size());
    let drag = |distance: f32| {
        let button = PointerEventButton::Left;
        let y = place.y + size.height / 2.0;
        let position = LogicalPosition::new(place.x + 2.0, y);
        stage.move_pointer(position.x, position.y);
        let window = stage.window.window();
        window.dispatch_event(WindowEvent::PointerPressed { position, button });
        stage.move_pointer(position.x + distance, y);
        let position = LogicalPosition::new(position.x + distance, y);
        window.dispatch_event(WindowEvent::PointerReleased { position, button });
        stage.settle();
        ui::PageBridge::get(&stage.window).get_tab()
    };
    assert!(size.width > 24.0, "the pointer stays on the tab");
    assert_eq!(drag(20.0), ui::TabName::Home, "it moves the window");
    assert_eq!(drag(2.0), ui::TabName::Films);
}
