# Koma UI shell (Phase 1 Step 7) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `koma-ui` has the Marquee theme, a focus engine, page navigation, in-window overlays, basic components and window chrome, shown together in a gallery window.

**Architecture:** Every decision is in plain Rust modules without Slint types (`focus`, `nav`, `overlay`, `input`, `chrome`, `shell`). Slint files draw state and report events; `bind.rs` connects the two. `koma-platform` reads desktop settings and, later, holds the native window code.

**Tech Stack:** Rust 1.95.0 (edition 2024); Slint `~1.19.1` with `i-slint-backend-testing` `~1.19.1` for tests; `fluent-bundle` 0.16; `zbus` 5 in `koma-platform` on Linux.

**Spec:** [step 7 design](../specs/2026-12-23-koma-ui-step7-design.md). Read it with this plan; section numbers below refer to it.

## Scope

In: spec §4 to §11 on Linux, and the platform-independent parts for Windows and macOS.
Out: real screens and data, the player UI and the `koma-app` window (step 11); saved window position and settings (steps 8 and 11).

## Global Constraints

- AGENTS.md binds every task: tests first, 100 % line and region coverage, no missed mutants, no `unwrap`, `expect` or `panic!` outside tests, public items documented.
- `.slint` files hold no decisions. A condition that is more than a property comparison belongs in Rust.
- Colours, lengths and durations only in `ui/theme/`; user-visible text only from `ui/strings.slint`.
- Every interactive component has a focus node, a visible ring, a role and a label.
- Fade by colour alpha, never by opacity on a parent of glass. No `cache-rendering-hint` around glass.
- Every animation is tested with normal and with reduced motion.
- Each test thread starts the testing backend once: one `init_no_event_loop()` per test. Every `tests` module passes on its own ([ADR-0056](../../adr/0056-mutated-module-tests-first.md)).
- Do not start fullscreen windows or change display modes on the owner's desktop without asking.
- Each task ends with `cargo fmt`, `cargo clippy -p <crate> --all-targets --locked -- -D warnings` and the crate's tests passing. `TMPDIR` is on disk.
- The work stays uncommitted until the owner or the coordinator says otherwise. The commit subjects below are for that moment and follow AGENTS.md §6.

## Review Focus

1. **Holding an arrow key** in a grid while it scrolls: no step is lost and the window never ends up without a key receiver. Tests: `queued_moves_run_in_order` (task 4), `focus_survives_scrolling_its_item_away` (task 15).
2. **Closing things quickly:** Esc twice during a sheet's exit, back twice during a push, a menu opened while another closes. Tests: `back_during_exit_acts_on_the_next_layer` (task 7), `pop_during_push` (task 6).
3. **Focus return:** the opener of a closed sheet or menu gets the focus back, also when it no longer exists. Tests: `closing_returns_focus`, `a_vanished_opener_gives_the_first_node` (task 4).
4. **Small windows:** menus and tooltips at every edge of a 960 × 600 window stay inside it. Tests in task 8.
5. **Reduced motion switched on during an animation:** nothing stays half open. Test: `reducing_motion_finishes_an_exit` (task 14).

## Verified facts the tasks rely on

Spec [§2](../specs/2026-12-23-koma-ui-step7-design.md#2-verified-facts), checked 2026-12-23. The three that shape the code:

- `changed` handlers run a turn later, and a second round runs after all of the first. The focus census depends on it.
- An overlay must be inserted closed and opened in a later turn, or it does not animate.
- With nothing focused, no element receives keys.

## Lanes and order

| Lane | Task | Files (new unless noted) | Needs | Owner answer |
|---|---|---|---|---|
| A | 1 theme tokens | `koma-ui/{Cargo.toml,build.rs,src/lib.rs}`, `ui/theme/*`, `tests/theme*`; root `Cargo.toml`, `deny.toml` | — | — |
| A | 2 fonts, icons, missing motion tokens | `assets/fonts/*`, `assets/icons/*`, `ui/theme/{icons,motion,theme}.slint`, `THIRD_PARTY_NOTICES.md`, `docs/design/theme-tokens.md` | 1 | — |
| B | 3 string lint | `xtask/src/tokens.rs` (changed) | — | — |
| S | skeleton (see below) | `koma-ui/src/lib.rs` (changed), empty module files, shared types in `src/focus.rs` | 1 | — |
| C | 4 focus engine | `src/focus.rs`, `src/focus/spatial.rs` | S | — |
| C | 5 list movement | `src/focus/list.rs` | S | — |
| D | 6 page stack | `src/nav.rs` | S | — |
| E | 7 overlay state | `src/overlay.rs` | S (`Scope`) | — |
| E | 8 placement | `src/overlay/place.rs` | S (`Rect`) | — |
| F | 9 input map | `src/input.rs` | S (`Direction`) | — |
| F | 10 button order | `src/chrome.rs` | S | — |
| G | 11 strings | `src/strings.rs`, `i18n/en/koma.ftl`, `ui/strings.slint`; `koma-ui/Cargo.toml`, `Cargo.lock` (changed) | S | — |
| H | 12 bridge and first components | `src/{shell,bind,ui}.rs`, `ui/{app,focus}.slint`, `ui/components/{focus-ring,button,glass}.slint`, `build.rs`, `koma-ui/Cargo.toml` (changed), ADR | 2, 4 to 11 | — |
| H | 13 other components | `ui/components/*` | 12 | — |
| I | 14 overlays, select | `ui/overlays/*`, `ui/components/select.slint`, `src/bind.rs` (changed) | 12 | — |
| I | 15 shell and gallery | `ui/shell/*`, `examples/gallery.rs`, `src/{shell,bind}.rs` (changed) | 13, 14 | — |
| J | 16 desktop settings on Linux | `crates/koma-platform/*`; root `Cargo.toml`, `Cargo.lock`, `xtask/src/gates.rs` (changed), ADR | — | 1 |
| J | 17 window buttons | `ui/shell/window-buttons.slint`, `examples/gallery.rs` (changed) | 15, 16 | 1 |
| K | 18 Windows hit test | `koma-platform/src/windows.rs` | 17 | 2 |
| K | 19 macOS buttons | `koma-platform/src/macos.rs` | 17 | 2 |
| L | 20 gamepad device | decided with question 4 | 9, 15 | 4 |

**In parallel:**

- Now, next to task 1: task 3.
- Then the skeleton, one short step by the developer of task 1: every `pub mod` line in `src/lib.rs`, the empty module files, and the plain types `Direction`, `Rect`, `Size`, `Point` and `Scope` in `src/focus.rs`. After it nobody but task 12 edits `src/lib.rs`, and only lane C edits `src/focus.rs`.
- After the skeleton: lanes A (task 2), C, D, E, F and G at the same time. They share no source file, but C to G share one crate: code that does not compile in one lane stops the tests of the others. Each lane therefore works in a worktree of its own and brings its finished files back, or the lanes run one after the other.
- After task 12: tasks 13 and 14. Both add export lines to `ui/app.slint`: task 12 marks a place for each. Task 16: next to any lane but G, which also changes `Cargo.lock`.
- Shared documents (`docs/i18n.md`, `docs/verify-register.md`, `docs/progress.md`, `docs/design/theme-tokens.md`, the `koma-ui` README, `THIRD_PARTY_NOTICES.md`) are edited by the coordinator only; a lane reports the text it needs there.
- Tasks 12, 15 and 17 join lanes and are done by one developer each.

## Interfaces fixed up front

```rust
// focus.rs
pub enum Direction { Up, Down, Left, Right }
pub struct Rect { pub x: f32, pub y: f32, pub width: f32, pub height: f32 }
pub struct Size { pub width: f32, pub height: f32 }
pub struct Point { pub x: f32, pub y: f32 }
/// Layers above the pages (sheets, menus, toasts) have numbers below zero; the top bar and pages do not.
pub struct Scope(pub i32);
impl Scope { pub fn is_layer(self) -> bool; }
pub struct Node { pub scope: Scope, pub id: String, pub rect: Rect }

impl FocusEngine {
    /// Replaces the active scopes, the main one last; says whether a census must start now. A new main scope gets the
    /// focus: the element it had before, else its first one.
    pub fn set_scopes(&mut self, scopes: &[Scope]) -> bool;
    /// Forgets the saved focus of a scope that does not come back.
    pub fn forget(&mut self, scope: Scope);
    /// The elements of a new scope exist now; says whether a census must start. Moves wait until then.
    pub fn created(&mut self, scope: Scope) -> bool;
    /// Queues a move and says whether a census must start now.
    pub fn request(&mut self, direction: Direction) -> bool;
    pub fn report(&mut self, node: Node);
    /// A shelf or grid reports itself; inside it the focus moves by the items' numbers.
    pub fn report_list(&mut self, list: List);
    /// Ends a census: the new target, if any, and whether another census must start.
    pub fn resolve(&mut self) -> Resolution;
    /// Slint gave a node the focus (Tab, click or our own request).
    pub fn gained(&mut self, scope: Scope, id: &str);
    pub fn key_pressed(&mut self);
    pub fn pointer_pressed(&mut self);
    pub fn ring(&self) -> bool;
}

// focus/spatial.rs
pub fn nearest(from: Option<Rect>, direction: Direction, candidates: &[Rect]) -> Option<usize>;

// focus/list.rs
pub fn step(index: usize, columns: usize, count: usize, direction: Direction) -> Option<usize>;
pub fn visible(offset: f32, viewport: f32, item: f32, gap: f32, count: usize, overscan: usize) -> Range<usize>;

// nav.rs
pub enum Phase { Entering, Shown, Covered, Leaving }
impl Navigation {
    pub fn push(&mut self, route: Route) -> bool;
    pub fn pop(&mut self) -> bool;
    /// Returns the pages that are gone at once, for `FocusEngine::forget`.
    pub fn switch_tab(&mut self, tab: Tab) -> Vec<PageId>;
    /// The page's animation has ended; returns the pages that are gone.
    pub fn settled(&mut self, page: PageId) -> Vec<PageId>;
    pub fn pages(&self) -> &[Page];
    pub fn is_visible(&self, page: PageId) -> bool;
}

// overlay.rs
impl Overlays {
    /// The scopes for `FocusEngine::set_scopes`.
    pub fn scopes(&self, base: &[Scope]) -> Vec<Scope>;
    /// Does what is due; returns the scopes of removed overlays, for `FocusEngine::forget`.
    pub fn advance(&mut self, now: Duration) -> Vec<Scope>;
    pub fn next_wake(&self) -> Option<Duration>;
}

// overlay/place.rs
pub enum Align { Left, Right }
pub fn menu(anchor: Rect, align: Align, size: Size, window: Size, margin: f32) -> Point;
pub fn tooltip(anchor: Rect, size: Size, window: Size, margin: f32) -> Point;

// input.rs
pub enum Command { Move(Direction), Activate, Back, Search, Settings, ItemMenu }
pub fn command(key: Key, modifiers: Modifiers, editing: bool) -> Option<Command>;

// chrome.rs
pub enum WindowButton { Minimise, Maximise, Close }
pub fn button_order(layout: Option<&str>) -> Vec<WindowButton>;
```

```slint
// ui/focus.slint
export global FocusBridge {
    in property <int> census;
    in property <int> target-scope;
    in property <string> target-id;
    in property <int> target-serial;  // counts up each time the target is to take the focus
    in property <int> park;           // counts up when the window itself is to take the focus
    in property <bool> ring;
    callback report(scope: int, id: string, x: length, y: length, width: length, height: length);
    callback resolve();
    callback gained(scope: int, id: string, keys: KeyUse);
    callback inserted(scope: int);    // a page or overlay was created
    callback pressed();
    callback key(text: string, control: bool, shift: bool, other: bool) -> bool;
    pure callback active(scope: int, revision: int) -> bool;
    in property <int> revision;  // changes with the active scopes, so that `active` is asked again
}
```

Names may change while building; a change is made here first, because other lanes build against it.

## Pull Request Batches

| PR | Tasks | Content | Mutants (counted 2026-12-23) |
|---|---|---|---|
| 7-1 `feat/ui-theme` | 1, 2, 3, skeleton | crate, tokens, fonts, icons, string lint | 40, in `xtask` |
| 7-2a `feat/ui-focus` | 4 | focus engine with `focus/spatial.rs` | 103 |
| 7-2b `feat/ui-input` | 5, 9 | lists, key map | 94 |
| 7-3a `feat/ui-overlays` | 7 | overlay state | 114 |
| 7-3b `feat/ui-pages` | 6, 8, 10 | pages, placement, button order | 84 |
| 7-4a `feat/ui-state` | 11, `shell.rs` of 12 | strings, shell state; still no generated code | 123 |
| 7-4b `feat/ui-components` | 12, 13, 14 | bridge, components, overlays in Slint | 32 |
| 7-5a `feat/ui-shell-a` | `focus.rs`, `focus/list.rs` and `pages.rs` of 15 | lists in the focus engine, pages over time | 141 |
| 7-5b `feat/ui-shell` | rest of 15 | shell, gallery | 100 after its review; over the 85, see above |
| 7-6a `feat/platform-linux` | 16 | `koma-platform` on Linux, mutation gate per system | 45 after its review |
| 7-6b `feat/ui-chrome` | 17 | window buttons | 57 after its review |
| 7-7 to 7-9 | 18, 19, 20 | Windows, macOS, gamepad | set when unblocked |

7-2b, 7-3a and 7-3b need the shared types of 7-2a; 7-4a needs all of them.

**Batch limit.** The gate runs two shards per OS with 900 s each ([ADR-0050](../../adr/0050-mutation-budget-900-s-and-in-place-ci.md)). Measured on the development laptop on 2026-12-23: 1.5 s for a mutant while the library has no generated Slint code, 2.5 s with it. The Windows cost of `koma-ui` is not measured yet. The estimate is about 7 s and 12 s, from the Windows shard of pull request #100 (188 s baseline, 3.8 s for each `koma-viewer` mutant), which was about 2.4 times slower than Linux CI. With `2 × (900 s − baseline) ÷ time per mutant`, less a fifth as reserve and with a baseline of 250 s, the limit is about 145 mutants without and 85 with generated code. Check both numbers with the first Windows run of 7-2a and 7-4b. Pull request 7-5a was opened with 104 mutants and has 141 after its reviews, more than the 85 estimated for generated code: compare the time of its Windows shards with the 900 s, and split it if they do not fit.

### PR checkpoints

- [ ] `git add` the new files, then `cargo mutants --list --in-diff <(git diff origin/main) | wc -l`; over the limit, split the pull request.
- [ ] `cargo xtask ci --base origin/main` passes; report its output.
- [ ] Update `docs/progress.md`, the `koma-ui` README, `docs/roadmap.md`, `docs/verify-register.md`, `docs/architecture/overview.md` where it applies.
- [ ] Open the pull request with the template and gate summary, post the independent review ([ADR-0036](../../adr/0036-review-requirement-with-one-maintainer.md)), squash-merge when the required checks are green.

---

## PR 7-1

### Task 1: Theme tokens

- [x] Globals of spec §4 with the values of [theme-tokens.md](../../design/theme-tokens.md); tests compare each value, the contrast table, and normal and reduced durations.
- [x] `crates/koma-ui/README.md` (checked by `check-docs`), the `koma-features` dev-dependency (`check-features`), a coverage-exclusion row for `build.rs`.
- [x] Commit: `feat(ui): add the marquee theme tokens`

### Task 2: Fonts, icons and missing motion tokens

- [x] Write failing tests: `the_added_timings_follow_reduced_motion` (the table in spec §4, in `motion.slint`; `toast-stay` and `tooltip-delay` keep their value), `every_icon_has_a_size` (each `Icons` image has a width above 0).
- [x] Add the tokens to `motion.slint` and to theme-tokens.md §8 in the same change.
- [x] Add the three variable fonts from the Google Fonts repository at a recorded commit, with licence files and SHA-256 in the README; import them in the theme. Record their script coverage in [i18n](../../i18n.md) and close V-36.
- [x] Copy only the Phosphor SVGs named in theme-tokens.md §10 and used by tasks 12 to 17, from `@phosphor-icons/core` 2.1.1, with its licence.
- [x] Extend `THIRD_PARTY_NOTICES.md`. Commit: `feat(ui): bundle the ui fonts and icons`

### Task 3: Reject user-visible string literals

- [x] Write failing tests in `xtask/src/tokens.rs`: a literal on each property listed in spec §10 fails; an empty string, an id, an `@image-url`, a comment and `ui/strings.slint` pass; a literal inside a conditional expression fails; line and column are right.
- [x] Implement. The present lint blanks strings before it searches, so the new rule needs the source with only the comments blanked.
- [x] Decide about `crates/koma-viewer`: it is a development tool without translations, so it is exempt by path, with a comment and a test **[Call]**; the same for the test fixtures in `crates/koma-ui/tests/`.
- [x] Update i18n.md ("Not enforced yet"). Commit: `feat(xtask): lint user-visible strings in slint`

## PR 7-2

### Task 4: Focus engine

- [x] Write failing tests for `nearest`: each direction; 4 px overlap accepted and 5 px refused; the weight 2.2 decides between a near diagonal and a far straight candidate; ties; no candidate; no current element gives reading order.
- [x] Write failing tests for the engine: `queued_moves_run_in_order`, `reports_of_inactive_scopes_are_dropped`, `closing_returns_focus`, `a_vanished_opener_gives_the_first_node`, `the_ring_shows_after_a_key_and_hides_after_a_press`, `a_census_without_nodes_changes_nothing`.
- [x] Implement; reuse the report buffer between censuses. Commit: `feat(ui): add the focus engine`

### Task 5: List movement

- [x] Write failing tests: one row, a full grid, a short last row (Down from above the gap goes to the last item), all four edges, zero and one item; `visible` at the start, middle and end, with overscan, an empty list and a viewport of zero.
- [x] Implement. Commit: `feat(ui): move the focus inside long lists`

### Task 9: Input map

- [x] Write a failing table test for every key in UI spec §6 that is not a player key, with and without modifiers, and with `editing` on and off. Backspace and `/` do nothing special while editing; Esc always goes back.
- [x] Write failing tests for the gamepad: A, B, D-pad; the stick below and above the dead zone; the dominant axis wins; key repeat starts after a delay and stops on release.
- [x] Implement. Commit: `feat(ui): map keys and gamepad to commands`

## PR 7-3

### Task 6: Page stack

- [x] Write failing tests: push covers, pop uncovers, `settled` removes; `pop_during_push`; two pops during one exit; the first page cannot be popped; pushing the top route again does nothing; `settled` for an unknown page is ignored. That the saved focus returns is tested in `focus.rs` (`closing_returns_focus`), because the focus engine keeps it per scope.
- [x] Write failing tests for `switch_tab`: it replaces the whole stack (spec §6), crossfade phases, the current tab again returns to its first page **[Call]**, a switch during a push.
- [x] Implement.
- [x] Commit: `feat(ui): add tabs and the page stack`

### Task 7: Overlay state

- [x] Write failing tests: entering, open, leaving, removed; `back_during_exit_acts_on_the_next_layer`; sheets stack; a second menu closes the first; submenu levels and wrap; Esc at each level; a new toast replaces the old one and restarts its time; Undo returns the caller's token once; a tooltip needs its delay and a press cancels it; the active focus scopes for each combination, with a toast's Undo in them.
- [x] Implement with the time passed in, so no clock is read. Commit: `feat(ui): add the overlay state`

### Task 8: Overlay placement

- [x] Write failing tests: below, above when there is no room below, the taller side when neither fits, clamped 8 px at each edge, a window smaller than the menu, menus aligned to either edge of the anchor; tooltip centred, above, clamped.
- [x] Implement. Commit: `feat(ui): place menus and tooltips`

### Task 10: Button order

- [x] Write failing tests: the strings `:minimize,maximize,close`, `close,minimize:`, `appmenu:close`, `:`, an empty string, unknown names, repeated names and `None`.
- [x] Implement. Commit: `feat(ui): read the window button order`

## PR 7-4

### Task 11: Strings

- [x] The library has no generated Slint code yet: `strings.rs` gives the text for a key, the tests read the property names from the source of `ui/strings.slint`, and task 12 sets the properties in `bind.rs`.
- [x] Write failing tests: every key of `koma.ftl` whose message has no variables has a property and the reverse; a missing key gives the English text and one log line; an argument is inserted; the pseudo-locale lengthens a text by about 40 %, adds accents and keeps its arguments.
- [x] Implement with `fluent-bundle`; check `cargo deny` and close V-35. Commit: `feat(ui): fill ui strings from fluent`

### Task 12: Bridge and first components

- [x] Write the ADR on unsafe code in generated Slint modules (spec §3) and add it to the index.
- [x] Write failing headless tests with one test window: `an_arrow_key_moves_the_focus` (key event to `has-focus`), `a_moved_and_scrolled_node_reports_its_place`, `tab_stays_inside_the_active_scope` (also backwards, and past the last node), `a_node_created_as_the_target_takes_the_focus`, `enter_activates`, `a_click_hides_the_ring`, `buttons_have_role_and_label`.
- [x] Implement `shell.rs` (tested without Slint), `bind.rs`, `FocusBridge`, `FocusNode`, the focus ring, the buttons, `Glass` (tasks 13 and 14 need it) and the filling of `Strings`. `shell.rs` sets `Motion.reduced` when the setting or the OS asks for it (four cases tested).
- [x] Record a headless test for V-25: a zero duration finishes at once.
- [ ] Measure the time per mutant (done locally; Windows with the first CI run) and set the batch limit above. Commit: `feat(ui): connect focus and buttons to slint`

### Task 13: Other components

- [x] For each of segmented control, switch, check box, slider, field, artwork placeholder, bulbs and spinner: write failing tests for geometry, state change by click and by key, role, label and value, and motion; then implement.
- [x] The slider changes by keys without leaving it; Left and Right in a field edit the text; the spinner stands still with reduced motion.
- [x] Commit: `feat(ui): add the marquee components`

### Task 14: Overlays

- [x] Write failing tests: a sheet is at scale 0.92 when inserted, halfway at half its time and at 1 at the end; the scrim, Esc and the close button close it; focus goes in and comes back; menu keys; submenu slide; toast stay and Undo; tooltip delay; `reducing_motion_finishes_an_exit`.
- [x] Implement sheet, menu, toast and tooltip with `Glass`, then the select, which opens a menu (same tests as the components of task 13). Commit: `feat(ui): draw sheets, menus and toasts`

## PR 7-5

### Task 15: Shell and gallery

- [x] Write failing tests: push and pop geometry over time; the tab dot shows only on a tab's first page; the bar turns to glass after 24 px of scrolling; `focus_survives_scrolling_its_item_away`; `a_focused_node_scrolls_into_view` (by arrow and by Tab, down the page and sideways in a row, never under the top bar); a pushed page focuses its first node; a grid of 10,000 items creates only visible rows plus overscan; a shelf does the same sideways; the splash lights ten bulbs and leaves.
- [x] Implement the top bar, page host with a thin scroll bar (Slint draws none, [mapping](../../design/slint-mapping.md)), shelf, grid and splash.
- [x] Write `examples/gallery.rs`: synthetic pages with every component and overlay, the pseudo-locale and a reduced-motion switch. No personal data and no artwork files.
- [x] Compare the gallery with the mock-up in a normal window on Linux: V-16, V-18, V-19, V-20 (Linux) and V-73 (wheel events only; a real trackpad is open). Record the results in the register. (Pictures were taken in a private X server with a software GPU, the frame times in a normal window on the AMD GPU.)
- [x] Commit: `feat(ui): add the shell and a gallery`

## PR 7-6

The owner agreed on 2026-12-23 to create `koma-platform` now, with only the window chrome and reduced motion (spec §13, question 1).

### Task 16: Desktop settings on Linux

- [x] Create `crates/koma-platform` with README and `koma-features` dev-dependency; no unsafe code yet. Update the roadmap (steps 7 and 10) and the architecture overview.
- [x] Write failing tests against a private fake portal service: both settings read; a missing portal, a wrong type, an error and a timeout give "unknown"; a change signal is passed on.
- [x] Implement with `zbus`, off the UI thread: `koma_platform::linux::watch`.
- [x] Leave files for other systems out of the mutation gate ([ADR-0061](../../adr/0061-mutants-of-other-systems-left-out.md)), else it fails on Windows.
- [ ] Try it inside the Flatpak build and close V-23 and the rest of V-25. Missing: `flatpak` is not installed on the development laptop, and nothing in the Flatpak calls `koma-platform` before step 11.
- [x] Commit: `feat(platform): read linux desktop settings`

### Task 17: Window buttons

- [x] Write failing tests: order from `button_order`; round and flat form; roles and labels; the maximise button's label changes when maximised; hidden in full screen; above an open sheet and usable there with the pointer; arrow keys do not reach them, and Tab does unless a menu or sheet is open.
- [x] Call `koma_platform::linux::watch` once in the gallery (Linux only) and hand each report to the UI thread: `button_layout` goes to `chrome::button_order`, `reduced_motion == Some(true)` is the system's side of `shell::reduced`. Until the first report, use the defaults of both.
- [x] Implement, with `no-frame`, resize borders, `WindowMoveArea` and double click to maximise in the gallery.
- [ ] Check on GNOME Wayland by hand: moving, resizing, shadow and corners (V-24). Commit: `feat(ui): draw the window buttons`

## Blocked tasks

### Task 18: Windows hit test (waits for the Windows PC)

- [ ] Answer `WM_NCHITTEST` with `HTMAXBUTTON` over the maximise button and pass hover, press and click on to the component; the rectangle test is plain Rust with unit tests. Read the Windows animation setting for Koma's timers (spec §9). Close V-22.

### Task 19: macOS window buttons (waits for the MacBook)

- [ ] Transparent title bar through the winit hook; centre the system buttons after resize, full screen and display changes; read the reduced-motion preference. The position arithmetic has unit tests. Close V-21.

### Task 20: Gamepad device (moved to step 11, owner 2026-12-23)

- [ ] Read `gilrs` events on their own thread and pass them to `input.rs`; close V-110.
- [ ] A gamepad's commands go to `Shell::command`, which skips two things that `Shell::key` does: they do not call `key_pressed()`, so the focus ring shows only after a move outside a menu, and Left and Right leave a slider (`KeyUse::Sideways`) instead of changing it. Write failing tests for both, then fix them.
