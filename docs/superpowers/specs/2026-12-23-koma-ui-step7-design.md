# Koma UI shell — phase 1 step 7 design

- **Status:** Draft. The owner's answers to the questions in [§13](#13-open-questions-for-the-owner) came on 2026-12-23; everything else marked **[Call]** is a builder's choice.
- **Date:** 2026-12-23
- **Roadmap:** phase 1 step 7 ([roadmap](../../roadmap.md)): `koma-ui` shell, theme tokens, focus engine, motion, in-window overlays, window chrome
- **Plan:** [2026-12-23-phase1-step7-koma-ui.md](../plans/2026-12-23-phase1-step7-koma-ui.md)
- **Contract:** [UI spec](../../design/ui-spec.md), [theme tokens](../../design/theme-tokens.md), [Slint mapping](../../design/slint-mapping.md), [mock-up](../../design/mockup/README.md)
- **Decisions it follows:** [ADR-0003](../../adr/0003-slint-ui-with-skia-wgpu.md), [0007](../../adr/0007-centralised-theme-tokens.md), [0013](../../adr/0013-input-model-and-focus.md), [0016](../../adr/0016-motion-system.md), [0017](../../adr/0017-fonts-and-icons.md), [0019](../../adr/0019-workspace-and-crate-boundaries.md), [0020](../../adr/0020-window-chrome-and-resizing.md), [0024](../../adr/0024-marquee-visual-design.md), [0025](../../adr/0025-video-and-ui-composition.md)

## 1. Goal and scope

Step 7 builds the frame that every screen of step 11 sits in: tokens, fonts, icons, basic components, focus, navigation, overlays and window chrome. It ends with a gallery window that shows all of it with synthetic content.

| In step 7 | Left to |
|---|---|
| Theme globals, fonts, icons, `Strings` global, string-literal lint | — |
| Focus engine, page stack, overlays, keyboard map | — |
| Buttons, segmented control, switch, check box, slider, field, select, focus ring, bulbs, artwork placeholder, glass | — |
| Top bar, page host, shelf and grid virtualisation, scroll bar, splash | real screens and their data, the page-colour wash and the levels inside a sheet (`motion-sheet-level`): step 11 |
| Window chrome and OS preferences on Linux | Windows and macOS native code: see [question 2](#13-open-questions-for-the-owner) |
| A gallery example | `koma-app` window and the player UI: step 11 |
| — | saved window position, tabs and settings: `koma-db`, step 8, wired in step 11 |

`koma-viewer` stays as it is until step 11 ([ADR-0046](../../adr/0046-development-viewer-crate.md)). The zero-missed-frames measurement stays the exit criterion of step 11.

## 2. Verified facts

Read in the Slint 1.19.1 sources (the version in `Cargo.lock`) on 2026-12-23. "Run" means also run in a throwaway headless test on the same day, with `i-slint-backend-testing` 1.19.1.

| Fact | Source |
|---|---|
| Every element has `absolute-position`; it is computed through ancestor transforms when read. Run: it follows a `Flickable`'s scroll offset and a parent's `transform-scale` | `i-slint-compiler/typeregister.rs:431`, `passes/lower_absolute_coordinates.rs` |
| A `changed` handler runs in the turn after the property changed, not inside the setter. Handlers triggered by other handlers run in a later round of the same turn. Run: a second-round handler ran after all first-round ones | `i-slint-core/properties/change_tracker.rs:237` |
| In one turn, timers fire before `changed` handlers. Run | `i-slint-core/context.rs`, `update_timers_and_animations` |
| An element removed by a condition can still answer `changed` until the tree is next updated. Run | `i-slint-core/window.rs`, `ensure_tree_instantiated` |
| A property set in `init` does not animate: the element appears in its final state. Run. Inserted closed and opened in a later turn, it animates. Run | same test |
| An animation with a zero duration finishes at once, without time passing. Run | `i-slint-core/properties/properties_animations.rs` |
| Reduced motion in Slint's context makes every animation jump to its target. Run. Only a backend can set it; the public API cannot | `i-slint-compiler/llr/lower_expression.rs`, `i-slint-core/context.rs` |
| Keys go to `capture-key-pressed` from the window down to the focused item, then to `key-pressed` back up, and only then does Tab move focus. Run: a capturing root scope sees Tab and arrows first. With nothing focused, no element receives a key. Run | `i-slint-core/window.rs:1395-1500` |
| Tab walks the whole tree, wraps around, and skips items that are hidden or do not accept focus | `i-slint-core/window.rs`, `move_focus` |
| Slint globals cannot hold animations | `i-slint-compiler/object_tree.rs`, `disallow_non_member_content` |
| `Flickable` has `scroll-to(position, ScrollBehavior)`; with reduced motion, smooth becomes instant. The smooth scroll is a spring with a fixed stiffness, not a duration | `i-slint-core/items/flickable.rs:299, 1151` |
| `ListView` virtualises vertical lists. `Window` has `no-frame`, `resize-border-width`, `minimized`, `maximized`, `full-screen`, `close()`; resize borders work only without decorations | `i-slint-compiler/object_tree.rs:2124`, `i-slint-backend-winit/drag_resize_window.rs` |
| `WindowMoveArea` starts moving after a drag threshold, so a `TouchArea` inside it still gets clicks and double clicks | `i-slint-core/items/input_items.rs:295` |
| `AccessibleRole` has no dialog, menu or menu-item role | `i-slint-common/enums.rs` |
| The testing backend allows one backend per test thread, uses mock time (timers and animations) and a mock renderer. `ElementHandle` lookups need debug information (`CompilerConfiguration::with_debug_info(true)`) | `i-slint-backend-testing/lib.rs` |
| `backdrop-blur` works on the element's own `opacity`, but inside a parent with `opacity` below 1 it blurs only that parent's content | `i-slint-compiler/builtin_elements.rs`, Backdrop Blur |

Outside Slint, checked 2026-12-23:

- On the development machine (GNOME, outside a sandbox) the settings portal's `Read` returns `org.gnome.desktop.wm.preferences button-layout` and `org.gnome.desktop.interface enable-animations`, the same values as `gsettings`. Its `org.freedesktop.appearance` group also has `reduced-motion`. Reading them inside Flatpak is still open (V-23, V-25).
- Licences (crates.io metadata): `fluent-bundle` 0.16.0 Apache-2.0 or MIT; `unic-langid` 0.9.6 and `sys-locale` 0.3.2 MIT or Apache-2.0; `gilrs` 0.11.2 Apache-2.0/MIT; `zbus` 5.19.0 MIT, already in the tree through Slint's winit backend. `cargo deny` checks what they pull in.
- `gilrs-core` 0.6.8 needs `libudev-sys` on Linux, a system library, and by default the `windows` crate on Windows.
- Fonts, from the Google Fonts repository: `BigShouldersDisplay[wght].ttf` (219,532 bytes, weights 100 to 900), `InstrumentSans[wdth,wght].ttf` (194,336 bytes) and its italic (202,128 bytes), all OFL.
- Icons: `@phosphor-icons/core` 2.1.1, MIT (npm registry).

## 3. Crate layout

Since 2026-12-30 ([ADR-0075](../../adr/0075-interface-logic-without-slint.md)) the modules without Slint types, from
`focus.rs` to `shell.rs` below, and `i18n/` are in `crates/koma-ui-model`. `koma-ui` keeps the rest and re-exports the
modules. The layout below is as step 7 built it.

```text
crates/koma-ui/
  build.rs             compiles the Slint files (coverage exclusion, as in koma-viewer)
  i18n/en/koma.ftl     English strings
  examples/gallery.rs  the development window
  src/
    focus.rs, focus/{spatial,list}.rs   focus engine
    nav.rs             tabs and page stack
    overlay.rs, overlay/place.rs        sheets, menus, toast, tooltip; placement
    input.rs           keys and gamepad buttons to commands
    chrome.rs          order, style and room of the window buttons
    strings.rs         Fluent bundle to the Strings global
    shell.rs           combines the modules: command in, state and effects out
    bind.rs            connects shell.rs to the generated types
    ui.rs              generated Slint code (coverage exclusion)
  ui/
    theme/  components/  overlays/  shell/  strings.slint
```

- The modules from `focus.rs` to `shell.rs` are plain Rust and do not name a Slint type. They hold every decision and are tested without a window.
- `bind.rs` holds no decisions. The headless component tests cover it, so it needs no exclusion.
- **Unsafe code [Call]:** Slint's generated code contains `#[allow(unsafe_code)]`, which `forbid` rejects. As in `koma-viewer`, the crate root uses `#![deny(unsafe_code)]`, only `ui.rs` allows it, and every module Koma writes has `#![forbid(unsafe_code)]`. [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md) names only some crates for this arrangement, so the plan records it in a new ADR.

## 4. Theme

The globals follow [ADR-0007](../../adr/0007-centralised-theme-tokens.md): `Palette`, `Type`, `Space`, `Size`, `Radius`, `Elevation`, `Motion`, `Icons`, plus `Easing`, because Slint does not allow easing properties in a global that Rust can reach. `Motion.reduced` turns every duration into zero.

The UI spec and the mock-up use some timings that have no token yet. Step 7 adds them to [theme-tokens.md](../../design/theme-tokens.md#8-motion) and `motion.slint` with the same values **[Call]**:

| Token | Value | Reduced | From |
|---|---|---|---|
| `motion-thumb` | 200 ms `ease-out-quart` | 0 | UI spec §5, segmented control |
| `motion-switch` | 180 ms `ease-out-quart` | 0 | mock-up, switch (its track colour fades with `ease-out`) |
| `motion-toast` | 200 ms `ease-out` | 0 | mock-up, toast fade |
| `motion-menu-level` | 160 ms `ease-out-quart` | 0 | mock-up, submenu slide of 24 px |
| `motion-splash-step` | 70 ms | all lit | UI spec §1 |
| `motion-splash-bulb` | 120 ms `ease-out` | 0 | mock-up, one splash bulb lighting |
| `splash-lead`, `splash-hold` | 150 ms, 350 ms | 0 | mock-up, before the first bulb and after the last |
| `motion-splash-out` | 400 ms `ease-out` | 0 | mock-up, splash fade-out |
| `toast-stay` | 4 s | 4 s | UI spec §4 |
| `tooltip-delay` | 600 ms | 600 ms | UI spec §4 |

**Fonts:** the three variable fonts above are bundled with their licence files and imported by the Slint files. [ADR-0017](../../adr/0017-fonts-and-icons.md) already settled that variable weights work. The static Instrument Sans files stay, for libass only.

**Icons:** only the Phosphor SVGs in use are copied in, coloured with `colorize` and named by the `Icons` global.

**Glass:** one `Glass` component with a tint, a blur and an optional supplied backdrop image. Without an image it uses `backdrop-blur`; over video, step 11 supplies the blurred frame ([ADR-0025](../../adr/0025-video-and-ui-composition.md)).

## 5. Focus engine

### 5.1 Model

- A focusable element is a `FocusNode` (Slint) with a **scope** and an **id** that is unique in the scope. A scope is a layer or a page: the top bar, each page, each sheet, the menu, the window buttons.
- The engine (Rust) holds the active scopes, the focused node, the last focused node of each scope, and whether the ring shows.
- Active scopes: the menu if one is open; else the top sheet; else the player; else the top bar and the top page. The window buttons are left out of arrow navigation, so an arrow key never lands on Close, but Tab reaches them while no menu or sheet is open **[Call]**; the pointer always does.
- A toast with Undo adds its own scope to the active ones while it shows, so Undo works without a mouse (AGENTS.md §4). It never takes the focus by itself; [§5.3](#53-choosing-the-target) says how the arrow keys get there.
- A node is enabled only while its scope is active. Slint's own Tab order then stays inside an open sheet, because Tab skips scopes that do not accept focus and wraps around.

### 5.2 Where the rectangles come from

Slint cannot list focusable elements and has no callback for a removed one, so a registry filled from `init` would go stale and would need an update on every scroll frame. Instead the engine asks when it needs the answer **[Call]**:

1. An arrow key arrives. Rust adds one to `FocusBridge.census`.
2. In the next turn every enabled node reports its scope, id and rectangle from its `changed` handler.
3. The root element's handler triggers a second `changed` round, which calls `resolve`. All reports are in by then ([§2](#2-verified-facts)).
4. The engine picks the target and sets `FocusBridge.target`; that node takes Slint focus.

An arrow key that comes before a new page or layer has elements waits: a page tells `FocusBridge.inserted` from its `init`, and then the engine starts a census (`FocusEngine::created`).

This costs nothing while idle or scrolling. Reports for scopes that are no longer active are dropped, which covers elements that were just removed. A second arrow key before `resolve` waits in a queue, so key repeat loses nothing.

### 5.3 Choosing the target

The mock-up's rule: a candidate must lie beyond the current element's edge in the pressed direction, with 4 px of overlap allowed. The score is the distance between centres along the direction plus 2.2 times the distance across it; the lowest score wins, and the first reported in reading order wins a tie. With no current element, the first node in reading order (top to bottom, then left to right) is chosen.

Two layers lie over the page and need rules of their own **[Call]**:

- **The top bar** may be nearer than what the page has scrolled away behind and above it. A move therefore stays in its scope while there is a candidate, and leaves it only at its end.
- **Undo in a toast** lies at the bottom of the window, over content that goes on below it, so that by the first rule, or inside a list by §5.4, a long page would always pass it. Down therefore goes to Undo when Undo lies below the current element and could no longer be reached from the next one, which is the case before the page scrolls on under the toast. This holds in a page, a sheet and a list alike. Down again goes on from the element that had the focus before, so that no row is left out and the column stays; an element that is already beside Undo passes it. Up from there and then Down reaches Undo again. When the focused item of a list is scrolled away, so that it has no element, Down first goes to the next item, which brings the list back into view, and Undo follows from there; after the last item Undo comes at once. Left, Right and Up do not look for Undo while the scope has a candidate.

### 5.4 Lists

Only visible items of a shelf or grid exist, so inside a list the engine moves by model index: left and right by one, up and down by one row in a grid. At an edge it falls back to §5.3, without the list's own items, but Left and Right never leave a list with a single row, as a shelf is: they stop at its ends (owner, 2026-12-24) and bring the item there back into view if it was scrolled away **[Call]**. A grid whose items fit in one row counts as such a list **[Call]**. They leave a row of a grid only at the sides of the whole grid, also from a short last row, which therefore ends as the full rows do: Right on its last item does not jump up to the row above, to a button of the top bar or to Undo **[Call]**. When Left or Right comes from outside a shelf to an item of a shelf in another row, as to one beyond the window's edge, Right goes to the first item of that shelf (owner, 2026-12-24) and Left, which goes back, to its last one **[Call]**. A shelf beside the element is entered at the nearest item, and so is every grid, and every list by Up and Down. A list of which no item exists, because it is far out of view, stands for its first item in §5.3, or for its last one on the way up. Its place is then the point on the near side of the list that is nearest to the current element's centre, because the middle of a wide or tall grid may be farther than what lies beyond it. The move is:

1. Slint focus is parked on the page's root scope, because a destroyed focused item would leave the window without a key receiver.
2. The list scrolls the target into view, smoothly, or instantly with reduced motion.
3. The item takes focus when it exists: a node checks `target` in `init` as well as in `changed`, since `changed` does not run for the first value.

Tab moves inside a list by index as well, in the same three steps: Slint's own order holds only the items that exist, so a held Tab, faster than the scrolling, would leave the list in the middle. After the last item, or before the first with Shift, Slint moves the focus on, as soon as that item exists ([ADR-0013](../../adr/0013-input-model-and-focus.md): the two orders agree). When Slint so comes to a list, it takes the first item that has an element, or with Shift the last one, wherever the list is scrolled; the engine then moves the focus to the first item of the whole list (owner, 2026-12-24), or with Shift to the last one **[Call]**, so that Shift+Tab goes back the way that Tab came.

Outside lists, every node of the page exists, also those scrolled out of view, so a census can choose one. Whenever a node gains the focus by a key, Tab included, the page and the row around it scroll by the least distance that shows it whole and clear of the top bar ([UI spec §6](../../design/ui-spec.md#6-input), [accessibility](../../accessibility.md#requirements)). The distance is computed in Rust from the reported rectangle. In a sheet or menu, which has no top bar, the element does it itself with Slint's `ensure-visible`, at once.

### 5.5 Ring and pointer

The ring shows after keyboard or gamepad input and hides after a pointer press, as theme tokens §3 and the mock-up say. A click still moves the focus. Text fields show focus on their container; cards ring their artwork.

## 6. Navigation

`nav.rs` holds the current tab and a stack of pages. Each page has an id, a route and a phase: `Entering`, `Shown`, `Covered`, `Leaving`. Its saved focus is kept by `FocusEngine`, under the page's scope.

- **Push** adds a page and covers the one below. **Pop** marks the top page as leaving and uncovers the one below; the page is removed when its animation has run. Further pops during the animation act on the next page.
- **Tab switch** crossfades: the new page fades in over the old one, which stays opaque until it is removed. It replaces the whole stack, so a tab always opens at its first page: the [UI spec §1](../../design/ui-spec.md#1-global-structure) says so and the mock-up does it.
- Covered pages stay in the tree, invisible, so their scroll position survives **[Call]**. A limit on the depth is not needed for the routes in the UI spec.
- The page below is dimmed by a `house`-coloured rectangle over it, not by opacity on the page, so that glass on it keeps its blur.
- Pushing the route that is already on top does nothing.
- A new page focuses its first node, as in the mock-up; a page that is uncovered gets its saved focus back.

## 7. Overlays

`overlay.rs` holds a stack of sheets, at most one menu, one toast and one tooltip. All are drawn inside the window.

- **Enter and leave.** An overlay is inserted closed. Its `init` tells Rust, which opens it one turn later through a zero-delay timer; opening it in `init` would skip the animation ([§2](#2-verified-facts)). Closing sets `Leaving`, and a timer of the token's duration removes it. With reduced motion the duration is zero.
- **Sheets** stack, trap focus, focus their first control, and give the focus back when they close. Esc, the close button and a press on the scrim close the top one. A sheet on its way out ignores presses on its controls, so that a double click acts once. The scrim and the panel are siblings, so the scrim's fade does not affect the panel's blur.
- **Menus** open 8 px below their anchor, or above it when there is no room, and stay 8 px from the window edges. Width is 240 to 340 px. A submenu replaces the list in place; the menu keeps the side it opened on, also when the submenu has another height. Up and Down wrap; Right or Enter opens a submenu; Left or Esc goes back; Esc on the first level closes. A press outside closes the menu and does nothing else. Opening a menu closes the other one. An item can keep the menu open; the caller then gives it new items, and the level and the selection stay. A menu longer than the window scrolls inside.
- **Toast:** a new one replaces the old one. The optional Undo returns a token to the caller; the button stays while the toast leaves.
- **Tooltip:** after 600 ms of hover, centred 8 px below the button, else above; a press hides it, and so does the end of its button's layer or page.
- **Layer order**, bottom to top: page, top bar, player, sheets, window buttons, menus, tooltip and toast.
- **Accessibility:** Slint has no dialog or menu roles, so sheets use `Groupbox` and menu items `Button`, both labelled, as [accessibility.md](../../accessibility.md) allows **[Call]**.

## 8. Input

`input.rs` maps a key with its modifiers, or a gamepad button, to a `Command`: `Move(Direction)`, `Activate`, `Back`, `Search`, `Settings`, `ItemMenu`. Mouse and touch call the same commands through the components.

- The shell's root scope captures keys. It passes a key on when a text field has the focus and the key edits text: Left, Right, Backspace, Space, `/` and any other character.
- Player keys (UI spec §6) are part of step 11, which adds a second map used while the player is on top.
- Gamepad buttons and stick are mapped here with a dead zone and key repeat; reading the device is [question 4](#13-open-questions-for-the-owner).
- The dead zone, the repeat delay and interval, and the turn threshold that keeps a stick near a diagonal on its axis are constants in `input.rs`, not theme tokens: they describe the input, not the look **[Call]**.

## 9. Motion preference

`Motion.reduced` is true when the setting in Appearance (Full or Reduced, [UI spec §2.8](../../design/ui-spec.md#28-settings---settings-ctrl)) is Reduced or when the OS asks for it; the setting cannot override the OS ([theme tokens §8](../../design/theme-tokens.md#8-motion)). `koma-platform` reads the OS preference on Linux and macOS. On Windows Slint reads it and skips its animations, but not Koma's timers (spinner, splash, hero rotation, exits), and its public API does not tell the value; so `koma-platform` reads the same Windows setting (`SPI_GETCLIENTAREAANIMATION`, at start and when the window gains focus, as Slint does) with task 18. A change applies at once: running animations finish at their target. Rust reads the exit durations from the `Motion` global, so each value exists once.

## 10. Strings

- Messages are in Fluent files. `strings.rs` gives the text for each key and `bind.rs` sets the property of that name in the `Strings` global; a test compares the keys of the `.ftl` file with the properties.
- `fluent-bundle` is used directly. `fluent-templates` adds loaders and macros that Koma does not need **[Call]**.
- `cargo xtask lint-tokens` learns to reject a non-empty string literal given to a user-visible property (`text`, `title`, `placeholder-text`, `accessible-label`, `accessible-description`, `accessible-value`) outside `ui/strings.slint`. Ids and icon paths stay allowed.
- A pseudo-locale lengthens every string by about 40 %, adds accents ([i18n](../../i18n.md#strings)) and is available in the gallery.

## 11. Window chrome

- `chrome.rs` turns a button-layout string such as `:minimize,maximize,close` into an ordered list. Unknown names are ignored. Buttons named left of the colon are drawn at the right too, because the UI spec puts Linux buttons at the right **[Call]**. An empty or unreadable setting (no colon and no known name) gives minimise, maximise, close; a layout without `close`, or without any button, is respected.
- **Linux:** frameless window, resize borders from Slint, top bar inside a `WindowMoveArea`, double click maximises. `koma-platform` reads the button layout and the motion preference through the settings portal with `zbus` and watches them for changes, off the UI thread ([README](../../../crates/koma-platform/README.md)). Motion is reduced when GNOME's `enable-animations` is off or the setting that all desktops share, `org.freedesktop.appearance reduced-motion`, asks for it **[Call]**.
- **Windows:** the buttons are drawn by the same component in the flat 46 × 68 form. Snap layouts need the native hit test in `koma-platform`.
- **macOS:** no drawn buttons; the top bar starts at 100 px. Centring the system buttons needs native code in `koma-platform`.
- If the check of V-24 shows that a frameless window does not work well on a desktop, that desktop gets native decorations ([ADR-0020](../../adr/0020-window-chrome-and-resizing.md)).
- The buttons are hidden in full screen. Fading with the player controls is a property that step 11 drives.

## 12. Testing

- Pure modules: unit tests in the module, each able to run alone ([ADR-0056](../../adr/0056-mutated-module-tests-first.md)).
- Components: headless tests with mock time. They check state, geometry, focus order, labels and motion, both normal and reduced. The mock renderer draws nothing, so they prove no pixels.
- Look: the gallery is compared with the mock-up by eye on Linux. This closes V-16, V-18, V-19, V-24 and the Linux part of V-20.
- **Mutation cost:** every mutant rebuilds `koma-ui` with its generated Slint code. The cost per mutant is unknown until the first components exist; the plan measures it there and sets the batch size from it.

## 13. Open questions for the owner

The coordinator passed on the owner's answers on 2026-12-23. Task numbers refer to the [plan](../plans/2026-12-23-phase1-step7-koma-ui.md). Question 3 (tab stacks) is gone: the UI spec settles it ([§6](#6-navigation)).

| # | Question | Recommendation | Blocks | Answer (2026-12-23) |
|---|---|---|---|---|
| 1 | `koma-platform` is roadmap step 10, but window chrome and reduced motion in step 7 need it. Create it now, with only those parts? | Yes. Credentials and media keys stay in step 10 | 16, 17 | Yes, with only the window chrome and reduced motion |
| 2 | The Windows PC and the MacBook are not available, so native window code for them cannot be checked by hand (CI only compiles and tests it). Build it now unchecked, or wait? | Wait. Finish step 7 on Linux and do tasks 18 and 19 when a machine is available, before step 11 ends | 18, 19 | Wait for the machines |
| 4 | Read real gamepads in step 7, or in step 11 with the player? `gilrs` adds a system library (libudev) to the Linux packages | Step 11. The mapping is built and tested now | 20 | Step 11 |

The minimum window width for Windows 11 snap zones is already with the owner ([design doc §19](2026-12-01-koma-design.md#19-pending-owner-decisions)). It blocks nothing here: the width is one token.

## 14. Still to verify

- Existing rows due in this step: V-16, V-18, V-19, V-20, V-21, V-22, V-23, V-24, V-25, V-35, V-36, V-73 ([register](../../verify-register.md)).
- **[Verify]** (V-110) `gilrs` finds gamepads inside Flatpak, and its libudev dependency is met in each Linux package.
- **[Verify]** (V-111) KDE Plasma offers the button order and the reduced-motion setting through the settings portal. The portal documents a shared `button-placement` setting (2026-12-23), which Koma does not read.
