use super::*;
use crate::overlay::Timings;
use crate::pages;
use crate::restore::RESTORE_SHEET;

fn shell() -> Shell {
    let timings = Timings {
        sheet: ms(260),
        menu: ms(140),
        toast: ms(200),
        toast_stay: ms(4000),
        tooltip_delay: ms(600),
    };
    let pages = pages::Timings {
        nav: ms(240),
        tab: ms(300),
    };
    Shell::new(timings, pages)
}

const fn ms(time: u64) -> Duration {
    Duration::from_millis(time)
}

/// The names of the sheets that are there, from the bottom to the top.
fn names(shell: &Shell) -> Vec<String> {
    shell.sheets().into_iter().map(|sheet| sheet.name).collect()
}

#[test]
fn a_seen_notice_is_not_shown() {
    let (mut shell, mut notice) = (shell(), Notice::new(true));
    assert!(!notice.show_if_due(&mut shell, ms(0)));
    assert_eq!(names(&shell), [""; 0]);
    assert_eq!(notice.closed(), None);
    assert_eq!(notice.acted(0, &mut shell, ms(0)), None);
}

#[test]
fn the_notice_waits_for_the_recovery_sheet() {
    let (mut shell, mut notice) = (shell(), Notice::new(false));
    let recovery = shell.open_sheet(RESTORE_SHEET, ms(0));
    assert!(!notice.show_if_due(&mut shell, ms(0)));
    assert_eq!(names(&shell), [RESTORE_SHEET]);
    // Closing that sheet does not close a notice that never came.
    assert_eq!(notice.closed(), None);
    shell.close_sheet(recovery, ms(10));
    // It may come while the other sheet is still on its way out.
    assert!(notice.show_if_due(&mut shell, ms(10)));
    assert_eq!(names(&shell), [RESTORE_SHEET, NOTICE_SHEET]);
}

#[test]
fn a_notice_that_is_up_is_not_opened_again() {
    let (mut shell, mut notice) = (shell(), Notice::new(false));
    assert!(notice.show_if_due(&mut shell, ms(0)));
    assert!(!notice.show_if_due(&mut shell, ms(0)));
    assert_eq!(names(&shell), [NOTICE_SHEET]);
}

/// The message that the sheet closed is lost: the sheet goes in the shell and `closed` is not called.
#[test]
fn a_lost_close_message_is_made_up_for_by_the_next_look() {
    // While the sheet is on its way out, and after it has gone.
    for wait in [20, 1000] {
        let (mut shell, mut notice) = (shell(), Notice::new(false));
        assert!(notice.show_if_due(&mut shell, ms(0)));
        assert_eq!(notice.look(&shell), None, "it is up");
        let top = shell.overlays().top_sheet().unwrap();
        shell.close_sheet(top, ms(10));
        shell.advance(ms(wait));
        let closed = NoticeClosed {
            open_settings: false,
        };
        assert_eq!(notice.look(&shell), Some(closed));
        assert_eq!(notice.look(&shell), None);
        // The message that comes late tells nothing twice.
        assert_eq!(notice.closed(), None);
        assert!(!notice.show_if_due(&mut shell, ms(wait)));
    }
}

#[test]
fn a_look_tells_nothing_of_a_notice_that_never_came() {
    let shell = shell();
    for seen in [false, true] {
        assert_eq!(Notice::new(seen).look(&shell), None);
    }
}

#[test]
fn each_button_closes_the_notice_and_only_open_settings_opens_settings() {
    for (index, open_settings) in [(0, true), (1, false)] {
        let (mut shell, mut notice) = (shell(), Notice::new(false));
        assert!(notice.show_if_due(&mut shell, ms(0)));
        assert_eq!(
            notice.acted(index, &mut shell, ms(10)),
            Some(NoticeClosed { open_settings })
        );
        assert_eq!(shell.overlays().top_sheet(), None);
        assert_eq!(notice.acted(index, &mut shell, ms(20)), None);
        assert_eq!(notice.closed(), None);
        assert!(!notice.show_if_due(&mut shell, ms(1000)));
    }
}

#[test]
fn closing_the_notice_opens_nothing() {
    let (mut shell, mut notice) = (shell(), Notice::new(false));
    assert!(notice.show_if_due(&mut shell, ms(0)));
    let closed = NoticeClosed {
        open_settings: false,
    };
    assert_eq!(notice.closed(), Some(closed));
    assert_eq!(notice.closed(), None);
    assert!(!notice.show_if_due(&mut shell, ms(1000)));
}
