//! The player screen: what it shows, and what it reports to the shell's owner.
#![forbid(unsafe_code)]

use super::Bridge;
use crate::focus::PLAYER;
use crate::input::{Command, PlayerKey};
use crate::player::PlayerView;
use crate::shell::Event;
use crate::ui;
use slint::{Global, Image, SharedString};

impl Bridge {
    /// Back asks the shell, as the Esc key does; play/pause is the key of the player. `PlayerBridge.moved` is left to the
    /// owner.
    pub(super) fn connect_player(&self, window: &ui::AppWindow) {
        let player = ui::PlayerBridge::get(window);
        player.set_scope(PLAYER.0);
        let bridge = self.clone();
        player.on_back(move || bridge.change(|shell, now| shell.command(Command::Back, now).1));
        let bridge = self.clone();
        player.on_toggle(move || (bridge.0.events)(Event::Player(PlayerKey::Toggle)));
    }

    /// Opens the player with this view, or shows another one in it; `None` closes it. The texts stay while it slides out,
    /// and so does the picture until [`show_video`](Self::show_video) takes it away.
    pub fn show_player(&self, view: Option<&PlayerView>) {
        let Some(window) = self.0.window.upgrade() else {
            return;
        };
        let player = ui::PlayerBridge::get(&window);
        let hidden = view.is_some_and(|view| !view.controls);
        // Asked before the view is set.
        let hides = hidden && player.get_controls();
        if let Some(view) = view {
            player.set_title(view.title.as_str().into());
            player.set_line(view.line.as_str().into());
            player.set_paused(view.paused);
            player.set_controls(view.controls);
            player.set_busy(view.busy);
        }
        player.set_open(view.is_some());
        ui::WindowBridge::get(&window).set_buttons_hidden(hidden);
        self.update(|shell, _| {
            if view.is_some() {
                shell.open_player();
            } else {
                shell.close_player();
            }
            if hides {
                shell.player_controls_hid();
            }
        });
    }

    /// The video picture, the size of the window; `None` leaves the screen black.
    pub fn show_video(&self, picture: Option<Image>) {
        if let Some(window) = self.0.window.upgrade() {
            let player = ui::PlayerBridge::get(&window);
            player.set_has_picture(picture.is_some());
            player.set_picture(picture.unwrap_or_default());
        }
    }
}

/// The texts of the player in the `Strings` global.
pub(super) fn show_strings(global: &ui::Strings<'_>, text: &dyn Fn(&str) -> SharedString) {
    global.set_player_play(text("player-play"));
    global.set_player_pause(text("player-pause"));
    global.set_player_loading(text("player-loading"));
    global.set_toast_cannot_play(text("toast-cannot-play"));
}
