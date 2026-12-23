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

/// How many rows of a grid, or items of a shelf, exist beyond each end of the visible part, so that scrolling and Tab
/// find them there.
const OVERSCAN: usize = 2;

/// The items to create for a grid of `columns` that lies `offset` above the viewport; `item` and `gap` are the height of
/// a row and of the space below it. A shelf is a grid on its side with one column.
#[must_use]
pub fn cells(
    offset: f32,
    viewport: f32,
    item: f32,
    gap: f32,
    count: usize,
    columns: usize,
) -> Range<usize> {
    let columns = columns.max(1);
    let rows = visible(
        offset,
        viewport,
        item,
        gap,
        count.div_ceil(columns),
        OVERSCAN,
    );
    (rows.start * columns).min(count)..(rows.end * columns).min(count)
}

/// The scroll offset that shows `length` from `start` on, `lead` clear of the viewport's start, with the least
/// movement from `offset`. What does not fit shows its start. Offsets past the end are left to the list.
#[must_use]
pub fn scrolled(offset: f32, viewport: f32, start: f32, length: f32, lead: f32) -> f32 {
    let latest = start - lead;
    let earliest = start + length - viewport;
    offset.max(earliest).min(latest).max(0.0)
}

/// Whether a turn of the wheel that goes both ways is one up or down that only drifts sideways.
#[must_use]
pub fn drifts(sideways: f32, down: f32) -> bool {
    sideways != 0.0 && sideways.abs() <= down.abs()
}

/// The id of an item's element in the list `list`.
#[must_use]
pub fn cell_id(list: &str, index: usize) -> String {
    format!("{list}/{index}")
}

/// The list and the number of the item with this id; `None` for an element that is not in a list.
#[must_use]
pub fn cell_of(id: &str) -> Option<(&str, usize)> {
    let (list, index) = id.rsplit_once('/')?;
    Some((list, index.parse().ok()?))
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
    fn a_swipe_drifts_when_more_of_it_goes_up_or_down() {
        assert!(drifts(3.0, -10.0));
        assert!(drifts(-3.0, 10.0));
        assert!(drifts(5.0, 5.0));
        assert!(!drifts(-10.0, 3.0));
        assert!(!drifts(10.0, 0.0));
        // With Shift, a wheel that turns only up or down scrolls sideways.
        assert!(!drifts(0.0, 10.0));
    }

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

    #[test]
    fn the_items_of_whole_rows_exist() {
        // Rows of 90 with gaps of 10, of which 3 to 6 show, and two more on each side.
        assert_eq!(cells(350.0, 300.0, 90.0, 10.0, 100, 4), 4..36);
        assert_eq!(cells(0.0, 300.0, 90.0, 10.0, 11, 4), 0..11);
        assert_eq!(cells(350.0, 300.0, 90.0, 10.0, 100, 1), 1..9);
        assert_eq!(cells(9000.0, 300.0, 90.0, 10.0, 11, 4), 11..11);
        // No column yet, before the first layout, counts as one.
        assert_eq!(cells(0.0, 100.0, 90.0, 10.0, 100, 0), 0..3);
    }

    #[test]
    fn a_list_scrolls_by_the_least_distance() {
        let to = |offset, start, length| scrolled(offset, 500.0, start, length, 70.0);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(near(to(100.0, 200.0, 50.0), 100.0), "it shows whole");
        assert!(near(to(100.0, 170.0, 430.0), 100.0), "it just fits");
        assert!(near(to(100.0, 580.0, 50.0), 130.0), "down");
        assert!(near(to(100.0, 160.0, 50.0), 90.0), "up, clear of the lead");
        assert!(near(to(100.0, 20.0, 50.0), 0.0), "not past the start");
        assert!(near(to(0.0, 300.0, 600.0), 230.0), "too long: its start");
    }

    #[test]
    fn an_id_names_the_list_and_the_item() {
        assert_eq!(cell_id("films", 12), "films/12");
        assert_eq!(cell_of("films/12"), Some(("films", 12)));
        assert_eq!(cell_of("a/b/3"), Some(("a/b", 3)));
        for other in ["films", "films/", "films/x", "films/-1"] {
            assert_eq!(cell_of(other), None, "{other}");
        }
    }
}
