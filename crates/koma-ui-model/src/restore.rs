//! Pure view-model for the database recovery sheet shown when `user.db` is damaged or missing
//! with backups (step 11 design §4.5, UI spec §3).
#![forbid(unsafe_code)]

use std::time::{SystemTime, UNIX_EPOCH};

use crate::strings::Strings;

/// Sheet identifier passed to [`Shell::open_sheet`](crate::shell::Shell::open_sheet).
pub const RESTORE_SHEET: &str = "restore";

/// Why `user.db` cannot be used as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreCause {
    /// The file is damaged or belongs to another program.
    Damaged,
    /// The file is missing or empty, and backups exist.
    Missing,
}

/// Action chosen by the user on the database recovery sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreChoice {
    /// Restore the newest usable backup.
    Restore,
    /// Start with a new, empty `user.db`.
    StartEmpty,
    /// Quit without changing anything.
    Quit,
}

/// Input state describing the recovery question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestorePrompt {
    /// What happened to `user.db`.
    pub cause: RestoreCause,
    /// Whether a usable backup can be restored.
    pub can_restore: bool,
}

/// One button at the foot of the database recovery sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreActionView {
    /// Localized button label.
    pub label: String,
    /// `true` for the primary action button, `false` for ghost buttons.
    pub primary: bool,
}

/// Ready-to-render content for the database recovery sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreView {
    /// Sheet title.
    pub title: String,
    /// Plain-language explanation of the situation and options.
    pub body: String,
    /// Buttons in display order from left to right.
    pub actions: Vec<RestoreActionView>,
}

impl RestorePrompt {
    /// Builds the localized sheet content for this prompt.
    #[must_use]
    pub fn view(&self, strings: &Strings) -> RestoreView {
        let (title_key, body_key) = match (self.cause, self.can_restore) {
            (RestoreCause::Damaged, true) => ("restore-damaged-title", "restore-damaged-body"),
            (RestoreCause::Damaged, false) => {
                ("restore-damaged-title", "restore-damaged-no-backup-body")
            }
            (RestoreCause::Missing, true) => ("restore-missing-title", "restore-missing-body"),
            (RestoreCause::Missing, false) => {
                ("restore-missing-title", "restore-missing-no-backup-body")
            }
        };
        let mut actions = vec![
            RestoreActionView {
                label: strings.text("restore-action-quit"),
                primary: false,
            },
            RestoreActionView {
                label: strings.text("restore-action-empty"),
                primary: false,
            },
        ];
        if self.can_restore {
            actions.push(RestoreActionView {
                label: strings.text("restore-action-restore"),
                primary: true,
            });
        }
        RestoreView {
            title: strings.text(title_key),
            body: strings.text(body_key),
            actions,
        }
    }

    /// Maps a button index from [`RestoreView::actions`] back to the user's choice.
    #[must_use]
    pub fn choice_for_action(&self, index: usize) -> RestoreChoice {
        match index {
            1 => RestoreChoice::StartEmpty,
            2 if self.can_restore => RestoreChoice::Restore,
            _ => RestoreChoice::Quit,
        }
    }
}

/// Formats `time` as a UTC calendar date `YYYY-MM-DD`, clamping pre-epoch times to `1970-01-01`.
#[must_use]
pub fn format_utc_date(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let days = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Formats `time` as a UTC timestamp `YYYY-MM-DD HH:MM UTC`, clamping pre-epoch times to `1970-01-01 00:00 UTC`.
#[must_use]
pub fn format_utc_datetime(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let days = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX);
    let (year, month, day) = civil_from_days(days);
    let hour = (seconds % 86_400) / 3_600;
    let minute = (seconds % 3_600) / 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Formats the toast shown after restoring backup `number` made at `made`.
#[must_use]
pub fn format_restored_toast(strings: &Strings, number: u32, made: SystemTime) -> String {
    let date = format_utc_date(made);
    strings.format(
        "restore-done",
        &[("number", number.into()), ("date", date.into())],
    )
}

/// Howard Hinnant's civil-from-days algorithm: converts days since 1970-01-01 to `(year, month, day)`.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days.saturating_add(719_468);
    let era = shifted.div_euclid(146_097);
    let doe = shifted.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (
        year,
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

#[cfg(test)]
mod tests;
