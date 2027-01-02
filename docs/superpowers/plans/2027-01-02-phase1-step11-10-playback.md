# Phase 1 Step 11, Pull Request 10: Playback in the Window, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Koma plays a film inside its own window, goes on where the viewer stopped, answers the media keys, keeps the computer awake, and no longer needs `koma-viewer`.

**Architecture:** `koma-open`, a named thread, prepares a film (fingerprint, key, position, files, subtitles). `Playback` in `koma-app` is a pure state machine: events go in, actions come out. One `Player` lives as long as the window and plays one film after another. `VideoView` draws its pictures into a texture that the player screen shows as an `Image` ([ADR-0025](../../adr/0025-video-and-ui-composition.md)). `koma-media`, another named thread, talks to the media keys and the sleep service.

**Tech Stack:** Rust (edition 2024), Slint 1.19.1 (`skia-wgpu`), wgpu 30.0.2. No new third-party dependency; `koma-app` gains `koma-player`.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.4 to 4.6 and 6 (row 10); [UI spec](../../design/ui-spec.md) section 2.9; [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md), [ADR-0046](../../adr/0046-development-viewer-crate.md), [ADR-0066](../../adr/0066-named-threads-instead-of-tokio.md).

**Branches:** four pull requests, in this order, each from `main` after the one before is merged.

| PR | Branch | Content | Expected mutants |
|---|---|---|---|
| 10a | `feat/playback-step11-10` (holds this plan) | the player screen, not wired | 95 (at most 25 in `koma-ui`) |
| 10b | `feat/playback-step11-10b` | preparing a film: store, fingerprint, subtitles, `koma-open` | 95 (75 in `koma-app`) |
| 10c | `feat/playback-step11-10c` | the playback session, media keys, sleep | 95 (all in `koma-app`) |
| 10d | six branches, [below](#pull-request-10d-video-in-the-window) | video in the window, entry points, `koma-viewer` removed | 20, 42, 30, 36, 9 and 3 |

**10b came in two (2027-01-02):** the whole of Tasks 5 to 8 counted 124 mutants, 110 of them in `koma-app`, and a Windows shard of it was likely to need more than 900 s (an estimate from the times of earlier pull requests). 10b-1 (`feat/prepare-step11-10b1`) holds Tasks 5 and 6, 10b-2 (`feat/prepare-step11-10b`) Tasks 7 and 8. In Task 8 the file is read again after `fingerprint_now`: a renamed or moved file takes its old row, and with it another id.

**10b-2 came in two as well (2027-01-02):** as one pull request (#200, 110 mutants) the Windows shard of `gate / windows-x64` took 985 s of 900 for its 55 mutants. 10b-2a (`feat/prepare-step11-10b2a`, merged, #201) holds Task 7 and the types that Task 8 starts from (`film.rs`), 10b-2b (`feat/prepare-step11-10b2b`, on top of it) the thread `koma-open`. `sidecars::discover` and `film::path_in_sources` are public in 10b-2a only, because their one caller is in 10b-2b.

**10c came in four (2027-01-02):** counted on a sketch of its three files it was about 143 mutants, all but one in `koma-app`. 10c-1 (`feat/playback-step11-10c1`) is the session that opens, plays, fails and closes a film (Task 9 in part); 10c-2 adds positions, the watched mark and quitting (the rest of the saving in Task 9); 10c-3 `PlayerEvents` (Task 10), the keys, the media commands and the test with a real player; 10c-4 the thread `koma-media` (Task 11 without `media_port.rs`, which moves to 10d, because only `main.rs` can declare it). Each holds at most 45 mutants. Changed in 10c-1:
- `play` takes `&Strings` too: while the film opens, the screen shows its file name. `PlayerPage::set_texts` puts the title in when the answer has come.
- `PlaybackAction::Media` comes with 10c-4, `key`, `toggle`, `wake`, `on_media` and `set_slide` with 10c-3, `quit` with 10c-2.
- `Render` says that `view` gives something else; `Redraw` asks for a video picture, after each accepted state, picture and subtitle report. While the screen slides out, `view` gives its last look, so no `Render` comes then.
- `play` first ends the film before: `Stop` if the player has it, `ForgetFilm`, `CancelOpen`, `Change::Play { item: None }`. The last three are sent also when nothing played. `CancelOpen` comes before the change, so that the note of the old wish is undone whatever `koma-open` was doing. An answer with an old number therefore sends nothing; an error that answers the current wish closes the player, and that sends the change.
- `Error(Failed)` is never ignored, unlike what D5 says of other reports: a crashed engine answers no `Stop`. The player is replaced, and a `Stop` is counted only when the player has a film.
- The toast is a key, `toast-cannot-play`, a new message.

Changed in 10c-2:
- `quit` takes `now`. It pauses and saves an open film and gives no `Stop`, which 10d sends after the store has answered. No later call gives anything.
- A saved position at or after the watched mark starts the film at zero: another version, or a film with a part gone, can be shorter than the position saved under its key. The position that a film starts at counts as saved, so nothing is written until the film moves.
- "Every 10 s of playing" (D9) is film time: 10 s past the position saved last, or past the start. No position is saved twice; after a `finish`, the next position before the mark is always saved.
- Positions are saved, and films finished, only with a key and a last file. `Finish` comes before `Change::Play { item: None }`, because `koma-store` reads the keys of the file when it comes to it. The end of the data finishes a film only at or after the mark, or without a known length; before the mark it saves like a close (ruling 2027-01-02 on the review, which found that an incomplete copy wiped the saved position; it replaces the first rule, that every end finishes).
- Saving on pause comes with 10c-3, which brings the keys: nothing pauses a film before that.
- `PlayerEvents` moves to 10c-3: with it this part counted 51 mutants by `cargo mutants --list --in-diff`, above the limit of 45, and without it 39.

Changed in 10c-3:
- While a film opens only play and pause count; skips are ignored, because there is no position or length yet.
- A seek or drag from before the watched mark to it or past it counts only once the film has played 1 s on from there (ruling 2027-01-02, D10). The 10 s of D9 count from the position saved last, the start, or where the last seek went. While a run of skips goes on, its reports are not taken. After a seek or scrub, reports of another place are older than it and are not taken until the player reports that place or a state, and four at most (review of 10c-3: a report from before a skip back marked a film as watched).
- `Play` and `Pause` of the media keys toggle only when that changes something. `SeekRelative` counts from the position of the session; both seeks are kept inside the film, then go the way of a key. `Next`, `Previous`, `Raise` and `Quit` do nothing here.
- The test with a real player is `crates/koma-app/tests/playback.rs`. It probes the sample file, builds the `Playable` with `koma_player::playable` and uses a sound backend without a device.

Changed in 10c-4:
- `media_port.rs` and its row in the coverage exclusions move to 10d (Task 14): until `main.rs` declares it, no compiler, clippy or test would see it. `MediaState` is defined in `media_thread.rs`.
- `show`, `status` and `position` of `MediaPort` give `Result<(), MediaControlsError>`: swallowed, a lost connection would leave the keys dead until the next start. After an error the thread counts as not connected, and the next film connects again; all three are then told.
- "Another film" is a `now` that is there and differs from the one before. `stay_awake` is called when `awake` changes and for another film that plays. A film that went is told as an empty `NowPlaying`.
- Nothing is logged only once: tries come only with a film or a resume. `Unsupported` is logged at `debug`, all else at `warn`.
- `awake` is "a film is open and the viewer did not pause". While a film opens, slides out or after `quit`, the session tells the default state.
- The seeks of the media keys are not folded here: they come in through the port, which 10d writes, so that is where a waiting seek can give way to a newer one.

**Written:** 2027-01-02 at `main` `ff0d4ed`. Names and signatures were read in the code. One thing was compiled: `Player`, `Renderer`, `HwDecodeCap` and `wgpu::Texture` are `Send`. Nothing was measured; the mutant counts are estimates.

## Global Constraints
- **The owner's desktop:** never change a display mode, refresh rate, colour mode or GPU profile; never start a full-screen or maximised GPU run without asking the owner first. Use a private X server or a normal window, one GPU run at a time, under the shared GPU lock and the memory cap. Stop only programs that you started.
- **The owner's media files must not be used.** Tests and runs use `crates/koma-ffmpeg/tests/media/` or clips made with FFmpeg's test sources below the git-ignored `target/`.
- **Mutation budget:** 900 s for each CI shard. After each task count with `cargo mutants --list --in-diff`. Stop and split above 130 in a pull request, 110 in `koma-app`, 25 in `koma-ui`, 35 in `koma-render` or 75 in `koma-player`. From 10c on (2027-01-02): a Windows shard can spend about 400 s of its 900 s on the baseline build before the first mutant, so a pull request of `koma-app` stops at 45.
- 100 % coverage. `window.rs` and `gpu.rs` of `koma-app` stay excluded, so they hold no decision: an `if` on playback belongs in a tested module.
- Only the UI thread submits to the graphics queue. The UI thread never opens a file, waits for a database or for D-Bus.
- No allocation for each frame while drawing. No log for each frame above `trace`.
- `Debug` and logs hold no path, title or key (`koma_core::Redacted`, [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)).
- New tokens go to `crates/koma-ui/ui/theme/`, `docs/design/theme-tokens.md` and `crates/koma-ui/tests/theme.rs`; new texts to `crates/koma-ui-model/i18n/en/koma.ftl` and, in the same order, `crates/koma-ui/ui/strings.slint`.
- Every pull request updates `docs/progress.md`, the crate READMEs it touches and the roadmap status, and runs `cargo xtask ci --base origin/main`, `cargo xtask windows --base origin/main` and `cargo xtask macos` before it is opened. Commits follow AGENTS.md section 6.

## Decisions
All are **[Call]** made by Claude under the owner's delegation of 2026-12-28.

| # | Decision | Reason |
|---|---|---|
| D1 | **Entry points:** the "Other videos" rows of folder pages, `koma FILE`, and the file of a second launch. Cards of films and shows stay without an action until pull request 13. | They need no screen that does not exist yet. |
| D2 | **Controls now:** back button, title, subtitle line, play/pause. Keys: Space or K, ← and → (10 s), Esc or Backspace. A click on the picture plays or pauses. All else of UI spec 2.9 stays hidden until pull request 11; ↑ and ↓ move the focus until they get the volume there. | Decision 2 of the design hides what does not work yet. |
| D3 | **One `Player` for the window.** A film ends with `Command::Stop`, not by dropping the player. Only after `Error(Failed)` is it replaced, and the old one is dropped on a thread of its own. | Dropping can take 2.1 s, which would freeze the interface. |
| D4 | The opener looks up the source in `FilmSources`, a small table that holds the sources of the open film only. | The opener is given once to a player that outlives films. |
| D5 | **Old reports are not mistaken for new ones:** `Playback` counts the `Stop`s it sent to a player with a film and ignores every event until as many `State(Idle)` came back. | Events carry no film number; the engine tells `Idle` for each such `Stop` (`core.rs`, `stop`). |
| D6 | A video without a key gets its fingerprint before it plays. When that fails, it plays all the same and no position is saved. | The technical call of the design; playing matters more than the position. |
| D7 | The version that holds the chosen file is played, all its parts in order. | The row names one file. |
| D8 | A launched file is looked up in the sources by its canonical path. Found, it is played like its row; else it plays from the start, without a position, and its subtitles are found too. | The same film must not have two behaviours. |
| D9 | **Saving:** every 10 s of playing (position events come four times a second), on pause, seek, close, end and quit. | ADR-0031. |
| D10 | **Watched:** the mark is the start of the last chapter named "credits", "end credits", "closing credits" or "ending" (any case) in the second half, else 90 %. Without a known length only the end counts. `finish` replaces the save when a 10 s save, close, end or quit happens at or after the mark. With a known length the end of the data before the mark finishes nothing and saves like a close (ruling 2027-01-02, review of 10c-2: an incomplete copy must not wipe the position). A pause or seek there saves nothing. A position that a seek or drag brought there from before the mark does not count, neither at a close nor at the end, until the film has played 1 s on from it (ruling 2027-01-02, 10c-3). Below the mark again, positions are saved again. | Decision 7 of the design, without marking a film for one wrong seek. |
| D11 | **Skipping:** the first press seeks at once. Another within 300 ms adds 10 s to the target and scrubs; 300 ms after the last one the exact seek follows. | Single presses are exact, held keys stay fast, and no key release is needed, which the bridge does not have. |
| D12 | Closing pauses and saves at once; the last picture slides out with the screen; `Stop` follows after `Motion.player` (450 ms; at once with reduced motion). | The screen must not turn black while it moves. |
| D13 | Ambient light is Balanced and dynamic peak on. No glass texture is drawn, because nothing of glass lies over the video yet; V-70 moves to pull request 11. | No GPU work without use. |
| D14 | The first film's `Renderer` is made on `koma-open` and kept. A new `Renderer::forget_film` drops imported surfaces, subtitles and the last picture when a film closes. | Pipelines take time to compile; imported textures must not outlive FFmpeg's pool. |
| D15 | `koma-media` gets one snapshot of the state, and a newer one replaces it. It has no artwork. | Nothing can pile up behind a slow service. Posters are in a private cache; see "Deferred". |
| D16 | `koma-app` gets its own `sidecars.rs` in 10b; the viewer's goes in 10d. | 300 doubled lines for two pull requests are simpler than a shared crate. |
| D17 | No ADR: nothing supersedes ADR-0025, 0031, 0046 or 0066. | |

### Depends on the owner (deferred, not blocking)
- Full-screen or maximised runs, and the 4K measurement with video on the owner's displays (S2; also due in pull request 22). Claude measures in a normal window.
- The combined 5a/5c visual check on both displays; from 10d on with `koma FILE`. V-87 (tempo by ear), V-96 and V-109 (real files).
- Runs on the RTX 4060, until the driver mismatch is gone (reboot).
- Pressing the media keys and watching the sleep inhibition on the owner's GNOME session (V-142).
- Windows and macOS: `MediaControls` and `SleepInhibit` answer `Unsupported` there; adapters and hands-on runs need those machines.

### Not confirmed [Verify]
- **V-141:** compiling `Renderer::new` on `koma-open` while the UI thread draws does not hold up frames (Task 14 measures it).
- **V-142:** media keys and sleep inhibition work in a real GNOME session with `koma` itself.
- **V-143:** with the interface on top, 4K video in the window keeps the frame budget (Task 16, normal window).

## Review Focus
1. **The position of one film never lands on another**, also when films follow each other quickly: `events_before_the_answer_to_stop_are_ignored` (Task 9), `a_late_answer_opens_nothing` (Task 8).
2. **A quit loses nothing and never hangs:** `quitting_saves_the_position_before_stop` (Task 9), `a_closed_store_ends_the_wait` (Task 8).
3. **A hardware surface is released only after the GPU has read it:** `a_drawn_surface_is_held_until_the_gpu_is_done` (Task 12).
4. **A dead mount, a deleted or a broken file gives a toast and the page stays usable:** `a_file_that_cannot_be_opened_is_an_error` (Task 8), `an_error_closes_the_player_with_a_toast` (Task 9).
5. **Keys do what the screen shows:** a menu or sheet first, then the player, then the page: `back_closes_a_sheet_before_the_player` (Task 3).

## Files

| File | Change | PR |
|---|---|---|
| `docs/design/ui-spec.md`, `docs/design/mockup/*` | the player of phase 1 | 10a |
| `crates/koma-ui-model/src/player.rs` (new), `input.rs`, `shell.rs`, `files.rs` | view-model, keys, layer, intent | 10a, 10d |
| `crates/koma-ui/ui/player.slint` (new), `app.slint`, `window-buttons.slint`, `theme/*`, `strings.slint`, `src/bind/player.rs` (new) | the screen | 10a |
| `crates/koma-db/src/queries.rs`, `crates/koma-library/src/jobs.rs` | file lookups, fingerprint now | 10b |
| `crates/koma-app/src/{sidecars,film,open_thread}.rs` (new), `store_thread.rs`, `workers.rs`, `outbox.rs` | preparing a film | 10b |
| `crates/koma-app/src/{playback,player_events,media_thread,media_port}.rs` (new) | the session | 10c |
| `crates/koma-render/src/renderer.rs`, `crates/koma-player/src/player.rs` | forget a film, draw and hold | 10d |
| `crates/koma-app/src/video.rs` (new), `actions.rs`, `gpu.rs`, `window.rs` | video and wiring | 10d |
| `crates/koma-viewer/` | deleted, with every reference | 10d |

---

# Pull request 10a: the player screen

### Task 1: UI spec and mock-up

**Files:** Modify `docs/design/ui-spec.md` (2.2, 2.3, 2.9, 6), `docs/design/theme-tokens.md`, `docs/design/mockup/{app.js,app.css,index.html,README.md}`.

- [ ] **Step 1:** In 2.9 add "Until pull request 11" with D2, D11 and D12, the loading state (the film's black screen with the title; no spinner before 500 ms, then the `Spinner` of `bulbs.slint` in place of play/pause) and the error (player closes, toast "This video cannot be played"). State that the window buttons hide and show with the controls.
- [ ] **Step 2:** In 2.2 and 2.3 replace "rows of other videos do nothing yet" with "plays the video". In 6 state that Space plays or pauses whatever has the focus, and Enter activates the focused button.
- [ ] **Step 3:** Give the mock-up a screen-menu entry `player-basic` with only the controls of D2. Open it, compare it with the text and fix the mock-up where they differ.
- [ ] **Step 4:** Run `cargo xtask check-docs`. Commit `docs(design): describe the first player`.

### Task 2: The player's view-model and keys

**Files:** Create `crates/koma-ui-model/src/player.rs` (tests inside); modify `input.rs`, `lib.rs`, `i18n/en/koma.ftl`.

**Interfaces — Consumes:** `input::{Key, Modifiers}`, `koma_core::{Card, CardKind, MediaTime, PlayerState}`, `Strings`.
**Produces:**
```rust
// input.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerKey { Toggle, Back10, Forward10 }
pub fn player_key(key: Key, modifiers: Modifiers) -> Option<PlayerKey>;

// player.rs
/// How long the controls stay without input, and how long a skip waits for another one.
pub const IDLE: Duration = Duration::from_secs(3);
pub const SKIP_REST: Duration = Duration::from_millis(300);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerIntent { Play, Pause, Scrub(MediaTime), Seek(MediaTime) }
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PlayerView { pub title: String, pub line: String, pub paused: bool, pub controls: bool, pub busy: bool }
pub struct PlayerPage { /* private */ }
impl PlayerPage {
    pub fn new(title: String, line: String, now: Duration) -> Self;
    /// The length when it is known; skipping stops there.
    pub fn set_length(&mut self, length: Option<MediaTime>);
    pub fn state(&mut self, state: PlayerState, now: Duration);
    pub fn position(&mut self, position: MediaTime);
    pub fn key(&mut self, key: PlayerKey, now: Duration) -> Option<PlayerIntent>;
    pub fn toggle(&mut self, now: Duration) -> PlayerIntent;
    /// The pointer moved, or a key or button was used. `held`: a menu or sheet is open.
    pub fn wake(&mut self, now: Duration);
    pub fn tick(&mut self, held: bool, now: Duration) -> Option<PlayerIntent>;
    pub fn next_wake(&self) -> Option<Duration>;
    pub fn view(&self, now: Duration) -> PlayerView;
}
/// The title and the line below it: of a film year and genres, of an episode "Season 2, episode 4: Interference",
/// of another video its file name and the name of its source.
pub fn title_lines(card: Option<&Card>, file_name: &str, source: &str, strings: &Strings) -> (String, String);
```
The view-model remembers what the viewer asked for (playing or paused), so a toggle during `Buffering` or `Seeking` is right. `PlayerView` has a hand-written `Debug` without the texts.

- [ ] **Step 1: Write the failing tests:** `space_and_k_toggle_and_arrows_skip`; `keys_with_control_are_not_the_players`; `controls_hide_three_seconds_after_the_last_input` (shown at 2.999 s, hidden at 3 s); `controls_stay_while_paused_or_held`; `pausing_shows_the_controls`; `a_single_skip_seeks_at_once` (at 60 s, Right gives `Seek(70 s)`); `quick_skips_scrub_and_end_in_one_seek` (three presses 100 ms apart: `Seek(70)`, `Scrub(80)`, `Scrub(90)`, then `tick` 300 ms later gives `Seek(90)` once); `skips_stay_inside_the_film` (at 4 s Left gives 0; at 98 of 100 s Right gives 100); `without_a_length_forward_is_not_limited`; `positions_do_not_move_a_pending_skip`; `toggle_while_seeking_follows_the_wish`; `busy_shows_after_half_a_second`; `next_wake_is_the_earliest_of_idle_skip_and_busy`; `title_lines_of_a_film_an_episode_and_a_file`.
- [ ] **Step 2:** Run `cargo test -p koma-ui-model player`; expect compile errors for the missing items.
- [ ] **Step 3:** Implement. **Step 4:** Run again; all pass. **Step 5:** Commit `feat(ui): add the player's view-model`.

### Task 3: The player as a layer of the shell

**Files:** Modify `crates/koma-ui-model/src/{shell.rs,focus.rs}`.

**Interfaces — Produces:**
```rust
// focus.rs
pub const PLAYER: Scope = Scope(9);
// shell.rs; two new variants of Event
Event::Player(PlayerKey)
Event::ClosePlayer
impl Shell {
    pub fn open_player(&mut self);
    /// False when it was not open. The focus goes back to where it was on the page.
    pub fn close_player(&mut self) -> bool;
    pub fn player_open(&self) -> bool;
}
```
While it is open the base is `[WINDOW, PLAYER]` (in `follow_pages`). `Shell::key` asks `player_key` first when the player is open and no overlay is modal. `Command::Back` goes menu or sheet, then `Event::ClosePlayer`, then page. `Search`, `Settings` and `ItemMenu` give no event while it is open. Pages begin at scope 10 (`pages.rs`, `FIRST_SCOPE`).

- [ ] **Step 1: Write the failing tests:** `player_keys_come_before_the_page`; `back_closes_a_sheet_before_the_player`; `back_closes_the_player_before_a_page`; `no_search_or_settings_over_the_player`; `the_bar_and_the_page_take_no_focus_under_the_player`; `closing_gives_the_focus_back`; `a_page_opened_under_the_player_keeps_it_on_top`; `close_player_twice_says_false`.
- [ ] **Step 2:** Run `cargo test -p koma-ui-model shell`; expect failures. **Step 3:** Implement. **Step 4:** All pass. **Step 5:** Commit `feat(ui): let the shell open the player`.

### Task 4: The player screen in Slint

**Files:** Create `crates/koma-ui/ui/player.slint`, `crates/koma-ui/src/bind/player.rs` and icons `play-fill.svg`, `pause-fill.svg` (same set and licence as the others, listed in the icons' README and `theme/icons.slint`); modify `app.slint`, `window-buttons.slint`, `theme/{palette,space,size}.slint`, `strings.slint`, `src/bind.rs`, `tests/theme.rs`, `examples/` (a gallery entry); tests in `crates/koma-ui/src/bind/tests.rs`.

**Interfaces — Produces:**
```slint
export global PlayerBridge {
    in property <bool> open; in property <image> picture; in property <bool> has-picture;
    in property <string> title; in property <string> line;
    in property <bool> paused; in property <bool> controls; in property <bool> busy;
    callback back(); callback toggle(); callback moved();
}
// WindowBridge: in property <bool> buttons-hidden;
```
```rust
impl Bridge {
    pub fn show_player(&self, view: Option<&PlayerView>);
    pub fn show_video(&self, picture: Option<slint::Image>);
}
```
New tokens: `Palette.video-black`, `Space.player-top` (26), `Space.player-bottom` (30), `Size.play-icon` (28). The player comes after `TopBar` and before the sheets. It slides with `Motion.player`; controls and window buttons fade with `Motion.hud`. Hidden controls take no click: the first click on the picture then plays or pauses, as in the mock-up. Back uses `RoundButton` of kind `bar`; both buttons have labels ("Back", "Play" or "Pause").

- [ ] **Step 1: Write the failing tests** with the headless backend: `the_player_covers_the_page_and_its_bar`; `play_and_pause_have_their_labels`; `hidden_controls_hide_the_window_buttons_too`; `a_click_on_the_picture_toggles`; `the_back_button_asks_to_close`; `reduced_motion_opens_without_a_slide`; `a_sheet_lies_over_the_player`; and the new rows of `tests/theme.rs`.
- [ ] **Step 2:** Run `cargo test -p koma-ui`; expect failures. **Step 3:** Implement. **Step 4:** All pass; `cargo xtask lint-tokens` is clean.
- [ ] **Step 5:** Compare the gallery entry with the mock-up's `player-basic` on a private X server, with a still picture from a synthetic clip. Commit `feat(ui): add the player screen`.
- [ ] **Step 6:** Update READMEs, progress and roadmap; run the gates; open 10a.

---

# Pull request 10b: preparing a film

### Task 5: Database reads and changes

**Files:** Modify `crates/koma-db/src/queries.rs` (+ tests, README), `crates/koma-app/src/store_thread.rs` (+ tests).

**Interfaces — Produces:**
```rust
impl Databases {
    /// The file at this path that is not gone.
    pub fn file_at(&self, path: &VPath) -> Result<Option<LibraryFile>, DbError>;
    /// The items that hold this file, by id.
    pub fn items_of_file(&self, file: FileId) -> Result<Vec<ItemId>, DbError>;
}
// store_thread.rs, new variants of Change
SavePosition { key: ItemKey, position: MediaTime }
Finish(FileId)
```
`SavePosition` calls `user().set_position(&key, position, SystemTime::now())` and `Finish` calls `finish(file, SystemTime::now())`. `Finish` also sets `Updates::library_changed`. Reword the comment of `Databases::finish`: a position may be saved afterwards when the viewer goes back before the mark (D10).

- [ ] **Step 1: Write the failing tests:** `file_at_finds_a_file_and_not_a_gone_one`; `file_at_tells_sources_apart`; `items_of_file_gives_both_episodes`; `a_position_is_saved`; `finish_marks_watched_and_shows_it`; `a_position_waiting_at_the_end_is_still_saved` (change, then `finish_store`).
- [ ] **Step 2:** Run `cargo test -p koma-db file_at items_of` and `cargo test -p koma-app store_thread`; expect failures. **Step 3:** Implement. **Step 4:** All pass. **Step 5:** Commit `feat(db): look up a file and save positions`.

### Task 6: A fingerprint before the first play

**Files:** Modify `crates/koma-library/src/jobs.rs` (+ tests, README).

**Interfaces — Produces:**
```rust
/// Gives `file` its fingerprint now, outside the queue. True when it has one afterwards. Its id and its items can be others then.
/// Nothing is written while something plays, or when the file changed since it was listed.
pub fn fingerprint_now(store: &dyn JobStore, media: &dyn MediaSource, file: &LibraryFile, now: SystemTime,
    interrupt: &Interrupt) -> Result<bool, StoreError>;
```
`run_fingerprint` and it share the part from `media.open` to `enqueue_matches_for_file`; the queued job stays and completes itself later, because the file then needs none.

- [ ] **Step 1: Write the failing tests:** `fingerprint_now_gives_the_key`; `fingerprint_now_reads_nothing_when_it_is_known`; `fingerprint_now_says_false_for_a_changed_file`; `fingerprint_now_writes_nothing_while_something_plays`; `fingerprint_now_stops_when_interrupted`; `the_queued_job_completes_afterwards`.
- [ ] **Step 2:** Run `cargo test -p koma-library fingerprint_now`; expect failures. **Step 3:** Implement. **Step 4:** All pass, the old fingerprint tests too. **Step 5:** Commit `feat(library): fingerprint a file at once`.

### Task 7: Subtitles next to a film in any folder

**Files:** Create `crates/koma-app/src/sidecars.rs`; modify `Cargo.toml` (add `koma-player`), `lib.rs`, `xtask/src/cross/gaps.rs`.

**Interfaces — Consumes:** `SourceRoot::{list, media}`, `koma_subs::sidecar::match_sidecars`, `koma_player::Sidecar`. **Produces:**
```rust
/// The subtitle files in the folder of `film` and in its `Subs` folder. A folder that cannot be listed gives none.
pub(crate) fn discover(root: &dyn SourceRoot, film: &VPath, interrupt: &Interrupt) -> Vec<Sidecar>;
```
`match_sidecars` gets bare names; the film's folder is put before the names it returns. Write it test-first; take over the behaviour and the tests of `crates/koma-viewer/src/sidecars.rs`.

- [ ] **Step 1: Write the failing tests:** those of the viewer, for a film in the root, plus `discover_works_in_a_subfolder` (`a/b/Film.mkv`, `a/b/Film.en.srt`, `a/b/Subs/Film.de.srt`; the paths start with `a/b/`), `discover_ignores_the_parent_folder`, `discover_stops_when_interrupted`. Add rows for the two link tests with the new file to `gaps.rs` and its test's list.
- [ ] **Step 2:** Run `cargo test -p koma-app sidecars`; expect failures. **Step 3:** Implement. **Step 4:** All pass, and `cargo test -p xtask gaps`. **Step 5:** Commit `feat(app): find subtitles in any folder`.

### Task 8: The thread that opens films

**Files:** Create `crates/koma-app/src/film.rs`, `crates/koma-app/src/open_thread.rs`; modify `workers.rs`, `outbox.rs`, `source_root.rs` (`LocalRoot::at(folder: &Path) -> LocalRoot`).

**Interfaces — Produces:**
```rust
// film.rs
#[derive(Clone, PartialEq, Eq)]
pub enum PlayTarget { Video { item: ItemId, path: VPath }, File(PathBuf) }
pub struct OpenedFilm {
    pub number: u64, pub playable: Playable, pub sources: Vec<(SourceId, Arc<dyn SourceRoot>)>,
    pub card: Option<Card>, pub file_name: String, pub source_name: String,
    pub item: Option<ItemId>, pub key: Option<ItemKey>, pub last_file: Option<FileId>,
    pub position: MediaTime, pub length: Option<MediaTime>, pub film_size: (u32, u32), pub sample_aspect: (u32, u32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError { Missing, Unreadable, NotPlayable, Interrupted }
#[derive(Default)]
pub struct FilmSources(/* Mutex<Vec<(SourceId, Arc<dyn SourceRoot>)>> */);
impl FilmSources { pub fn set(&self, sources: Vec<(SourceId, Arc<dyn SourceRoot>)>); pub fn opener(self: &Arc<Self>) -> Opener; }
/// The path inside a source, for a canonical `file`. The source with the longest root wins.
pub(crate) fn path_in_sources(file: &Path, sources: &[Source]) -> Option<VPath>;
// open_thread.rs
pub(crate) struct OpenInbox; // newest wish only; each ask triggers the interrupt of the one before
impl OpenInbox { pub(crate) fn ask(&self, number: u64, target: PlayTarget); pub(crate) fn cancel(&self); pub(crate) fn stop(&self); }
pub(crate) fn run(databases: Arc<Databases>, workers: Arc<Workers>);
// workers.rs
impl Workers { pub fn open_film(&self, number: u64, target: PlayTarget); pub fn cancel_open(&self); }
// outbox.rs, in Updates: a newer answer replaces an older one
pub opened: Option<Result<Box<OpenedFilm>, (u64, OpenError)>>,
```
Order for a library video: `file_at`; `fingerprint_now` when it has none; the item (the wished one when it still holds the file, else the first of `items_of_file`); `item_files` and D7; `Demuxer::open(..).info()` of each part; `discover` for a film of one part; `playable`; then `Change::Play` and its answer; then `item_state`. `Change::Play` goes through `koma-store`, so that it stays in order with the end of the film before. A launched file uses `LocalRoot::at(parent)` with `SourceId(-1)`, which no stored source has. `length` is `None` when a part has no duration, because `playable` then claims a day. A triggered interrupt after `Change::Play` sends `Play { item: None }` again. The thread starts in `start_threads` among `writers`, like `koma-scan`; `Workers::stop` stops it.

- [ ] **Step 1: Write the failing tests** with sources in memory and `koma-ffmpeg`'s test media: `a_video_opens_with_its_key_and_position`; `a_video_without_a_key_gets_one`; `a_copy_plays_as_the_item_it_joined`; `the_version_of_the_chosen_file_plays_whole`; `parts_have_no_sidecars`; `without_a_duration_the_length_is_unknown`; `a_file_that_cannot_be_opened_is_an_error` (missing, unreadable, a text file); `a_launched_file_of_a_source_is_its_video`; `a_launched_file_elsewhere_has_no_key`; `path_in_sources_compares_components` (`/v/Films 2` is not in `/v/Films`); `a_newer_wish_interrupts_the_older`; `a_late_answer_opens_nothing`; `a_closed_store_ends_the_wait`; `a_cancelled_film_does_not_stay_playing`; `the_opener_knows_only_the_open_film`.
- [ ] **Step 2:** Run `cargo test -p koma-app film open_thread`; expect failures. **Step 3:** Implement. **Step 4:** All pass. **Step 5:** Commit `feat(app): open films on their own thread`.
- [ ] **Step 6:** Count the mutants; above 110 in `koma-app` move Task 7 to a pull request of its own. Update the documents, run the gates, open 10b.

---

# Pull request 10c: the playback session

### Task 9: The session

**Files:** Create `crates/koma-app/src/playback.rs` with `playback/tests.rs`; modify `lib.rs`.

**Interfaces — Consumes:** Tasks 2, 5 and 8. **Produces:**
```rust
pub enum PlaybackAction {
    OpenFilm(u64, PlayTarget), CancelOpen,
    /// Make the player if there is none, give the opener these sources.
    Sources(Vec<(SourceId, Arc<dyn SourceRoot>)>),
    Player(Command), ReplacePlayer,
    Film { size: (u32, u32), sample_aspect: (u32, u32) }, ForgetFilm,
    Change(Change), Media(MediaState),
    ShowPlayer, HidePlayer, Render, Redraw, Toast(&'static str),
}
pub struct Playback { /* private */ }
impl Playback {
    pub fn new(slide: Duration) -> Self;
    pub fn play(&mut self, target: PlayTarget, now: Duration) -> Vec<PlaybackAction>;
    pub fn opened(&mut self, answer: Result<Box<OpenedFilm>, (u64, OpenError)>, strings: &Strings, now: Duration) -> Vec<PlaybackAction>;
    pub fn on_player(&mut self, event: PlayerEvent, now: Duration) -> Vec<PlaybackAction>;
    pub fn key(&mut self, key: PlayerKey, now: Duration) -> Vec<PlaybackAction>;
    pub fn toggle(&mut self, now: Duration) -> Vec<PlaybackAction>;
    pub fn wake(&mut self, now: Duration) -> Vec<PlaybackAction>;
    pub fn on_media(&mut self, command: MediaCommand, now: Duration) -> Vec<PlaybackAction>;
    pub fn close(&mut self, now: Duration) -> Vec<PlaybackAction>;
    pub fn tick(&mut self, held: bool, now: Duration) -> Vec<PlaybackAction>;
    pub fn next_wake(&self) -> Option<Duration>;
    pub fn view(&self, now: Duration) -> Option<PlayerView>;
    pub fn set_slide(&mut self, slide: Duration);
    /// The end of the program: every later call gives nothing. Pauses and saves; `Stop` comes after the store's answer.
    pub fn quit(&mut self) -> Vec<PlaybackAction>;
}
/// Where a film counts as watched (D10).
pub(crate) fn watched_mark(length: Option<MediaTime>, chapters: &[Chapter]) -> Option<MediaTime>;
```
`MediaState` is that of Task 11; define the struct here and the thread there. A media seek goes through the same path as a key: `SeekRelative` adds to the position, `SeekAbsolute` replaces it, both limited to the film. `Stop` of the media keys closes. `Next` and `Previous` do nothing. `Raise` and `Quit` are the window's (Task 15).

- [ ] **Step 1: Write the failing tests.** Opening: `playing_shows_the_player_at_once_and_opens_the_film`; `an_opened_film_starts_at_its_position`; `a_film_closed_while_opening_is_cancelled`; `an_answer_with_an_old_number_is_dropped`; `playing_another_film_saves_and_stops_the_first`. Reports: `events_before_the_answer_to_stop_are_ignored` (film A at 50 s, close, play B, `Position(50 s)`, `Idle`, `Opening`, `Position(1 s)`: only 1 s counts, for B's key); `an_error_closes_the_player_with_a_toast`; `a_failed_engine_is_replaced`. Saving: `a_position_is_saved_every_ten_seconds_of_playing` (9.9 s none, 10 s one); `pause_seek_and_close_save`; `without_a_key_nothing_is_saved`; `past_the_mark_the_film_is_finished_once`; `a_seek_past_the_mark_marks_nothing`; `going_back_before_the_mark_saves_again`; `the_end_finishes_and_closes`; `watched_mark_prefers_late_credits` (a first chapter "Credits" is not taken); `without_a_length_there_is_no_mark`. Ending: `closing_stops_after_the_slide` (`Pause`, save and `Play { item: None }` at once; `Stop` and `ForgetFilm` at 450 ms); `quitting_saves_the_position_before_stop`; `after_quit_nothing_happens`. Media: `media_commands_do_what_the_keys_do`; `the_computer_stays_awake_only_while_playing` (also awake in `Buffering` and `Seeking`, asleep when paused, ended or failed).
- [ ] **Step 2:** Run `cargo test -p koma-app playback`; expect failures. **Step 3:** Implement. **Step 4:** All pass. **Step 5:** Commit `feat(app): add the playback session`.

### Task 10: From the engine's thread to the interface

**Files:** Create `crates/koma-app/src/player_events.rs`; test `crates/koma-app/tests/playback.rs`.

**Interfaces — Produces:**
```rust
/// Carries the player's events to the interface: one wake-up at a time, and only the newest position.
pub struct PlayerEvents { /* Mutex<Vec<PlayerEvent>>, wake */ }
impl PlayerEvents {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self>;
    pub fn put(&self, event: PlayerEvent);
    pub fn take(&self) -> Vec<PlayerEvent>;
    pub fn close(&self); // what comes later is dropped
}
```
A new `Position`, `Picture` or `Subtitles` replaces the waiting one of its kind, at the end of the list, unless a `State` lies between; states are never dropped. Each player gets its own `PlayerEvents`; replacing the player closes the old one.

- [ ] **Step 1: Write the failing tests:** `one_wake_for_many_events`; `states_keep_their_order`; `a_position_does_not_cross_a_state`; `a_closed_one_takes_nothing`. In `tests/playback.rs`, with a real `Player`, a backend whose `device` fails and test media: `a_film_plays_pauses_and_stops_through_the_session` and `two_films_in_a_row_keep_their_positions`, which drive `Playback` with real events and check the `SavePosition` keys. Limit each wait to 10 s.
- [ ] **Step 2:** Run both; expect failures. **Step 3:** Implement. **Step 4:** All pass, 20 times in a row. **Step 5:** Commit `feat(app): hand player events to the window`.

### Task 11: Media keys and sleep

**Files:** Create `crates/koma-app/src/media_thread.rs` and `crates/koma-app/src/media_port.rs`; modify `crates/koma-app/README.md`, `docs/testing/coverage-exclusions.md`. Until Task 14 declares `media_port` in `main.rs`, nothing compiles the port, so Task 14 checks it.

**Interfaces — Consumes:** `koma_platform::{MediaControls, MediaControlsError, MediaCommand, NowPlaying, PlaybackStatus, SleepInhibit, SleepError}`. **Produces:**
```rust
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MediaState { pub now: Option<NowPlaying>, pub status: PlaybackStatus, pub position: Duration, pub awake: bool }
/// The services of the system; a fake in tests. Its calls can wait for D-Bus.
pub trait MediaPort: Send {
    fn connect(&mut self) -> Result<(), MediaControlsError>;
    fn show(&mut self, now: &NowPlaying);
    fn status(&mut self, status: PlaybackStatus);
    fn position(&mut self, position: Duration);
    fn stay_awake(&mut self, awake: bool) -> Result<(), SleepError>;
}
pub struct MediaThread { /* slot, group */ }
impl MediaThread {
    pub fn start(port: Box<dyn MediaPort>) -> io::Result<Self>;
    pub fn set(&self, state: MediaState);
    pub fn join_within(&mut self, limit: Duration) -> bool;
}
```
The real port is `SystemPort` in `crates/koma-app/src/media_port.rs`, which only passes calls on (a new row in the coverage exclusions; the library declares the trait, the program the port). `connect` comes with the first film, not with the window. `Unsupported` is logged once at `debug`, another error once at `warn`, and each new film tries again. The reason of the inhibition is "Playing a video".

- [ ] **Step 1: Write the failing tests** with a fake port: `only_what_changed_is_told`; `a_slow_service_gets_the_newest_state`; `sleep_is_let_go_when_paused_and_at_the_end`; `a_refused_service_is_tried_again_with_the_next_film`; `joining_ends_the_thread`; `a_hanging_service_does_not_hold_the_end` (returns false at the limit).
- [ ] **Step 2:** Run `cargo test -p koma-app media_thread`; expect failures. **Step 3:** Implement. **Step 4:** All pass. **Step 5:** Commit `feat(app): answer media keys, prevent sleep`.
- [ ] **Step 6:** Count the mutants (split before Task 11 when above 110), update the documents, run the gates, open 10c.

---

# Pull request 10d: video in the window

**10d comes in six (pre-flight of 2027-01-02, against `main` `7cfb206`).** One after another, each from `main`. Where this part and Tasks 12 to 17 below differ, this part holds; each pull request writes its changes here. The stop rule stays 45 mutants.

| PR | Branch | Content | Mutants, expected |
|---|---|---|---|
| 10d-1 | `feat/video-step11-10d1` | below the app: `Renderer::forget_film`, `display_time`, media flags that follow the status, the top of the player moves the window | 20 |
| 10d-2 | `feat/video-step11-10d2` | `VideoView` and `draw_surface`, both in `koma-player` | 42 |
| 10d-3 | `feat/video-step11-10d3` | parts of the app, not wired: `FilmPlayer`, the inhibition that is kept, the renderer made on `koma-open`, one waiting position for each film | 30 |
| 10d-4 | `feat/video-step11-10d4` | the wiring: a video row plays in the window, media keys, the end of the program | 36 |
| 10d-5 | `feat/video-step11-10d5` | `koma FILE` and the file of a second launch; the runs and measurements | 9 |
| 10d-6 | `refactor/remove-viewer-step11-10d6` | `koma-viewer` removed, last and alone, after the comparison with it | 3 |

**Rulings for all six:**
- **`VideoView` goes into `koma-player`** (`src/view.rs`), not `koma-app`: it needs the player, the renderer and wgpu, and nothing of Slint. So `draw_surface` stays `pub(crate)`, and the feature `fakes`, `Player::fake_surface`, `koma-app/src/video.rs` and its test of Tasks 12 and 13 are not needed.
- **What a later pull request calls** is `pub` and documented in a library crate. `media_port.rs` comes with its caller (10d-4).
- **Excluded files** (`window.rs`, `gpu.rs`, `media_port.rs`) hold no decision.
- **A frame can be drawn at any time**, so the video hook borrows neither the interface's state nor anything held across a call into Slint.
- **The renderer lets go of a film before FFmpeg does:** `Playback::unload` gives `ForgetFilm` before `Player(Stop)` (10d-3), and `ReplacePlayer` calls `VideoView::forget_film` first. Forgetting never blanks the screen: the last picture slides out.
- **An old picture never shows in a new film:** `VideoView` draws nothing without a film, and after `film(..)` nothing until a picture with `discontinuity`.
- **Media seeks** are not folded in the port: `StoreInbox::change` lets a position take the place of the last waiting change when that is a position with the same key (10d-3).
- **`PlayerBridge.moved`** calls `Playback::wake` (10d-4).

**Changed in 10d-1 (built):**
- Task 12 is split: `Renderer::forget_film` is here, `draw_surface` comes with 10d-2. Tests: `forgetting_a_film_draws_black_and_empties_the_cache`, `a_film_after_forgetting_draws_as_before`.
- `koma_player::display_time` moved from the viewer, which keeps its own copy until 10d-6.
- `koma-platform`: `CanPlay`, `CanPause` and `CanSeek` are true only while the status is not `Stopped` and are told with the status that changes them; `CanGoNext` and `CanGoPrevious` are false until pull request 18.
- The top 68 px of the player act as the title bar (UI spec 2.9): drag, double click, off in full screen, a click does nothing. The back button lies on that strip and, while hidden, leaves the pointer to it (`Control.takes-pointer`). Dragging cannot be tested headlessly: 10d-4 checks it in the window.

**Changed in 10d-2 (built):**
- `VideoView` is `crates/koma-player/src/view.rs` with its tests in `view/tests.rs`: `new(device, queue, ambient)`, `set_renderer`, `set_playing`, `film(sample_aspect)`, `draw(player, size, at)`, `forget_film` and `end`. `film` takes no size. `at` comes from `display_time`, so the view needs no refresh rate. `Drawn` is `texture`, `again` and `error`.
- `again` is "playing, or the picture was busy, or the renderer wants another draw".
- `forget_film` also drops the view's hold on the texture, without touching it: the screen keeps the last picture, and the next film gets a new texture, which the window shows anew.
- The player learns the size of the screen with the first draw of each film, so a new player after a failure learns it too.
- A kind of error is given once for each film in `Drawn::error`; `koma-player` logs nothing. A failed draw is tried again with the next one. A new texture is given out only once a draw into it worked, so the screen keeps the picture it has.
- A draw without a film asks the player for its picture, so that it lets go of the last one and of the decoder's surfaces. One more draw is needed after `Stop` is handled: 10d-4 draws once when `State(Idle)` comes after a close, and goes on while `Drawn::again`, which passes on that the queue of pictures was in use.
- When the player's picture is gone, nothing is drawn: after a hardware picture the texture would turn black.
- `draw_surface` is as in Task 12, and `pub(crate)`. The video texture can be copied (`COPY_SRC`) in test builds only, so that tests can read it back.
- `the_display_time_is_one_refresh_later` is not needed (10d-1). The mutants of the diff are 37.

### Task 12: Forget a film, draw and hold a surface

**Files:** Modify `crates/koma-render/src/{renderer.rs,device_select.rs}`, `crates/koma-player/src/player.rs` with their tests and READMEs.

**Interfaces — Produces:**
```rust
impl Renderer { /// Drops the imported surfaces, the subtitles and the last picture; pipelines and buffers stay.
    pub fn forget_film(&mut self); }
impl Player {
    /// Lets `draw` submit the shown hardware picture and keeps its surface until the GPU is done. `None` for a software picture.
    pub fn draw_surface<E>(&mut self, sample_aspect: (u32, u32), queue: &wgpu::Queue,
        draw: impl FnOnce(&GpuFrame<'_>) -> Result<(), E>) -> Option<Result<(), E>>;
}
```
`draw_surface` uses the frame in `Shown`, `gpu_frame`, `defer_release` and `on_submitted_work_done`. `defer_release` stays public for other callers. `koma-player` gets a feature `fakes` (it turns on that of `koma-ffmpeg`) with `Player::fake_surface(&mut self)`, which marks the shown picture as a fake hardware surface, so that Task 13 can test its branch without hardware decoding.

- [ ] **Step 1: Write the failing tests:** `forgetting_a_film_draws_black_and_empties_the_cache`; `a_film_after_forgetting_draws_as_before`; `a_drawn_surface_is_held_until_the_gpu_is_done` (a frame with `set_fake_hw_surface`; held before `device.poll`, free after it); `a_surface_that_was_not_drawn_is_not_held` (`draw` fails); `a_software_picture_has_no_surface`. Add the GPU tests to `gaps.rs`.
- [ ] **Step 2:** Run them; expect failures. **Step 3:** Implement. **Step 4:** All pass, under the GPU lock. **Step 5:** Commit `feat(render): forget a film, hold its surfaces`.

### Task 13: The video picture

**Files:** Create `crates/koma-app/src/video.rs`; test `crates/koma-app/tests/video.rs`.

**Interfaces — Produces:**
```rust
pub struct VideoView { /* renderer, draw_gpu, texture, film, lost_subtitles, drawn, error_logged */ }
pub struct Drawn { /// A new texture to show, after a change of size.
    pub texture: Option<wgpu::Texture>, pub again: bool }
impl VideoView {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self;
    pub fn set_renderer(&mut self, renderer: Renderer); // ignored when there is one
    pub fn film(&mut self, size: (u32, u32), sample_aspect: (u32, u32));
    /// Draws when something changed. `size`: the window in physical pixels; `refresh_mhz`: of its screen, when known.
    pub fn draw(&mut self, player: &mut Player, size: (u32, u32), now: Instant, refresh_mhz: Option<u32>) -> Drawn;
    pub fn forget_film(&mut self);
    pub fn end(&mut self); // drops texture and renderer
}
pub(crate) fn display_time(now: Instant, refresh_mhz: Option<u32>) -> Instant;
```
The order of work is that of `crates/koma-viewer/src/window.rs` without glass: subtitles when fresh or lost, then `draw_surface` or `upload_staged`/`upload` and `draw`. `draw_gpu` is a field with the function `Renderer::draw_gpu`; tests put a fake function there, because a fake surface must never reach a driver. A kind of error is logged once for each film, also when a draw in between works (progress note on refused subtitle images).

- [ ] **Step 1: Write the failing tests** with `koma_render::open_device` and software decoding of test media: `the_first_picture_is_drawn` (read back: not black); `nothing_new_draws_nothing`; `another_size_gives_another_texture_with_the_picture` (while paused); `a_size_of_zero_draws_nothing`; `forgetting_a_film_shows_none_of_it`; `subtitles_come_back_with_a_new_renderer`; `an_error_is_logged_once_for_each_film`; `the_display_time_is_one_refresh_later` (60 Hz when unknown). In `video.rs` itself, with the fake function: `a_hardware_picture_goes_through_draw_surface`; `a_refused_surface_gives_the_subtitles_again`. The tests of private items are in `video.rs` too.
- [ ] **Step 2:** Run `cargo test -p koma-app --test video`; expect failures. **Step 3:** Implement. **Step 4:** All pass. **Step 5:** Commit `feat(app): draw the video picture`.

### Task 14: Wiring in the window

**Files:** Modify `crates/koma-app/src/{gpu.rs,window.rs,open_thread.rs,actions.rs,lifecycle.rs}`, `docs/testing/coverage-exclusions.md`; declare `media_port` in `main.rs` and in `examples/perf/main.rs`.

**Interfaces — Consumes:** everything above. **Produces:** `AppGpu.hardware: Option<HardwareDevice>` (from `SharedGpu.hw_decode`; `Vulkan` and, on Linux, `Vaapi`; a failure is a warning and software decoding); `AppState::playback_mut(&mut self) -> &mut Playback`; `Action::Playback(PlaybackAction)`; `AppState::next_wake` includes that of `Playback`.

- [ ] **Step 1: Write the failing tests** in `actions/tests.rs`: `the_events_of_the_shell_reach_the_playback` (`Event::Player`, `Event::ClosePlayer`); `an_opened_film_in_the_updates_plays`; `the_next_wake_includes_the_player`; `an_open_sheet_holds_the_controls`; `a_page_under_the_player_still_gets_its_data`.
- [ ] **Step 2:** Run them; expect failures. Implement the tested part; all pass.
- [ ] **Step 3: Wire `window.rs`:** `koma_ffmpeg::init()` before the first player; `Player::with_video(opener, Box::new(CpalBackend::default()), VideoConfig { hardware, staging_device }, ..)` at the first `Sources`; a video hook registered with the notifier that calls `VideoView::draw`, gives a new texture to `show_video` and asks for another frame when `again`; `PlayerEvents` drained as `drain_and_run` does; the cursor hidden with the controls through winit; reduced motion to `set_slide`.
- [ ] **Step 4: Wire the end** in the order of ADR-0066: in `make_early_shutdown` the actions of `Playback::quit` come before `end_workers`, whose `finish_store` is the wait for the saved position; then `Stop`; `MediaThread::join_within` shares the 500 ms of the workers. At Teardown `show_video(None)`, then `VideoView::end`, then the poll. The `Player` drops at `Stage::Player`, then a poll. If the order of two of these needs a decision, move it to `lifecycle.rs` and test it.
- [ ] **Step 5:** `koma-open` makes the `Renderer` for the first film: `Workers::set_video_device(device: wgpu::Device)` gives it the device before the threads start, `OpenedFilm` and `PlaybackAction::Film` get `renderer: Option<Renderer>`, and `VideoView::set_renderer` takes it. Tests first: `the_first_film_brings_a_renderer_and_the_next_does_not`, `without_a_device_there_is_none`. Log at `debug` how long that took and the longest UI frame meanwhile, in a release build on the AMD GPU and on lavapipe; record it at V-141.
- [ ] **Step 6:** Build and run `cargo run --release -p koma-app --example perf` once, since it includes these files. Commit `feat(app): show video in the window`.

### Task 15: Ways to start a film

**Files:** Modify `crates/koma-ui-model/src/files.rs` (+ `files/tests.rs`), `crates/koma-ui/ui/pages/folder.slint` (`lights`), `crates/koma-app/src/{actions.rs,window.rs}`.

**Interfaces — Produces:** `FilesIntent::Play { item: ItemId, path: VPath }` (`Debug` without the path); `AppState::play_file(&mut self, file: PathBuf, shell: &mut Shell, now: Duration) -> Vec<Action>`, which waits for the databases (the first `Updates::settings`) and closes no sheet.

- [ ] **Step 1: Write the failing tests:** `a_video_row_plays` (replaces the assertion "Playing comes with the player" in `files/tests.rs`); `a_title_card_still_does_nothing`; `a_file_waits_for_the_databases` (the last of two wins); `a_second_file_replaces_the_film`; `no_file_plays_over_the_restore_question`.
- [ ] **Step 2:** Run them; expect failures. **Step 3:** Implement; give `context.launch.file` and `activation.file`, resolved with `resolve_launch_path`, to `play_file`; `MediaCommand::Raise` raises as a second launch does, `Quit` closes the window.
- [ ] **Step 4:** All pass. **Step 5:** Commit `feat(app): play videos, launched files too`.

### Task 16: Look at it, measure it

**Files:** Modify `docs/testing/performance.md`, `docs/verify-register.md`.

- [ ] **Step 1:** Make synthetic clips below `target/` with sound: 1080p and 4K HEVC 10-bit, 60 frames a second, one with subtitles next to it.
- [ ] **Step 2:** On a private X server, then in a normal window: start each way of D1; pause, skip, hold →, close during the slide, open another film at once, quit while playing and start again (the position is there), delete the file while it plays, play a text file named `.mkv`. Take screenshots and compare them with the mock-up's `player-basic`.
- [ ] **Step 3:** With Vulkan's validation layer: play, close, play another, quit. No message about freed or destroyed images may appear.
- [ ] **Step 4:** Measure GPU and UI time with the 4K clip in a normal window, controls shown and hidden, three runs by the [protocol](../../testing/performance.md#measurement-protocol). Record them as V-143's first part. Above the budget: profile before the merge.
- [ ] **Step 5:** On Linux check with `playerctl` or `busctl` on a private session bus that play, pause and seek arrive. Record V-142's part. Commit `docs: record the first playback in the window`.

### Task 17: Remove koma-viewer

**Files:** Delete `crates/koma-viewer/`. Modify `Cargo.toml`, `Cargo.lock`, `AGENTS.md` (section 3, the crates with generated code), `crates/koma-app/Cargo.toml`, `crates/koma-ui/Cargo.toml`, `crates/koma-ui-model/src/strings.rs`, `crates/koma-platform/README.md`, `crates/koma-core/src/hw.rs`, `crates/koma-render/src/interop/linux_shim.rs`, `crates/koma-render/examples/measure.rs` (comments), `xtask/src/tokens.rs`, `xtask/src/cross/gaps.rs`, `docs/testing/coverage-exclusions.md`, `docs/i18n.md`, `docs/architecture/overview.md`, `docs/roadmap.md`, `docs/progress.md`, `docs/adr/README.md`.

- [ ] **Step 1:** In `tokens.rs` change the test first: a text in `crates/koma-viewer/` is now reported. It fails; remove the exception; it passes. Remove the viewer's two rows in `gaps.rs` and its line in the test.
- [ ] **Step 2:** Delete the crate. `rg -l koma-viewer` may then name only history: accepted ADRs, old plans and specs, results in `performance.md`, closed rows of the register and finished entries of `progress.md`. In the ADR index note at ADR-0046 that it is carried out.
- [ ] **Step 3:** In `progress.md` say how the owner's 5a/5c check runs now (`koma FILE`; glow is Balanced only until pull request 11 brings the menu, so that part waits) and close the notes this work settles: sidecar search off the UI thread, renderer before player, draw and release in one call, window buttons with the controls, the refused subtitle image, a new player after a failure.
- [ ] **Step 4:** Add a dated note to section 6 of the step 11 design: row 10 came in four pull requests, and V-70 moved to row 11.
- [ ] **Step 5:** Run all gates, commit `refactor: remove koma-viewer`, open 10d.

---

## Deferred, with their place
- Poster in the system's media panel (`NowPlaying.art_url`): needs a file that other programs may read; pull request 13.
- Glass over video and V-70, ambient choices, volume, tracks, scrub bar, pause card: pull request 11. Resume question and "Play again": 13. Loop and next episode: 18.
- Choosing another version of a film: 13.
- The debug build's abort at exit on lavapipe is known (Slint's context has no teardown) and stays.
