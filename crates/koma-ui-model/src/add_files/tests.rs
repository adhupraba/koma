use std::time::Duration;

use super::*;
use crate::overlay::Timings;
use crate::pages;
use crate::strings::Strings;

fn shell() -> Shell {
    let timings = Timings {
        sheet: Duration::from_millis(260),
        menu: Duration::from_millis(140),
        toast: Duration::from_millis(200),
        toast_stay: Duration::from_secs(4),
        tooltip_delay: Duration::from_millis(600),
    };
    let pages = pages::Timings {
        nav: Duration::from_millis(240),
        tab: Duration::from_millis(300),
    };
    Shell::new(timings, pages)
}

#[test]
fn without_a_picker_the_sheet_says_so() {
    let mut shell = shell();
    let mut sheet = AddFiles::new(false);
    sheet.look(&shell); // Closed look is a no-op.
    assert!(sheet.open(&mut shell, Duration::ZERO));
    assert!(!sheet.open(&mut shell, Duration::ZERO));
    let view = sheet.view();
    assert_eq!(view.step, AddFilesStep::Choose);
    assert!(!view.can_pick);
    assert!(!view.picking);
    assert_eq!(sheet.choose_folder(), None);
    sheet.cancel(&mut shell, Duration::ZERO);
    assert!(shell.overlays().top_sheet().is_none());
    sheet.cancel(&mut shell, Duration::ZERO);
}

#[test]
fn an_empty_name_is_not_accepted() {
    let mut shell = shell();
    let mut sheet = AddFiles::new(true);
    assert_eq!(sheet.choose_folder(), None);
    assert_eq!(sheet.submit(&mut shell, Duration::ZERO), None);
    sheet.picked("/media/Films".to_owned(), "Films"); // Ignored while closed.
    sheet.pick_cancelled(); // Ignored while closed.
    sheet.set_name("Ignored".to_owned()); // Ignored while closed.
    assert!(sheet.open(&mut shell, Duration::ZERO));
    sheet.pick_cancelled(); // No-op while not picking.
    assert_eq!(sheet.choose_folder(), Some(AddFilesAction::PickFolder));
    // Double-click while picker is open does nothing.
    assert_eq!(sheet.choose_folder(), None);
    assert!(sheet.view().picking);

    sheet.pick_cancelled();
    assert!(!sheet.view().picking);
    assert_eq!(sheet.choose_folder(), Some(AddFilesAction::PickFolder));

    sheet.picked("/media/Films".to_owned(), "Films");
    assert_eq!(sheet.view().step, AddFilesStep::Name);
    assert_eq!(sheet.view().name, "Films");
    assert_eq!(sheet.view().path, "/media/Films");
    assert_eq!(sheet.choose_folder(), None);

    sheet.set_name("   \n\t ".to_owned());
    assert_eq!(sheet.submit(&mut shell, Duration::ZERO), None);
    assert!(sheet.view().invalid_name);
    // Still blank keeps invalid_name set.
    sheet.set_name("   ".to_owned());
    assert!(sheet.view().invalid_name);

    sheet.set_name("  My Films  ".to_owned());
    assert!(!sheet.view().invalid_name);
    let action = sheet.submit(&mut shell, Duration::ZERO);
    assert_eq!(
        action,
        Some(AddFilesAction::AddSource {
            name: "My Films".to_owned(),
            root: "/media/Films".to_owned(),
        })
    );
    assert!(shell.overlays().top_sheet().is_none());
    assert_eq!(
        added_toast("My Films", &Strings::english()),
        "My Films added. Looking for videos."
    );
}

#[test]
fn look_resets_when_sheet_closed_externally() {
    let mut shell = shell();
    let mut sheet = AddFiles::new(true);
    assert!(sheet.open(&mut shell, Duration::ZERO));
    let scope = shell.overlays().top_sheet().unwrap();
    let _ = shell.close_sheet(scope, Duration::ZERO);
    sheet.look(&shell);
    assert!(sheet.open(&mut shell, Duration::from_millis(300)));
    sheet.picked("/secret/path".to_owned(), "SecretName");
    sheet.look(&shell); // Still open in Name step.
    sheet.pick_cancelled(); // Ignored while in Name step.
    let view = sheet.view();
    let action = AddFilesAction::AddSource {
        name: "SecretName".to_owned(),
        root: "/secret/path".to_owned(),
    };
    let closed_dbg = format!("{:?}", AddFiles::new(false));
    assert!(closed_dbg.contains("open: false"), "{closed_dbg}");
    let open_dbg = format!("{sheet:?}");
    assert!(open_dbg.contains("open: true"), "{open_dbg}");
    let view_dbg = format!("{view:?}");
    assert!(view_dbg.contains("AddFilesView"), "{view_dbg}");
    let add_dbg = format!("{action:?}");
    assert!(add_dbg.contains("AddSource"), "{add_dbg}");
    let pick_dbg = format!("{:?}", AddFilesAction::PickFolder);
    assert!(pick_dbg.contains("PickFolder"), "{pick_dbg}");
    for text in [open_dbg, closed_dbg, view_dbg, add_dbg, pick_dbg] {
        assert!(!text.contains("SecretName"), "{text}");
        assert!(!text.contains("/secret/path"), "{text}");
    }
    // Cancel from the Name step closes and resets the sheet.
    sheet.cancel(&mut shell, Duration::from_millis(300));
    assert_eq!(sheet.view().step, AddFilesStep::Choose);
    assert!(shell.overlays().top_sheet().is_none());
    // External close resets via `closed()`.
    assert!(sheet.open(&mut shell, Duration::from_millis(600)));
    sheet.closed();
    assert_eq!(sheet.view().step, AddFilesStep::Choose);
}
