//! Flat adapters connecting the Library page, Add files sheet and Settings page view-models to Slint.
#![forbid(unsafe_code)]

use slint::{Global, ModelRc, VecModel};

use crate::add_files::{AddFilesStep, AddFilesView};
use crate::library::LibraryView;
use crate::settings::SettingsView;
use crate::ui;

/// Fills the Library page bridge from `view`.
pub fn show_library(window: &ui::AppWindow, view: &LibraryView) {
    let groups: Vec<ui::LibraryGroupCell> = view
        .groups
        .iter()
        .map(|group| ui::LibraryGroupCell {
            name: group.name.as_str().into(),
            folders: ModelRc::new(VecModel::from(
                group
                    .folders
                    .iter()
                    .map(|folder| ui::LibraryFolderCell {
                        node: folder.node.as_str().into(),
                        name: folder.name.as_str().into(),
                        included: folder.included,
                    })
                    .collect::<Vec<_>>(),
            )),
        })
        .collect();
    ui::LibraryBridge::get(window).set_library(ui::LibraryState {
        updated: view.updated.as_str().into(),
        films: view.films.as_str().into(),
        episodes: view.episodes.as_str().into(),
        others: view.others.as_str().into(),
        review: view.review.as_str().into(),
        show_review: view.show_review,
        scanning: view.scanning,
        groups: ModelRc::new(VecModel::from(groups)),
    });
}

/// Fills the Add files sheet bridge from `view`.
pub fn show_add_files(window: &ui::AppWindow, view: &AddFilesView) {
    let bridge = ui::AddFilesBridge::get(window);
    bridge.set_step(i32::from(view.step == AddFilesStep::Name));
    bridge.set_can_pick(view.can_pick);
    bridge.set_picking(view.picking);
    bridge.set_name(view.name.as_str().into());
    bridge.set_path(view.path.as_str().into());
    bridge.set_invalid_name(view.invalid_name);
}

/// Fills the Settings page bridge from `view`.
pub fn show_settings(window: &ui::AppWindow, view: SettingsView) {
    ui::SettingsBridge::get(window).set_offline(view.offline);
}
