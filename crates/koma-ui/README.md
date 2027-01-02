# koma-ui

Koma's interface in Slint ([ADR-0003](../../docs/adr/0003-slint-ui-with-skia-wgpu.md)). It holds the theme tokens of
the Marquee design ([ADR-0007](../../docs/adr/0007-centralised-theme-tokens.md)), the components and overlays, and the
bridge to the plain Rust modules of [`koma-ui-model`](../koma-ui-model/README.md) that decide what the shell does
([step 7 design](../../docs/superpowers/specs/2026-12-23-koma-ui-step7-design.md)). The shell around the screens is there
(top bar, page host, lists, splash), and of the screens the Files, folder, Library, Settings, Films and Shows pages plus
the Add files sheet; the others follow in step 11. `koma-app` wires the Films
and Shows screens since step 11, pull request 8b-2.
`examples/gallery.rs` shows everything with made-up content.

## Public API
The Rust modules without Slint types (`focus`, `nav`, `pages`, `overlay`, `input`, `scroll`, `chrome`, `files`,
`library`, `add_files`, `settings`, `restore`, `confirm`, `notice`, `data`, `strings`, `titles` and `shell`) are in [`koma-ui-model`](../koma-ui-model/README.md)
([ADR-0075](../../docs/adr/0075-interface-logic-without-slint.md)). This crate re-exports them under the same names, so
`koma_ui::shell` is `koma_ui_model::shell`.

With Slint types:
- `bind` — `Bridge::new(window, clock, events)` connects a window to a `Shell`; `update` changes the shell and shows the
  result; `set_reduced_motion`; `show_strings` fills the `Strings` global; `show_window_buttons` sets the window buttons; `show_restore` fills `RestoreBridge`;
  `show_confirm` fills `ConfirmBridge`. Both sheets report their buttons through `acted` of their global. `show_files`
  and `show_folder` draw a view-model on the page with that focus scope; what is chosen there arrives at
  `FilesBridge.chosen`. The films and shows of a folder are poster cards in the `PosterGrid` of the Films and Shows
  pages: the grid reports the span near the visible part at `FilesBridge.titles-visible`, and `show_folder` takes the
  same image resolver as `show_titles`. `show_library`, `show_add_files` and `show_settings` fill `LibraryBridge`, `AddFilesBridge` and
  `SettingsBridge`. `show_titles` fills one tab's `TitlesState` and `TitleCardCell` rows from a `TitlesPage`, taking an
  image resolver `Fn(&PictureRequest) -> Option<slint::Image>` (it never asks the pictures service itself) and keeping
  existing rows by identity. `apply_pictures` puts arrived pictures into rows matching a `PictureRequest` by `(key, size)`
  so titles sharing a poster key all receive it, leaving other fields and unmatched rows alone; `clear_titles` resets a
  tab to its default "Looking…" state and `clear_pictures(scope, titles)` drops a folder page's model by scope or, when
  `titles` is `Some(kind)`, clears that tab. `show_player` opens the player screen with a `PlayerView` (it also opens
  the shell's player layer) and `None` closes it; `show_video` gives or takes its picture. Back of the player goes
  through the shell (`Event::ClosePlayer`), a click on the picture and play/pause give `Event::Player(Toggle)`, and
  `PlayerBridge.moved` is the owner's to connect: the pointer moved, or a key that is not the player's own was used.
- `ui` — the generated code of `ui/app.slint`.

Slint:
- `ui/app.slint` — `ShellWindow`, a window without a frame (except on macOS) that routes keys and draws the window buttons
  and then menus, tooltips and toasts above its content, and the splash above all while `PageBridge.splash` is set; `AppWindow` adds the `TopBar`, `Page` host, database recovery `Sheet` (`Size.sheet-dialog-width`), and
  `Dialogs`, which shows the confirm sheet or the first start notice for its name.
- `ui/player.slint` — `PlayerBridge` and `Player`, the player screen (UI spec §2.9): over the pages and the top bar,
  below sheets, toasts and the window buttons, which hide with its controls. Its play/pause button stays while the spinner
  is drawn in it, because no key reaches a window whose focused element is invisible. Its top `Size.topbar-height` is a
  title bar (`WindowMoveArea`): dragging moves the window, a double click maximises or restores it, neither in full
  screen, and a click does nothing. There is one strip for shown and hidden controls, because a drag wakes the controls
  and must not lose the area that it began on; the back button lies in it, so that a drag from it moves the window, and, while
  hidden, leaves the pointer to it (`Control.takes-pointer`). The move itself is not tested headlessly (below).
- `ui/focus.slint` — `FocusBridge`, `FocusLink` for an element that can take the focus, `PressArea` for
  what only keeps presses from what is below it, `KeyRoot` for a window.
- `ui/components/` — `Control` (the base of all that can be pressed), `Button`, `RoundButton`, `Segmented`, `Switch`,
  `CheckBox`, `Slider`, `Field`, `Select`, `Card` (a picture with two lines, all of it one
  button; the ring goes around the picture, `lifts` is for posters, and children lie on the picture), `PosterCard`
  (168 × 252 poster, title, line and a 12-bulb progress row in the grid gap, created only when a bulb is lit, with
  the corner bulb for unwatched and the focus ring around the artwork only), `TitleListRow` and its local `TitleListState` enum (`loading`, `unwatched`,
  `inProgress`, `watched`; 48 × 72 poster, title, genres, year, length, score, status and a ring around the whole row),
  `LinkButton` (accent text button, e.g. Clear filters), `SortButton` (combobox pill showing the sort and filters),
  `Artwork`, `Bulb`, `Bulbs` (`described` hides the progress role when a card or row speaks it), `Spinner`, `Glass`,
  `Icon`, `Label`, `FocusRing`, `Tile` and `ListRow` (of the Files and folder pages), `TooltipArea` (gives a control a
  tooltip), `ScrollArea` (clips and scrolls, for pages, sheets and menus, with a bar that can be dragged).
- `ui/overlays/` — `AddFilesSheet`, `ConfirmSheet` and `NoticeSheet` (each a `Sheet` with its words or form), `Dialogs`, `Sheet` (its content comes from the screen that uses it; `actions` are the buttons at its foot, which do
  not scroll, and `acted(index)` tells which was used), `Menu`, `Toast`, `Tooltip`, and
  `OverlayBridge`.
- `ui/pages/` — `Screen`, the content of a page by its kind, with `FilesScreen`, `FolderScreen`, `LibraryScreen`, `SettingsScreen`, `TitlesScreen`,
  `FilesBridge`, `LibraryBridge`, `SettingsBridge` and `TitlesBridge`; `TitlesBridge` carries `TitlesState`, `TitleCardCell`,
  `TitleKindUi`, `TitleStateUi` and the `open-sort`, `chosen` and `visible` callbacks. `TitlesScreen` renders the films
  or shows header, note states, a `PosterGrid` (shared with the folder pages) or `Rows` of `TitleListRow`s; `PosterGrid` and
  `TitlesRows` report their first span after a 0 ms timer and then on each change, and cells outside the model use
  the explicit `EmptyTitle.cell` fallback (loading state, velvet placeholder).
- `ui/shell/` — `Page` (one for each `PageState` of `PageBridge.pages`; its content comes from the screen), `TopBar`, `Shelf`,
  `Rows` and `Grid` (only the items near the visible part exist), `Splash`, `WindowButtons`, and the globals `PageBridge`,
  `ListBridge` and `WindowBridge` (order and style of the window buttons, the window's state, and the space that a row at the
  top of the window keeps free for them). While a
  sheet or menu covers it (`PageBridge.covered`), Slint keeps the page as one picture and redraws it only when it changes.
- `ui/strings.slint` — the `Strings` global, one property for each static message.

`ui/theme/theme.slint` exports the globals; each token of the [catalogue](../../docs/design/theme-tokens.md) loses the
prefix its global already says (`type-body` is `Type.body`, `motion-nav` is `Motion.nav`).

- `Palette` — colours, materials, shades, opacity levels. `room` is the page colour's target; `room-from(artwork)`
  mixes it; `shade-hero-*` and `shade-backdrop-*` take the page's own animated colour.
- `Type` — a `TextStyle` (family, size, weight, line-height factor, letter spacing, italic) per text role;
  `hero-title(window-width)` clamps. Upper case is up to the component.
- `Space`, `Size` (`hero-height(window-height)` clamps), `Radius` (`pill(height)`) and `Elevation` (a `Shadow` per
  token, and the blur of the glass materials).
- `Motion` — durations, all 0 while `reduced` is true, except `idle`. `Easing` holds the curves: `page`
  (`ease-out-quart`) for `nav`, `tab`, `sheet`, `sheet-level`, `thumb`, `switch`, `menu-level` and
  `player`, `exit` (`ease-in`) for `hero-text-out`,
  `standard` (`ease-out`) for the rest.

Where the catalogue gives a range, there is one token per element with the mock-up's value: `surface-hover-*` and
`glow-*`.

- `Icons` — the icon images, and `named` for the icon of a menu line (including `funnel` and `tag`).

Title cards and lists add `Space.card-bulbs-gap`, `Space.bulb-corner-inset`, `Space.list-top`,
`Size.bulb-corner-ring`, `Size.list-status-gap`, `Size.title-row-height`, `Size.list-poster-width`,
`Size.list-poster-height`, `Size.poster-texts-height`, `Size.title-list-year`, `Size.title-list-length`,
`Size.title-list-score`, `Size.title-list-status`, `Radius.list-poster`, `Type.list-meta`, `Type.list-score`,
`Palette.corner-bulb-ring` and `Elevation.glow-corner`.

## Fonts and icons
`assets/` holds the files with their licences ([ADR-0017](../../docs/adr/0017-fonts-and-icons.md),
[notices](../../THIRD_PARTY_NOTICES.md)); `ui/theme/theme.slint` imports the fonts. The nine
icons of the Files and folder pages were fetched on 2026-12-30, `squares-four.svg`, `list.svg`,
`funnel.svg` and `tag.svg` for the Films and Shows pages on 2026-12-31, `play-fill.svg` and `pause-fill.svg` for the
player on 2027-01-02, the rest on 2026-12-23.

| File | Source | SHA-256 |
|---|---|---|
| `BigShouldersDisplay.ttf` | `ofl/bigshouldersdisplay/BigShouldersDisplay[wght].ttf` | `60e208dc276a1c35fc5b62e94f9fb959c40c11783a9eb7548175c14b1fbeb720` |
| `InstrumentSans.ttf` | `ofl/instrumentsans/InstrumentSans[wdth,wght].ttf` | `b24f1812584816958afcf22e22d08e44318c5e51651e25d2438efdde389b33b1` |
| `InstrumentSans-Italic.ttf` | `ofl/instrumentsans/InstrumentSans-Italic[wdth,wght].ttf` | `a74203cc5066a3b2f8de1a7b0887ef897773c2319dc86c911f8e85350cde0d07` |

- The fonts are from `https://github.com/google/fonts` at commit `ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9` (OFL 1.1).
- The icons are from the npm package `@phosphor-icons/core` 2.1.1 (MIT), whose archive has the SHA-256
  `313332be6190b724da24107addd781799b48bf76b13963f24501112ffe1baadd`. Only those in use are copied, with LF line ends.
  On 2026-12-31 that hash and the four new files (`squares-four.svg`, `list.svg`, `funnel.svg`, `tag.svg`) were checked
  against the archive, from its `assets/regular/` folder. On 2027-01-02 the same was done for `play-fill.svg` and
  `pause-fill.svg`, from `assets/fill/`.

## Invariants
- Each message of `koma-ui-model`'s `koma.ftl` without variables has a property in `ui/strings.slint`, in the same order
  (tested there).
- `PosterGrid` and `TitlesRows` report their first visible span only after a 0 ms `Timer`, so the pre-layout span is
  not sent; later changes report from the `changed` handler. A cell index past the end of the model, on the Films and
  Shows screen and on folder pages, uses `EmptyTitle.cell` (loading state, velvet placeholder; `TitlesScreen.empty-cell`
  for its rows), never an uninitialised row.
- `TitlesBridge` defaults both tabs to the loading state ("Looking…"); before Rust sets them the Films and Shows pages
  show that note only.
- `Bulbs` with `described: true` adds no progress-indicator role or label of its own, because the card or row's
  accessible description carries the state.
- In `.slint` files, colour, length and duration literals exist only in `ui/theme/` (`cargo xtask lint-tokens`).
- An opener has the focus before its layer opens: `Control` focuses itself before `clicked`.
- A folder page is shown (`show_folder`) as soon as it is open, also while nothing is known: a page without an element
  gives the focus to none.
- A page calls `FocusBridge.inserted(scope)` from its `init`, else arrow keys wait for its elements for ever. Elements
  that exist before the `Bridge` need no call unless they are in the main scope.
- Scope 1 is the top bar (`shell::BAR`), 8 the window buttons (`focus::WINDOW`), pages have scopes from 10 on, and those
  below zero belong to overlays. Tab reaches the window buttons unless a sheet or menu is open, an arrow key only leaves them,
  and using one, also with a screen reader and above a sheet or menu, does not move the focus (`Control.takes-focus`). In an
  overlay the element that takes the focus scrolls itself into view. A page and a shelf scroll to it when a key moved the
  focus, clear of the top bar, by the distance that `focus::list::scrolled` gives; a click scrolls nothing. The one exception is
  `Field`: its `TextInput` takes the focus itself and cannot be made larger than the page as `Control`'s `FocusScope` is,
  so a click on a field that is partly out of view lets Slint scroll it in, by the least distance and without regard to the
  top bar. That is accepted, because the text that is typed next must show.
- A screen creates one element for each number in a list's `cells`, at `cell-x` and `cell-y`, with the node `id(number)`,
  which is `<list>/<number>`. In a page, no other node may have an id that ends in a slash and a number.
- When the list scrolls the focused item away, its element is gone and the window takes the keys (`Shell::list_shows`), so
  that the next arrow key goes on from that item.
- Inside a shelf or grid Tab goes by the items' numbers too (`Shell::key`), because Slint's own order holds only the items
  that exist: a held Tab is faster than the scrolling and would leave the list in the middle. At the last item, or with
  Shift the first, the key is left to Slint once that item exists. A list tells its items and their number with
  `ListBridge.slide` whenever they change. For the same reason `Shell::gained` corrects Slint's choice when Tab enters a list:
  its first item, or with Shift its last one, and not the first or last that has an element.
- The splash waits for `PageBridge.drawn`, which the owner of the window sets once, after the first frame (`tell_first_frame`
  in the gallery): Slint tells only a rendering notifier in Rust of a drawn frame, and a window has room for one. Without it
  the splash stays. A slow start therefore does not shorten it.
- While the splash is up it takes the keys (`KeyRoot.covered`), also while it fades; clicks and the wheel reach the page
  as soon as the fade starts. Commands that do not come from the keyboard, as those of a gamepad will, have to ask for
  `PageBridge.splash` themselves.
- A screen reader reaches covered and disabled elements, so each `accessible-action-*` checks `active` first.
- A control in a sheet or menu that leaves takes the press and does nothing (`FocusBridge.leaving`), so that a double click
  acts once and does not reach the layer below. This is not `active`: Undo in a fading toast and window buttons above a
  sheet still work. The scrim of a leaving sheet and the backdrop of a leaving menu take presses in the same way, and hold
  the wheel back too. All of this lasts only as long as the exit: with reduced motion there is none, so the layer is gone
  at once and a second click reaches what is below.
- A click of the pointer on a menu line counts only if the menu showed that level when the click, or the run of clicks it
  belongs to, began (`Shell::takes_click`). Clicks are a run when each is less than 500 ms after the last and less than 10 px
  from it (`input::Press`), as Slint tells a double click by default. So the second click of a double click that opens a menu,
  a submenu or the level above chooses nothing, also with reduced motion, while a click elsewhere counts at once. Keys and
  screen readers are not asked. In the same way a click on a control of the current page counts only if that page was the
  current one when the clicks began, so the second click of a double click on a card does nothing on the page that the first
  one opens. The top bar is not asked, so Back can be clicked quickly. Two limits: the 500 ms are fixed, so where the system
  allows a slower double click, a second click after that time still counts; and quick clicks that go on at the same place
  stay ignored until a pause of 500 ms.
- Rows of a menu are matched by their id and changed in place while `Menu::turns` stays the same; a new level gets new
  elements, which slide in.
- Every `TouchArea` that takes presses asks `FocusBridge.pressed`, or is a `PressArea`: a `TouchArea` takes every button, so a
  bare one would swallow the mouse's back button. The `TextInput` of a `Field` is no `TouchArea`: it takes the left button
  itself, without asking, and leaves the back button to the field's `TouchArea` below it.
  `bind` turns that button into `Command::Back` one turn later. At once, it could disable the pressed element, which would then
  pass the press on to the one below, and Koma would go back twice. The splash is the exception: it keeps the button to itself, as it does the keys.
- A press on the track of a scroll bar brings the thumb there and does not go page by page: a grid of 10,000 films has
  hundreds of pages. In a menu that scrolls, the bar covers the last 14 px of the lines.
- A held Enter acts once: repeated presses are ignored.
- Sheets and menus accept the wheel, so that the page below does not scroll.
- A turn of the wheel over a shelf that goes both ways belongs to the shelf when more of it goes sideways, else to the page
  (`focus::list::drifts`). With Shift the two directions change places, so the wheel scrolls the shelf.
- The buttons at the ends of a shelf are controls with `pointer-only`: no census, Tab or arrow key finds them, and using them
  leaves the focus where it is. Give a shelf the `art-height` of its items, so that the buttons are centred on the pictures.
  `focus::list::Row` says where a click leads and whether a button shows. A run of clicks that began on such a control counts
  only for such controls (`Shell::takes_click`): the button goes at the end of the shelf, and the second click of a double
  click would open the card below it. Such a press does not move the focus either (`Shell::click_begins`). On a page that a
  sheet or menu covers, the buttons do nothing, also for a screen reader. The buttons are created when the pointer first comes over the shelf, so a page that is
  only looked at pays nothing for them.
- Opacity and transforms go on `Glass` itself, never on a parent.
- No `Glass` in the content of a page. While a sheet or menu covers the page, Slint keeps that content as one picture, and
  glass in it would no longer blur what lies outside, the page's background (read in Slint 1.19.1 on 2026-12-23:
  `visit_layer` in `i-slint-renderer-skia-1.19.1/itemrenderer.rs`). The top bar and the overlays are outside.
- Only `Palette.room` and `Motion` change at run time. Set `Motion.reduced` and never a single duration: that would
  replace its binding, and it would no longer follow `reduced`.
- A `Timer` on `hero-rotate` or `chase-step` runs only while that token is above zero.
- Slint skips animations by itself when the system asks for reduced motion on Windows; `Motion.reduced` is for the
  in-app setting, macOS and Linux ([ADR-0016](../../docs/adr/0016-motion-system.md)).
- Every module but `ui`, and the generated `probe` module of `tests/theme.rs`, has `#![forbid(unsafe_code)]`; `examples/gallery.rs` and `tests/theme.rs` deny it at their root and allow it on the generated module ([ADR-0059](../../docs/adr/0059-unsafe-in-generated-slint-code.md)).

## Slint facts (1.19.1, checked 2026-12-23)
- Easing properties are not allowed in a global that Rust can reach (`i-slint-compiler-1.19.1/langtype.rs`,
  `ok_for_public_api`), so `Easing` is a global of its own and is not exported to Rust.
- A picture from pixels in memory (`Image::from_rgb8`) has no cache key: it is converted and uploaded again for each element that
  shows it (`i-slint-renderer-skia-1.19.1/cached_image.rs`). Give artwork as a texture (`Image::try_from`), as the gallery does.
- A cached picture of elements (`cache-rendering-hint`) is drawn again when a property that its drawing read may have changed,
  also when the new value is the same. A binding with `&&` reads only up to the first false part, so the order counts.
- An animation with a zero duration completes at once (headless test).
- An animation starts only from a value that was read before the change, as a drawn property is. An overlay therefore
  reads its closed values in `init`: its opening may come before the first frame.
- A `TouchArea` that gets disabled while it handles a press passes the press on to what is below it
  (`i-slint-core-1.19.1/items/input_items.rs`). The scrim of a leaving sheet and the backdrop of a leaving menu therefore
  stay enabled and ignore the press instead.
- After a change of an `if` or a model, the handlers of the old elements can still run once, after the `init` of the new
  ones. An id that is used by both would focus the old one, so the ids of menu lines contain their level.
- `focus()` on a `FocusScope` that is disabled gives the focus to another element, so `Control` and `Field` ask
  `active` first (headless test).
- In `init`, a layout does not have the height of its `for` and `if` elements yet. A menu therefore chooses its side when it
  opens, one turn later (headless test).
- `TouchArea` reports `double-clicked` only after `clicked` and gives no click count (`i-slint-core-1.19.1/items/input_items.rs`),
  so an element cannot tell the second click of a double click that began on another one. The time between the clicks, which
  Slint takes from the desktop (`i-slint-backend-winit-1.19.1/lib.rs`, `click_interval`), is not given to the application.
- `TouchArea` calls `moved` while any button is down, but `pressed` is true only for the left one
  (`i-slint-core-1.19.1/items/input_items.rs`).
- `TextInput` has a built-in `accessible-action-set-value` that ignores `enabled`
  (`i-slint-compiler-1.19.1/passes/lower_accessibility.rs`), so `Field` has its own.
- A `Flickable` glides for 180 ms after a turn of the wheel unless the system asks for reduced motion
  (`i-slint-core-1.19.1/items/flickable.rs`); `Motion.reduced` does not reach it.
- The testing backend does not find elements that a `Flickable` clips away entirely.
- Slint scrolls every `Flickable` around an element that takes the focus, also after a click, by the least distance that
  shows it (`i-slint-core-1.19.1/window.rs`, `publish_focus_item`), but not for an element larger than the view (headless
  test). In a page, the `FocusScope` of `Control` is therefore larger than any window (`Size.beyond`), and Koma scrolls.
- A `Rectangle` component outside a layout is as wide as its parent unless it gets a width.
- With Shift held, a `Flickable` swaps the two directions of the wheel, except on macOS, where the system does it
  (`scroll_delta` in `i-slint-core-1.19.1/items/flickable.rs`); `TouchArea.scroll-event` gets them as they came (2026-12-24).
- `flicked` tells of the wheel, a trackpad and a finger, not of `scroll-to` (same file, 2026-12-24). It does not tell of a turn
  that stops a glide without scrolling, as one up or down over a shelf (headless test).
- When the content of a `Flickable` gets smaller during a glide, the glide jumps to the new end. `Shelf` therefore stops it
  before it leaves a turn to the page (headless test).
- A binding of a visible element that reads a changing value can make Slint draw an extra frame, also when its result stays the
  same ([measured](../../docs/testing/performance.md#the-buttons-of-a-row-2026-12-24)). `ShelfButton` copies the result to a plain
  property in a `changed` handler and binds to that.
- A `TouchArea` around others has `has-hover` also while the pointer is on one of them; one below them does not (headless test).
- The phases of a trackpad's events (`Started`, `Moved`, `Ended`) are not in Slint's public events. The tests send them with
  the hidden `WindowEvent::internal` of `i-slint-core`, a dev-dependency for that only.
- A `Flickable` that can scroll sideways takes every turn of the wheel with a sideways part and drops the rest of it
  (`i-slint-core-1.19.1/items/flickable.rs:591-604`); `interactive` does not change that. One whose content is as wide as
  itself leaves the turn to what is below. `Shelf` does this for the one event: a `TouchArea` above the content sets
  `drifting` before the `Flickable` gets the event, and one below the `Flickable` clears it (headless test with wheel
  events; a trackpad's have other phases, and the owner ran the steps of V-73 on 2026-12-24 and reported them working).
- `WindowMoveArea` takes over a press once the pointer has moved 8 px, also one on a control inside it, which then is not
  clicked (`i-slint-core-1.19.1/items/drag_n_drop.rs`; headless test). The testing backend counts the moves only with its
  `internal` feature, which changes its other functions, so the tests check the click alone.
- A double click can be made with a click that opened the screen: after a click on a page's tab, two more clicks at the
  same place on the player's title strip call `double-clicked` there (headless test, 2027-01-02). So the strip asks
  `takes-click`, as controls do.
- On Wayland winit does not know whether a window is minimised (`is_minimized` gives `None`,
  `winit-0.30.13/src/platform_impl/linux/wayland/window/mod.rs:368`), so Slint's `minimized` stays true after the window is back.
  Then a second request to minimise does nothing, and Slint no longer follows the desktop's maximised state
  (`i-slint-backend-winit-1.19.1/winitwindowadapter.rs:1357`). `bind` sets it back when the window becomes active again, which
  Slint tells only the element with the focus, or when the pointer is pressed (headless tests; the owner ran the
  steps of V-24 on 2026-12-24 and reported them working). A mere move of the pointer does not count: on X11 it may come before the
  window goes and would bring it back.
- `close()` of a window asks `on_close_requested` first, like the desktop's own close button.
- The outer 6 px of a frameless window belong to resizing (`Size.resize-border`), and the scroll bar of a page lies there.
  While the pointer is on that bar (`WindowBridge.scroll-bar-scope`), the border is only the 2 px beside it. Slint reads its width
  at each move of the pointer, before the elements get the move, and a press uses what the last move found
  (`i-slint-backend-winit-1.19.1/winitwindowadapter.rs:1690-1745`). So the narrower border counts from the second move on
  the bar; the bar's area is 14 px wide, so that the pointer usually is on it before it gets to the border. Sheets and menus
  keep farther from the edge and need none of this.
- `resize-border-width` works only while the window has no frame, and takes the press before any element
  (`i-slint-backend-winit-1.19.1/drag_resize_window.rs`). It is 0 while the window is maximised or in full screen.
- Physical lengths (`phx`) are not allowed in a global, which does not know the scale; hence the components `Sharp` (icons) and `Hairline`
  (separators) in `ui/theme/`.
- A `Path` with a viewbox is fitted into its element less the stroke width (`i-slint-core-1.19.1/items/path.rs:165-197`), so
  two strokes of different width over the same path need elements of different size.

## How to test
`cargo test -p koma-ui`: headless, with Slint's testing backend and mocked time; it opens no window and needs no GPU.
`cargo test -p koma-ui-model` covers the pure `titles` view-model and data types. The titles bind tests live in
`src/bind/tests/titles.rs` and use the real `TitlesScreen` through the `titles-screen` property of `tests/test-window.slint`
(the `TitlesFallbackProbe` window checks the `empty-cell` fallback). `tests/sheets.rs` uses the interface's own window, for what `ui/app.slint` alone does.
The logic has its own tests (`cargo test -p koma-ui-model`); they do not run for `-p koma-ui`.
`build.rs` also compiles two files that only the tests use, because Rust reaches Slint globals through a component:
`tests/test-window.slint`, whose `AppWindow` takes the place of the real one in the unit tests, and
`tests/theme-probe.slint`. The headless backend draws nothing and does not read colours, radii or shadows. The unit tests check
those of an element in `tests/test-window.slint` that has them as properties: that titles are not cut off, that the ring of a
square element is square and that a close button keeps its fill under the pointer. The rest of the look (glass, shadows, that
the bulbs of the spinner do not glow, text as drawn) is checked by eye in the
gallery: `cargo run -p koma-ui --example gallery` opens a normal window. The buttons on its Home page open the Files and
folder pages in each state. Its Films page has 10,000 items and the title-screen demos (grid, list, loading, empty, no
matches) with a live sort menu, and its Shows page has all controls and the switches for reduced motion, the
pseudo-locale and the flat window buttons of Windows. On Linux it
follows the desktop's button order and reduced motion. It includes `src/bind.rs` as a module of its own,
because its window is another Slint component than the interface's. It was compared with the mock-up on Linux on 2026-12-23, at
960 × 600, 1440 × 900 and 1920 × 1080. With `-- --player PICTURE` it opens the player over that still picture, which was compared
with the mock-up's `player-basic` on 2027-01-02 (a private X server with lavapipe, 1440 × 900). With `-- --measure` it plays scrolling, pages, sheets and menus and prints how long the
frames take ([results](../../docs/testing/performance.md#step-7-the-interfaces-frames-2026-12-23)); use `--release` for that.
