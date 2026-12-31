//! `cargo xtask cross-setup`: prepares `.ffmpeg/cross` for the checks of Windows and macOS. Every finished part is
//! left as it is, so running it again finishes an interrupted setup and renews a stale FFmpeg.

use super::{DIR, FFMPEG, MACOS_TARGET, WINDOWS_TARGET, XWIN, env, linux_only};
use crate::ffmpeg::pins::{PINS_PATH, stamp};
use crate::system::{System, remove_dir_if_present, run_checked, stdout_of};
use crate::tools::HostOs;
use anyhow::{Context, bail};
use std::io::Write;

/// The command that does the whole setup.
pub const COMMAND: &str = "cargo xtask cross-setup --accept-microsoft-license";

/// cargo-xwin writes it when the Windows SDK and C runtime are complete.
const SDK: &str = ".ffmpeg/cross/xwin/xwin/DONE";

/// Wine writes it when the prefix is set up.
const WINE_REGISTRY: &str = ".ffmpeg/cross/wine/system.reg";

/// The pins that the build for Windows was made from, as `cargo xtask ffmpeg build` records them.
const STAMP: &str = "koma-ffmpeg.stamp";

/// Where FFmpeg is downloaded to before it takes its place.
const DOWNLOAD: &str = ".ffmpeg/cross/ffmpeg-download";

/// Where Microsoft's licence is, as cargo-xwin 0.25.0's README gives it (read 2026-12-28).
const LICENCE: &str = "https://go.microsoft.com/fwlink/?LinkId=2086102";

/// The programs the setup and the checks start, and how to install each (Ubuntu 26.04).
const PROGRAMS: [(&str, &str); 10] = [
    ("rustup", "https://rustup.rs"),
    ("wine", "sudo apt install wine"),
    ("wineboot", "sudo apt install wine"),
    ("clang-cl", "sudo apt install clang"),
    ("lld-link", "sudo apt install lld"),
    ("llvm-lib", "sudo apt install llvm"),
    ("zig", "sudo apt install zig0.14"),
    ("gh", "sudo apt install gh"),
    (
        "cargo-xwin",
        "cargo install --locked cargo-xwin --version 0.25.0",
    ),
    (
        "cargo-zigbuild",
        "cargo install --locked cargo-zigbuild --version 0.22.3",
    ),
];

/// What `gh` prints for each artefact, newest first: its run, the repository the run's commit came from, the one
/// the run belongs to and whether the artefact has expired.
const FIELDS: &str = ".artifacts | sort_by(.created_at) | reverse | .[] | [.workflow_run.id, \
                      .workflow_run.head_repository_id, .workflow_run.repository_id, .expired] | @tsv";

/// Returns when the file named after it exists.
const AWAIT_FILE: &str = "until [ -e \"$0\" ]; do sleep 1; done";

/// Why there may be nothing to download, and how to get it.
const NO_BUILD: &str = "no CI run of this repository has a Windows FFmpeg for the current pins (they expire after \
                        90 days); the `gate / windows-x64` job uploads one, so open a pull request or push to main and \
                        run this again when it has passed";

/// Adds the Rust targets, downloads the Windows SDK, sets up a Wine prefix and takes CI's Windows build of FFmpeg; false when a program is
/// missing or Microsoft's licence is not accepted.
///
/// # Errors
/// Fails when a step fails or a file cannot be read or written.
pub fn run(
    os: HostOs,
    accept_license: bool,
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<bool> {
    if let Err(reason) = linux_only(os).and_then(|()| programs_present(sys)) {
        let _ = writeln!(out, "[FAILED] cross-setup: {reason}");
        return Ok(false);
    }
    // cargo-xwin downloads without asking, so this flag is where the licence is accepted.
    if !accept_license {
        let _ = writeln!(
            out,
            "the setup downloads Microsoft's Windows SDK and C runtime; read their licence at {LICENCE}, \
             then run `{COMMAND}`"
        );
        return Ok(false);
    }
    // rustup leaves a target that is there as it is, so this needs no check.
    part(sys, out, "Rust targets", false, |sys| {
        run_checked(
            sys,
            "rustup",
            &["target", "add", WINDOWS_TARGET, MACOS_TARGET],
        )
    })?;
    let done = sys.exists(SDK);
    part(sys, out, "Windows SDK", done, download_sdk)?;
    let done = sys.exists(WINE_REGISTRY);
    part(sys, out, "Wine prefix", done, create_prefix)?;
    let pins = sys
        .read_to_string(PINS_PATH)
        .with_context(|| format!("cannot read {PINS_PATH}"))?;
    let wanted = stamp(&pins);
    let done = has_stamp(sys, FFMPEG, &wanted);
    part(sys, out, "FFmpeg for Windows", done, |sys| {
        download_ffmpeg(sys, &wanted)
    })?;
    Ok(true)
}

/// Checks that every part of the setup is there and FFmpeg is current.
///
/// # Errors
/// Names the first part that is not, and the command that sets it up.
pub fn ready(sys: &dyn System) -> Result<(), String> {
    let current = sys
        .read_to_string(PINS_PATH)
        .is_ok_and(|pins| has_stamp(sys, FFMPEG, &stamp(&pins)));
    let parts = [
        (sys.exists(SDK), "the Windows SDK is missing"),
        (sys.exists(WINE_REGISTRY), "the Wine prefix is missing"),
        (
            current,
            "FFmpeg for Windows is missing or not built for the current pins",
        ),
    ];
    match parts.into_iter().find(|(there, _)| !there) {
        Some((_, what)) => Err(format!("{what}; run {COMMAND}")),
        None => Ok(()),
    }
}

/// Looks every program up without starting it: starting a Wine program would set up the user's own prefix.
fn programs_present(sys: &mut dyn System) -> Result<(), String> {
    let missing: Vec<String> = PROGRAMS
        .iter()
        .filter(|(program, _)| {
            let args = ["-c", "command -v \"$0\"", program].map(str::to_owned);
            !sys.capture("sh", &args).is_ok_and(|found| found.success)
        })
        .map(|(program, hint)| format!("{program} ({hint})"))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("missing programs: {}", missing.join("; ")))
    }
}

/// Makes one part of the setup unless it is there already.
fn part(
    sys: &mut dyn System,
    out: &mut dyn Write,
    name: &str,
    there: bool,
    make: impl FnOnce(&mut dyn System) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if there {
        let _ = writeln!(out, "[skipped] {name}: already there");
    } else {
        make(sys)?;
        let _ = writeln!(out, "[ok] {name}");
    }
    Ok(())
}

fn download_sdk(sys: &mut dyn System) -> anyhow::Result<()> {
    let cache = sys.absolute(XWIN);
    sys.set_child_env("XWIN_CACHE_DIR", &cache);
    // Without the architecture cargo-xwin would fetch the SDK for aarch64 too.
    run_checked(
        sys,
        "cargo",
        &["xwin", "cache", "xwin", "--xwin-arch", "x86_64"],
    )
}

fn create_prefix(sys: &mut dyn System) -> anyhow::Result<()> {
    // Wine makes the prefix folder, but not its parents.
    sys.create_dir_all(DIR)
        .with_context(|| format!("cannot create {DIR}"))?;
    for (key, value) in env::wine(sys) {
        sys.set_child_env(&key, &value);
    }
    run_checked(sys, "wineboot", &["--init"])?;
    // Wine writes the registry some seconds after wineboot has returned (seen 2026-12-28).
    run_checked(
        sys,
        "timeout",
        &["60", "sh", "-c", AWAIT_FILE, WINE_REGISTRY],
    )
}

/// Whether the build of FFmpeg in `folder` is of the pins with the stamp `wanted`.
fn has_stamp(sys: &dyn System, folder: &str, wanted: &str) -> bool {
    sys.read_to_string(&format!("{folder}/{STAMP}"))
        .is_ok_and(|have| have == wanted)
}

/// Downloads the artefact of the newest CI run that may be trusted, and keeps it only when it is of these pins.
fn download_ffmpeg(sys: &mut dyn System, wanted: &str) -> anyhow::Result<()> {
    let name = format!("ffmpeg-windows-x64-{wanted}");
    let query = format!("repos/{{owner}}/{{repo}}/actions/artifacts?name={name}&per_page=100");
    let listing = stdout_of(sys, "gh", &["api", &query, "--jq", FIELDS])?;
    let run = run_to_download(&listing).context(NO_BUILD)?;
    // Downloaded beside its place, so that an interrupted download never looks finished.
    remove(sys, DOWNLOAD)?;
    run_checked(
        sys,
        "gh",
        &["run", "download", run, "--name", &name, "--dir", DOWNLOAD],
    )?;
    if !has_stamp(sys, DOWNLOAD, wanted) {
        bail!("the FFmpeg of CI run {run} is not built for the current pins");
    }
    remove(sys, FFMPEG)?;
    run_checked(sys, "mv", &[DOWNLOAD, FFMPEG])
}

fn remove(sys: &mut dyn System, folder: &str) -> anyhow::Result<()> {
    remove_dir_if_present(sys, folder).with_context(|| format!("cannot remove {folder}"))
}

/// The newest run in `gh`'s lines whose artefact may be used: not expired, and from this repository rather than a
/// fork, because the DLLs in it run on this machine.
fn run_to_download(listing: &str) -> Option<&str> {
    listing
        .lines()
        .find_map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            [run, head, repository, "false"] if !head.is_empty() && head == repository => Some(run),
            _ => None,
        })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const PINS: &str = "pins";
    const FFMPEG_STAMP: &str = ".ffmpeg/cross/ffmpeg/koma-ffmpeg.stamp";
    const DOWNLOADED_STAMP: &str = ".ffmpeg/cross/ffmpeg-download/koma-ffmpeg.stamp";
    const MOVE: &str = "mv .ffmpeg/cross/ffmpeg-download .ffmpeg/cross/ffmpeg";

    /// Adds what a finished setup leaves behind.
    pub(crate) fn with_setup(sys: FakeSystem) -> FakeSystem {
        sys.with_file(PINS_PATH, PINS)
            .with_file(SDK, "x86_64")
            .with_file(WINE_REGISTRY, "WINE")
            .with_file(FFMPEG_STAMP, &stamp(PINS))
    }

    fn name() -> String {
        format!("ffmpeg-windows-x64-{}", stamp(PINS))
    }

    fn api() -> String {
        format!(
            "gh api repos/{{owner}}/{{repo}}/actions/artifacts?name={}&per_page=100 --jq {FIELDS}",
            name()
        )
    }

    fn download(run: &str) -> String {
        format!(
            "gh run download {run} --name {} --dir .ffmpeg/cross/ffmpeg-download",
            name()
        )
    }

    fn registry_wait() -> String {
        "timeout 60 sh -c until [ -e \"$0\" ]; do sleep 1; done .ffmpeg/cross/wine/system.reg"
            .to_owned()
    }

    fn probe(program: &str) -> String {
        format!("sh -c command -v \"$0\" {program}")
    }

    /// A machine with every program but those in `missing`.
    pub(crate) fn machine(missing: &[&str]) -> FakeSystem {
        PROGRAMS
            .iter()
            .fold(FakeSystem::default(), |sys, (program, _)| {
                if missing.contains(program) {
                    sys.with_failed_capture(&probe(program), "")
                } else {
                    sys.with_capture(&probe(program), "/usr/bin/x\n")
                }
            })
            .with_file(PINS_PATH, PINS)
    }

    /// A machine on which CI's build can be downloaded.
    fn online(listing: &str) -> FakeSystem {
        machine(&[]).with_capture(&api(), listing).with_run_writing(
            &download("42"),
            DOWNLOADED_STAMP,
            &stamp(PINS),
        )
    }

    const TARGETS: &str = "rustup target add x86_64-pc-windows-msvc aarch64-apple-darwin";

    const OWN: &str = "42\t7\t7\tfalse\n";

    fn set_up(sys: &mut FakeSystem) -> anyhow::Result<(bool, String)> {
        let mut out = Vec::new();
        let done = run(HostOs::Linux, true, sys, &mut out)?;
        Ok((done, String::from_utf8(out).unwrap()))
    }

    fn started(sys: &FakeSystem, start: &str) -> bool {
        sys.commands
            .iter()
            .any(|command| command.starts_with(start))
    }

    #[test]
    fn a_full_run_does_each_part_in_order() {
        let mut sys = online(OWN);
        let (done, printed) = set_up(&mut sys).unwrap();
        assert!(done);
        let mut expected: Vec<String> =
            PROGRAMS.iter().map(|(program, _)| probe(program)).collect();
        expected.extend([
            TARGETS.to_owned(),
            "[env] XWIN_CACHE_DIR=/ws/.ffmpeg/cross/xwin".to_owned(),
            "cargo xwin cache xwin --xwin-arch x86_64".to_owned(),
            "[mkdir] .ffmpeg/cross".to_owned(),
            "[env] WINEPREFIX=/ws/.ffmpeg/cross/wine".to_owned(),
            "[env] WINEPATH=Z:/ws/.ffmpeg/cross/ffmpeg/bin".to_owned(),
            "[env] WINEDEBUG=-all".to_owned(),
            "[env] WINEDLLOVERRIDES=winedbg.exe=d;winemenubuilder.exe=d;mscoree=d;mshtml=d"
                .to_owned(),
            "[env] RUST_TEST_THREADS=1".to_owned(),
            "wineboot --init".to_owned(),
            registry_wait(),
            api(),
            "[remove] .ffmpeg/cross/ffmpeg-download".to_owned(),
            download("42"),
            "[remove] .ffmpeg/cross/ffmpeg".to_owned(),
            MOVE.to_owned(),
        ]);
        assert_eq!(sys.commands, expected);
        assert_eq!(
            printed,
            "[ok] Rust targets\n[ok] Windows SDK\n[ok] Wine prefix\n[ok] FFmpeg for Windows\n"
        );
    }

    #[test]
    fn finished_parts_are_left_as_they_are() {
        let mut sys = machine(&[])
            .with_file(SDK, "x86_64")
            .with_file(WINE_REGISTRY, "WINE")
            .with_file(FFMPEG_STAMP, &stamp(PINS));
        let (done, printed) = set_up(&mut sys).unwrap();
        assert!(done);
        assert_eq!(sys.commands.len(), PROGRAMS.len() + 1);
        assert_eq!(sys.commands.last().unwrap(), TARGETS);
        assert_eq!(
            printed,
            "[ok] Rust targets\n[skipped] Windows SDK: already there\n[skipped] Wine prefix: already there\n\
             [skipped] FFmpeg for Windows: already there\n"
        );
    }

    #[test]
    fn a_stale_ffmpeg_is_downloaded_again() {
        let mut sys = online(OWN)
            .with_file(SDK, "x86_64")
            .with_file(WINE_REGISTRY, "WINE")
            .with_file(FFMPEG_STAMP, &stamp("old pins"));
        assert!(set_up(&mut sys).unwrap().0);
        assert!(sys.commands.contains(&download("42")));
        assert_eq!(sys.commands.last().unwrap(), MOVE);
    }

    #[test]
    fn it_runs_on_linux_only() {
        for os in [HostOs::MacOs, HostOs::Windows] {
            let mut sys = machine(&[]);
            let mut out = Vec::new();
            assert!(!run(os, true, &mut sys, &mut out).unwrap());
            assert_eq!(
                String::from_utf8(out).unwrap(),
                "[FAILED] cross-setup: runs on Linux only; on this system `cargo xtask ci` does the job\n"
            );
            assert!(sys.commands.is_empty());
        }
    }

    #[test]
    fn every_missing_program_is_named_with_its_hint() {
        let mut sys = machine(&["clang-cl", "cargo-xwin"]);
        let (done, printed) = set_up(&mut sys).unwrap();
        assert!(!done);
        assert_eq!(
            printed,
            "[FAILED] cross-setup: missing programs: clang-cl (sudo apt install clang); \
             cargo-xwin (cargo install --locked cargo-xwin --version 0.25.0)\n"
        );
        assert_eq!(sys.commands.len(), PROGRAMS.len());
    }

    #[test]
    fn a_program_that_cannot_be_looked_up_counts_as_missing() {
        let mut sys = FakeSystem::default();
        let (done, printed) = set_up(&mut sys).unwrap();
        assert!(!done);
        for (program, _) in PROGRAMS {
            assert!(printed.contains(&format!("{program} (")), "{printed}");
        }
    }

    #[test]
    fn the_licence_has_to_be_accepted_before_any_download() {
        let mut sys = online(OWN);
        let mut out = Vec::new();
        assert!(!run(HostOs::Linux, false, &mut sys, &mut out).unwrap());
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("https://go.microsoft.com/fwlink/?LinkId=2086102"));
        assert!(printed.contains("cargo xtask cross-setup --accept-microsoft-license"));
        assert_eq!(sys.commands.len(), PROGRAMS.len());
    }

    #[test]
    fn only_an_unexpired_run_of_this_repository_is_taken() {
        // A fork, an expired one, one whose fork is gone, a short line, then two of this repository.
        let listing = "1\t9\t7\tfalse\n2\t7\t7\ttrue\n3\t\t7\tfalse\n4\t\t\tfalse\n5\n42\t7\t7\tfalse\n43\t7\t7\tfalse\n";
        assert_eq!(run_to_download(listing), Some("42"));
        assert_eq!(run_to_download("1\t9\t7\tfalse\n"), None);
        assert_eq!(run_to_download(""), None);
    }

    #[test]
    fn the_newest_runs_come_first() {
        assert!(FIELDS.starts_with(".artifacts | sort_by(.created_at) | reverse | "));
    }

    fn without_ffmpeg(sys: FakeSystem) -> FakeSystem {
        sys.with_file(SDK, "x86_64")
            .with_file(WINE_REGISTRY, "WINE")
    }

    #[test]
    fn a_fork_run_is_not_downloaded_and_the_way_to_a_build_is_told() {
        let mut sys = without_ffmpeg(online("42\t9\t7\tfalse\n"));
        let error = set_up(&mut sys).unwrap_err().to_string();
        assert_eq!(error, NO_BUILD);
        assert!(error.contains("gate / windows-x64"), "{error}");
        assert!(!started(&sys, "gh run"));
    }

    #[test]
    fn a_download_of_other_pins_does_not_replace_the_build_that_is_there() {
        let mut sys = without_ffmpeg(machine(&[]))
            .with_capture(&api(), OWN)
            .with_run_writing(&download("42"), DOWNLOADED_STAMP, &stamp("other pins"));
        let error = set_up(&mut sys).unwrap_err().to_string();
        assert_eq!(
            error,
            "the FFmpeg of CI run 42 is not built for the current pins"
        );
        assert_eq!(sys.commands.last(), Some(&download("42")));
    }

    #[test]
    fn every_failing_step_stops_the_setup() {
        for (sys, message) in [
            (
                online(OWN).with_run(TARGETS, false, 0),
                format!("`{TARGETS}` failed"),
            ),
            (
                online(OWN).with_unstartable("cargo xwin cache xwin --xwin-arch x86_64"),
                "cannot start `cargo xwin cache xwin --xwin-arch x86_64`".to_owned(),
            ),
            (
                online(OWN).with_uncreatable(".ffmpeg/cross"),
                "cannot create .ffmpeg/cross".to_owned(),
            ),
            (
                online(OWN).with_run("wineboot --init", false, 0),
                "`wineboot --init` failed".to_owned(),
            ),
            (
                online(OWN).with_run(&registry_wait(), false, 60),
                format!("`{}` failed", registry_wait()),
            ),
            (
                machine(&[]).with_failed_capture(&api(), "no network"),
                format!("`{}` failed: no network", api()),
            ),
            (
                online(OWN).with_unwritable(DOWNLOAD),
                "cannot remove .ffmpeg/cross/ffmpeg-download".to_owned(),
            ),
            (
                online(OWN).with_unwritable(FFMPEG),
                "cannot remove .ffmpeg/cross/ffmpeg".to_owned(),
            ),
            (
                online(OWN).with_run(MOVE, false, 0),
                format!("`{MOVE}` failed"),
            ),
            (
                online(OWN).with_run(&download("42"), false, 0),
                format!("`{}` failed", download("42")),
            ),
            (
                online(OWN).with_unreadable(PINS_PATH),
                "cannot read xtask/ffmpeg.toml".to_owned(),
            ),
        ] {
            let mut sys = sys;
            assert_eq!(set_up(&mut sys).unwrap_err().to_string(), message);
        }
    }

    #[test]
    fn ready_names_the_first_part_that_is_missing_and_the_command() {
        let command = "cargo xtask cross-setup --accept-microsoft-license";
        let parts = |count: usize| {
            [
                (SDK, "x86_64".to_owned()),
                (WINE_REGISTRY, "WINE".to_owned()),
                (FFMPEG_STAMP, stamp(PINS)),
            ]
            .into_iter()
            .take(count)
            .fold(
                FakeSystem::default().with_file(PINS_PATH, PINS),
                |sys, (path, text)| sys.with_file(path, &text),
            )
        };
        for (count, what) in [
            (0, "the Windows SDK is missing"),
            (1, "the Wine prefix is missing"),
            (
                2,
                "FFmpeg for Windows is missing or not built for the current pins",
            ),
        ] {
            assert_eq!(ready(&parts(count)), Err(format!("{what}; run {command}")));
        }
        assert_eq!(ready(&parts(3)), Ok(()));
        let stale = parts(3).with_file(FFMPEG_STAMP, &stamp("old pins"));
        assert!(ready(&stale).is_err());
        let unreadable = parts(3).with_unreadable(PINS_PATH);
        assert!(ready(&unreadable).is_err());
    }
}
