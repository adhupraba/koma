# Phase 1 Step 11, Pull Request 9: First Frame Measurement with Real Cards, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task by task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `cargo xtask perf` plays scripted scenes over the real Koma window with 5,000 real posters, compares the frame times with the budgets and saves them per machine class, before more screens are built.

**Architecture:** An example of `koma-app` opens the program's own window (`window.rs`) on a made-up library, plays the scenes and writes raw samples to a file. `cargo xtask perf` builds and runs it three times, reads the samples, and does all arithmetic and judgement in tested code. A small Wayland shim in `koma-platform` reports when each frame was really shown. The shipped program gets no measuring mode.

**Tech Stack:** Rust 1.95 (edition 2024), Slint 1.19.1 (`skia-wgpu`, winit 0.30.13), wgpu 30.0.2, `wayland-client` 0.31.15, `wayland-protocols` 0.32.13. No new third-party dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) section 6 (row 9: needs 8, at most 150 mutants) and section 7; [performance](../../testing/performance.md) (budgets, protocol); [Koma design](../specs/2026-12-01-koma-design.md) section 14 (S2 scenario); [verify register](../../verify-register.md) V-26, V-124, V-125, V-139, V-140.

**Branch:** `feat/perf-step11-9` from `main`, one pull request.

**Written:** 2027-01-01 at `main` `e93938b`. Facts were read in the code; nothing was built or measured for this plan.

## Global Constraints
- **The owner's desktop:** never change a display mode, refresh rate, colour mode or GPU profile; never start a full-screen or maximised GPU run without asking the owner first. Every run of this plan uses a private X server or a normal window.
- **One GPU run at a time**, under the shared GPU lock and the memory cap. Stop only programs that you started.
- At most **150 mutants** for the pull request (`cargo mutants --list --in-diff` after Tasks 1 to 3). Expected: about 110, all in `xtask`.
- 100 % coverage. One new exclusion row (the presentation shim, Task 4); `window.rs` stays excluded, and its reason names the observer.
- `unsafe` only in the new shim of `koma-platform` ([ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md)), each block with a `// SAFETY:` comment. The example denies `unsafe_code`.
- No trace of the machine's owner in samples, baselines, logs or documents: no home path, user name or host name. Made-up titles only. Raw samples and logs stay in the git-ignored `target/perf/`.
- Measure as [performance](../../testing/performance.md#measurement-protocol) says: release build, mains power, native refresh rate, three runs, median reported, worst kept. Say what else was running.
- Never copy spike code. Commits follow AGENTS.md section 6.

## Decisions
All are **[Call]** made by Claude under the owner's delegation of 2026-12-28.

| # | Decision | Reason |
|---|---|---|
| D1 | The example records, `xtask` judges. | Decisions stay in covered, quickly mutated code; `koma-app` mutants are slow. |
| D2 | The example includes `window.rs` and `gpu.rs` by `#[path]` and runs them through `koma_app::run::run` with its own `Host` and folders. | It measures the real wiring. The gallery already includes `bind.rs` this way. |
| D3 | The library is 5,000 films and 5,000 shows of one episode, with 5,000 different posters (film and show *n* share one), in a temporary folder below `target/perf/`. | 5,000 posters are those of S2; 10,000 items are those of the memory budget. Posters must differ, because the store names a picture by its SHA-256. |
| D4 | A **missed vsync** is a refresh that passed without a new frame between two frames that were shown, while something moved after the first of them. Without Wayland presentation times the column says "not measured", and only late frames are counted (interval over 1.5 times the median). | The budget is in vsyncs; the gallery's measurement knew only when drawing began. |
| D5 | The wheel turns every 2 ms, by a quarter of the gallery's step (6 instead of 24 logical pixels per 8 ms). | Every refresh then has something new at 165 and 240 Hz, so each missed one counts. |
| D6 | `cargo xtask perf` runs on Linux only; elsewhere it fails with one line. | The tools for Windows and macOS are not chosen (V-26). |
| D7 | A budget that is missed does not fail the command; an incomplete sample does. | The result is a measurement, not a gate. A hidden window gives few frames, which must not pass for a good result. |
| D8 | Video below the interface, shelves of Home and the 60 s run of S2 are left to pull requests 10, 12 and 22. | The app has neither playback nor shelves yet. |
| D9 | The validation runs (V-124, V-140) use the same example with `--check`. | Covering a page, changing the scale and going back need the same driver. |

### What happens with the result
The gallery already misses the 2 ms budget on the AMD 780M: 2.2 to 5.0 ms at p99 ([results](../../testing/performance.md#step-7-the-interfaces-frames-2026-12-23)). So:

1. **The app is at most 0.5 ms above the gallery at p99 in scenes of the same kind:** record it and go on with pull request 10. Pull request 22 judges the budget.
2. **The pictures' part is over 0.5 ms at p99 on the AMD GPU:** halve `FRAME_PICTURES` (`koma-artwork`), measure again and keep the better value, in this pull request.
3. **Otherwise:** profile, and fix it in a pull request 9b before 10. A new ADR decides if the bar cannot be met.

## Review Focus
1. **A bad run must not look like a good one:** a cut-off file, a missing scene or a hidden window is an error (Task 1 `a_file_without_an_end_is_refused`, Task 3 `a_hidden_window_is_an_error`).
2. **Missed vsyncs are counted only while something moved**, and by the display's times (Task 2 `missed_counts_skipped_refreshes_while_something_moved`).
3. **The worst run is kept**, not averaged away (Task 2 `median_and_worst_of_three_runs`).
4. **Nothing of the machine's owner reaches a committed file** (Task 3 `the_class_is_a_plain_name`).
5. **The program is unchanged without an observer:** no clock, no allocation, no extra hook (Task 5; no test can show it because `window.rs` is excluded, so the reviewer reads that diff).

## The Sample File
One record per line, fields separated by tabs, times as whole numbers. Tasks 1 and 6 both rely on it.

```text
koma-perf	1
gpu	<adapter label>
window	<width px>	<height px>	<scale, such as 1.33>
scene	<name>
frame	<begin µs>	<drawing µs>	<thread µs>	<pictures µs>	<moving 0|1>
present	<frame, from 0 in the scene>	<time ns>	<refresh ns>
discard	<frame, from 0 in the scene>
memory	<resident KiB>
end
```

- `thread` is the processor time of the UI thread since the end of the frame before, as in the gallery, so it includes events and layout. `pictures` is the time of the picture hook in `BeforeRendering`.
- `moving` says whether an animation or the script still moves something after this frame.
- The scenes, in this order: `grid-wheel`, `list-wheel`, `grid-arrow`, `grid-bar`, `folder-push`, `tabs`, `sort-menu`, `add-sheet`, `idle`.

## Files

| File | Change |
|---|---|
| `xtask/src/perf.rs`, `xtask/src/perf/{sample,stats,report}.rs` | new: command, parser, statistics, table |
| `xtask/src/{cli,lib}.rs`, `xtask/README.md` | the `perf` command |
| `crates/koma-platform/src/presentation_shim.rs`, `lib.rs`, `README.md` | new shim |
| `docs/testing/coverage-exclusions.md` | its row; the reason of `window.rs` |
| `crates/koma-app/src/observe.rs`, `lib.rs`, `window.rs`, `main.rs` | the observer |
| `crates/koma-app/examples/perf/{main,seed,script,record}.rs` | new example |
| `docs/testing/perf/*.md`, `docs/testing/performance.md` and the documents of Task 9 | results |

---

### Task 1: Read a sample file

**Files:** Create `xtask/src/perf.rs` (`pub mod sample;`) and `xtask/src/perf/sample.rs` with its tests; modify `xtask/src/lib.rs` (`pub mod perf;`).

**Interfaces — Produces:**
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample { pub gpu: String, pub window: Window, pub scenes: Vec<Scene>, pub memory_kib: u64 }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window { pub width: u32, pub height: u32, pub scale: String }
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scene { pub name: String, pub frames: Vec<Frame>, pub presents: Vec<Present>, pub discarded: u64 }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame { pub begin_us: u64, pub drawing_us: u64, pub thread_us: u64, pub pictures_us: u64, pub moving: bool }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present { pub frame: usize, pub time_ns: u64, pub refresh_ns: u64 }
/// # Errors
/// Names the line that is wrong, or what is missing.
pub fn parse(text: &str) -> Result<Sample, String>;
```

- [ ] **Step 1: Write the failing tests.** `GOOD` is a constant with the header, GPU `Test GPU`, window `1440 900 1.33`, scene `grid-wheel` with `frame 10 2 3 1 1`, `frame 16 2 4 0 0`, `present 0 500 6000`, `discard 1`, scene `idle` without frames, `memory 2048` and `end` (tabs between fields).
  - `a_sample_is_read`: `parse(GOOD)` equals the whole `Sample` written out by hand.
  - `a_file_without_an_end_is_refused`: `GOOD` without its last line gives `Err("the sample has no end: the run was cut off")`.
  - `a_wrong_line_is_named`: a table of (line replaced, error): `frame 10 2 3 1` → `line 5: frame 10 2 3 1` (tabs kept); `frame 10 2 3 1 2` (moving is neither 0 nor 1); `frame x 2 3 1 1`; an unknown word; a `frame` before any `scene`; anything after `end`. Each error names its line.
  - `a_sample_of_another_version_is_refused`: `koma-perf 2` gives `Err("not a sample of version 1")`; so does an empty file.
  - `missing_parts_are_named`: without `gpu`, `window` or `memory`: `Err("the sample has no gpu line")` and so on.
  - `a_present_of_an_unknown_frame_is_refused`: `present 2 500 6000` with two frames is a wrong line.
- [ ] **Step 2:** Run `cargo test -p xtask perf::sample`. Expected: it does not compile, `parse` is missing.
- [ ] **Step 3:** Implement `parse` with slice patterns over `line.split('\t')`, as `cli::parse` does. No regex.
- [ ] **Step 4:** Run the tests again. Expected: all pass.
- [ ] **Step 5:** Commit `feat(xtask): read frame samples`.

### Task 2: Statistics of a scene and of three runs

**Files:** Create `xtask/src/perf/stats.rs` with its tests; modify `xtask/src/perf.rs`.

**Interfaces — Consumes:** `Scene`, `Frame`, `Present`. **Produces:**
```rust
/// Nearest rank; 0 without values.
pub fn percentile(values: &[u64], percent: usize) -> u64;
/// `None` when no frame was shown with a known refresh time.
pub fn missed(scene: &Scene) -> Option<u64>;
/// Intervals between the beginnings of frames over 1.5 times their median, each after a moving frame.
pub fn late(scene: &Scene) -> u64;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneStats { pub frames: u64, pub thread_p50_us: u64, pub thread_p99_us: u64, pub pictures_p99_us: u64, pub missed: Option<u64>, pub late: u64 }
pub fn summarise(scene: &Scene) -> SceneStats;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spread { pub median: u64, pub worst: u64 }
/// The worst is the largest. `None` without values.
pub fn spread(values: &[u64]) -> Option<Spread>;
```

- [ ] **Step 1: Write the failing tests.**
  - `percentile_takes_the_nearest_rank`: 1 to 100 in reverse order: p50 = 50, p99 = 99; 1 to 101: p99 = 100; `[7]`: 7; `[]`: 0.
  - `missed_counts_skipped_refreshes_while_something_moved`: refresh 6,000,000 ns, shown at 0, 6.0, 18.1 and 24.0 ms. All moving: `Some(1)`. Frame 1 not moving: `Some(0)`. Third at 30.1 ms instead and the fourth at 36.0: `Some(3)`.
  - `missed_rounds_to_whole_refreshes`: two frames 8.9 ms apart: `Some(0)`; 9.1 ms: `Some(1)`.
  - `a_discarded_frame_is_no_presentation`: frames 0 and 2 shown 12 ms apart, 1 discarded, frame 0 moving: `Some(1)`.
  - `missed_needs_presentation_times`: no `present` line, or only ones with refresh 0: `None`.
  - `late_counts_intervals_over_one_and_a_half_medians`: begins at 0, 6000, 12000, 18000, 27000 µs: 0; the last at 27001: 1; the same with the fourth frame not moving: 0.
  - `a_scene_is_summarised`: three frames with different numbers in every field; the whole `SceneStats` by hand. A scene without frames: all 0 and `missed: None`.
  - `median_and_worst_of_three_runs`: `[1820, 2400, 1790]` gives median 1820, worst 2400; `[]` gives `None`.
- [ ] **Step 2:** Run `cargo test -p xtask perf::stats`. Expected: it does not compile.
- [ ] **Step 3:** Implement with whole numbers: rank `(len * percent).div_ceil(100)`; refreshes `(delta + refresh / 2) / refresh`, less one, never below 0; late is `2 * interval > 3 * median`. Use the refresh time of the later frame, and sort presentations by time first.
- [ ] **Step 4:** Run the tests again. Expected: all pass.
- [ ] **Step 5:** Commit `feat(xtask): add frame time statistics`.

### Task 3: The `cargo xtask perf` command and its table

**Files:** Create `xtask/src/perf/report.rs`; modify `xtask/src/perf.rs`, `xtask/src/cli.rs`, `xtask/src/lib.rs`, `xtask/README.md`.

**Interfaces — Consumes:** `parse`, `summarise`, `spread`, `System` (`run`, `read_to_string`, `write`, `create_dir_all`, `set_child_env`), `ffmpeg::ready`, `ffmpeg::environment`. **Produces:**
```rust
// cli.rs: `perf [--save <class>]`
Command::Perf { save: Option<String> }
// perf.rs
pub const SCENES: [&str; 9]; // the names and order of "The Sample File"
pub fn run(os: HostOs, save: Option<&str>, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool>;
// report.rs: the Markdown that is printed and saved
pub fn render(title: &str, runs: &[Sample]) -> String;
```

Behaviour of `run`: refuse other systems and a bad class before anything is built; check FFmpeg and set its environment as `gates::prepare` does; create `target/perf`; three times run `cargo run --release -p koma-app --example perf -- target/perf/run-<n>.tsv` and parse that file; check it; print the table; with `--save` write it to `docs/testing/perf/<class>.md`. Empty each file before its run, so that an old one is never read.

The table: a title, a line with GPU, window and scale, then per scene frames, UI thread p50 and p99, pictures p99, missed vsyncs and late frames, each as `median (worst)` in ms with two decimals or as a count; then resident memory. A **median** over its budget is bold. Budgets: UI thread p99 2,000 µs, pictures p99 500 µs, missed 0, frames in `idle` 0, memory 390,625 KiB (400 MB).

- [ ] **Step 1: Write the failing tests** with `FakeSystem` (`with_run`, `with_run_writing`).
  - `perf_is_parsed` (`cli.rs`): `perf` and `perf --save linux-laptop-amd`; `perf --save`, `perf x` and `perf --save a b` give `USAGE`, which lists `perf`.
  - `three_runs_are_printed_as_one_table`: three samples with different numbers; compare the **whole** text with a constant, including one bold cell, one value exactly at its budget that is not bold, and "not measured" for missing presentation times.
  - `perf_saves_only_when_asked`: without `--save` no `[write]` below `docs/`; with it, exactly `docs/testing/perf/linux-laptop-amd.md`.
  - `the_class_is_a_plain_name`: `../x`, `Linux`, `a b`, an empty one and `a_b` are refused with `a class has only a to z, 0 to 9 and -` and nothing is run.
  - `a_hidden_window_is_an_error`: 59 frames in `tabs` give `run 2: 59 frames in tabs; was the window hidden?`; 60 pass; `idle` may have none.
  - `a_missing_scene_is_an_error`: no `sort-menu`, or two scenes swapped: `run 1: the scenes are not those of this version`.
  - `a_run_that_fails_ends_the_command`: a command that fails, one that cannot be started and one that writes no end; the later runs do not start and nothing is saved.
  - `runs_on_different_windows_are_refused`: another GPU, size or scale in run 3 is an error, because their median means nothing.
  - `perf_runs_on_linux_only`: `HostOs::Windows` and `HostOs::MacOs` give `perf: runs on Linux only (V-26)`.
  - `perf_needs_ffmpeg` and `run_dispatches_perf` (`lib.rs`), like the tests of `cross-setup` there.
- [ ] **Step 2:** Run `cargo test -p xtask perf` and `cargo test -p xtask cli`. Expected: they do not compile.
- [ ] **Step 3:** Implement. Keep budgets as named constants in `report.rs`.
- [ ] **Step 4:** Run `cargo test -p xtask`. Expected: all pass. Then `cargo mutants --list --in-diff` on the diff to `origin/main`: at most 140, or simplify now.
- [ ] **Step 5:** Add the command to both lists of `xtask/README.md`; say that it opens a normal window, needs an untouched desktop while it runs (Task 7 adds how long that is), and picks the GPU by `DRI_PRIME`. Commit `feat(xtask): add the perf command`.

### Task 4: When a frame was shown (Wayland)

**Files:** Create `crates/koma-platform/src/presentation_shim.rs`; modify its `Cargo.toml` (feature `alloc` of `raw-window-handle`, which gives `Arc<W>` the handle traits), `lib.rs` (module, exports, the comment about the only unsafe module), `README.md`, and `docs/testing/coverage-exclusions.md`.

**Interfaces — Produces** (Linux only):
```rust
pub struct Presentations { /* connection, queue, wp_presentation, surface; last field: the window */ }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presented { Shown { frame: u64, time_ns: u64, refresh_ns: u64 }, Discarded { frame: u64 } }
impl Presentations {
    /// `None` without Wayland or without `wp_presentation`. Keeps the window alive, so the handles stay valid.
    pub fn new<W: HasDisplayHandle + HasWindowHandle + 'static>(window: Arc<W>) -> Option<Self>;
    /// Asks about the next commit of the window; call it in `AfterRendering`, before Slint presents.
    pub fn request(&self, frame: u64);
    /// What has arrived since the last call. Never waits.
    pub fn take(&mut self) -> Vec<Presented>;
}
```

- It follows `activate/wayland_shim.rs`: `Backend::from_foreign_display`, a queue of its own, `ObjectId::from_ptr`. `new` is a safe function because it takes the window itself and keeps it; the `SAFETY` comments say so. Declare the window field last, so that it is dropped last.
- `take` uses `dispatch_pending` only: winit reads the socket, and libwayland sorts the events into this queue. **[Verify]** (V-26) in Task 6 that events arrive without a read of our own; the S2 spike got its answers this way (2026-12-06).
- No decision beyond "is it Wayland": it is excluded from coverage and mutants.

- [ ] **Step 1:** Write the shim and its row: "Logic-free Wayland `presentation-time` FFI shim: asks when each frame of winit's live surface was shown and passes the answers on (ADR-0019, V-26)", dated the day of the change.
- [ ] **Step 2:** Run `cargo clippy -p koma-platform --all-targets` and `cargo xtask check-exclusions`. Expected: both pass. There is no unit test: nothing in it runs without a compositor. Task 6 runs it.
- [ ] **Step 3:** Commit `feat(platform): report when frames are shown`.

### Task 5: An observer for the window

**Files:** Create `crates/koma-app/src/observe.rs` (types only); modify `lib.rs`, `window.rs`, `main.rs`, `README.md` and the reason of `window.rs` in `coverage-exclusions.md`.

**Interfaces — Produces:**
```rust
/// What a measuring program is told by the window. The program itself passes none.
pub struct Observer {
    /// Each phase of the renderer, before the picture hook.
    pub before: Box<dyn FnMut(RenderPhase)>,
    /// The same phase, after the picture hook.
    pub after: Box<dyn FnMut(RenderPhase)>,
    /// A texture was handed to Slint, or let go of.
    pub textures: Box<dyn FnMut(TextureChange)>,
    /// The window is wired; called once, just before the event loop.
    pub ready: Box<dyn FnOnce(&AppWindow, &Bridge, &wgpu::Device)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureChange { Shown { width: u32 }, Retired { width: u32 } }
// window.rs
pub fn run(context: SessionContext<'_>, observer: Option<Observer>) -> anyhow::Result<Ended>;
```

- `Observer` lives in the library, or the program's build would warn about a type it never makes. `main.rs` passes `&|context| window::run(context, None)`.
- `install_notifier` registers `before`, the pictures, `after`, in this order (`Notifier` keeps it); with `None` it registers only the pictures, as now. `textures` is called inside the two closures of `upload_pictures`.

- [ ] **Step 1:** Make the change. Run `cargo clippy -p koma-app --all-targets` and `cargo test -p koma-app`. Expected: both pass, no test changed.
- [ ] **Step 2:** Start the debug program on a private X server with the software GPU (`xvfb-run -a env WGPU_ADAPTER_NAME=llvmpipe`) and with `HOME` and the XDG folders in a temporary folder; close it after 10 s. Expected: the log says "GPU opened" and no error.
- [ ] **Step 3:** Read the diff for review focus 5. Commit `refactor(app): let a program observe the window`.

### Task 6: The example that plays the scenes

**Files:** Create `crates/koma-app/examples/perf/main.rs`, `seed.rs`, `script.rs`, `record.rs`; modify `crates/koma-app/README.md` (how to run it). Cargo finds the example by its folder; `tempfile`, `rusqlite` and `image` (PNG) are dev-dependencies already.

**Interfaces — Consumes:** `Observer`, `Presentations`, `koma_app::run::{run, Host}`, `AppDirs`. **Produces:** `perf <sample file>` and `perf --check <log file>` (Task 8), and in the files:
```rust
pub fn seed(root: &Path, dirs: &AppDirs) -> anyhow::Result<()>;                    // seed.rs
pub fn play(window: &AppWindow, bridge: &Bridge, record: &Rc<Record>);             // script.rs; quits the loop at the end
impl Record { pub fn scene(&self, name: &str); pub fn write(&self, to: &Path) -> anyhow::Result<()>; } // record.rs
```

**Rules for the files**
- `main.rs` begins with `#![cfg(not(test))]` and `#![deny(unsafe_code)]`, like the gallery, and includes `../../src/window.rs` and `../../src/gpu.rs`. `Host.dirs` gives folders in `tempfile::tempdir_in("target/perf")`; the log goes there too. `Host.run_session` is an `Fn`, so it takes the observer out of a `RefCell<Option<_>>`.
- **Seed:** follow `add` in `crates/koma-db/examples/measure.rs`. Each video is a real, tiny file, and the database gets the size and time that `std::fs::metadata` gives, or the first scan changes the library. 200 films lie in the root of the source, 4,800 in `Films/`, the shows in `Shows/`. Posters are 500 × 750 PNG gradients with the number in their colours, stored with `DiskCache::put_content` in `<cache>/artwork`; film and show *n* get the same name. Set offline mode and the first-start notice as seen. Close the databases, then empty the table `jobs` through `rusqlite` as that example does: new items queue work that would run during the scenes.
- **Script:** wait until `TitlesBridge.films.total` is 5,000 and no frame has come for 2 s (at most 60 s, then fail). Before each scene, go to its page and rest for 1 s; let each run for 4 s, `idle` for 5 s. Use the callbacks that the interface uses, so that `AppState` hears of it; `Bridge::update` alone opens a page that nobody fills.

| Scene | What it does |
|---|---|
| `grid-wheel`, `list-wheel` | `PointerScrolled` every 2 ms by 6 logical px, turning round at the ends; the list after `TitlesBridge.chosen(.., "list-view")` |
| `grid-arrow` | Down held: `KeyPressed`, then `KeyPressRepeated` every 33 ms |
| `grid-bar` | the scroll bar dragged to and fro with pointer events, as in the gallery |
| `folder-push` | the root of the source and its folder `Films`: `FilesBridge.chosen` and `PageBridge.back` in turn, every 500 ms; take the node names from `FilesBridge`'s models |
| `tabs` | Films and Shows in turn, every 500 ms |
| `sort-menu` | `TitlesBridge.open-sort` and Back, every 400 ms |
| `add-sheet` | `TitlesBridge.chosen(.., "add-files")` and Back, every 500 ms; it never presses a button of the sheet, which would open a system dialog |
| `idle` | nothing |

- **Record:** reserve the vectors before a scene, so that recording does not allocate in a frame. Write the file only at the end. Take the presentation answers at the beginning of each frame and after each rest. Get the window for `Presentations` from `winit_window()`; drop it before the event loop ends. `/proc/thread-self/schedstat` and `VmRSS` of `/proc/self/status` give processor time and memory.
- The window keeps its normal size. Nothing maximises it or makes it full-screen.

- [ ] **Step 1:** Write the seed. Check it in the example itself: after the first scan, `films.total` is still 5,000, no update says that the library changed, and `jobs` is empty; otherwise fail with one line.
- [ ] **Step 2:** Write the record and the script.
- [ ] **Step 3:** Run a debug build on a private X server with the software GPU. Expected: a file that ends with `end`, nine scenes, no `present` line (X11), exit 0. Keep two or three screenshots locally to see that posters, menu and sheet were really there; do not commit them.
- [ ] **Step 4:** Run `cargo run --release -p koma-app --example perf -- target/perf/smoke.tsv` once in a normal window on the desktop, under the GPU lock and with `eval "$(cargo xtask ffmpeg env)"`. Expected: `present` lines in all scenes but `idle`, with a refresh near 6,060,000 ns on the 165 Hz panel. If none arrive, settle the **[Verify]** of Task 4 first.
- [ ] **Step 5:** Run `cargo clippy -p koma-app --all-targets` and `cargo xtask check-features`. Commit `test(app): play scenes over real cards`.

### Task 7: Measure and decide

**Files:** Create `docs/testing/perf/linux-laptop-amd.md` and, if that GPU can draw to the window, `linux-laptop-nvidia.md` (both by `--save`); modify `docs/testing/performance.md`; `crates/koma-artwork` only under rule 2.

- [ ] **Step 1:** Check mains power, the refresh rate and what else runs, by reading only. Tell the owner with `notify-send` that windows will open and for how long.
- [ ] **Step 2:** Run the gallery's `--measure` once in release on the same day, for the comparison of the rules above.
- [ ] **Step 3:** Run `cargo xtask perf --save linux-laptop-amd`. If a run is refused because the window was hidden, run all three again.
- [ ] **Step 4:** Run it on the RTX 4060 with `DRI_PRIME` as the README of `koma-render` describes, and check the `gpu` line: a table of the wrong GPU is thrown away. Do not change the GPU profile.
- [ ] **Step 5:** Apply [What happens with the result](#what-happens-with-the-result) and write down which rule held and why. Under rule 2 the tests of `koma-artwork` that name the limit change first.
- [ ] **Step 6:** Add a dated section to `performance.md`: machine class, window, scale, refresh, what else ran, the tables' main numbers, V-125, memory, the comparison with the gallery, and what was **not** measured (D8 and the owner's list). Link the baselines and say how the command is used in its protocol. Commit `docs(perf): record frame times with real cards`.

### Task 8: Validation runs (V-124, V-140, part of V-139)

**Files:** Modify `crates/koma-app/examples/perf/script.rs` (`--check`), `docs/verify-register.md`, `crates/koma-app/README.md`, `crates/koma-render/README.md`.

**What `--check` does,** logging each step and every texture change with its width:
1. Open the root of the source, scroll its 200 posters by, then open `Films` over it.
2. Dispatch `WindowEvent::ScaleFactorChanged` with another scale (1.33 to 2.0). Every page wants new sizes, so the covered page's old textures are no longer wanted.
3. Scroll `Films` until far more than 256 MiB of textures were shown at the new size. Both pages had the same old width, so **the run counts only if every texture of the old width that was shown is also retired before going back**: then those of the covered page are among them. Log both counts.
4. Log `device.generate_allocator_report()` before and after, go back, scroll the uncovered page, then set the first scale again.
5. Open and close the sort menu, the main menu and a sheet; then quit in the normal way, so that teardown is checked too.

- [ ] **Step 1:** Write it. Run it on a private X server with the software GPU and the validation layer (debug build, `VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`). Check in the log that the layer was loaded. Keep the **whole** log below `target/perf/`.
- [ ] **Step 2:** Run it in a normal window on the AMD GPU, then on the RTX 4060.
- [ ] **Step 3: V-124.** Close the row if textures of the covered page were retired on a real GPU, the page was drawn again and the layer said nothing about destroyed or freed images. Any such message is a defect: stop, write a failing test at the level where it can be tested, and fix it in this pull request.
- [ ] **Step 4: V-140.** Hypothesis, from reading Skia 0.157.0 on 2027-01-01 (`src/gpu/ganesh/vk/GrVkImage.cpp`): for an image that was in the layout `GENERAL`, Skia takes `ALL_COMMANDS` as the source stage and puts `HOST_WRITE` among the source accesses; `ALL_COMMANDS` does not cover host access, which is what the message says. Confirm it: the message must name `oldLayout GENERAL` and these accesses, and a breakpoint in the layer's callback must show a Skia frame. If it holds, close the row: host writes before a submit are made visible by the submit itself **[Verify]** (V-140) in the Vulkan specification (host write ordering guarantees), and Koma writes no such image from the host. If not, record what was found and leave the row open.
- [ ] **Step 5: V-139.** Note that a scale change at run time was drawn correctly on one screen. The row stays open for two real screens.
- [ ] **Step 6:** Commit `test(app): check freed pictures on a real gpu`.

### Task 9: Documents and gates

- [ ] **Step 1:** Update `docs/progress.md` (status, deferred findings, the owner's list below), the roadmap's status, a dated note at row 9 of the step 11 design, `docs/verify-register.md` (V-26: Linux done, Windows and macOS open; V-124, V-125, V-139, V-140) and `docs/architecture/overview.md` if it lists the `xtask` commands.
- [ ] **Step 2:** Run `cargo xtask cross-setup` if needed, then `cargo xtask windows --base origin/main`, `cargo xtask macos` and `cargo xtask ci --base origin/main`. Expected: all gates pass and at most 150 mutants; paste the summary into the pull request. The example must compile on Windows and macOS too: put the Linux-only parts behind `cfg`.
- [ ] **Step 3:** Commit `docs(progress): record pull request 9`. An independent review of the whole branch follows (ADR-0036).

## Left to the Owner
None of these blocks the pull request. List them in `docs/progress.md` under "Waiting on the owner".

| What | Why it needs the owner |
|---|---|
| Full-screen and maximised runs, on both GPUs | agreement before each one |
| The 240 Hz Odyssey, if it is not connected, or needs the window moved or a mode set | the desktop is the owner's |
| Runs with nothing else open, and on battery power | only the owner can close programs or unplug |
| V-139 on two screens of different scale, Linux and Windows | needs the screens and a window moved by hand |
| The Windows PC (V-75) and the MacBook Air (V-03), with V-26 for both | other machines |
| The visual comparison with the mock-up (V-72) | the owner judges it |

## Risks
- **The budget is probably missed**, because the gallery misses it already. The rules above say what follows, so that this pull request does not grow into an optimisation.
- **Feedback may name the wrong frame** if Slint commits at another moment than expected. Slint 1.19.1 presents after the `AfterRendering` callback (`wgpu_30_surface.rs`), so a request there belongs to that frame; Task 6 checks that there is one answer per frame.
- **The desktop shares the GPU** and can hide the window. Three runs, the worst value and the limit of 60 frames show it, but cannot prevent it.
- **Scenes differ from the gallery's:** the wheel is finer (D5) and the cards are real. Compare kinds of scenes, not single numbers.
