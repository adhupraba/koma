//! The `koma` program: wiring only (excluded from coverage, see docs/testing/coverage-exclusions.md).

#![forbid(unsafe_code)]
// Release builds are GUI programs on Windows: no console window opens with them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    koma_app::main_with(
        &args,
        include_str!("../Cargo.toml"),
        env!("CARGO_PKG_VERSION"),
        &mut std::io::stdout().lock(),
        || {
            koma_app::check_runtime_with(
                &koma_ffmpeg::check_runtime,
                &koma_subs::library_version,
                &|| koma_audio::Backend::device(&mut koma_audio::CpalBackend::default()),
            )
        },
    )
}
