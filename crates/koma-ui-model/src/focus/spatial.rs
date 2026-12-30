//! The nearest element in a direction, by the rule of the mock-up (docs/design/mockup).

use super::{Direction, Rect};
use std::cmp::Ordering;

/// How far a candidate may reach back over the edge of the current element, in pixels.
const OVERLAP: f32 = 4.0;
/// How much more a distance across the direction counts than one along it.
const ACROSS: f32 = 2.2;

/// The candidate to move to from `from`: it lies beyond the edge in that direction and has the least distance between
/// centres, where the distance across the direction counts 2.2 times. The first in reading order wins a tie, and is the
/// answer when there is no current element. The current element itself may be among the candidates.
#[must_use]
pub fn nearest(from: Option<Rect>, direction: Direction, candidates: &[Rect]) -> Option<usize> {
    candidates
        .iter()
        .enumerate()
        .filter_map(|(index, rect)| {
            let score = match from {
                Some(from) => score(from, direction, *rect)?,
                None => 0.0,
            };
            Some((index, score, rect))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(reading_order(a.2, b.2)))
        .map(|(index, ..)| index)
}

/// The point of `to` that a move from `from` comes to first: on the side that faces it, as near to its middle as `to`
/// goes. It stands for something large, whose own middle may be far from there.
pub(super) fn near_side(from: Rect, direction: Direction, to: Rect) -> Rect {
    let centre = from.centre();
    let x = centre.x.min(to.right()).max(to.x);
    let y = centre.y.min(to.bottom()).max(to.y);
    let (x, y) = match direction {
        Direction::Up => (x, to.bottom()),
        Direction::Down => (x, to.y),
        Direction::Left => (to.right(), y),
        Direction::Right => (to.x, y),
    };
    Rect {
        x,
        y,
        width: 0.0,
        height: 0.0,
    }
}

/// Whether the two lie side by side, at least in part.
pub(super) fn share_a_row(a: Rect, b: Rect) -> bool {
    a.y < b.bottom() && b.y < a.bottom()
}

/// Top to bottom, then left to right.
pub(super) fn reading_order(a: &Rect, b: &Rect) -> Ordering {
    a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
}

/// The weighted distance, or `None` for an element that is not in that direction.
fn score(from: Rect, direction: Direction, to: Rect) -> Option<f32> {
    // The current element: smaller than the overlap, it would lie beyond its own edge.
    if to == from {
        return None;
    }
    let (a, b) = (from.centre(), to.centre());
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (gap, along, across) = match direction {
        Direction::Up => (from.y - to.bottom(), -dy, dx),
        Direction::Down => (to.y - from.bottom(), dy, dx),
        Direction::Left => (from.x - to.right(), -dx, dy),
        Direction::Right => (to.x - from.right(), dx, dy),
    };
    (gap >= -OVERLAP).then(|| along + across.abs() * ACROSS)
}

#[cfg(test)]
mod tests {
    use super::Direction::{Down, Left, Right, Up};
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// A square of 20 around a centre.
    fn at(x: f32, y: f32) -> Rect {
        rect(x - 10.0, y - 10.0, 20.0, 20.0)
    }

    #[test]
    fn each_direction_finds_its_own_neighbour() {
        let around = [
            at(100.0, 50.0),
            at(100.0, 150.0),
            at(50.0, 100.0),
            at(150.0, 100.0),
        ];
        let from = Some(at(100.0, 100.0));
        assert_eq!(nearest(from, Up, &around), Some(0));
        assert_eq!(nearest(from, Down, &around), Some(1));
        assert_eq!(nearest(from, Left, &around), Some(2));
        assert_eq!(nearest(from, Right, &around), Some(3));
    }

    #[test]
    fn two_share_a_row_when_their_heights_overlap() {
        let here = rect(0.0, 100.0, 10.0, 50.0);
        for (y, height, shared) in [
            (120.0, 10.0, true),
            (0.0, 500.0, true),
            (149.0, 50.0, true),
            (51.0, 50.0, true),
            (150.0, 50.0, false),
            (50.0, 50.0, false),
            (300.0, 50.0, false),
        ] {
            let there = rect(700.0, y, 10.0, height);
            assert_eq!(share_a_row(here, there), shared, "{y}");
            assert_eq!(share_a_row(there, here), shared, "{y}");
        }
    }

    #[test]
    fn the_nearer_of_two_in_line_wins() {
        let from = Some(at(500.0, 500.0));
        assert_eq!(
            nearest(from, Up, &[at(500.0, 300.0), at(500.0, 400.0)]),
            Some(1)
        );
        assert_eq!(
            nearest(from, Down, &[at(500.0, 700.0), at(500.0, 600.0)]),
            Some(1)
        );
        assert_eq!(
            nearest(from, Left, &[at(300.0, 500.0), at(400.0, 500.0)]),
            Some(1)
        );
        assert_eq!(
            nearest(from, Right, &[at(700.0, 500.0), at(600.0, 500.0)]),
            Some(1)
        );
    }

    #[test]
    fn an_overlap_of_four_pixels_is_accepted_and_five_refused() {
        // The current element spans 100 to 120 both ways.
        let from = Some(rect(100.0, 100.0, 20.0, 20.0));
        for (direction, four, five) in [
            (
                Up,
                rect(100.0, 84.0, 20.0, 20.0),
                rect(100.0, 85.0, 20.0, 20.0),
            ),
            (
                Down,
                rect(100.0, 116.0, 20.0, 20.0),
                rect(100.0, 115.0, 20.0, 20.0),
            ),
            (
                Left,
                rect(84.0, 100.0, 20.0, 20.0),
                rect(85.0, 100.0, 20.0, 20.0),
            ),
            (
                Right,
                rect(116.0, 100.0, 20.0, 20.0),
                rect(115.0, 100.0, 20.0, 20.0),
            ),
        ] {
            assert_eq!(nearest(from, direction, &[four]), Some(0), "{direction:?}");
            assert_eq!(nearest(from, direction, &[five]), None, "{direction:?}");
        }
    }

    #[test]
    fn the_weight_decides_between_near_diagonal_and_far_straight() {
        let near = |x: f32, y: f32| at(500.0 + x, 500.0 + y);
        let from = Some(near(0.0, 0.0));
        // The diagonal one scores 50 + 2.2 × 50 = 160, on either side.
        for diagonal in [near(50.0, 50.0), near(50.0, -50.0)] {
            assert_eq!(nearest(from, Right, &[diagonal, near(159.0, 0.0)]), Some(1));
            assert_eq!(nearest(from, Right, &[near(161.0, 0.0), diagonal]), Some(1));
        }
        for diagonal in [near(50.0, 50.0), near(-50.0, 50.0)] {
            assert_eq!(nearest(from, Down, &[diagonal, near(0.0, 159.0)]), Some(1));
            assert_eq!(nearest(from, Down, &[near(0.0, 161.0), diagonal]), Some(1));
        }
    }

    #[test]
    fn reading_order_settles_a_tie() {
        let from = Some(at(100.0, 100.0));
        assert_eq!(
            nearest(from, Right, &[at(200.0, 120.0), at(200.0, 80.0)]),
            Some(1)
        );
        assert_eq!(
            nearest(from, Down, &[at(120.0, 200.0), at(80.0, 200.0)]),
            Some(1)
        );
    }

    #[test]
    fn nothing_in_that_direction_gives_nothing() {
        let from = Some(at(100.0, 100.0));
        assert_eq!(nearest(from, Up, &[at(100.0, 200.0)]), None);
        assert_eq!(nearest(from, Up, &[]), None);
        assert_eq!(nearest(None, Up, &[]), None);
    }

    #[test]
    fn without_a_current_element_the_first_in_reading_order_is_taken() {
        let rects = [
            at(50.0, 90.0),
            at(90.0, 10.0),
            at(10.0, 10.0),
            at(5.0, 50.0),
        ];
        assert_eq!(nearest(None, Down, &rects), Some(2));
    }

    #[test]
    fn the_near_side_faces_the_current_element() {
        // From 100 to 400 across and 200 to 300 down.
        let large = rect(100.0, 200.0, 300.0, 100.0);
        for (direction, from, x, y) in [
            (Up, at(150.0, 500.0), 150.0, 300.0),
            (Up, at(50.0, 500.0), 100.0, 300.0),
            (Up, at(450.0, 500.0), 400.0, 300.0),
            (Down, at(150.0, 50.0), 150.0, 200.0),
            (Left, at(600.0, 220.0), 400.0, 220.0),
            (Left, at(600.0, 120.0), 400.0, 200.0),
            (Left, at(600.0, 350.0), 400.0, 300.0),
            (Right, at(50.0, 220.0), 100.0, 220.0),
        ] {
            let side = near_side(from, direction, large);
            assert_eq!(side, rect(x, y, 0.0, 0.0), "{direction:?} from {from:?}");
        }
    }

    #[test]
    fn a_tiny_element_is_not_its_own_neighbour() {
        let tiny = rect(100.0, 100.0, 2.0, 2.0);
        assert_eq!(nearest(Some(tiny), Right, &[tiny]), None);
        assert_eq!(
            nearest(Some(tiny), Right, &[tiny, at(130.0, 100.0)]),
            Some(1)
        );
    }
}
