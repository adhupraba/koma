//! Where menus and tooltips go in the window. `margin` is the space between an overlay and its anchor, and the least
//! space to the window's edges: the token `Space.overlay-gap`.

use super::super::focus::{Point, Rect, Size};

/// The edge of the anchor that a menu lines up with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// The menu starts at the anchor's left edge.
    Left,
    /// The menu ends at the anchor's right edge, as for buttons at the right of the window.
    Right,
}

/// The top left corner of a menu: below its anchor, or above it when there is no room below, or where more room is
/// when there is not enough on either side. It stays clear of the window's edges, even where it has to cover its
/// anchor. `size` is that of the panel, which is never higher than the window has room for: a longer menu scrolls.
#[must_use]
pub fn menu(anchor: Rect, align: Align, size: Size, window: Size, margin: f32) -> Point {
    let x = match align {
        Align::Left => anchor.x,
        Align::Right => anchor.right() - size.width,
    };
    place(x, anchor, size, window, margin)
}

/// The top left corner of a tooltip: centred below its button, or above it when there is no room below, and clear of
/// the window's edges.
#[must_use]
pub fn tooltip(anchor: Rect, size: Size, window: Size, margin: f32) -> Point {
    let x = anchor.centre().x - size.width / 2.0;
    place(x, anchor, size, window, margin)
}

fn place(x: f32, anchor: Rect, size: Size, window: Size, margin: f32) -> Point {
    let below = window.height - anchor.bottom();
    let needed = size.height + 2.0 * margin;
    let y = if below >= needed || below >= anchor.y {
        anchor.bottom() + margin
    } else {
        anchor.y - margin - size.height
    };
    Point {
        x: inside(x, size.width, window.width, margin),
        y: inside(y, size.height, window.height, margin),
    }
}

/// Moves a start so that the length fits between the margins; the start counts more than the end.
fn inside(start: f32, length: f32, window: f32, margin: f32) -> f32 {
    start.min(window - length - margin).max(margin)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARGIN: f32 = 8.0;

    const WINDOW: Size = Size {
        width: 960.0,
        height: 600.0,
    };
    const MENU: Size = Size {
        width: 240.0,
        height: 200.0,
    };
    const TIP: Size = Size {
        width: 80.0,
        height: 30.0,
    };

    /// A button of 40 by 40.
    fn button(x: f32, y: f32) -> Rect {
        Rect {
            x,
            y,
            width: 40.0,
            height: 40.0,
        }
    }

    fn at(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    #[test]
    fn a_menu_opens_below_at_either_edge_of_its_anchor() {
        let anchor = button(400.0, 100.0);
        assert_eq!(
            menu(anchor, Align::Left, MENU, WINDOW, MARGIN),
            at(400.0, 148.0)
        );
        assert_eq!(
            menu(anchor, Align::Right, MENU, WINDOW, MARGIN),
            at(200.0, 148.0)
        );
    }

    #[test]
    fn a_menu_opens_above_when_there_is_no_room_below() {
        // Below the button at 344 there are 216 px: 200 for the menu and 8 on each side of it.
        assert_eq!(
            menu(button(400.0, 344.0), Align::Left, MENU, WINDOW, MARGIN),
            at(400.0, 392.0)
        );
        assert_eq!(
            menu(button(400.0, 345.0), Align::Left, MENU, WINDOW, MARGIN),
            at(400.0, 137.0)
        );
    }

    #[test]
    fn a_menu_that_fits_on_neither_side_takes_the_taller_one() {
        let tall = Size {
            width: 240.0,
            height: 400.0,
        };
        // 260 px above, 300 below.
        assert_eq!(
            menu(button(400.0, 260.0), Align::Left, tall, WINDOW, MARGIN),
            at(400.0, 192.0)
        );
        // 300 px above, 260 below.
        assert_eq!(
            menu(button(400.0, 300.0), Align::Left, tall, WINDOW, MARGIN),
            at(400.0, 8.0)
        );
        // 280 px on both sides: below.
        assert_eq!(
            menu(button(400.0, 280.0), Align::Left, tall, WINDOW, MARGIN),
            at(400.0, 192.0)
        );
        // Exactly enough above, less below.
        assert_eq!(
            menu(button(400.0, 416.0), Align::Left, tall, WINDOW, MARGIN),
            at(400.0, 8.0)
        );
        // Exactly enough below: 416 px, for 400 and 8 on each side. The 144 px above do not matter.
        assert_eq!(
            menu(button(400.0, 144.0), Align::Left, tall, WINDOW, MARGIN),
            at(400.0, 192.0)
        );
    }

    #[test]
    fn a_menu_above_is_chosen_only_with_enough_room_or_more_than_below() {
        // 346 px needed: 345 below is one too few, but still more than the 215 above.
        let tall = Size {
            width: 240.0,
            height: 330.0,
        };
        assert_eq!(
            menu(button(400.0, 215.0), Align::Left, tall, WINDOW, MARGIN),
            at(400.0, 262.0)
        );
        // A flat window: 216 above is enough, 100 below is not.
        let window = Size {
            width: 960.0,
            height: 356.0,
        };
        assert_eq!(
            menu(button(400.0, 216.0), Align::Left, MENU, window, MARGIN),
            at(400.0, 8.0)
        );
    }

    #[test]
    fn a_menu_stays_clear_of_the_left_and_right_edges() {
        assert_eq!(
            menu(button(2.0, 100.0), Align::Left, MENU, WINDOW, MARGIN),
            at(8.0, 148.0)
        );
        assert_eq!(
            menu(button(100.0, 100.0), Align::Right, MENU, WINDOW, MARGIN),
            at(8.0, 148.0)
        );
        assert_eq!(
            menu(button(900.0, 100.0), Align::Left, MENU, WINDOW, MARGIN),
            at(712.0, 148.0)
        );
        assert_eq!(
            menu(button(918.0, 100.0), Align::Right, MENU, WINDOW, MARGIN),
            at(712.0, 148.0)
        );
    }

    #[test]
    fn a_window_smaller_than_the_menu_shows_its_start() {
        let window = Size {
            width: 200.0,
            height: 150.0,
        };
        for align in [Align::Left, Align::Right] {
            assert_eq!(
                menu(button(100.0, 50.0), align, MENU, window, MARGIN),
                at(8.0, 8.0)
            );
        }
    }

    #[test]
    fn a_tooltip_is_centred_below_or_above_its_button() {
        assert_eq!(
            tooltip(button(400.0, 100.0), TIP, WINDOW, MARGIN),
            at(380.0, 148.0)
        );
        assert_eq!(
            tooltip(button(400.0, 540.0), TIP, WINDOW, MARGIN),
            at(380.0, 502.0)
        );
    }

    #[test]
    fn a_tooltip_stays_clear_of_the_edges() {
        assert_eq!(
            tooltip(button(10.0, 100.0), TIP, WINDOW, MARGIN),
            at(8.0, 148.0)
        );
        assert_eq!(
            tooltip(button(915.0, 100.0), TIP, WINDOW, MARGIN),
            at(872.0, 148.0)
        );
    }

    #[test]
    fn the_margin_is_the_callers() {
        let anchor = button(400.0, 100.0);
        assert_eq!(
            menu(anchor, Align::Left, MENU, WINDOW, 20.0),
            at(400.0, 160.0)
        );
        assert_eq!(
            tooltip(button(0.0, 100.0), TIP, WINDOW, 20.0),
            at(20.0, 160.0)
        );
    }
}
