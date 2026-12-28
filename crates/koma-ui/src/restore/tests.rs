use std::time::Duration;

use super::*;

#[test]
fn damaged_prompt_with_backup_shows_three_actions() {
    let strings = Strings::english();
    let prompt = RestorePrompt {
        cause: RestoreCause::Damaged,
        can_restore: true,
    };
    let view = prompt.view(&strings);
    assert_eq!(view.title, "Your Koma data is damaged");
    assert!(view.body.contains("restore the newest backup"));
    assert_eq!(
        view.actions,
        [
            RestoreActionView {
                label: "Quit".to_owned(),
                primary: false,
            },
            RestoreActionView {
                label: "Start empty".to_owned(),
                primary: false,
            },
            RestoreActionView {
                label: "Restore backup".to_owned(),
                primary: true,
            },
        ]
    );
    assert_eq!(prompt.choice_for_action(0), RestoreChoice::Quit);
    assert_eq!(prompt.choice_for_action(1), RestoreChoice::StartEmpty);
    assert_eq!(prompt.choice_for_action(2), RestoreChoice::Restore);
    assert_eq!(prompt.choice_for_action(9), RestoreChoice::Quit);
}

#[test]
fn prompts_without_backup_omit_restore_and_map_index_two_to_quit() {
    let strings = Strings::english();
    for (cause, title, body_part) in [
        (
            RestoreCause::Damaged,
            "Your Koma data is damaged",
            "no usable backup was found",
        ),
        (
            RestoreCause::Missing,
            "Your Koma data is missing",
            "no usable backup was found",
        ),
    ] {
        let prompt = RestorePrompt {
            cause,
            can_restore: false,
        };
        let view = prompt.view(&strings);
        assert_eq!(view.title, title);
        assert!(view.body.contains(body_part));
        assert_eq!(view.actions.len(), 2);
        assert_eq!(prompt.choice_for_action(0), RestoreChoice::Quit);
        assert_eq!(prompt.choice_for_action(1), RestoreChoice::StartEmpty);
        assert_eq!(prompt.choice_for_action(2), RestoreChoice::Quit);
    }
}

#[test]
fn missing_prompt_with_backup_uses_missing_copy() {
    let strings = Strings::english();
    let prompt = RestorePrompt {
        cause: RestoreCause::Missing,
        can_restore: true,
    };
    let view = prompt.view(&strings);
    assert_eq!(view.title, "Your Koma data is missing");
    assert!(view.body.contains("backup is available"));
    assert_eq!(view.actions.len(), 3);
}

#[test]
fn formats_utc_dates_across_epoch_leap_year_and_year_rollover() {
    let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
    assert_eq!(
        format_utc_date(UNIX_EPOCH - Duration::from_secs(5)),
        "1970-01-01"
    );
    assert_eq!(format_utc_date(at(0)), "1970-01-01");
    assert_eq!(format_utc_date(at(951_782_400)), "2000-02-29");
    assert_eq!(format_utc_date(at(951_868_800)), "2000-03-01");
    assert_eq!(format_utc_date(at(1_709_164_800)), "2024-02-29");
    assert_eq!(format_utc_date(at(1_709_251_199)), "2024-02-29");
    assert_eq!(format_utc_date(at(1_709_251_200)), "2024-03-01");
    assert_eq!(format_utc_date(at(1_735_689_599)), "2024-12-31");
    assert_eq!(format_utc_date(at(1_735_689_600)), "2025-01-01");
    assert_eq!(format_utc_date(at(1_798_416_000)), "2026-12-28");
    assert_eq!(format_utc_date(at(4_107_456_000)), "2100-02-28");
    assert_eq!(format_utc_date(at(4_107_542_400)), "2100-03-01");
}

#[test]
fn formats_restored_toast_message() {
    let strings = Strings::english();
    let made = UNIX_EPOCH + Duration::from_hours(499_560);
    assert_eq!(
        format_restored_toast(&strings, 3, made),
        "Restored backup 3 from 2026-12-28."
    );
}
