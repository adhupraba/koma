//! The view-model of the Add files sheet (UI spec §3.1).
#![forbid(unsafe_code)]

use std::fmt;
use std::time::Duration;

use crate::focus::Scope;
use crate::names::{on_one_line, shortened};
use crate::shell::Shell;
use crate::strings::Strings;

/// Sheet identifier passed to [`Shell::open_sheet`](crate::shell::Shell::open_sheet).
pub const ADD_FILES_SHEET: &str = "add-files";

/// What the Add files sheet asks the owner to do. Its `Debug` omits the name and path (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub enum AddFilesAction {
    /// Open the operating system folder picker.
    PickFolder,
    /// Add the confirmed local folder source.
    AddSource {
        /// Display name of the source.
        name: String,
        /// Path returned by the folder picker.
        root: String,
    },
}

impl fmt::Debug for AddFilesAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PickFolder => f.write_str("PickFolder"),
            Self::AddSource { .. } => f.write_str("AddSource"),
        }
    }
}

/// Which step of the Add files sheet is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddFilesStep {
    /// Choosing a source kind ("On this computer" -> Folder, or D27 fallback).
    Choose,
    /// Naming the chosen folder before adding it.
    Name,
}

/// Everything the Add files sheet draws. Its `Debug` omits the name and path (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct AddFilesView {
    /// Current step.
    pub step: AddFilesStep,
    /// Whether this system has a folder picker.
    pub can_pick: bool,
    /// Whether a folder picker dialog is currently open.
    pub picking: bool,
    /// Editable name text in step 2.
    pub name: String,
    /// Read-only path text in step 2.
    pub path: String,
    /// Whether the last submit failed because the name was empty.
    pub invalid_name: bool,
}

impl fmt::Debug for AddFilesView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AddFilesView")
            .field("step", &self.step)
            .field("can_pick", &self.can_pick)
            .field("picking", &self.picking)
            .field("invalid_name", &self.invalid_name)
            .finish_non_exhaustive()
    }
}

enum State {
    Closed,
    Choose {
        scope: Scope,
        picking: bool,
    },
    Name {
        scope: Scope,
        path: String,
        name: String,
        invalid: bool,
    },
}

/// The Add files sheet across one run of Koma.
pub struct AddFiles {
    can_pick: bool,
    state: State,
}

impl fmt::Debug for AddFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let open = !matches!(self.state, State::Closed);
        f.debug_struct("AddFiles")
            .field("can_pick", &self.can_pick)
            .field("open", &open)
            .finish_non_exhaustive()
    }
}

impl AddFiles {
    /// Creates a closed Add files sheet; `can_pick` says whether the platform has a folder picker.
    #[must_use]
    pub fn new(can_pick: bool) -> Self {
        Self {
            can_pick,
            state: State::Closed,
        }
    }

    /// Opens the sheet on the choose step. Returns `false` if it is already open.
    pub fn open(&mut self, shell: &mut Shell, now: Duration) -> bool {
        if !matches!(self.state, State::Closed) {
            return false;
        }
        let scope = shell.open_sheet(ADD_FILES_SHEET, now);
        self.state = State::Choose {
            scope,
            picking: false,
        };
        true
    }

    /// Resets when the sheet closed externally.
    pub fn closed(&mut self) {
        self.state = State::Closed;
    }

    /// Detects that the sheet closed without [`closed`](Self::closed) having been called.
    pub fn look(&mut self, shell: &Shell) {
        let scope = match self.state {
            State::Closed => return,
            State::Choose { scope, .. } | State::Name { scope, .. } => scope,
        };
        if !shell.sheet_is_open(scope) {
            self.closed();
        }
    }

    /// Starts the folder picker when open on the choose step, capable, and not already picking.
    pub fn choose_folder(&mut self) -> Option<AddFilesAction> {
        let State::Choose { picking, .. } = &mut self.state else {
            return None;
        };
        if !self.can_pick || *picking {
            return None;
        }
        *picking = true;
        Some(AddFilesAction::PickFolder)
    }

    /// Advances to the name step with the picked folder's path and default name.
    pub fn picked(&mut self, path: String, default_name: &str) {
        let State::Choose { scope, .. } = self.state else {
            return;
        };
        self.state = State::Name {
            scope,
            path,
            name: on_one_line(default_name),
            invalid: false,
        };
    }

    /// Clears the picking flag after the dialog was cancelled or failed.
    pub fn pick_cancelled(&mut self) {
        if let State::Choose { picking, .. } = &mut self.state {
            *picking = false;
        }
    }

    /// Updates the editable name text and clears the validation message once non-empty.
    pub fn set_name(&mut self, new_name: String) {
        if let State::Name { name, invalid, .. } = &mut self.state {
            *name = new_name;
            if *invalid && !name.trim().is_empty() {
                *invalid = false;
            }
        }
    }

    /// Validates the name, closes the sheet on success, and returns the add request.
    pub fn submit(&mut self, shell: &mut Shell, now: Duration) -> Option<AddFilesAction> {
        let State::Name {
            scope,
            path,
            name,
            invalid,
        } = &mut self.state
        else {
            return None;
        };
        let cleaned = on_one_line(name).trim().to_owned();
        if cleaned.is_empty() {
            *invalid = true;
            return None;
        }
        let scope = *scope;
        let root = std::mem::take(path);
        self.state = State::Closed;
        let _ = shell.close_sheet(scope, now);
        Some(AddFilesAction::AddSource {
            name: cleaned,
            root,
        })
    }

    /// Closes and resets the sheet when Cancel is pressed.
    pub fn cancel(&mut self, shell: &mut Shell, now: Duration) {
        let scope = match self.state {
            State::Closed => return,
            State::Choose { scope, .. } | State::Name { scope, .. } => scope,
        };
        self.state = State::Closed;
        let _ = shell.close_sheet(scope, now);
    }

    /// Current sheet state for the window.
    #[must_use]
    pub fn view(&self) -> AddFilesView {
        match &self.state {
            State::Closed => AddFilesView {
                step: AddFilesStep::Choose,
                can_pick: self.can_pick,
                picking: false,
                name: String::new(),
                path: String::new(),
                invalid_name: false,
            },
            State::Choose { picking, .. } => AddFilesView {
                step: AddFilesStep::Choose,
                can_pick: self.can_pick,
                picking: *picking,
                name: String::new(),
                path: String::new(),
                invalid_name: false,
            },
            State::Name {
                path,
                name,
                invalid,
                ..
            } => AddFilesView {
                step: AddFilesStep::Name,
                can_pick: self.can_pick,
                picking: false,
                name: name.clone(),
                path: on_one_line(path),
                invalid_name: *invalid,
            },
        }
    }
}

/// Formats the toast shown after a source named `name` is added.
#[must_use]
pub fn added_toast(name: &str, strings: &Strings) -> String {
    strings.format("toast-source-added", &[("name", shortened(name).into())])
}

#[cfg(test)]
mod tests;
