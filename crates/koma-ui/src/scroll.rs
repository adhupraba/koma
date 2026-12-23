//! The bar at the side of what scrolls: where its thumb lies, and where a press or drag on it leads.

/// The lengths that a scroll bar follows from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    /// The height of the visible part.
    pub viewport: f32,
    /// The height of the whole content.
    pub content: f32,
    /// The height of the track, in which the thumb moves.
    pub track: f32,
    /// The thumb is at least this long, so that the pointer can hold it.
    pub least: f32,
}

impl Bar {
    /// The length of the thumb: the share of the content that shows.
    #[must_use]
    pub fn length(&self) -> f32 {
        let share = self.viewport / self.content * self.track;
        share.max(self.least).min(self.track)
    }

    /// Where the thumb starts in the track while the content is scrolled by `offset`.
    #[must_use]
    pub fn start(&self, offset: f32) -> f32 {
        part(offset, self.hidden()) * self.free()
    }

    /// The offset at which the thumb lies so that the pointer, at `place` in the track, holds it at `grip`.
    #[must_use]
    pub fn offset(&self, place: f32, grip: f32) -> f32 {
        part(place - grip, self.free()) * self.hidden()
    }

    /// How far the content can scroll.
    fn hidden(&self) -> f32 {
        self.content - self.viewport
    }

    /// How far the thumb can move.
    fn free(&self) -> f32 {
        self.track - self.length()
    }
}

/// Where in the thumb a press at `place` in the track holds it: where it was pressed, or, for a press beside it, in the
/// middle. The thumb then jumps to the pointer.
#[must_use]
pub fn grip(place: f32, start: f32, length: f32) -> f32 {
    let inside = place - start;
    if (0.0..=length).contains(&inside) {
        inside
    } else {
        length / 2.0
    }
}

/// How much of `whole` this is, from 0 to 1; 0 when there is no way to go.
fn part(length: f32, whole: f32) -> f32 {
    if whole > 0.0 {
        (length / whole).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Bar = Bar {
        viewport: 100.0,
        content: 400.0,
        track: 80.0,
        least: 10.0,
    };

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_thumb_shows_which_part_is_visible() {
        assert!(near(BAR.length(), 20.0));
        assert!(near(BAR.start(0.0), 0.0));
        assert!(near(BAR.start(150.0), 30.0));
        assert!(near(BAR.start(300.0), 60.0));
        // While the content is pulled past its ends.
        assert!(near(BAR.start(-50.0), 0.0));
        assert!(near(BAR.start(350.0), 60.0));
    }

    #[test]
    fn the_thumb_of_long_content_keeps_a_least_length_and_reaches_the_end() {
        let bar = Bar {
            content: 100_100.0,
            ..BAR
        };
        assert!(near(bar.length(), 10.0));
        assert!(near(bar.start(100_000.0), 70.0));
        assert!((bar.offset(75.0, 5.0) - 100_000.0).abs() < 0.1);
    }

    #[test]
    fn a_track_without_room_holds_a_thumb_that_cannot_move() {
        let bar = Bar { track: 8.0, ..BAR };
        assert!(near(bar.length(), 8.0));
        assert!(near(bar.start(300.0), 0.0));
        assert!(near(bar.offset(6.0, 2.0), 0.0));
    }

    #[test]
    fn the_content_follows_the_pointer_and_stops_at_its_ends() {
        assert!(near(BAR.offset(35.0, 5.0), 150.0));
        assert!(near(BAR.offset(-40.0, 5.0), 0.0));
        assert!(near(BAR.offset(200.0, 5.0), 300.0));
        let place = BAR.start(120.0) + 7.0;
        assert!(near(BAR.offset(place, 7.0), 120.0));
    }

    #[test]
    fn a_press_holds_the_thumb_where_it_is_or_brings_its_middle() {
        assert!(near(grip(37.0, 30.0, 20.0), 7.0));
        assert!(near(grip(30.0, 30.0, 20.0), 0.0));
        assert!(near(grip(50.0, 30.0, 20.0), 20.0));
        assert!(near(grip(29.0, 30.0, 20.0), 10.0));
        assert!(near(grip(51.0, 30.0, 20.0), 10.0));
    }
}
