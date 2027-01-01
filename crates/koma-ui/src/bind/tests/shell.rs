//! The pages, the top bar, the shelves and grids and the splash.

use super::*;
use crate::pages::PageView;

const HOME: i32 = 10;
const NEXT: i32 = 11;
/// The space of a focus ring outside its element.
const REACH: f32 = 5.0;
const TOP_BAR: f32 = 68.0;

impl Stage {
    fn tab(tab: Tab) -> Self {
        let stage = Self::new();
        stage.bridge.update(|shell, now| shell.open_tab(tab, now));
        stage.settle();
        stage
    }

    fn open_film(&self, key: &str) {
        let route = Route::Film(key.to_owned());
        self.bridge.update(|shell, now| shell.open_page(route, now));
    }

    fn views(&self) -> Vec<PageView> {
        self.bridge.0.shell.borrow().pages().unwrap().views()
    }

    /// The left edges of the pages.
    fn page_edges(&self) -> Vec<f32> {
        let pages = ElementHandle::find_by_element_type_name(&self.window, "TestPage");
        pages.map(|page| page.absolute_position().x).collect()
    }

    /// The numbers of the items that were created since the last call, in that order.
    fn created(&self, list: &str) -> Vec<usize> {
        let created = ui::Created::get(&self.window);
        let ids = created.get_ids();
        created.set_ids(SharedString::new());
        let cells = ids.split_whitespace().filter_map(list::cell_of);
        cells
            .filter(|(id, _)| *id == list)
            .map(|(_, index)| index)
            .collect()
    }

    /// Lets what scrolls come to rest.
    fn rest(&self) {
        for _ in 0..100 {
            self.pass(10);
        }
    }

    fn wheel_sideways(&self, x: f32, y: f32, delta_x: f32) {
        self.wheel_both(x, y, delta_x, 0.0);
    }

    /// Turns the wheel both ways at once. Slint gives this event the phase `Cancelled`. From winit, a wheel sends `Moved`
    /// and a trackpad `Started`, `Moved` and `Ended`, which the public API cannot.
    fn wheel_both(&self, x: f32, y: f32, delta_x: f32, delta_y: f32) {
        self.move_pointer(x, y);
        let position = LogicalPosition::new(x, y);
        let window = self.window.window();
        window.dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x,
            delta_y,
        });
        self.rest();
    }

    /// The element shows whole with its ring, below the top bar.
    fn assert_in_view(&self, label: &str) {
        assert!(self.exists(label), "{label} is not there");
        let element = self.find(label);
        let (place, size) = (element.absolute_position(), element.size());
        let (right, bottom) = (place.x + size.width, place.y + size.height);
        let whole = place.y > TOP_BAR + REACH - 0.51
            && bottom < 600.0 - REACH + 0.51
            && place.x > REACH - 0.51
            && right < 960.0 - REACH + 0.51;
        assert!(whole, "{label}: {place:?} {size:?}");
    }

    fn glass(&self) -> f32 {
        let mut glass = ElementHandle::find_by_element_id(&self.window, "TopBar::glass");
        glass.next().map_or(0.0, |glass| glass.computed_opacity())
    }
}

// ----- Pages

#[test]
fn the_first_page_is_there_at_once_and_focuses_its_first_node() {
    let stage = Stage::tab(Tab::Home);
    assert_eq!(stage.focus(), (HOME, "Top".to_owned()));
    assert_eq!(stage.page_edges(), [0.0]);
    let bridge = ui::PageBridge::get(&stage.window);
    assert_eq!(bridge.get_bar_scope(), BAR.0);
}

#[test]
fn a_page_slides_in_over_the_one_before_and_out_again() {
    let stage = Stage::tab(Tab::Home);
    stage.open_film("a");
    stage.pass(0);
    assert!(near(stage.page_edges()[1], 960.0));
    stage.settle();
    stage.pass(52);
    let edges = stage.page_edges();
    assert!(edges[0] < -40.0 && edges[0] > -115.2, "{edges:?}");
    assert!(edges[1] > 0.0 && edges[1] < 480.0, "{edges:?}");
    stage.pass(240);
    stage.settle();
    let edges = stage.page_edges();
    assert!(near(*edges.last().unwrap(), 0.0), "{edges:?}");
    assert!(!stage.views()[0].visible);

    stage.press(SlintKey::Escape);
    stage.pass(52);
    let edges = stage.page_edges();
    assert!(edges[0] < 0.0 && edges[0] > -115.2, "{edges:?}");
    assert!(edges[1] > 480.0 && edges[1] < 960.0, "{edges:?}");
    stage.pass(240);
    stage.settle();
    assert_eq!(stage.page_edges(), [0.0]);
    assert_eq!(stage.events(), [Event::PageChanged, Event::PageGone]);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.events(), [Event::Back], "there is no page to close");
}

#[test]
fn a_covered_page_dims() {
    let stage = Stage::tab(Tab::Home);
    let dim = || {
        let mut dims = ElementHandle::find_by_element_id(&stage.window, "Page::dim");
        dims.next().unwrap().computed_opacity()
    };
    assert!(near(dim(), 0.0));
    stage.open_film("a");
    stage.pass(0);
    stage.settle();
    stage.pass(52);
    assert!(dim() > 0.0 && dim() < 1.0, "{}", dim());
    stage.press(SlintKey::Escape);
    stage.pass(240);
    stage.settle();
    assert!(near(dim(), 0.0));
}

#[test]
fn a_pushed_page_focuses_its_first_node_and_the_one_below_gets_its_own_back() {
    let stage = Stage::tab(Tab::Home);
    stage.press(SlintKey::DownArrow);
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focus(), (HOME, "first/1".to_owned()));
    stage.open_film("a");
    stage.settle();
    assert_eq!(stage.focus(), (NEXT, "Play a".to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["Play"]);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.focus(), (HOME, "first/1".to_owned()));
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["first/1"]);
}

#[test]
fn a_covered_page_keeps_its_scroll_position() {
    let stage = Stage::tab(Tab::Home);
    stage.wheel(500.0, 550.0, -300.0);
    let place = || stage.by_id("Page::content").absolute_position().y;
    assert!(near(place(), -300.0));
    stage.open_film("a");
    stage.settle();
    stage.pass(300);
    stage.press(SlintKey::Escape);
    stage.pass(300);
    stage.settle();
    assert!(near(place(), -300.0));
}

#[test]
fn a_tab_fades_in_over_the_old_page() {
    let stage = Stage::tab(Tab::Home);
    stage.click("Films");
    stage.pass(40);
    let opacity = |index: usize| {
        let mut pages = ElementHandle::find_by_element_type_name(&stage.window, "TestPage");
        pages.nth(index).unwrap().computed_opacity()
    };
    assert!(near(stage.page_edges()[1], 0.0));
    assert!((opacity(0) - 1.0).abs() < 1e-3, "it stays opaque");
    assert!(opacity(1) > 0.1 && opacity(1) < 0.99, "{}", opacity(1));
    stage.pass(240);
    stage.settle();
    assert_eq!(stage.views().len(), 1);
    assert!((opacity(0) - 1.0).abs() < 1e-3);
    assert_eq!(stage.focus(), (NEXT, "Sort".to_owned()));
}

/// Slint then keeps the page as one picture and draws it anew only when something in it changes.
#[test]
fn a_page_is_kept_as_a_picture_only_while_a_sheet_or_menu_is_there() {
    let stage = Stage::tab(Tab::Home);
    let kept = || ui::PageBridge::get(&stage.window).get_covered();
    let leaves = |time| {
        assert!(kept(), "open");
        stage.press(SlintKey::Escape);
        assert!(kept(), "on its way out");
        stage.pass(time);
        stage.settle();
        assert!(!kept(), "gone");
    };
    assert!(!kept());
    stage.open_sheet("A sheet");
    leaves(260);
    let open = |shell: &mut Shell, now| shell.open_menu(items(), anchor(600.0, 200.0), now);
    stage.bridge.update(open);
    stage.settle();
    leaves(100);
    stage
        .bridge
        .update(|shell, now| shell.show_toast("A toast", None, now));
    stage.settle();
    assert!(!kept(), "a toast leaves the page in use");
}

#[test]
fn a_page_on_its_way_out_takes_no_clicks() {
    let stage = Stage::tab(Tab::Home);
    stage.open_film("a");
    stage.settle();
    stage.pass(300);
    stage.press(SlintKey::Escape);
    stage.click("Play a");
    assert_eq!(stage.used(), [""; 0]);
}

#[test]
fn a_press_on_an_empty_page_hides_the_ring() {
    let stage = Stage::tab(Tab::Home);
    stage.press(SlintKey::DownArrow);
    assert!(stage.ring());
    stage.click_at(900.0, 100.0);
    assert!(!stage.ring());
    stage.press(SlintKey::RightArrow);
    assert!(stage.ring());
    stage.click_at(500.0, 30.0);
    assert!(!stage.ring(), "nor on the bar");
}

#[test]
fn with_reduced_motion_pages_are_there_at_once() {
    let stage = Stage::tab(Tab::Home);
    stage.bridge.set_reduced_motion(true);
    stage.open_film("a");
    stage.settle();
    assert_eq!(stage.page_edges().last(), Some(&0.0));
    assert!(!stage.views()[0].visible);
    stage.press(SlintKey::Escape);
    assert_eq!(stage.page_edges(), [0.0]);
    stage.click("Films");
    assert_eq!(stage.views().len(), 1);
    assert_eq!(
        stage.events(),
        [
            Event::PageChanged,
            Event::PageGone,
            Event::PageChanged,
            Event::PageGone
        ]
    );
    // The page and the shelf jump.
    stage.press(SlintKey::DownArrow);
    for _ in 0..4 {
        stage.press(SlintKey::DownArrow);
    }
    stage.assert_in_view("films/16");
}

#[test]
fn reducing_motion_ends_a_push() {
    let stage = Stage::tab(Tab::Home);
    stage.open_film("a");
    stage.settle();
    stage.press(SlintKey::Escape);
    assert_eq!(stage.views().len(), 2);
    stage.bridge.set_reduced_motion(true);
    stage.settle();
    assert_eq!(stage.views().len(), 1);
}

#[test]
fn each_route_has_its_page() {
    let key = || "k".to_owned();
    let film = Route::Film(key());
    for (route, kind, key) in [
        (Route::Tab(Tab::Home), ui::PageKind::Home, ""),
        (Route::Tab(Tab::Films), ui::PageKind::Films, ""),
        (Route::Tab(Tab::Shows), ui::PageKind::Shows, ""),
        (Route::Tab(Tab::Files), ui::PageKind::Files, ""),
        (film, ui::PageKind::Film, "k"),
        (Route::Show(key()), ui::PageKind::Show, "k"),
        (Route::Folder(key()), ui::PageKind::Folder, "k"),
        (Route::Library, ui::PageKind::Library, ""),
        (Route::Search, ui::PageKind::Search, ""),
        (Route::Settings, ui::PageKind::Settings, ""),
    ] {
        let state = page_state(PageView {
            scope: Scope(12),
            route,
            place: Place::Clear,
            visible: true,
        });
        assert_eq!((state.kind, state.key.as_str()), (kind, key));
        assert_eq!((state.scope, state.place), (12, ui::PagePlace::Clear));
    }
}

// ----- The top bar

#[test]
fn the_dot_shows_only_on_the_first_page_of_the_active_tab() {
    let stage = Stage::tab(Tab::Home);
    let dots = || -> Vec<bool> {
        stage.pass(300);
        stage.settle();
        let dots = ElementHandle::find_by_element_id(&stage.window, "TabButton::dot");
        dots.map(|dot| dot.computed_opacity() > 0.5).collect()
    };
    assert_eq!(dots(), [true, false, false, false]);
    let home = stage.find("Home");
    assert_eq!(home.accessible_role(), Some(AccessibleRole::Tab));
    assert_eq!(home.accessible_item_selected(), Some(true));
    stage.open_film("a");
    assert_eq!(dots(), [false; 4]);
    stage.press(SlintKey::Escape);
    assert_eq!(dots(), [true, false, false, false]);
    for (index, tab) in ["Home", "Films", "Shows", "Files"].into_iter().enumerate() {
        stage.click(tab);
        let expected: Vec<bool> = (0..4).map(|dot| dot == index).collect();
        assert_eq!(dots(), expected, "{tab}");
    }
}

#[test]
fn the_bar_turns_to_glass_after_24_px() {
    let stage = Stage::tab(Tab::Home);
    let scroll = |by: f32| stage.wheel(500.0, 550.0, -by);
    scroll(24.0);
    assert!(!ui::PageBridge::get(&stage.window).get_glass());
    scroll(1.0);
    assert!((stage.glass() - 1.0).abs() < 1e-3);
    // A page above has its own.
    stage.open_film("a");
    stage.settle();
    stage.pass(300);
    assert!(!ui::PageBridge::get(&stage.window).get_glass());
    stage.press(SlintKey::Escape);
    stage.pass(300);
    assert!((stage.glass() - 1.0).abs() < 1e-3);
    scroll(-25.0);
    assert!(!ui::PageBridge::get(&stage.window).get_glass());
}

#[test]
fn back_is_there_only_above_the_first_page() {
    let stage = Stage::tab(Tab::Home);
    let mark = || stage.by_id("TopBar::wordmark").absolute_position().x;
    assert!(!stage.exists("Back"));
    assert!(near(mark(), 48.0));
    stage.open_film("a");
    stage.settle();
    stage.pass(300);
    assert!(near(stage.find("Back").absolute_position().x, 48.0));
    assert!(near(mark(), 48.0 + 40.0 + 20.0));
    stage.click("Back");
    stage.pass(300);
    stage.settle();
    assert_eq!(stage.views().len(), 1);
    assert!(!stage.exists("Back"));
    assert_eq!(stage.focus().0, HOME);
}

#[test]
fn the_arrow_keys_reach_the_bar() {
    let stage = Stage::tab(Tab::Home);
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focus(), (BAR.0, "home".to_owned()));
    stage.press(SlintKey::RightArrow);
    stage.press(SlintKey::Return);
    assert_eq!(stage.focus(), (NEXT, "Sort".to_owned()));
}

#[test]
fn search_and_the_menu_give_their_events() {
    let stage = Stage::tab(Tab::Home);
    stage.click("Search");
    assert_eq!(stage.events(), [Event::Search]);
    for (item, event) in [
        ("Settings", Event::Settings),
        ("Manage library", Event::Library),
        ("Edit Home", Event::EditHome),
        ("Add files…", Event::AddFiles),
        ("Keyboard shortcuts", Event::Shortcuts),
        ("About Koma", Event::About),
    ] {
        stage.click("Menu");
        stage.click(item);
        stage.pass(300);
        stage.settle();
        assert_eq!(stage.events(), [event], "{item}");
    }
    let menu = stage.find("Menu");
    let right = menu.absolute_position().x + menu.size().width;
    stage.click("Menu");
    let panel = stage.by_id("Menu::panel");
    assert!(near(
        panel.absolute_position().x + panel.size().width,
        right
    ));
}

#[test]
fn the_menu_names_the_key_for_settings_of_this_system() {
    let stage = Stage::tab(Tab::Home);
    stage.click("Menu");
    let shell = stage.bridge.0.shell.borrow();
    let hint = &shell.overlays().current_menu().unwrap().items()[0].hint;
    let expected = if cfg!(target_os = "macos") {
        "⌘,"
    } else {
        "Ctrl+,"
    };
    assert_eq!(hint, expected);
}

// ----- Shelves and grids

#[test]
fn a_long_grid_creates_only_the_visible_rows_and_a_few_more() {
    let stage = Stage::tab(Tab::Films);
    // 168 wide with gaps of 24 between insets of 48: four columns. Two rows show, and two more exist.
    assert_eq!(stage.created("films"), (0..16).collect::<Vec<_>>());
    let place = |index: usize| stage.find(&format!("films/{index}")).absolute_position();
    assert!(near(place(3).x, 48.0 + 3.0 * 192.0));
    assert!(near(place(4).x, 48.0) && near(place(4).y - place(0).y, 282.0));
    // One row further, one row more.
    stage.wheel(500.0, 550.0, -282.0);
    assert_eq!(stage.created("films"), [16, 17, 18, 19]);
    // At the end, all that is left has been created and little on the way.
    stage.wheel(500.0, 550.0, -1e7);
    let created = stage.created("films");
    assert_eq!(created.last(), Some(&9999));
    assert!(created.len() < 400, "{}", created.len());
    assert!(stage.exists("End"));
    // And back: the rows above, in front of the others.
    stage.wheel(500.0, 550.0, 1000.0);
    let created = stage.created("films");
    assert!(created.iter().all(|index| *index < 9990) && !created.is_empty());
}

#[test]
fn a_long_shelf_creates_only_the_visible_items_and_a_few_more() {
    let stage = Stage::tab(Tab::Home);
    // 172 px each from 48 on: six show in 960 px, and two more exist.
    assert_eq!(stage.created("first"), (0..8).collect::<Vec<_>>());
    stage.wheel_sideways(500.0, 300.0, -172.0);
    assert_eq!(stage.created("first"), [8]);
    stage.wheel_sideways(500.0, 300.0, -(48.0 + 172.0 * 49.0));
    assert!(near(stage.find("first/50").absolute_position().x, 0.0));
    let created = stage.created("first");
    assert_eq!(created.last(), Some(&57));
    assert!(!stage.exists("first/1"));
}

#[test]
fn the_wheel_over_a_shelf_scrolls_the_page() {
    let stage = Stage::tab(Tab::Home);
    let place = stage.find("Top").absolute_position().y;
    stage.wheel(500.0, 300.0, -30.0);
    assert!(near(stage.find("Top").absolute_position().y, place - 30.0));
}

/// A turn of the wheel up or down can drift a little sideways. Slint's row would keep all of it (V-73). The
/// events of a trackpad have other phases (see `wheel_both`); shelf.rs sends those.
#[test]
fn a_turn_over_a_shelf_goes_where_most_of_it_goes() {
    let stage = Stage::tab(Tab::Home);
    let row = || stage.find("first/2").absolute_position();
    let start = row();
    stage.wheel_sideways(500.0, 300.0, -40.0);
    assert!(near(row().x, start.x - 40.0));
    for (delta_x, moved) in [(-12.0, 30.0), (9.0, 60.0)] {
        stage.wheel_both(500.0, 250.0, delta_x, -30.0);
        let place = row();
        assert!(near(place.x, start.x - 40.0), "{place:?}");
        assert!(near(place.y, start.y - moved), "{place:?}");
    }
    stage.pass(2000);
    stage.wheel_both(500.0, 250.0, -50.0, -30.0);
    let place = row();
    assert!(near(place.x, start.x - 90.0), "{place:?}");
    assert!(near(place.y, start.y - 60.0), "{place:?}");
}

#[test]
fn a_list_may_be_empty_or_change() {
    let stage = Stage::tab(Tab::Shows);
    assert_eq!(stage.focus(), (HOME, "films/0".to_owned()));
    stage.window.set_count(5);
    stage.settle();
    assert!(stage.exists("films/4") && !stage.exists("films/5"));
    stage.window.set_count(0);
    stage.settle();
    assert!(!stage.exists("films/0"));
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "End", "the window still gets the keys");
}

#[test]
fn a_model_that_is_not_the_lists_own_is_left_alone() {
    let numbers = ModelRc::new(2_usize);
    slide(&numbers, 0..5);
    assert_eq!(numbers.row_count(), 2);
}

#[test]
fn focus_survives_scrolling_its_item_away() {
    let stage = Stage::tab(Tab::Home);
    stage.press(SlintKey::DownArrow);
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "first/1");
    stage.wheel_sideways(500.0, 300.0, -3000.0);
    assert!(!stage.exists("first/1"));
    // Its element is gone: the keys still arrive, and Enter does nothing.
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), [""; 0]);
    stage.press(SlintKey::RightArrow);
    stage.rest();
    assert_eq!(stage.focused(), "first/2");
    stage.assert_in_view("first/2");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["first/2"]);

    // It takes the focus again when the pointer scrolls it back, without a jump.
    stage.wheel_sideways(500.0, 300.0, -3000.0);
    stage.wheel_sideways(500.0, 300.0, 2950.0);
    let place = stage.find("first/2").absolute_position().x;
    stage.rest();
    assert!(near(stage.find("first/2").absolute_position().x, place));
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["first/2"]);
}

#[test]
fn focus_survives_scrolling_a_grid_away() {
    let stage = Stage::tab(Tab::Films);
    stage.press(SlintKey::DownArrow);
    stage.wheel(500.0, 550.0, -20_000.0);
    assert!(!stage.exists("films/0"));
    stage.press(SlintKey::DownArrow);
    stage.rest();
    assert_eq!(stage.focused(), "films/4");
    stage.assert_in_view("films/4");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["films/4"]);
}

#[test]
fn a_held_arrow_key_loses_no_step() {
    let stage = Stage::tab(Tab::Films);
    // A key every 33 ms is faster than the grid scrolls.
    for _ in 0..41 {
        stage.type_key(SlintKey::DownArrow);
        stage.pass(16);
        stage.pass(17);
    }
    stage.rest();
    assert_eq!(stage.focused(), "films/160");
    stage.assert_in_view("films/160");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["films/160"]);
    // Turning back before the scrolling ends leaves the item in view.
    stage.type_key(SlintKey::DownArrow);
    stage.pass(30);
    stage.type_key(SlintKey::UpArrow);
    stage.rest();
    assert_eq!(stage.focused(), "films/160");
    stage.assert_in_view("films/160");
}

#[test]
fn a_focused_node_scrolls_into_view_by_arrow() {
    let stage = Stage::tab(Tab::Home);
    for expected in ["first/0", "second/0", "Low", "Lower", "Lowest"] {
        stage.press(SlintKey::DownArrow);
        stage.rest();
        assert_eq!(stage.focused(), expected);
        stage.assert_in_view(expected);
    }
    for expected in ["Lower", "Low", "second/0", "first/0"] {
        stage.press(SlintKey::UpArrow);
        stage.rest();
        assert_eq!(stage.focused(), expected);
        stage.assert_in_view(expected);
    }
    for index in 1..20 {
        stage.press(SlintKey::RightArrow);
        stage.rest();
        stage.assert_in_view(&format!("first/{index}"));
    }
    for index in (0..19).rev() {
        stage.press(SlintKey::LeftArrow);
        stage.rest();
        stage.assert_in_view(&format!("first/{index}"));
    }
}

#[test]
fn a_focused_node_scrolls_into_view_by_tab() {
    let stage = Stage::tab(Tab::Home);
    stage.window.set_count(30);
    stage.settle();
    let mut expected: Vec<String> = (0..30).map(|index| format!("first/{index}")).collect();
    expected.extend((0..3).map(|index| format!("second/{index}")));
    expected.extend(["Low", "Lower", "Lowest"].map(String::from));
    for label in &expected {
        stage.press(SlintKey::Tab);
        stage.rest();
        assert_eq!(&stage.focused(), label);
        stage.assert_in_view(label);
    }
    let window = stage.window.window();
    let shift: SharedString = SlintKey::Shift.into();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    for label in expected.iter().rev().skip(1) {
        stage.press(SlintKey::Backtab);
        stage.rest();
        assert_eq!(&stage.focused(), label);
        stage.assert_in_view(label);
    }
    window.dispatch_event(WindowEvent::KeyReleased { text: shift });
}

#[test]
fn a_held_tab_key_leaves_out_no_item() {
    let stage = Stage::tab(Tab::Home);
    stage.window.set_count(30);
    stage.settle();
    let mut all = vec!["Top".to_owned()];
    all.extend((0..30).map(|index| format!("first/{index}")));
    all.push("second/0".to_owned());
    // A key every 10 ms, or as many in a slow frame, is faster than the shelf scrolls.
    let hold = |key: SlintKey, last: &str| {
        let mut seen = vec![stage.focused()];
        for _ in 0..100 {
            if seen.last().is_some_and(|seen| seen == last) {
                break;
            }
            stage.type_key(key);
            stage.pass(10);
            seen.push(stage.focused());
        }
        // At the end of the shelf the key waits until the last item is there.
        seen.dedup();
        stage.rest();
        seen
    };
    assert_eq!(hold(SlintKey::Tab, "second/0"), all);
    let shift: SharedString = SlintKey::Shift.into();
    let window = stage.window.window();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    all.reverse();
    // The winit backend sends Tab while Shift is held, others send Backtab.
    assert_eq!(hold(SlintKey::Tab, "Top"), all);
    window.dispatch_event(WindowEvent::KeyReleased {
        text: shift.clone(),
    });
    all.reverse();
    assert_eq!(hold(SlintKey::Tab, "second/0"), all);
    window.dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    all.reverse();
    assert_eq!(hold(SlintKey::Backtab, "Top"), all);
    window.dispatch_event(WindowEvent::KeyReleased { text: shift });
}

#[test]
fn a_held_tab_key_goes_through_a_grid() {
    let stage = Stage::tab(Tab::Films);
    for _ in 0..200 {
        stage.type_key(SlintKey::Tab);
        stage.pass(10);
    }
    stage.rest();
    assert_eq!(stage.focused(), "films/199");
    stage.assert_in_view("films/199");
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["films/199"]);
}

#[test]
fn tab_goes_on_from_an_item_that_is_scrolled_away() {
    let stage = Stage::tab(Tab::Home);
    stage.window.set_count(30);
    stage.settle();
    stage.press(SlintKey::DownArrow);
    stage.wheel_sideways(500.0, 300.0, -3000.0);
    stage.press(SlintKey::Tab);
    stage.rest();
    assert_eq!(stage.focused(), "first/1");
    stage.assert_in_view("first/1");
}

/// Only the items near the visible part of a shelf exist, so neither Slint's own order nor the nearest element is its
/// first or last item.
#[test]
fn tab_enters_a_scrolled_shelf_at_its_first_item_and_shift_tab_at_its_last() {
    let stage = Stage::tab(Tab::Home);
    let window = stage.window.window();
    let shift: SharedString = SlintKey::Shift.into();
    for motion in [false, true] {
        stage.bridge.set_reduced_motion(motion);
        stage.window.set_count(30);
        stage.settle();
        stage.click("Top");
        stage.wheel_sideways(500.0, 300.0, -2000.0);
        assert!(!stage.exists("first/0"));
        stage.press(SlintKey::Tab);
        stage.rest();
        assert_eq!(stage.focused(), "first/0");
        stage.assert_in_view("first/0");
        // It has the focus of Slint too.
        stage.used();
        stage.press(SlintKey::Return);
        assert_eq!(stage.used(), ["first/0"]);

        stage.click("second/0");
        assert!(!stage.exists("first/29"));
        window.dispatch_event(WindowEvent::KeyPressed {
            text: shift.clone(),
        });
        stage.press(SlintKey::Backtab);
        stage.rest();
        window.dispatch_event(WindowEvent::KeyReleased {
            text: shift.clone(),
        });
        assert_eq!(stage.focused(), "first/29");
        stage.assert_in_view("first/29");
        stage.press(SlintKey::Return);
        assert_eq!(stage.used(), ["first/29"]);
        stage.wheel_sideways(500.0, 300.0, 9000.0);
    }
}

#[test]
fn right_and_left_stop_at_the_ends_of_a_row() {
    let stage = Stage::tab(Tab::Home);
    // Items of the first shelf lie beyond the window's right edge, and beyond its left one after scrolling.
    stage.click("second/2");
    stage.press(SlintKey::RightArrow);
    stage.rest();
    assert_eq!(stage.focused(), "second/2");
    stage.wheel_sideways(500.0, 300.0, -2000.0);
    stage.click("second/0");
    stage.press(SlintKey::LeftArrow);
    stage.rest();
    assert_eq!(stage.focused(), "second/0");
    // Up and Tab still change rows.
    stage.press(SlintKey::UpArrow);
    stage.rest();
    assert!(stage.focused().starts_with("first/"));
    stage.click("second/2");
    stage.press(SlintKey::RightArrow);
    stage.press(SlintKey::Tab);
    stage.rest();
    assert_eq!(stage.focused(), "Low");
}

#[test]
fn right_at_the_end_of_a_row_brings_its_last_item_back_into_view() {
    let stage = Stage::tab(Tab::Home);
    stage.window.set_count(30);
    stage.wheel_sideways(500.0, 300.0, -9000.0);
    stage.click("first/29");
    stage.wheel_sideways(500.0, 300.0, 9000.0);
    assert!(!stage.exists("first/29"));
    stage.press(SlintKey::RightArrow);
    stage.rest();
    assert_eq!(stage.focused(), "first/29");
    stage.assert_in_view("first/29");
}

#[test]
fn up_enters_a_scrolled_shelf_at_the_nearest_item() {
    let stage = Stage::tab(Tab::Home);
    stage.wheel_sideways(500.0, 300.0, -1720.0);
    stage.click("second/1");
    stage.press(SlintKey::UpArrow);
    stage.rest();
    assert_eq!(stage.focused(), "first/11");
}

#[test]
fn a_click_does_not_scroll() {
    let stage = Stage::tab(Tab::Home);
    // The sixth item is cut off at the right edge.
    let place = stage.find("first/5").absolute_position();
    stage.click_at(place.x + 10.0, place.y + 10.0);
    stage.rest();
    assert_eq!(stage.used(), ["first/5"]);
    assert!(near(stage.find("first/5").absolute_position().x, place.x));
}

// ----- The splash

#[test]
fn the_splash_lights_ten_bulbs_and_leaves() {
    let stage = Stage::tab(Tab::Home);
    let lit = || {
        let bulbs = ElementHandle::find_by_element_id(&stage.window, "Bulb::light");
        bulbs.filter(|bulb| bulb.computed_opacity() > 0.0).count()
    };
    ui::PageBridge::get(&stage.window).set_splash(true);
    stage.pass(0);
    stage.pass(140);
    assert_eq!(lit(), 0);
    // The first bulb after 150 ms, then one every 70 ms.
    stage.pass(10);
    for bulb in 1..=10 {
        stage.pass(35);
        assert_eq!(lit(), bulb);
        stage.pass(35);
    }
    let splash = || {
        let mut splash = ElementHandle::find_by_element_type_name(&stage.window, "Splash");
        splash.next().map(|splash| splash.computed_opacity())
    };
    stage.click("Films");
    assert_eq!(stage.views().len(), 1, "it covers the window");
    assert_eq!(splash(), Some(1.0));
    stage.pass(300);
    stage.pass(200);
    let fading = splash().unwrap();
    assert!(fading > 0.0 && fading < 1.0, "{fading}");
    stage.pass(400);
    stage.settle();
    assert_eq!(splash(), None);
    assert!(!ui::PageBridge::get(&stage.window).get_splash());
}

/// When the splash starts to fade and when it is gone, in ms, on a display that draws a frame each time this long.
fn splash_times(stage: &Stage, frame: u64) -> (u64, u64) {
    ui::PageBridge::get(&stage.window).set_splash(true);
    stage.pass(0);
    let (mut time, mut fades) = (0, None);
    loop {
        let mut splash = ElementHandle::find_by_element_type_name(&stage.window, "Splash");
        let Some(splash) = splash.next() else {
            return (fades.unwrap(), time);
        };
        if fades.is_none() && splash.computed_opacity() < 1.0 {
            fades = Some(time);
        }
        stage.pass(frame);
        time += frame;
        assert!(time < 3000);
    }
}

#[test]
fn the_splash_takes_as_long_on_every_display() {
    let stage = Stage::tab(Tab::Home);
    for frame in [7, 17, 42] {
        let (fades, gone) = splash_times(&stage, frame);
        // One frame for the timer, and one for the first step of the fade.
        assert!(
            (1200..=1200 + 2 * frame).contains(&fades),
            "{frame}: {fades}"
        );
        assert!((1600..=1600 + 3 * frame).contains(&gone), "{frame}: {gone}");
    }
}

#[test]
fn the_splash_starts_with_the_first_frame() {
    let stage = Stage::tab(Tab::Home);
    let bridge = ui::PageBridge::get(&stage.window);
    let lit = || {
        let bulbs = ElementHandle::find_by_element_id(&stage.window, "Bulb::light");
        bulbs.filter(|bulb| bulb.computed_opacity() > 0.0).count()
    };
    for reduced in [false, true] {
        stage.bridge.set_reduced_motion(reduced);
        bridge.set_drawn(false);
        bridge.set_splash(true);
        stage.pass(0);
        // The first frame takes long.
        for _ in 0..3 {
            stage.pass(900);
        }
        assert!(bridge.get_splash(), "reduced: {reduced}");
        assert_eq!(lit(), if reduced { 10 } else { 0 });
        bridge.set_drawn(true);
        stage.pass(0);
        if reduced {
            stage.settle();
            assert!(!bridge.get_splash());
            continue;
        }
        stage.pass(150);
        for bulb in 1..=10 {
            stage.pass(35);
            assert_eq!(lit(), bulb);
            stage.pass(35);
        }
        // 850 ms have passed; the fade starts after 1200.
        let splash = || {
            let mut splash = ElementHandle::find_by_element_type_name(&stage.window, "Splash");
            splash.next().unwrap().computed_opacity()
        };
        stage.pass(340);
        assert!(splash() > 0.99);
        stage.pass(10);
        stage.pass(100);
        assert!(splash() < 0.99);
        stage.pass(400);
        stage.settle();
        assert!(!bridge.get_splash());
    }
}

#[test]
fn the_splash_keeps_the_keys_from_what_is_below() {
    let stage = Stage::tab(Tab::Home);
    let bridge = ui::PageBridge::get(&stage.window);
    bridge.set_splash(true);
    stage.settle();
    let keys: [SharedString; 5] = [
        SlintKey::DownArrow.into(),
        SlintKey::Tab.into(),
        SlintKey::Return.into(),
        SlintKey::Escape.into(),
        "/".into(),
    ];
    for key in &keys {
        stage.press(key.clone());
    }
    assert_eq!(stage.focused(), "Top");
    assert_eq!((stage.used(), stage.events()), (vec![], vec![]));
    bridge.set_splash(false);
    stage.settle();
    stage.press(SlintKey::Return);
    assert_eq!(stage.used(), ["Top"]);
}

#[test]
fn with_reduced_motion_the_splash_leaves_at_once() {
    let stage = Stage::tab(Tab::Home);
    stage.bridge.set_reduced_motion(true);
    ui::PageBridge::get(&stage.window).set_splash(true);
    stage.pass(0);
    let bulbs = ElementHandle::find_by_element_id(&stage.window, "Bulb::light");
    let lit = bulbs.filter(|bulb| bulb.computed_opacity() > 0.99).count();
    assert_eq!(lit, 10);
    for _ in 0..3 {
        stage.settle();
    }
    assert!(!ui::PageBridge::get(&stage.window).get_splash());
}
