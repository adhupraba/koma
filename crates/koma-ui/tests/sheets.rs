//! The confirm sheet and the first start notice in the window of the interface itself (`ui/app.slint`). The tests of
//! `src/bind` have a window of their own in its place, so only this one tells that the interface shows the two sheets.
#![forbid(unsafe_code)]

use i_slint_backend_testing::{init_no_event_loop, mock_elapsed_time};
use koma_ui::bind::{Bridge, show_strings};
use koma_ui::confirm::CONFIRM_SHEET;
use koma_ui::notice::NOTICE_SHEET;
use koma_ui::strings::Strings;
use koma_ui::ui;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Global, SharedString};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

#[test]
fn the_window_shows_the_confirm_sheet_and_the_notice_by_their_names() {
    init_no_event_loop();
    let window = ui::AppWindow::new().unwrap();
    let clock = Rc::new(Cell::new(Duration::from_secs(9)));
    let time = clock.clone();
    let bridge = Bridge::new(&window, move || time.get(), |_| {});
    show_strings(&window, &Strings::english());
    window.show().unwrap();
    let pass = |milliseconds| {
        let time = Duration::from_millis(milliseconds);
        clock.set(clock.get() + time);
        mock_elapsed_time(time);
    };
    // A few turns, for all that follows from an event, and the time that a sheet takes to come or go.
    let settle = || {
        for _ in 0..8 {
            pass(1);
        }
        pass(300);
    };
    let press = |key: Key| {
        let text = SharedString::from(key);
        let window = window.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        settle();
    };
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let log = pressed.clone();
    ui::ConfirmBridge::get(&window)
        .on_acted(move |index| log.borrow_mut().push((CONFIRM_SHEET, index)));
    let log = pressed.clone();
    ui::NoticeBridge::get(&window)
        .on_acted(move |index| log.borrow_mut().push((NOTICE_SHEET, index)));

    for name in [CONFIRM_SHEET, NOTICE_SHEET] {
        let sheet = bridge.update(|shell, now| shell.open_sheet(name, now));
        settle();
        // From the close button to the second button at the foot.
        press(Key::Tab);
        press(Key::Tab);
        press(Key::Return);
        bridge.update(|shell, now| shell.close_sheet(sheet, now));
        settle();
    }
    assert_eq!(pressed.take(), [(CONFIRM_SHEET, 1), (NOTICE_SHEET, 1)]);
}
