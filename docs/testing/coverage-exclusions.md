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
| `crates/koma-app/src/main.rs` | Entry-point wiring: collects the arguments and calls `koma_app::main_with` with the embedded manifest and stdout; no branching. | 2026-12-06 |
| `crates/koma-app/build.rs` | Build-time wiring: hands the Windows icon to `winresource`; Windows and other hosts are selected by `cfg` attributes, with no `if`; runs outside the test binaries. | 2026-12-06 |
| `crates/koma-ffmpeg/build.rs` | Build-time wiring: links Koma's FFmpeg folder where the linker looks first; Unix and other hosts are selected by `cfg` attributes, with no `if`; runs outside the test binaries. | 2026-12-12 |
| `xtask/src/real_system.rs` | Process and file calls whose only logic is parameter passing; every decision lives in `system.rs` and the checks. | 2026-12-03 |
| `crates/koma-audio/src/cpal_output.rs` | Sound device calls that need real hardware: passes values between `cpal` and `device.rs`, which holds the decisions. What stays here is the attempt to reach the sound server before ALSA, and `cfg` attributes that select Linux or the other hosts. | 2026-12-12 |
