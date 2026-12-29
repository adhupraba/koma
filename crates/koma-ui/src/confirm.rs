//! The sheet that asks before something is done (UI spec §3): the question, and what the answer belongs to.
#![forbid(unsafe_code)]

use std::fmt;
use std::time::Duration;

use koma_core::SourceId;

use crate::focus::Scope;
use crate::shell::Shell;
use crate::strings::Strings;

/// Sheet identifier passed to [`Shell::open_sheet`](crate::shell::Shell::open_sheet).
pub const CONFIRM_SHEET: &str = "confirm";

/// What is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    /// Taking this source out of the library.
    RemoveSource(SourceId),
    /// Asking the providers again for all details.
    RefreshDetails,
}

/// The most characters of a source's name that a question shows. The title stays above what scrolls, so an endless name
/// would push the buttons off the sheet.
const NAME_LIMIT: usize = 80;

/// A name as a question shows it: on one line, and cut after [`NAME_LIMIT`] characters.
fn shortened(name: &str) -> String {
    let breaks =
        |character: char| character.is_control() || matches!(character, '\u{2028}' | '\u{2029}');
    let name = name.replace(breaks, " ");
    if name.chars().nth(NAME_LIMIT).is_none() {
        return name;
    }
    name.chars().take(NAME_LIMIT - 1).chain(['…']).collect()
}

/// A question, ready to show.
#[derive(Clone, PartialEq, Eq)]
pub struct ConfirmPrompt {
    /// The question.
    pub title: String,
    /// What happens when it is answered with the action.
    pub consequence: String,
    /// What the button that does it is called.
    pub action: String,
    /// What is asked about.
    pub kind: ConfirmKind,
}

impl ConfirmPrompt {
    /// Asks whether the source that is called `name` is to be removed.
    #[must_use]
    pub fn remove_source(source: SourceId, name: &str, strings: &Strings) -> Self {
        Self {
            title: strings.format("confirm-remove-title", &[("name", shortened(name).into())]),
            consequence: strings.text("confirm-remove-consequence"),
            action: strings.text("confirm-remove-action"),
            kind: ConfirmKind::RemoveSource(source),
        }
    }

    /// Asks whether all details are to be refreshed.
    #[must_use]
    pub fn refresh_details(strings: &Strings) -> Self {
        Self {
            title: strings.text("confirm-refresh-title"),
            consequence: strings.text("confirm-refresh-consequence"),
            action: strings.text("confirm-refresh-action"),
            kind: ConfirmKind::RefreshDetails,
        }
    }
}

impl fmt::Debug for ConfirmPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConfirmPrompt")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The confirm sheet that is open, if one is. It remembers what was asked, so that an answer belongs to the question on
/// the screen and not to what the owner means to ask next.
#[derive(Debug, Default)]
pub struct Confirm {
    shown: Option<(Scope, ConfirmKind)>,
}

impl Confirm {
    /// Opens the sheet for `prompt` and gives true; the caller then fills it with `bind::show_confirm`. While a question
    /// is open it gives false and changes nothing. A sheet that closed does not count, also if [`closed`](Self::closed)
    /// was never called.
    #[must_use]
    pub fn ask(&mut self, prompt: &ConfirmPrompt, shell: &mut Shell, now: Duration) -> bool {
        if self
            .shown
            .is_some_and(|(scope, _)| shell.sheet_is_open(scope))
        {
            return false;
        }
        let scope = shell.open_sheet(CONFIRM_SHEET, now);
        self.shown = Some((scope, prompt.kind));
        true
    }

    /// A button at the foot of the sheet was chosen: 0 is Cancel, 1 the action. Both close the sheet. Gives what was
    /// shown if the action was chosen, and nothing once the question is answered or its sheet has closed.
    pub fn acted(&mut self, index: usize, shell: &mut Shell, now: Duration) -> Option<ConfirmKind> {
        let (scope, kind) = self.shown.take()?;
        // A sheet that closed meanwhile was cancelled, also if nobody said so.
        let open = shell.sheet_is_open(scope);
        // The event is for a sheet that the user closed.
        let _ = shell.close_sheet(scope, now);
        (open && index == 1).then_some(kind)
    }

    /// The sheet closed in another way ([`Event::SheetClosed`](crate::shell::Event::SheetClosed)): that is Cancel.
    pub fn closed(&mut self) {
        self.shown = None;
    }
}

#[cfg(test)]
mod tests;
