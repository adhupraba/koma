# koma-viewer

Development video viewer window for phase 1 steps 5a–5c ([ADR-0046](../../docs/adr/0046-development-viewer-crate.md)): a
bare Slint window (`Skia` on `wgpu`) that plays one local file with sound, renders frames through `koma-render`, and
answers a minimal set of keys plus the 5c ambient, dynamic peak and glass test toggles, the 6d subtitle keys and an
audio track key. No package format builds it, and step 11 removes it when the player moves into `koma-app`.

## Usage
```
eval "$(cargo xtask ffmpeg env)"
cargo run --release -p koma-viewer -- <file> [--measure <seconds>] [--no-hw] [--glow <level>] [--glass]
```
- Without a file argument, exits with code `2`.
- `Space` toggles play/pause; `Left` and `Right` scrub by ±10 s while held and send an exact seek on release; `A`
  cycles the ambient glow level (Off, Subtle, Balanced, Vivid, Max, starting at Off by default); `D` toggles dynamic peak and
  shows `(dynamic peak off)` in the window title while it is off; `G` shows or hides the glass test panel over the
  right third of the window; `Escape` or closing the window stops playback and exits. `A`, `D` and `G` redraw the
  current picture immediately, including while paused.
- `T` cycles the audio tracks of a film that has more than one; with one or none it does nothing. There is no "off" in
  the cycle: silence is a matter of the volume, and with two tracks one press leads to the other. The player seeks to
  the current position to change the track, so there is a short gap. It works while paused and does not repeat while held.
- Subtitles start as the player chooses them. `C` cycles off and every subtitle track (embedded, then sidecar files);
  `[` and `]` show them 100 ms earlier or later and repeat while held. For plain-text subtitles, `S` cycles the size
  (Medium, Large, Small), `Y` switches white and yellow, and `B` switches outline and box. All work while paused.
- The window title names the chosen subtitle track by position, language and flags, or says `off`, with the delay when it
  is not zero and `failed` when the track could not be read. A film without subtitle tracks adds nothing to the title.
  Before it, the title names the audio track in the same way, but only when the film has more than one.
- Sidecar files are looked for next to the film and in its `Subs` folder (any case), by the rules of
  `koma_subs::sidecar`; a `.sub` file is used only when it reads as MicroDVD. A folder that cannot be listed gives none,
  and the film still opens.
- `--glow <off|subtle|balanced|vivid|max>` starts at the chosen ambient glow level (default `off`); `A` then cycles
  on from that level.
- `--glass` shows the glass test panel at start-up (default hidden); `G` then toggles from that state.
- `--measure <seconds>` records UI-thread wall time and per-pass GPU timestamps (when supported by the adapter) for the
  given duration and logs p50/p99 summaries via `tracing` for the convert, scale, output, ambient sum, glass and
  subtitle passes. It also logs the longest UI frame, the UI times of only the frames in which the subtitles changed, and how many
  canvases were staged or uploaded directly (`late`: after the first second).
- `--no-hw` disables hardware video decoding so staged software playback can be exercised and measured directly.

## Structure
- `src/viewer.rs` — pure view-model (`Viewer`, `CliArgs`, `CliError`, `GlowLevel`, `parse_args`, `Key`, `Action`,
  `RenderSettings`, `glass_sigma_px`, `glass_panel_clip`, `title_suffix`, `needs_draw`, `warmup_skip`,
  `tail_percentile`, `SubtitleUploads`): CLI flag parsing, key-to-command, audio and subtitle track choice and render setting logic, seek
  target accumulation and clamping, initial window sizing (80 % of work area at display aspect ratio), monitor refresh
  timing, redraw decision, render-error deduplication, glass clip arithmetic, and measurement percentile maths.
  Unit-tested with 100 % coverage and mutation testing.
- A track marked `failed` in the title stays so until another track is chosen, also when a seek lets it play again:
  the player sends no event for that.
- `src/sidecars.rs` — `discover`: lists the film's sidecar subtitle files. Unit-tested on temporary folders.
- `src/ui.rs`, `src/gpu.rs`, `src/window.rs`, `src/main.rs`, `build.rs` — generated Slint bindings and humble wiring
  files listed in [coverage-exclusions.md](../../docs/testing/coverage-exclusions.md).
- `ui/viewer.slint` — bare `Window` with a full-bleed picture `Image`, the glass test panel `Image` over the right
  third (source clip from `glass_panel_clip`), and `FocusScope`; holds no colour, length or duration literals
  ([ADR-0007](../../docs/adr/0007-centralised-theme-tokens.md)).

## Invariants
- Zero `unsafe` in Koma's own code: `#![deny(unsafe_code)]` at the crate root and `#![forbid(unsafe_code)]` on every
  Koma-authored module (`viewer`, `sidecars`, `gpu`, `window`, `build.rs`), with `#[allow(unsafe_code)]` isolated to
  `src/ui.rs`
  (`slint::include_modules!()`) because Slint 1.19.1's `ItemTreeVTable_static!` macro emits `#[allow(unsafe_code)]`
  (checked 2026-12-14; [ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)).
- `gpu.rs` opens the shared OS-native adapter, wgpu device and Linux hardware decode context (VA-API on AMD/Intel,
  Vulkan Video on NVIDIA, or software fallback) through `koma_render::open_device()`.
- Hardware frames draw zero-copy via `Renderer::draw_gpu` / `draw_gpu_timed` with `Player::defer_release()` wired to
  `wgpu::Queue::on_submitted_work_done`; software frames upload from `Picture.staged` via `Renderer::upload_staged`
  (falling back to `Renderer::upload` only when the staging ring was momentarily full).
- Closing the window (or finishing `--measure`) quits the Slint event loop, stops and drops `Player` before dropping the window, and polls the shared
  device so FFmpeg hardware frames and staging buffers finish tearing down while the Vulkan device is still alive.
- Uses `anyhow` as the temporary binary stand-in for `koma-app` until step 11 removes `koma-viewer` ([ADR-0046](../../docs/adr/0046-development-viewer-crate.md)).
- Logs never contain file paths or user data beyond the window title ([ADR-0028](../../docs/adr/0028-diagnostics-without-telemetry.md)).
- The renderer keeps the subtitles between draws: the window gives them to it only when they change, the renderer is
  new, or a failed hardware draw lost them (`Renderer::has_subtitles`), and takes them off when an image is refused. They come from
  `Picture.staged_subtitles` via `Renderer::set_subtitles_staged`, or else from the canvas via `Renderer::set_subtitles`. Every draw is submitted in
  the same callback, before the next direct upload. The player is told the window's physical size for drawing them.
- The picture texture and its quarter-size glass texture (`glass_size`, both `Rgba8Unorm`) are created and recreated
  together when the window's physical size changes, whether or not the glass panel is shown, and imported into Slint
  once per texture; `G` only controls whether the renderer draws and Slint shows the glass panel. A zero-sized or
  minimised window skips drawing without panicking.

## How to test
- `eval "$(cargo xtask ffmpeg env)" && cargo test -p koma-viewer` runs all unit tests of `viewer.rs` and
  `sidecars.rs`.
