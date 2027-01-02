# koma-ui-model

The logic of Koma's interface: what the shell does, apart from drawing it. No module names a Slint type, so all of it is
tested without a window, and a mutant of it compiles no generated code
([ADR-0075](../../docs/adr/0075-interface-logic-without-slint.md)). [`koma-ui`](../koma-ui/README.md) connects it to the
Slint files and re-exports its modules under the same names
([step 7 design](../../docs/superpowers/specs/2026-12-23-koma-ui-step7-design.md)). It depends on `koma-core` and no other
Koma crate.

## Public API
Times are passed in, so no module reads a clock.
- `focus` — `FocusEngine` (scopes, census, ring), `focus::spatial::nearest`, and the types `Direction`, `Rect`, `Size`,
  `Point`, `Scope` ([ADR-0013](../../docs/adr/0013-input-model-and-focus.md)). A shelf or grid takes part in a census as a
  `List` (`report_list`): inside it the focus moves by the items' numbers, and `Resolution` says whether the target has no
  element now (`missing`) and whether an arrow key led there (`moved`). Only both together scroll to the item: a sheet that
  closes leaves the page as it was scrolled. Left and Right stop at the ends of a list with a single row, as a shelf or a grid with few items is,
  and bring the item back into view; from
  the sides of a grid with several rows they go on to what lies beside it. Down stops at Undo in a toast before the page scrolls on below it.
- `focus::list` — for virtualised lists: `step`, `visible`, `cells` (the items to create), `scrolled` (the offset that
  shows an item), and `cell_id` and `cell_of` for the ids of the items.
- `nav` — `Navigation`: the tab and its stack of pages, with their phases and what is visible.
- `pages` — `Pages` runs a `Navigation` over time. `push`, `pop`, `switch_tab` and `inserted` start the movements,
  `advance` ends those that are due and returns the scopes of the pages that are gone (`Shell::advance` then returns
  `Event::PageGone`), `next_wake` says when. `views` gives
  each page's `Place`, which Slint animates to; `current`, `tab`, `at_first_page` and `is_scrolled` are for the top bar.
- `overlay` — `Overlays`: sheets (`top_sheet`), the menu with its submenus, toast and tooltip; `overlay::place` positions them. An
  `Item` with `keep_open` leaves the menu open when it is chosen; one with `toggle` has a tick that says on or off, so a
  menu does not open with its focus there.
- `input` — `command` for keys and `Gamepad` for buttons, stick and repeat; `Press` tells a double click.
- `scroll` — `Bar`: where the thumb of a scroll bar lies and which offset a press or drag leads to; `grip` says where a press
  holds the thumb.
- `chrome` — `button_order` of the window buttons ([ADR-0020](../../docs/adr/0020-window-chrome-and-resizing.md)) from the
  desktop's setting, their `caption_style` on each system, and `start` and `end`, the room that the top bar leaves for them;
  `koma-ui`'s
  `bind::show_window_buttons` shows them.
- `files` — `FilesPage` and `FolderPage`: the view-models of the Files page and of one folder page. They take the
  library's answers (`data`, `listing`, `files`) and the states of the sources in any order and drop what is older;
  `show` gives what to draw and where the focus goes when entries moved, `chosen` what an element asks for
  (`FilesIntent`). Time is passed in: at `next_wake` the owner calls `due`, which gives the toast that follows "Try
  again" and ends the wait for a listing (10 s), and shows the page again. The lists of a folder page are made when an
  answer arrives, not each time it is shown. The films and shows are poster cards: `FolderView::titles_count` counts
  them all, `title_cells` holds the cards of the span that the grid reported with `titles_visible`, and `visible_titles`
  and `wanted_titles` give their ids and pictures. A view without films resets the span, so a new grid reports it
  anew. Until the disk has listed a folder, its folders are those the library knows
  (`FolderData::folders`). A visit is one time the user opens the page or comes back to it; a change of
  the library asks again with the same number, else the wait for the disk would start with each change. `states` takes
  the time too: the wait starts anew when a source that was away or empty can be used again, and the owner then asks
  for the listing again. `FolderView::start` is where the focus goes when the page opens. `Debug` of
  `FilesIntent` has no paths (ADR-0028). Names are drawn as they are, on one line.
- `player` — `PlayerPage`, the view-model of the player screen (UI spec §2.9): `key` and `toggle` give a
  `PlayerIntent`, `seek` takes a seek from elsewhere and ends a run of skips, `state` and `position` take the player's reports, `set_texts` the title once the film's card is
  known, `tick` runs at `next_wake` (it ends a run of skips with the exact `Seek`, hides the controls, shows the
  spinner) and `view` gives what to draw. The wish to play or pause is the viewer's and no report changes it. `title_lines` makes the title and the line below it.
  `input::player_key` is the key map of the player.
- `restore` — `RESTORE_SHEET`, `RestoreCause`, `RestoreChoice`, `RestorePrompt`, `RestoreActionView`, `RestoreView`, `format_utc_date`, `format_utc_datetime`, `format_restored_toast`: pure view-model for the database recovery sheet (UI spec §3).
- `library` — `SCAN_NODE`, `REFRESH_NODE`, `LibraryIntent`, `ScanAction`, `LibraryFolderRow`, `LibrarySourceGroup`, `LibraryView`, `LibraryPage`: pure view-model for the Library page (UI spec §2.4), including scan spinner rules (`Runs`, `Stuck`, `pending`, `damaged`), file-based scan toasts, review row hidden at 0, case-insensitive folder groups, focus tracking, and optimistic folder-inclusion toggling so failed saves revert.
- `add_files` — `ADD_FILES_SHEET`, `AddFilesAction`, `AddFilesStep`, `AddFilesView`, `AddFiles`, `added_toast`: pure view-model for the local Add files sheet (UI spec §3.1) with `can_pick` D27 fallback, double-pick guard, and non-empty name validation.
- `settings` — `SettingsIntent`, `SettingsView`, `SettingsPage`: pure view-model for Settings (UI spec §2.8, Metadata -> Offline mode) with optimistic toggling so failed saves revert.
- `confirm` — `CONFIRM_SHEET`, `ConfirmKind`, `ConfirmPrompt` (`remove_source`, `refresh_details`) and `Confirm`, which
  opens the confirm sheet and remembers what it asked: `acted` gives the kind that was shown if the action was chosen,
  and every other way to close is Cancel (`closed`). While one question is open, no other replaces it; a sheet that
  has closed does not count as open, also if `closed` was never called. Names are cut after 80 characters (UI spec §3).
- `notice` — `NOTICE_SHEET`, `Notice` and `NoticeClosed`: the notice of the first start. `show_if_due` opens it when it
  was not seen and no other sheet is open; the owner asks again after a sheet closed. `acted` and `closed` give
  `NoticeClosed` once, with `open_settings` for the button that leads there; `look` gives it too when the sheet is gone
  and nobody said so (UI spec §3).
- `data` — what `koma-app` gives the Files, folder, Library, Settings and Films and Shows pages: `SourceKind`, `SourceTile`, `FilesData`,
  `FolderData` (the folders below it that the library knows, `TitleData`, `VideoRow`), `FolderListing`, `LibraryData`, `SettingsData`, `ScanSummary` (including
  `returned`), and for titles `TitleData` (`Card` with the optional dark `placeholder` from `room_from(wash)`), `TitlesListData`,
  `TitlesGenresData`, `TitlesCardsData`, `PictureSize` (`Grid` or `Row`) and `PictureRequest`. The data of a page carries
  the number of its `visit`. `Debug` leaves out names, titles, genres, paths and picture keys (ADR-0028).
- `titles` — the pure view-model of one Films or Shows page (UI spec §2.2): `TitlesPage` holds its order, Show and Genre
  filters, view mode, accepted list, genres, card cache, visible span and focus entries. `new(kind, visit)` asks for the
  list and genres; `visit(&mut self, visit)` starts a new visit (all request serials move on, the old grid, note and
  cards stay for display, and cached cards are marked stale to be read again), `visit_number()` returns the visit, and
  `refresh()` asks again in the same visit and marks cached cards stale. `needs_list`, `needs_genres` and `needs_cards`
  are pull-style and return `None` while that request is in flight; `list`, `genres` and `cards` accept only an answer
  of the matching kind and visit/serial (a wrong kind is rejected without consuming the in-flight request). `genres`
  clears a chosen genre that has disappeared and asks for a new list. `visible(first, end)` clamps to the list and
  returns `VisibleChange { cards, items }`; an unchanged range keeps an in-flight cards request, a new range
  supersedes it. `show`, `chosen`, `set_view`, `clear_filters`, `apply`, `menu_items`, `menu_choice`, `wanted` and
  `visible_items` drive what to draw and what the user asked for (`TitlesIntent`). When the list changes, `show`
  moves the focus of a `titles/N` node with its title (else the next title still there, else the one before, else
  the sort button). Cards live in an LRU cache capped at
  `CARD_CACHE = 512`, which never evicts an id in the current span. The formatting and menu helpers follow D1 to D8 and
  D11 to D12: `query`, `state` (the 12-bulb rule of D5), `subtitle` (D4), `length_label`, `score_label`, `genres_label`
  (`", "`), `count_label` (no order parameter; active filters in lowercase, genre then Show), `sort_label`, `state_label`,
  `description_card`, `description_row`, `picture_request`, `menu_items`/`menu_choice` (orders `0..=4` keep the menu open,
  Show `10..=12`, Genre `100+`), `TitlesMode`, `ShowFilter`, `TitleState` and `TitlesChoice`. `TitleKind` is re-exported
  from `koma-core`. Every data and view type has a redacted `Debug`; `Card.blurhash` stays unused (D1).
- `strings` — `Strings`: Fluent messages from `i18n/en/koma.ftl`, with English for missing keys and a pseudo-locale.
- `shell` — `Shell` joins the focus engine, the pages, the overlays and the key map, and gives the owner an `Event` for
  what it does not do itself (including `Event::SheetClosed(name)` when a sheet starts closing; `sheet_is_open` tells an
  owner that may have missed it). `focused_in` says which element of a page has or had the focus, and `renamed` moves
  the focus with an item whose number in a list has changed. `prefer` names the element that a page which is opening gives
  the focus to, in place of its first one. `open_tab` and `open_page` change the pages, and Back closes the current one when no layer is
  open; `open_player` and `close_player` put the player screen over the bar and the pages (focus scope
  `focus::PLAYER`): its keys come first unless a sheet or menu is open, Back gives `ClosePlayer` after the layers,
  Search, Settings and the item menu give nothing, and closing gives the focus back; `open_main_menu` opens the menu of the top bar, whose choices are events of their own; `reduced` combines the in-app setting and the system's. After an `Event::Chosen` of a `keep_open` item,
  the owner calls `refresh_menu` with the new items: the level, the focus and the scroll position stay.

## Invariants
- No Slint and no IO. A module that names a Slint type belongs in `koma-ui`.
- `titles` is pure: no Slint type, no database, no file, no thread and no clock; every answer is passed in.
- Data and view types redact titles, genres, names, paths and picture keys in `Debug` (ADR-0028).
- `#![forbid(unsafe_code)]` at the root and in every module.
- The last of the active focus scopes is the main one; it gets the focus when it changes. Report the focus of an opener
  (`FocusEngine::gained`) before opening its layer, so that it gets the focus back.
- Each message of `i18n/en/koma.ftl` without variables has a property in `koma-ui`'s `ui/strings.slint`, in the same order
  (tested). Those with variables have none: the view-models format them with `Strings::format`.
- The gamepad's dead zone, repeat times and turn threshold are constants in `src/input.rs`: they describe the input, not
  the look, so they are not theme tokens.

## How to test
`cargo test -p koma-ui-model`: plain unit tests that need no window, no GPU and no clock. The tests of `koma-ui`'s bridge
do not run for this crate's mutants, so each behaviour needs a test here. The `titles` tests in `src/titles/tests.rs`
drive `TitlesPage` through its pull-style requests and stale answers without a window.
