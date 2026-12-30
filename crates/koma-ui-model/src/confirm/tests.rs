use super::*;
use crate::overlay::Timings;
use crate::pages;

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

fn remove(source: i64, name: &str) -> ConfirmPrompt {
    ConfirmPrompt::remove_source(SourceId(source), name, &Strings::english())
}

#[test]
fn removing_a_source_says_what_goes_and_what_stays() {
    let prompt = remove(7, "Travel drive");
    assert_eq!(prompt.title, "Remove Travel drive?");
    assert_eq!(
        prompt.consequence,
        "Its films and shows leave your library. The files on the drive are not touched, and Koma remembers what \
         you watched. Its favourite folders and your choice of folders are forgotten."
    );
    assert_eq!(prompt.action, "Remove");
    assert_eq!(prompt.kind, ConfirmKind::RemoveSource(SourceId(7)));
}

#[test]
fn refreshing_says_what_is_asked_for_again() {
    let prompt = ConfirmPrompt::refresh_details(&Strings::english());
    assert_eq!(prompt.title, "Refresh all metadata?");
    assert_eq!(
        prompt.consequence,
        "Koma asks again for the details of the films and shows it found online, and gets artwork that is missing \
         or new. What you see now stays until the answers arrive, and your watch history is kept."
    );
    assert_eq!(prompt.action, "Refresh");
    assert_eq!(prompt.kind, ConfirmKind::RefreshDetails);
}

#[test]
fn a_prompt_keeps_the_name_of_the_source_out_of_the_log() {
    let shown = format!("{:?}", remove(7, "Secret drive"));
    assert_eq!(
        shown,
        "ConfirmPrompt { kind: RemoveSource(SourceId(7)), .. }"
    );
}

#[test]
fn the_action_gives_the_kind_once_and_closes_the_sheet() {
    let (mut shell, mut confirm) = (shell(), Confirm::default());
    assert!(confirm.ask(&remove(5, "Attic disk"), &mut shell, ms(0)));
    assert_eq!(names(&shell), [CONFIRM_SHEET]);
    assert_eq!(
        confirm.acted(1, &mut shell, ms(10)),
        Some(ConfirmKind::RemoveSource(SourceId(5)))
    );
    assert_eq!(shell.overlays().top_sheet(), None);
    assert_eq!(confirm.acted(1, &mut shell, ms(20)), None);
}

#[test]
fn cancel_closes_the_sheet_and_gives_nothing() {
    for index in [0, 2] {
        let (mut shell, mut confirm) = (shell(), Confirm::default());
        assert!(confirm.ask(&remove(5, "Attic disk"), &mut shell, ms(0)));
        assert_eq!(confirm.acted(index, &mut shell, ms(10)), None);
        assert_eq!(shell.overlays().top_sheet(), None);
        assert_eq!(confirm.acted(1, &mut shell, ms(20)), None);
    }
}

#[test]
fn an_open_question_is_not_replaced() {
    let (mut shell, mut confirm) = (shell(), Confirm::default());
    assert!(confirm.ask(&remove(7, "Travel drive"), &mut shell, ms(0)));
    assert!(!confirm.ask(&remove(3, "Attic disk"), &mut shell, ms(10)));
    assert_eq!(names(&shell), [CONFIRM_SHEET]);
    assert_eq!(
        confirm.acted(1, &mut shell, ms(20)),
        Some(ConfirmKind::RemoveSource(SourceId(7)))
    );
    // The next one is taken while the old sheet is still on its way out.
    assert!(confirm.ask(&remove(3, "Attic disk"), &mut shell, ms(30)));
    assert_eq!(
        confirm.acted(1, &mut shell, ms(40)),
        Some(ConfirmKind::RemoveSource(SourceId(3)))
    );
}

#[test]
fn a_long_name_is_cut_so_that_the_question_stays_short() {
    let eighty = "abcdefgh".repeat(10);
    assert_eq!(shortened(&eighty), eighty);
    let longer = format!("{eighty}i");
    let cut = format!("{}…", &eighty[..79]);
    assert_eq!(shortened(&longer), cut);
    assert_eq!(remove(7, &longer).title, format!("Remove {cut}?"));
}

#[test]
fn a_name_is_cut_between_characters() {
    // Characters of two, three and four bytes: the limit counts them, not their bytes.
    let eighty = "é映🎬a".repeat(20);
    assert_eq!(shortened(&eighty), eighty);
    let kept: String = eighty.chars().take(79).collect();
    assert_eq!(shortened(&format!("{eighty}é")), format!("{kept}…"));
}

#[test]
fn a_name_cannot_break_the_title_into_lines_of_its_own() {
    let name = "a\nb\r\tc\u{2028}d\u{2029}e f";
    assert_eq!(shortened(name), "a b  c d e f");
}

/// The message that a sheet closed is lost: the sheet goes in the shell and `closed` is not called.
#[test]
fn a_lost_close_message_does_not_keep_the_next_question_away() {
    // While the sheet is on its way out, and after it has gone.
    for wait in [20, 1000] {
        let (mut shell, mut confirm) = (shell(), Confirm::default());
        assert!(confirm.ask(&remove(7, "Travel drive"), &mut shell, ms(0)));
        let top = shell.overlays().top_sheet().unwrap();
        shell.close_sheet(top, ms(10));
        shell.advance(ms(wait));
        assert!(confirm.ask(&remove(3, "Attic disk"), &mut shell, ms(wait)));
        assert_eq!(
            confirm.acted(1, &mut shell, ms(wait + 10)),
            Some(ConfirmKind::RemoveSource(SourceId(3)))
        );
    }
}

#[test]
fn a_sheet_that_closed_confirms_nothing_also_without_the_message() {
    let (mut shell, mut confirm) = (shell(), Confirm::default());
    assert!(confirm.ask(&remove(7, "Travel drive"), &mut shell, ms(0)));
    let top = shell.overlays().top_sheet().unwrap();
    shell.close_sheet(top, ms(10));
    assert_eq!(confirm.acted(1, &mut shell, ms(20)), None);
}

#[test]
fn a_closed_sheet_leaves_nothing_to_answer() {
    let (mut shell, mut confirm) = (shell(), Confirm::default());
    assert!(confirm.ask(&remove(7, "Travel drive"), &mut shell, ms(0)));
    confirm.closed();
    assert_eq!(confirm.acted(1, &mut shell, ms(10)), None);
    assert!(confirm.ask(&remove(3, "Attic disk"), &mut shell, ms(20)));
}
