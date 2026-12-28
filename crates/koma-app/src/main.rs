//! The `koma` program: wiring only (excluded from coverage, see docs/testing/coverage-exclusions.md).

#![forbid(unsafe_code)]
// Release builds are GUI programs on Windows: no console window opens with them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use koma_app::run::{self, Host};
use koma_app::startup::Answer;

fn main() -> ExitCode {
    // `args` panics on an argument that is not Unicode.
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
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
        |launch, out| {
            let version = env!("CARGO_PKG_VERSION");
            let host = Host {
                dirs: &koma_platform::AppDirs::locate,
                on_panic: &koma_app::crash::install_hook,
                subscribe: &koma_app::logging::subscribe,
                // There is no window to ask in yet, and nothing may be replaced without an answer.
                ask: &|_| Answer::Quit,
                expired: || std::process::abort(),
            };
            run::finish(run::run(launch, version, &host), version, out)
        },
    )
}
