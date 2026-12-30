//! The view-model of the Settings page (UI spec §2.8).
#![forbid(unsafe_code)]

use crate::data::SettingsData;

/// What the user changed on the Settings page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsIntent {
    /// Turn Offline mode on or off.
    OfflineMode(bool),
}

/// Everything the Settings page draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsView {
    /// Whether Offline mode is currently shown as on.
    pub offline: bool,
}

/// State of the Settings page (Metadata -> Offline mode).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SettingsPage {
    offline: bool,
}

impl SettingsPage {
    /// Creates a page starting in the default state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies stored settings from `koma-store`.
    pub fn data(&mut self, data: SettingsData) {
        self.offline = data.offline;
    }

    /// Optimistically flips Offline mode so a failed save that re-sends the old `SettingsData` resets the Slint
    /// `Switch` back.
    pub fn toggle_offline(&mut self, offline: bool) -> SettingsIntent {
        self.offline = offline;
        SettingsIntent::OfflineMode(offline)
    }

    /// Current settings state for the window.
    #[must_use]
    pub fn view(&self) -> SettingsView {
        SettingsView {
            offline: self.offline,
        }
    }
}

#[cfg(test)]
mod tests;
