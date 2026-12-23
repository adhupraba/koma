//! Movement and virtualisation in long lists, where only the visible items exist.

use super::Direction;
use std::ops::Range;

/// The index next to `index` in a grid of `count` items in rows of `columns`; `None` at the grid's edge. A shelf is a
/// grid with one row. Down from above the gap of a short last row goes to the last item. An index past the end, as
/// after items were removed, counts as the last item.
#[must_use]
pub fn step(index: usize, columns: usize, count: usize, direction: Direction) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let columns = columns.clamp(1, count);
    let index = index.min(last);
    let column = index % columns;
    match direction {
        Direction::Left => (column > 0).then(|| index - 1),
        Direction::Right => (column + 1 < columns && index < last).then(|| index + 1),
        Direction::Up => index.checked_sub(columns),
        Direction::Down => (index / columns < last / columns).then(|| (index + columns).min(last)),
    }
}

/// The items, or rows, to create for a list scrolled by `offset`: those that show in the viewport and `overscan` more
/// at each end. Each item takes `item` pixels and is followed by a gap of `gap`. Without a size, as before the first
/// layout, there are none, so that a long list is never created whole.
#[must_use]
pub fn visible(
    offset: f32,
    viewport: f32,
    item: f32,
    gap: f32,
    count: usize,
    overscan: usize,
) -> Range<usize> {
    if viewport <= 0.0 || item <= 0.0 {
        return 0..0;
    }
    let pitch = item + gap;
    let first = whole(((offset - item) / pitch).floor() + 1.0);
    let end = whole(((offset + viewport) / pitch).ceil());
    let end = end.saturating_add(overscan).min(count);
    first.saturating_sub(overscan).min(end)..end
}

/// A whole number of items; below zero, as while a list is pulled past its start, it is zero.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // `as` saturates, which is what is wanted
fn whole(items: f32) -> usize {
    items as usize
}

#[cfg(test)]
mod tests {
    use super::Direction::{Down, Left, Right, Up};
    use super::*;

    #[test]
    fn a_shelf_moves_sideways_and_stops_at_its_ends() {
        assert_eq!(step(0, 5, 5, Right), Some(1));
        assert_eq!(step(4, 5, 5, Right), None);
        assert_eq!(step(4, 5, 5, Left), Some(3));
        assert_eq!(step(0, 5, 5, Left), None);
        assert_eq!(step(2, 5, 5, Up), None);
        assert_eq!(step(2, 5, 5, Down), None);
        // A shelf may give any number of columns.
        assert_eq!(step(2, usize::MAX, 5, Down), None);
        assert_eq!(step(2, usize::MAX, 5, Right), Some(3));
    }

    #[test]
    fn a_full_grid_moves_by_one_and_by_a_row() {
        // 0 1 2
        // 3 4 5
        // 6 7 8
        assert_eq!(step(4, 3, 9, Left), Some(3));
        assert_eq!(step(4, 3, 9, Right), Some(5));
        assert_eq!(step(4, 3, 9, Up), Some(1));
        assert_eq!(step(4, 3, 9, Down), Some(7));
    }

    #[test]
    fn a_grid_stops_at_all_four_edges() {
        assert_eq!(step(3, 3, 9, Left), None);
        assert_eq!(step(5, 3, 9, Right), None);
        assert_eq!(step(2, 3, 9, Up), None);
        assert_eq!(step(6, 3, 9, Down), None);
        assert_eq!(step(3, 3, 9, Up), Some(0));
    }

    #[test]
    fn a_short_last_row_takes_the_focus_from_above_its_gap() {
        // 0 1 2
        // 3
        assert_eq!(step(0, 3, 4, Down), Some(3));
        assert_eq!(step(2, 3, 4, Down), Some(3));
        assert_eq!(step(3, 3, 4, Down), None);
        assert_eq!(step(3, 3, 4, Right), None);
        assert_eq!(step(3, 3, 5, Right), Some(4));
    }

    #[test]
    fn empty_and_single_lists_have_nowhere_to_go() {
        for direction in [Up, Down, Left, Right] {
            assert_eq!(step(0, 3, 0, direction), None);
            assert_eq!(step(0, 3, 1, direction), None);
        }
    }

    #[test]
    fn odd_input_is_harmless() {
        // No column yet, before the first layout, counts as one.
        assert_eq!(step(1, 0, 3, Down), Some(2));
        assert_eq!(step(1, 0, 3, Right), None);
        // Items were removed since the index was stored.
        assert_eq!(step(9, 3, 5, Left), Some(3));
    }

    #[test]
    fn the_start_the_middle_and_the_end_show_what_is_in_view() {
        // Items of 90 with gaps of 10: item 3 is at 300 to 390.
        assert_eq!(visible(0.0, 300.0, 90.0, 10.0, 100, 0), 0..3);
        assert_eq!(visible(0.0, 301.0, 90.0, 10.0, 100, 0), 0..4);
        assert_eq!(visible(350.0, 300.0, 90.0, 10.0, 100, 0), 3..7);
        assert_eq!(visible(9700.0, 300.0, 90.0, 10.0, 100, 0), 97..100);
    }

    #[test]
    fn an_item_that_has_just_left_is_not_in_view() {
        assert_eq!(visible(89.0, 100.0, 90.0, 10.0, 100, 0), 0..2);
        assert_eq!(visible(90.0, 100.0, 90.0, 10.0, 100, 0), 1..2);
    }

    #[test]
    fn overscan_adds_items_at_both_ends_but_not_past_the_list() {
        assert_eq!(visible(350.0, 300.0, 90.0, 10.0, 100, 2), 1..9);
        assert_eq!(visible(0.0, 300.0, 90.0, 10.0, 100, 2), 0..5);
        assert_eq!(visible(9700.0, 300.0, 90.0, 10.0, 100, 2), 95..100);
    }

    #[test]
    fn nothing_shows_without_items_or_a_viewport() {
        assert_eq!(visible(0.0, 300.0, 90.0, 10.0, 0, 2), 0..0);
        assert_eq!(visible(350.0, 0.0, 90.0, 10.0, 100, 2), 0..0);
    }

    #[test]
    fn a_list_pulled_past_its_ends_stays_in_range() {
        assert_eq!(visible(-150.0, 300.0, 90.0, 10.0, 100, 0), 0..2);
        assert_eq!(visible(20_000.0, 300.0, 90.0, 10.0, 100, 1), 100..100);
    }

    #[test]
    fn items_without_a_size_do_not_show() {
        // Before the first layout: a long list must not be created whole.
        assert_eq!(visible(0.0, 300.0, 0.0, 0.0, 10_000, 1), 0..0);
        assert_eq!(visible(0.0, 300.0, 0.0, 10.0, 10_000, 1), 0..0);
        assert_eq!(visible(0.0, 300.0, -1.0, 10.0, 10_000, 1), 0..0);
    }
}
