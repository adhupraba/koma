# Coverage exclusions

Files excluded from unit-coverage gates. Every entry needs a reason that fits the rules in
[strategy.md §4](strategy.md#4-what-untestable-means-here). Reviewers reject entries that contain decision logic.

This table is the single source: `cargo xtask ci` generates the coverage regex (`cargo llvm-cov
--ignore-filename-regex`) and the mutation-testing excludes from it, so they cannot disagree.
`cargo xtask check-exclusions` fails when a row lacks a path in backticks, a reason or a date, repeats a path, or
matches no file. Globs are relative to the workspace root: `*` matches within one folder, `**/` any folders.

| Path (glob) | Reason | Added in |
|---|---|---|
| `xtask/src/main.rs` | Entry-point wiring: collects the arguments and calls `xtask::run` with the real system; no branching. | 2026-12-03 |
| `crates/koma-app/src/main.rs` | Entry-point wiring: collects the arguments and calls `koma_app::main_with` with the embedded manifest and stdout, and hands `koma_app::run::run` the real folders, crash hook, log subscriber, second-launch activation client, window runner and abort function; no branching. | 2026-12-06 |
| `crates/koma-app/src/gpu.rs` | GPU-setup wiring: opens the shared OS-native `wgpu` device through `koma_render::open_device()`, shows the native alert via `koma_platform::show_error` when unavailable, sets the XDG app ID on Linux, selects Slint's `winit` + `skia-wgpu` backend (`WGPUConfiguration::Manual`), and keeps handles of the device and queue. | 2026-12-28 |
| `crates/koma-app/src/window.rs` | Window-system wiring: binds Slint and winit callbacks, the page/sheet bridges (with the Films and Shows callbacks and the title spans of folder pages) and timer to `koma_app::actions`, the outbox wake-up, the single rendering notifier, desktop settings, second-launch activation server, recovery sheet, the artwork service's store, missing-picture hook, retry forwarding, redraw request, the pictures each page wants and their hand-over to the cards when they arrive, the following of the window's scale, and GPU calls (recording and submitting the copies, wrapping textures for Slint, freeing through `on_submitted_work_done`), the calls to a measuring program's observer (hooks around the pictures, texture changes, one call before the event loop), and staged shutdown to the tested modules in `koma_app`, `koma_ui`, and `koma_platform`. | 2026-12-28 |
| `crates/koma-app/build.rs` | Build-time wiring: hands the Windows icon to `winresource` and sets Linux `DT_RUNPATH` and macOS `LC_RPATH` on the `koma` binary; target OSes are selected by `cfg` attributes, with no `if`; runs outside the test binaries. | 2026-12-06 |
| `crates/koma-ffmpeg/build.rs` | Build-time wiring: links Koma's FFmpeg folder where the linker looks first; Unix and other hosts are selected by `cfg` attributes, with no `if`; runs outside the test binaries. | 2026-12-12 |
| `crates/koma-subs/build.rs` | Logic-free build wiring; links Koma's libass folder where the linker looks first; Unix and non-Unix are selected by `cfg`, with no decisions. | 2026-12-20 |
| `crates/koma-ffmpeg/src/ffi/hw_shim.rs` | Hardware-decoder FFI calls that need a real Linux Vulkan Video or VA-API GPU driver: passes values between FFmpeg and `hw.rs`, which holds every decision. | 2026-12-16 |
| `crates/koma-render/src/interop/linux_shim.rs` | GPU setup and Linux Vulkan/wgpu-hal interop driver calls (`open_with_callback`, `VK_EXT_physical_device_drm`, `VkImage`/DMA-BUF import and barriers); every policy decision lives in `device_select.rs`. | 2026-12-16 |
| `crates/koma-platform/src/activate/wayland_shim.rs` | Logic-free Wayland `xdg_activation_v1` FFI shim wrapping winit's live `wl_display` and `wl_surface` pointers to activate an existing window (ADR-0019, V-118). | 2026-12-28 |
| `crates/koma-platform/src/presentation/wayland_shim.rs` | Logic-free Wayland `presentation-time` FFI shim: asks when each frame of winit's live surface was shown and passes the answers on (ADR-0019, V-26). | 2027-01-01 |
| `xtask/src/real_system.rs` | Process and file calls whose only logic is parameter passing; every decision lives in `system.rs` and the checks. | 2026-12-03 |
| `crates/koma-audio/src/cpal_output.rs` | Sound device calls that need real hardware: passes values between `cpal` and `device.rs`, which holds the decisions. What stays here is the attempt to reach the sound server before ALSA, and `cfg` attributes that select Linux or the other hosts. | 2026-12-12 |
| `crates/koma-features/build.rs` | An empty `main`: the file only makes Cargo compile the `[build-dependencies]` of a crate without code (ADR-0055). | 2026-12-23 |
| `crates/koma-ui/build.rs` | Build-time wiring: compiles `ui/app.slint` and the tests' two windows through `slint-build`; no branching; runs outside the test binaries. | 2026-12-23 |
| `crates/koma-ui/src/ui.rs` | Generated Slint bindings: only `include!` of what `build.rs` wrote (ADR-0059). | 2026-12-23 |
| `crates/koma-viewer/build.rs` | Build-time wiring: compiles `ui/viewer.slint` through `slint-build` and creates `OUT_DIR` font symlinks on Linux hosts lacking `-dev` symlinks; runs outside the test binaries. | 2026-12-14 |
| `crates/koma-viewer/src/ui.rs` | Generated Slint bindings (`slint::include_modules!()`) for `ui/viewer.slint` (ADR-0046). | 2026-12-14 |
| `crates/koma-viewer/src/main.rs` | Entry-point wiring: reads CLI arguments, opens the film, builds the shared GPU/hardware-decode context and hands off to `gpu` and `window` (ADR-0046). | 2026-12-14 |
| `crates/koma-viewer/src/gpu.rs` | GPU-setup wiring: opens the shared OS-native wgpu adapter/device and optional hardware decode context through `koma_render::open_device()` for Slint (`WGPUConfiguration::Manual`, ADR-0045, ADR-0046). | 2026-12-14 |
| `crates/koma-viewer/src/window.rs` | Window-system wiring: binds Slint and winit callbacks to `viewer.rs` and wires hardware zero-copy and staged software draws through `koma-render` (ADR-0046). | 2026-12-14 |
