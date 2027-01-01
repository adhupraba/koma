//! The player over the page, with a still picture in place of the video: `--player PICTURE` opens it at the start, to
//! compare it with the mock-up's `player-basic`.

use crate::bind::Bridge;
use crate::player::PlayerView;
use crate::shell::Event;
use slint::Image;
use std::cell::RefCell;
use std::path::Path;

/// What the player shows.
#[derive(Default)]
pub struct Demo(RefCell<Option<PlayerView>>);

impl Demo {
    /// Opens the player over this picture.
    pub fn open(&self, bridge: &Bridge, picture: &Path) {
        let view = PlayerView {
            title: "The Lantern Keeper".to_owned(),
            line: "2024, Drama, Mystery".to_owned(),
            controls: true,
            ..PlayerView::default()
        };
        bridge.show_video(Image::load_from_path(picture).ok());
        bridge.show_player(Some(&view));
        *self.0.borrow_mut() = Some(view);
    }

    /// Play/pause and Back; other events are not the player's.
    pub fn follow(&self, bridge: &Bridge, event: &Event) {
        let mut view = self.0.borrow_mut();
        match (event, view.as_mut()) {
            (Event::Player(_), Some(view)) => {
                view.paused = !view.paused;
                bridge.show_player(Some(view));
            }
            (Event::ClosePlayer, Some(_)) => {
                bridge.show_player(None);
                *view = None;
            }
            _ => {}
        }
    }
}
