//! The confirm sheet and the first start notice in a window.

use super::*;
use crate::confirm::{CONFIRM_SHEET, Confirm, ConfirmKind, ConfirmPrompt};
use crate::notice::{NOTICE_SHEET, Notice, NoticeClosed};
use koma_core::SourceId;

/// One way to close a sheet.
type Close = fn(&Stage);

/// A window whose owner asks questions and shows the notice.
struct Owner {
    stage: Stage,
    confirm: Confirm,
    notice: Notice,
    /// The buttons that the two sheets reported.
    asked: Rc<RefCell<Vec<i32>>>,
    told: Rc<RefCell<Vec<i32>>>,
}

impl Owner {
    fn new() -> Self {
        let stage = Stage::new();
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = asked.clone();
        ui::ConfirmBridge::get(&stage.window).on_acted(move |index| log.borrow_mut().push(index));
        let told = Rc::new(RefCell::new(Vec::new()));
        let log = told.clone();
        ui::NoticeBridge::get(&stage.window).on_acted(move |index| log.borrow_mut().push(index));
        Self {
            stage,
            confirm: Confirm::default(),
            notice: Notice::new(false),
            asked,
            told,
        }
    }

    fn ask(&mut self, prompt: &ConfirmPrompt) -> bool {
        let confirm = &mut self.confirm;
        let asked = self
            .stage
            .bridge
            .update(|shell, now| confirm.ask(prompt, shell, now));
        if asked {
            show_confirm(&self.stage.window, prompt);
        }
        self.stage.settle();
        self.stage.pass(300);
        asked
    }

    fn ask_to_remove(&mut self, source: i64, name: &str) -> bool {
        let strings = Strings::english();
        self.ask(&ConfirmPrompt::remove_source(
            SourceId(source),
            name,
            &strings,
        ))
    }

    fn show_notice(&mut self) -> bool {
        let notice = &mut self.notice;
        let shown = self
            .stage
            .bridge
            .update(|shell, now| notice.show_if_due(shell, now));
        self.stage.settle();
        self.stage.pass(300);
        shown
    }

    /// Takes what the sheets reported since the last time and gives what was confirmed.
    fn confirmed(&mut self) -> Vec<ConfirmKind> {
        let mut confirmed = Vec::new();
        for index in self.asked.take() {
            let (confirm, index) = (&mut self.confirm, usize::try_from(index).unwrap());
            let kind = self
                .stage
                .bridge
                .update(|shell, now| confirm.acted(index, shell, now));
            confirmed.extend(kind);
        }
        for event in self.stage.events() {
            assert_eq!(event, Event::SheetClosed(CONFIRM_SHEET.to_owned()));
            self.confirm.closed();
        }
        self.stage.settle();
        confirmed
    }

    /// The same for the notice.
    fn closed(&mut self) -> Vec<NoticeClosed> {
        let mut closed = Vec::new();
        for index in self.told.take() {
            let (notice, index) = (&mut self.notice, usize::try_from(index).unwrap());
            let answer = self
                .stage
                .bridge
                .update(|shell, now| notice.acted(index, shell, now));
            closed.extend(answer);
        }
        for event in self.stage.events() {
            assert_eq!(event, Event::SheetClosed(NOTICE_SHEET.to_owned()));
            closed.extend(self.notice.closed());
        }
        self.stage.settle();
        closed
    }

    fn role(&self, label: &str) -> Option<AccessibleRole> {
        self.stage.find(label).accessible_role()
    }

    /// Presses a key and gives where the focus is then.
    fn after(&self, key: SlintKey) -> String {
        self.stage.press(key);
        self.stage.focused()
    }
}

#[test]
fn the_confirm_sheet_has_labels_and_a_focus_order() {
    let mut owner = Owner::new();
    assert!(owner.ask_to_remove(7, "Travel drive"));
    let title = "Remove Travel drive?";
    assert_eq!(owner.role(title), Some(AccessibleRole::Groupbox));
    let consequence = ConfirmPrompt::remove_source(SourceId(7), "x", &Strings::english());
    assert!(owner.stage.exists(&consequence.consequence));
    for button in ["Close", "Cancel", "Remove"] {
        assert_eq!(owner.role(button), Some(AccessibleRole::Button), "{button}");
    }
    // The way out has the focus first, so that Enter does not remove anything.
    assert_eq!(owner.stage.focused(), "close");
    assert_eq!(owner.after(SlintKey::Tab), "action-0");
    assert_eq!(owner.after(SlintKey::Tab), "action-1");
    assert_eq!(owner.after(SlintKey::Tab), "close");
    assert_eq!(owner.after(SlintKey::Backtab), "action-1");
    assert_eq!(owner.after(SlintKey::LeftArrow), "action-0");
    assert_eq!(owner.after(SlintKey::RightArrow), "action-1");
    assert_eq!(owner.after(SlintKey::UpArrow), "close");
    assert_eq!(owner.after(SlintKey::DownArrow), "action-1");
    owner.stage.press(SlintKey::Return);
    assert_eq!(owner.confirmed(), [ConfirmKind::RemoveSource(SourceId(7))]);
    assert_eq!(owner.stage.sheet_phases(), [Phase::Leaving]);
}

/// The left and upper edge, the width and the height of the element with this label and role.
fn place(stage: &Stage, label: &str, role: AccessibleRole) -> [f32; 4] {
    let mut all = ElementHandle::find_by_accessible_label(&stage.window, label);
    let element = all
        .find(|element| element.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("no element {label}"));
    let (place, size) = (element.absolute_position(), element.size());
    [place.x, place.y, size.width, size.height]
}

#[test]
fn a_long_name_wraps_in_the_title_and_the_buttons_stay_on_the_sheet() {
    let mut owner = Owner::new();
    let middle = |[_, y, _, height]: [f32; 4]| y + height / 2.0;
    let mut one_line = 0.0;
    // A short name, a long one of words, and a long one that has no place to break at.
    let names = [
        "Travel drive".to_owned(),
        "Family films and holiday recordings on the old network drive in the attic".to_owned(),
        "Family_films_and_holiday_recordings_".repeat(3),
    ];
    for name in names {
        assert!(owner.ask_to_remove(7, &name));
        let title = ConfirmPrompt::remove_source(SourceId(7), &name, &Strings::english()).title;
        let panel = place(&owner.stage, &title, AccessibleRole::Groupbox);
        let text = place(&owner.stage, &title, AccessibleRole::Text);
        let close = place(&owner.stage, "Close", AccessibleRole::Button);
        if one_line == 0.0 {
            one_line = text[3];
            // As a title of one line has stood all along: the button at the top of the head.
            assert!(near(close[1] - panel[1], 22.0), "{close:?} {panel:?}");
        } else {
            assert!(text[3] > one_line + 10.0, "{title}: {text:?}");
        }
        // The button stays beside the middle of the title, and nothing leaves the sheet.
        assert!(near(middle(close), middle(text)), "{close:?} {text:?}");
        for button in ["Close", "Cancel", "Remove"] {
            let [x, y, width, height] = place(&owner.stage, button, AccessibleRole::Button);
            assert!(
                x >= panel[0] && x + width <= panel[0] + panel[2],
                "{button}"
            );
            assert!(
                y >= panel[1] && y + height <= panel[1] + panel[3],
                "{button}"
            );
        }
        assert!(text[0] + text[2] <= close[0], "{text:?} {close:?}");
        owner.stage.press(SlintKey::Escape);
        assert_eq!(owner.confirmed(), []);
        owner.stage.pass(300);
    }
}

#[test]
fn escape_cancels_a_removal() {
    let mut owner = Owner::new();
    assert!(owner.ask_to_remove(7, "Travel drive"));
    owner.stage.press(SlintKey::Escape);
    assert_eq!(owner.confirmed(), []);
    assert_eq!(owner.stage.sheet_phases(), [Phase::Leaving]);
    // Nothing is left that a late press could confirm, and the next question can come.
    owner.asked.borrow_mut().push(1);
    assert_eq!(owner.confirmed(), []);
    owner.stage.pass(300);
    assert!(owner.ask_to_remove(3, "Attic disk"));
}

#[test]
fn every_other_way_to_close_a_question_cancels_it() {
    let ways: [Close; 5] = [
        |stage| stage.click("Cancel"),
        |stage| stage.click("Close"),
        |stage| stage.click_at(20.0, 580.0),
        |stage| stage.press(SlintKey::Backspace),
        |stage| stage.press(SlintKey::Return),
    ];
    let mut owner = Owner::new();
    for (way, close) in ways.iter().enumerate() {
        assert!(owner.ask_to_remove(5, "Attic disk"), "way {way}");
        close(&owner.stage);
        assert_eq!(owner.confirmed(), [], "way {way}");
        assert_eq!(owner.stage.sheet_phases(), [Phase::Leaving], "way {way}");
        owner.asked.borrow_mut().push(1);
        assert_eq!(owner.confirmed(), [], "way {way}");
        owner.stage.pass(300);
        assert_eq!(owner.stage.sheets(), [], "way {way}");
    }
}

#[test]
fn the_answer_belongs_to_the_prompt_shown() {
    let mut owner = Owner::new();
    assert!(owner.ask_to_remove(7, "Travel drive"));
    assert!(!owner.ask_to_remove(3, "Attic disk"));
    assert!(owner.stage.exists("Remove Travel drive?"));
    assert!(!owner.stage.exists("Remove Attic disk?"));
    owner.stage.click("Remove");
    assert_eq!(owner.confirmed(), [ConfirmKind::RemoveSource(SourceId(7))]);
    owner.stage.pass(300);

    let refresh = ConfirmPrompt::refresh_details(&Strings::english());
    assert!(owner.ask(&refresh));
    assert!(owner.stage.exists("Refresh all metadata?"));
    assert!(owner.stage.exists(&refresh.consequence));
    owner.stage.click("Refresh");
    assert_eq!(owner.confirmed(), [ConfirmKind::RefreshDetails]);
}

#[test]
fn the_notice_has_labels_and_a_focus_order() {
    let mut owner = Owner::new();
    assert!(owner.show_notice());
    let title = "Titles are looked up online";
    assert_eq!(owner.role(title), Some(AccessibleRole::Groupbox));
    assert!(owner.stage.exists(
        "Koma looks up your films and shows at TMDB and gets more artwork from Fanart.tv. It sends titles, years, \
         catalogue ids and your language, never your files. To stop this, turn on Offline mode in Settings, Metadata."
    ));
    for button in ["Close", "Open Settings", "OK"] {
        assert_eq!(owner.role(button), Some(AccessibleRole::Button), "{button}");
    }
    assert_eq!(owner.stage.focused(), "close");
    assert_eq!(owner.after(SlintKey::Tab), "action-0");
    assert_eq!(owner.after(SlintKey::Tab), "action-1");
    assert_eq!(owner.after(SlintKey::Tab), "close");
    assert_eq!(owner.after(SlintKey::Backtab), "action-1");
    assert_eq!(owner.after(SlintKey::LeftArrow), "action-0");
    owner.stage.press(SlintKey::Return);
    let closed = NoticeClosed {
        open_settings: true,
    };
    assert_eq!(owner.closed(), [closed]);
}

#[test]
fn every_way_to_close_the_notice_counts_as_seen() {
    let ways: [(Close, bool); 7] = [
        (|stage| stage.click("OK"), false),
        (|stage| stage.click("Open Settings"), true),
        (|stage| stage.click("Close"), false),
        (|stage| stage.click_at(20.0, 580.0), false),
        (|stage| stage.press(SlintKey::Escape), false),
        (|stage| stage.press(SlintKey::Backspace), false),
        // The mouse's back button, on the scrim.
        (
            |stage| stage.click_with(PointerEventButton::Back, 20.0, 580.0),
            false,
        ),
    ];
    let mut owner = Owner::new();
    for (way, (close, open_settings)) in ways.into_iter().enumerate() {
        // As in a run of its own.
        owner.notice = Notice::new(false);
        assert!(owner.show_notice(), "way {way}");
        close(&owner.stage);
        assert_eq!(
            owner.closed(),
            [NoticeClosed { open_settings }],
            "way {way}"
        );
        assert_eq!(owner.stage.sheet_phases(), [Phase::Leaving], "way {way}");
        owner.stage.pass(300);
        assert!(!owner.show_notice(), "way {way}");
        assert_eq!(owner.stage.sheets(), [], "way {way}");
    }
}

fn find_role(stage: &Stage, label: &str, role: AccessibleRole) -> ElementHandle {
    ElementHandle::find_by_accessible_label(&stage.window, label)
        .find(|element| element.accessible_role() == Some(role))
        .unwrap_or_else(|| panic!("no element {label} with role {role:?}"))
}

#[test]
fn a_library_check_box_keeps_its_binding_across_a_failed_save() {
    use crate::data::{LibraryData, SourceKind, SourceTile};
    use crate::library::{LibraryIntent, LibraryPage};
    use crate::nav::Route;
    use koma_core::{SourceFolder, VPath};

    let stage = Stage::new();
    let strings = Rc::new(Strings::english());
    show_strings(&stage.window, &strings);
    let lib_page = Rc::new(RefCell::new(LibraryPage::new(1)));
    let lib_data = LibraryData {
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
    };
    lib_page.borrow_mut().data(lib_data.clone());
    let (lib_view, _) = lib_page.borrow_mut().show(&strings, None);
    show_library(&stage.window, &lib_view);
    let page_cb = lib_page.clone();
    let win_cb = stage.window.as_weak();
    let strings_cb = strings.clone();
    let intents = Rc::new(RefCell::new(Vec::new()));
    let intents_cb = intents.clone();
    ui::LibraryBridge::get(&stage.window).on_chosen(move |_, node| {
        if let Some(intent) = page_cb.borrow_mut().chosen(&node) {
            intents_cb.borrow_mut().push(intent);
        }
        if let Some(win) = win_cb.upgrade() {
            let (view, _) = page_cb.borrow_mut().show(&strings_cb, None);
            show_library(&win, &view);
        }
    });
    stage.bridge.update(|shell, now| {
        shell.open_tab(Tab::Files, now);
        shell.open_page(Route::Library, now);
    });
    stage.settle();
    stage.pass(300);

    let check = find_role(&stage, "Movies", AccessibleRole::Checkbox);
    assert_eq!(check.accessible_checked(), Some(false));
    check.invoke_accessible_default_action();
    stage.settle();
    assert_eq!(
        intents.take(),
        [LibraryIntent::IncludeFolder {
            folder: VPath::new(SourceId(1), "Movies").unwrap(),
            included: true,
        }]
    );
    // `show_library` replaces the list model, so re-query the rebuilt CheckBox element.
    assert_eq!(
        find_role(&stage, "Movies", AccessibleRole::Checkbox).accessible_checked(),
        Some(true)
    );

    // Simulate failed save: koma-store re-sends `included: false`.
    lib_page.borrow_mut().data(lib_data);
    let (after_revert, _) = lib_page.borrow_mut().show(&strings, None);
    show_library(&stage.window, &after_revert);
    stage.settle();
    assert_eq!(
        find_role(&stage, "Movies", AccessibleRole::Checkbox).accessible_checked(),
        Some(false)
    );
}

#[test]
fn the_settings_switch_keeps_its_binding_across_a_failed_save() {
    use crate::data::SettingsData;
    use crate::nav::Route;
    use crate::settings::{SettingsIntent, SettingsPage};

    let stage = Stage::new();
    let strings = Strings::english();
    show_strings(&stage.window, &strings);
    let settings = Rc::new(RefCell::new(SettingsPage::new()));
    settings.borrow_mut().data(SettingsData {
        offline: false,
        notice_seen: true,
    });
    show_settings(&stage.window, settings.borrow().view());
    let settings_cb = settings.clone();
    let win_cb = stage.window.as_weak();
    let toggles = Rc::new(RefCell::new(Vec::new()));
    let toggles_cb = toggles.clone();
    ui::SettingsBridge::get(&stage.window).on_offline_toggled(move |offline| {
        toggles_cb
            .borrow_mut()
            .push(settings_cb.borrow_mut().toggle_offline(offline));
        if let Some(win) = win_cb.upgrade() {
            show_settings(&win, settings_cb.borrow().view());
        }
    });
    stage.bridge.update(|shell, now| {
        shell.open_tab(Tab::Files, now);
        shell.open_page(Route::Settings, now);
    });
    stage.settle();
    stage.pass(300);

    let switch = find_role(&stage, "Offline mode", AccessibleRole::Switch);
    assert_eq!(switch.accessible_checked(), Some(false));
    switch.invoke_accessible_default_action();
    stage.settle();
    assert_eq!(toggles.take(), [SettingsIntent::OfflineMode(true)]);
    assert_eq!(switch.accessible_checked(), Some(true));

    // Simulate failed save: koma-store re-sends `offline: false`.
    settings.borrow_mut().data(SettingsData {
        offline: false,
        notice_seen: true,
    });
    show_settings(&stage.window, settings.borrow().view());
    stage.settle();
    assert_eq!(switch.accessible_checked(), Some(false));
}
