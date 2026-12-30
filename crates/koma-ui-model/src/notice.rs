//! The notice of the first start (UI spec §3): when it comes, and what closing it means.
#![forbid(unsafe_code)]

use std::time::Duration;

use crate::focus::Scope;
use crate::shell::Shell;

/// Sheet identifier passed to [`Shell::open_sheet`](crate::shell::Shell::open_sheet).
pub const NOTICE_SHEET: &str = "notice";

/// The notice was closed, in whatever way: it counts as seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoticeClosed {
    /// Whether Settings is to open now.
    pub open_settings: bool,
}

/// Where the notice is in one run of Koma.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Due,
    Up(Scope),
    Seen,
}

/// The notice during one run of Koma. Once closed it does not come back, also while the setting is still being saved.
#[derive(Debug)]
pub struct Notice(State);

impl Notice {
    /// `seen` is whether it was closed in an earlier run.
    #[must_use]
    pub fn new(seen: bool) -> Self {
        Self(if seen { State::Seen } else { State::Due })
    }

    /// Opens the notice if it is due and no other sheet is open, and says whether it did. The caller asks again after a
    /// sheet closed. A sheet on its way out is not open.
    pub fn show_if_due(&mut self, shell: &mut Shell, now: Duration) -> bool {
        let due = self.0 == State::Due && shell.overlays().top_sheet().is_none();
        if due {
            self.0 = State::Up(shell.open_sheet(NOTICE_SHEET, now));
        }
        due
    }

    /// A button at the foot of the sheet was chosen: 0 is Open Settings, 1 OK. Both close the sheet.
    pub fn acted(
        &mut self,
        index: usize,
        shell: &mut Shell,
        now: Duration,
    ) -> Option<NoticeClosed> {
        let State::Up(scope) = self.0 else {
            return None;
        };
        self.0 = State::Seen;
        // The event is for a sheet that the user closed.
        let _ = shell.close_sheet(scope, now);
        Some(NoticeClosed {
            open_settings: index == 0,
        })
    }

    /// Finds out that the sheet closed although [`closed`](Self::closed) was never called, and tells it once. The
    /// owner looks at each of its turns: no request goes out before the notice was closed.
    pub fn look(&mut self, shell: &Shell) -> Option<NoticeClosed> {
        match self.0 {
            State::Up(scope) if !shell.sheet_is_open(scope) => self.closed(),
            _ => None,
        }
    }

    /// The sheet closed in another way ([`Event::SheetClosed`](crate::shell::Event::SheetClosed)).
    pub fn closed(&mut self) -> Option<NoticeClosed> {
        let State::Up(_) = self.0 else {
            return None;
        };
        self.0 = State::Seen;
        Some(NoticeClosed {
            open_settings: false,
        })
    }
}

#[cfg(test)]
mod tests;
