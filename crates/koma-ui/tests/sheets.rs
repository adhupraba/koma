//! The confirm sheet, first start notice, Add files sheet, Library page and Settings page in the window of the
//! interface itself (`ui/app.slint`). The tests of `src/bind` have a window of their own in its place, so only this one
//! tells that the interface shows these sheets and pages.
#![forbid(unsafe_code)]

use i_slint_backend_testing::{init_no_event_loop, mock_elapsed_time};
use koma_core::{SourceFolder, SourceId, VPath};
use koma_ui::add_files::{ADD_FILES_SHEET, AddFiles, AddFilesAction};
use koma_ui::bind::{Bridge, show_add_files, show_library, show_settings, show_strings};
use koma_ui::confirm::CONFIRM_SHEET;
use koma_ui::data::{LibraryData, SettingsData, SourceKind, SourceTile};
use koma_ui::library::{LibraryIntent, LibraryPage};
use koma_ui::nav::{Route, Tab};
use koma_ui::notice::NOTICE_SHEET;
use koma_ui::settings::{SettingsIntent, SettingsPage};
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
    let strings = Strings::english();
    show_strings(&window, &strings);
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

#[allow(clippy::unwrap_used)] // Test helper in an integration test binary.
fn app_window() -> (ui::AppWindow, Rc<Cell<Duration>>, Bridge, Strings) {
    init_no_event_loop();
    let window = ui::AppWindow::new().unwrap();
    let clock = Rc::new(Cell::new(Duration::from_secs(9)));
    let time = clock.clone();
    let bridge = Bridge::new(&window, move || time.get(), |_| {});
    let strings = Strings::english();
    show_strings(&window, &strings);
    window.show().unwrap();
    (window, clock, bridge, strings)
}

fn settle_window(clock: &Cell<Duration>) {
    let pass = |milliseconds| {
        let time = Duration::from_millis(milliseconds);
        clock.set(clock.get() + time);
        mock_elapsed_time(time);
    };
    for _ in 0..8 {
        pass(1);
    }
    pass(300);
}

fn press_key(window: &ui::AppWindow, clock: &Cell<Duration>, key: Key) {
    let text = SharedString::from(key);
    let inner = window.window();
    inner.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    inner.dispatch_event(WindowEvent::KeyReleased { text });
    settle_window(clock);
}

#[test]
fn the_window_shows_the_add_files_sheet() {
    let (window, clock, bridge, _) = app_window();
    let mut add_files = AddFiles::new(true);
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let log = chosen.clone();
    ui::AddFilesBridge::get(&window).on_choose_folder(move || log.borrow_mut().push("pick"));
    assert!(bridge.update(|shell, now| add_files.open(shell, now)));
    show_add_files(&window, &add_files.view());
    settle_window(&clock);
    assert_eq!(
        bridge.update(|shell, _| shell.sheets().into_iter().next().map(|s| s.name)),
        Some(ADD_FILES_SHEET.to_owned())
    );
    press_key(&window, &clock, Key::Tab);
    press_key(&window, &clock, Key::Return);
    assert_eq!(chosen.take(), ["pick"]);
    assert_eq!(add_files.choose_folder(), Some(AddFilesAction::PickFolder));
    add_files.picked("/media/Films".to_owned(), "Films");
    show_add_files(&window, &add_files.view());
    settle_window(&clock);
    assert_eq!(ui::AddFilesBridge::get(&window).get_step(), 1);
    assert_eq!(
        ui::AddFilesBridge::get(&window).get_name().as_str(),
        "Films"
    );
    assert_eq!(
        ui::AddFilesBridge::get(&window).get_path().as_str(),
        "/media/Films"
    );
    bridge.update(|shell, now| add_files.cancel(shell, now));
    settle_window(&clock);
}

#[test]
fn the_window_shows_the_library_page() {
    let (window, clock, bridge, strings) = app_window();
    let mut lib_page = LibraryPage::new(1);
    lib_page.data(LibraryData {
        visit: 1,
        films: 3,
        episodes: 7,
        others: 2,
        review: 1,
        updated: None,
        sources: vec![SourceTile {
            id: SourceId(1),
            kind: SourceKind::Local,
            name: "Films".to_owned(),
            items: 3,
        }],
        folders: vec![SourceFolder {
            path: VPath::new(SourceId(1), "Movies").unwrap(),
            included: false,
            favourite: false,
        }],
    });
    let (lib_view, _) = lib_page.show(&strings, None);
    show_library(&window, &lib_view);
    let intents = Rc::new(RefCell::new(Vec::new()));
    let intents_cb = intents.clone();
    ui::LibraryBridge::get(&window).on_chosen(move |_, node| {
        if let Some(intent) = lib_page.chosen(&node) {
            intents_cb.borrow_mut().push(intent);
        }
    });
    bridge.update(|shell, now| {
        shell.open_tab(Tab::Files, now);
        shell.open_page(Route::Library, now);
    });
    settle_window(&clock);
    assert!(ui::LibraryBridge::get(&window).get_library().show_review);
    assert_eq!(
        ui::LibraryBridge::get(&window).get_library().films.as_str(),
        "3"
    );
    // Opening the page focuses its first node, the folder check box.
    press_key(&window, &clock, Key::Return);
    assert_eq!(
        intents.take(),
        [LibraryIntent::IncludeFolder {
            folder: VPath::new(SourceId(1), "Movies").unwrap(),
            included: true,
        }]
    );
}

#[test]
fn the_window_shows_the_settings_page() {
    let (window, clock, bridge, _) = app_window();
    let mut settings = SettingsPage::new();
    settings.data(SettingsData {
        offline: false,
        notice_seen: true,
    });
    show_settings(&window, settings.view());
    let toggles = Rc::new(RefCell::new(Vec::new()));
    let toggles_cb = toggles.clone();
    ui::SettingsBridge::get(&window).on_offline_toggled(move |offline| {
        toggles_cb
            .borrow_mut()
            .push(settings.toggle_offline(offline));
    });
    bridge.update(|shell, now| {
        shell.open_tab(Tab::Files, now);
        shell.open_page(Route::Settings, now);
    });
    settle_window(&clock);
    assert!(!ui::SettingsBridge::get(&window).get_offline());
    press_key(&window, &clock, Key::Return);
    assert_eq!(toggles.take(), [SettingsIntent::OfflineMode(true)]);
}
