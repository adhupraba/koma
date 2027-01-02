//! Koma, the video player: the application crate. So far it starts and ends safely without a window ([`run::run`]) and
//! verifies that its bundled native libraries load at run time (`--check-runtime`).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod actions;
pub mod artwork;
pub mod cli;
pub mod crash;
pub mod damage;
pub mod film;
pub mod identity;
pub mod job_thread;
pub mod lifecycle;
pub mod logfile;
pub mod logging;
pub mod media_thread;
pub mod new_source;
pub mod notifier;
pub mod observe;
pub mod online;
mod open_thread;
pub mod outbox;
pub mod pictures;
pub mod playback;
pub mod player_events;
pub mod run;
mod scan_thread;
pub mod session;
pub mod shutdown;
mod sidecars;
pub mod source_root;
pub mod startup;
pub mod store_thread;
mod threads;
mod watch_thread;
pub mod workers;

use anyhow::Context;
use cli::{Action, Launch};
use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

/// The usage, printed for `--help` and for a command line that cannot be followed.
const USAGE: &str = "usage: koma [--safe-mode] [--log-level LEVEL] [--] [FILE]\n       koma --version | --check-runtime | --help";

/// Checks that FFmpeg, libass and audio initialisation work at run time and formats a single-line report.
///
/// Missing audio hardware or a missing sound daemon is reported as `unavailable (...)` rather than failing the
/// check, so headless runners and sandboxes still verify that the audio backend links and initialises cleanly.
///
/// # Errors
/// Fails when the FFmpeg runtime version check fails or libass returns a non-positive version integer.
pub fn check_runtime_with(
    ffmpeg: &dyn Fn() -> Result<koma_ffmpeg::Versions, koma_ffmpeg::FfmpegError>,
    libass_version: &dyn Fn() -> i32,
    audio_device: &dyn Fn() -> Result<koma_audio::device::DeviceInfo, koma_audio::OutputError>,
) -> anyhow::Result<String> {
    let versions = ffmpeg().context("FFmpeg runtime check failed")?;
    let ass = libass_version();
    if ass <= 0 {
        return Err(anyhow::Error::msg(format!(
            "libass returned non-positive version {ass:#x}"
        )));
    }
    let audio_status = match audio_device() {
        Ok(info) => format!("{} Hz {} ch", info.rate, info.channels),
        Err(error) => format!("unavailable ({error})"),
    };
    Ok(format!(
        "ffmpeg avutil={} avcodec={} avformat={}; libass={ass:#x}; audio={audio_status}",
        versions.avutil, versions.avcodec, versions.avformat
    ))
}

/// Runs Koma with `args` (after the program name), the embedded `manifest`, the build's `version`, the runtime check
/// called for `--check-runtime`, and `run`, which is called to start Koma and gives the exit code.
///
/// `--version` prints the product name and version; `--check-runtime` prints the native-library check report;
/// `--help` prints the usage. These three touch no folder. Exit codes: 0 on success, 1 when the manifest cannot be
/// read or the runtime check fails, 2 for a command line that cannot be followed. Write errors are ignored.
pub fn main_with(
    args: &[OsString],
    manifest: &str,
    version: &str,
    out: &mut dyn Write,
    check_runtime: impl FnOnce() -> anyhow::Result<String>,
    run: impl FnOnce(&Launch, &mut dyn Write) -> ExitCode,
) -> ExitCode {
    match cli::parse(args) {
        Ok(Action::Run(launch)) => run(&launch, out),
        Ok(Action::Version) => match identity::parse(manifest, version) {
            Ok(identity) => {
                let _ = writeln!(out, "{} {}", identity.product_name, identity.version);
                ExitCode::SUCCESS
            }
            Err(error) => {
                let _ = writeln!(out, "error: {error:#}");
                ExitCode::FAILURE
            }
        },
        Ok(Action::CheckRuntime) => match check_runtime() {
            Ok(report) => {
                let _ = writeln!(out, "{report}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                let _ = writeln!(out, "error: {error:#}");
                ExitCode::FAILURE
            }
        },
        Ok(Action::Help) => {
            let _ = writeln!(out, "{USAGE}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = writeln!(out, "error: {error}\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_audio::OutputError;
    use koma_audio::device::DeviceInfo;
    use koma_audio::layout::HostKind;
    use koma_ffmpeg::{FfmpegError, Versions};
    use std::ffi::OsString;
    use std::process::ExitCode;

    const MANIFEST: &str = include_str!("../Cargo.toml");

    fn versions() -> Versions {
        Versions {
            avutil: 61,
            avcodec: 63,
            avformat: 63,
        }
    }

    fn ass_ok() -> i32 {
        0x0170_5000
    }

    fn no_audio() -> Result<DeviceInfo, OutputError> {
        Err(OutputError::NoDevice)
    }

    /// The exit code and output of a run, and whether the runtime check was called.
    fn call(
        args: &[&str],
        manifest: &str,
        runtime_result: anyhow::Result<String>,
    ) -> (ExitCode, String, bool) {
        let (code, out, checked, _) = call_run(args, manifest, runtime_result);
        (code, out, checked)
    }

    /// As `call`, and what `run` was called with.
    fn call_run(
        args: &[&str],
        manifest: &str,
        runtime_result: anyhow::Result<String>,
    ) -> (ExitCode, String, bool, Vec<Launch>) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let mut out = Vec::new();
        let mut checked = false;
        let mut runs = Vec::new();
        let code = main_with(
            &args,
            manifest,
            "0.1.0",
            &mut out,
            || {
                checked = true;
                runtime_result
            },
            |launch, out| {
                runs.push(Launch {
                    file: launch.file.clone(),
                    ..*launch
                });
                let _ = writeln!(out, "ran");
                ExitCode::from(7)
            },
        );
        (code, String::from_utf8(out).unwrap(), checked, runs)
    }

    #[test]
    fn no_arguments_run_koma() {
        let (code, out, checked, runs) = call_run(&[], MANIFEST, Ok(String::new()));
        assert_eq!(code, ExitCode::from(7));
        assert_eq!(out, "ran\n");
        assert!(!checked);
        assert_eq!(runs, [Launch::default()]);
    }

    #[test]
    fn the_run_gets_what_the_command_line_asks_for() {
        let (.., runs) = call_run(&["--safe-mode", "a.mkv"], MANIFEST, Ok(String::new()));
        let launch = Launch {
            file: Some("a.mkv".into()),
            safe_mode: true,
            log_level: None,
        };
        assert_eq!(runs, [launch]);
    }

    #[test]
    fn version_flag_prints_name_and_version() {
        let (code, out, _, runs) = call_run(&["--version"], MANIFEST, Ok(String::new()));
        assert_eq!((code, out), (ExitCode::SUCCESS, "Koma 0.1.0\n".to_string()));
        assert!(runs.is_empty());
    }

    #[test]
    fn help_prints_usage() {
        assert_eq!(
            call(&["--help"], MANIFEST, Ok(String::new())),
            (
                ExitCode::SUCCESS,
                "usage: koma [--safe-mode] [--log-level LEVEL] [--] [FILE]\n       koma --version | --check-runtime | --help\n".to_string(),
                false,
            )
        );
    }

    #[test]
    fn unknown_argument_is_usage_error() {
        assert_eq!(
            call(&["--play"], MANIFEST, Ok(String::new())),
            (
                ExitCode::from(2),
                format!("error: unknown option\n{USAGE}\n"),
                false,
            )
        );
    }

    #[test]
    fn broken_manifest_fails_with_message() {
        let (code, out, called) = call(&["--version"], "[package", Ok(String::new()));
        assert_eq!(code, ExitCode::FAILURE);
        assert!(!called);
        assert!(out.starts_with("error: "), "{out}");
        assert!(out.ends_with('\n'), "{out}");
    }

    #[test]
    fn check_runtime_flag_prints_report_on_success() {
        assert_eq!(
            call(
                &["--check-runtime"],
                MANIFEST,
                Ok("ffmpeg ok; libass=0x1705000; audio=48000 Hz 2 ch".to_owned()),
            ),
            (
                ExitCode::SUCCESS,
                "ffmpeg ok; libass=0x1705000; audio=48000 Hz 2 ch\n".to_string(),
                true,
            )
        );
    }

    #[test]
    fn check_runtime_flag_prints_error_on_failure() {
        let (code, out, called) = call(
            &["--check-runtime"],
            MANIFEST,
            Err(anyhow::anyhow!("FFmpeg missing")),
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(called);
        assert_eq!(out, "error: FFmpeg missing\n");
    }

    #[test]
    fn check_runtime_with_reports_device_details() {
        let report = check_runtime_with(&|| Ok(versions()), &ass_ok, &|| {
            Ok(DeviceInfo {
                host: HostKind::PulseAudio,
                rate: 48_000,
                channels: 2,
            })
        })
        .unwrap();
        assert_eq!(
            report,
            "ffmpeg avutil=61 avcodec=63 avformat=63; libass=0x1705000; audio=48000 Hz 2 ch"
        );
    }

    #[test]
    fn check_runtime_with_reports_unavailable_audio_without_failing() {
        let report = check_runtime_with(&|| Ok(versions()), &ass_ok, &no_audio).unwrap();
        assert_eq!(
            report,
            "ffmpeg avutil=61 avcodec=63 avformat=63; libass=0x1705000; audio=unavailable (no audio output device is available)"
        );
    }

    #[test]
    fn check_runtime_with_fails_on_ffmpeg_mismatch() {
        let error = check_runtime_with(
            &|| {
                Err(FfmpegError::VersionMismatch {
                    library: "libavcodec",
                    compiled: 63,
                    runtime: 62,
                })
            },
            &ass_ok,
            &no_audio,
        )
        .unwrap_err();
        assert!(
            format!("{error:#}").contains("FFmpeg runtime check failed"),
            "{error:#}"
        );
    }

    #[test]
    fn check_runtime_with_rejects_non_positive_libass_version() {
        for bad in [0, -1] {
            let error = check_runtime_with(&|| Ok(versions()), &|| bad, &no_audio).unwrap_err();
            assert!(
                format!("{error:#}").contains("non-positive version"),
                "{error:#}"
            );
        }
    }

    #[test]
    fn check_runtime_with_real_ffmpeg_and_libass_succeeds() {
        let report = check_runtime_with(
            &koma_ffmpeg::check_runtime,
            &koma_subs::library_version,
            &no_audio,
        )
        .unwrap();
        assert!(report.contains("ffmpeg avutil="), "{report}");
        assert!(report.contains("libass=0x1705000"), "{report}");
    }
}
