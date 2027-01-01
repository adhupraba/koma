//! The `koma` program: wiring only (excluded from coverage, see docs/testing/coverage-exclusions.md).

// ADR-0019: only `gpu::activate_wayland_surface` may contain `unsafe`; `window.rs` forbids it.
#![deny(unsafe_code)]
// Release builds are GUI programs on Windows: no console window opens with them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod gpu;
mod window;

use std::process::ExitCode;

use koma_app::run::{self, Host};

fn main() -> ExitCode {
    // `args` panics on an argument that is not Unicode.
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    koma_app::main_with(
        &args,
        include_str!("../Cargo.toml"),
        env!("CARGO_PKG_VERSION"),
        &mut std::io::stdout(),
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
                activation_token: &koma_platform::launch_activation_token,
                notify_running: &koma_platform::notify_running,
                run_session: &|context| window::run(context, None),
                expired: || std::process::abort(),
            };
            run::finish(run::run(launch, version, &host), version, out)
        },
    )
}
