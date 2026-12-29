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
