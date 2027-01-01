//! `cargo xtask perf`: frame times of the real window over a made-up library.

pub mod report;
pub mod sample;
pub mod stats;

use crate::gates;
use crate::system::{System, run_checked};
use crate::tools::HostOs;
use anyhow::{Context, anyhow, bail};
use sample::Sample;
use std::io::Write;

/// The scenes a run plays, in this order.
pub const SCENES: [&str; 9] = [
    "grid-wheel",
    "list-wheel",
    "grid-arrow",
    "grid-bar",
    "folder-push",
    "tabs",
    "sort-menu",
    "add-sheet",
    IDLE,
];

/// The one scene in which nothing moves.
const IDLE: &str = "idle";

/// A scene with fewer frames was not really seen: a hidden window draws almost nothing.
const LEAST_FRAMES: usize = 60;

/// Where the raw samples go; git ignores it.
const FOLDER: &str = "target/perf";

/// Runs the `perf` example of `koma-app` three times, prints the table of the three runs and, with `save`, writes
/// it to `docs/testing/perf/<save>.md`. A budget that is missed does not fail it; an incomplete sample does.
///
/// # Errors
/// Fails on another system than Linux, for a class that is not a plain name, when a run fails or its sample is
/// not usable, and when a file cannot be read or written.
pub fn run(
    os: HostOs,
    save: Option<&str>,
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<bool> {
    if os != HostOs::Linux {
        bail!("perf: runs on Linux only (V-26)");
    }
    if let Some(class) = save
        && !is_plain(class)
    {
        bail!("a class has only a to z, 0 to 9 and -, and does not start with -");
    }
    if !gates::prepare(os, sys, out) {
        return Ok(false);
    }
    sys.create_dir_all(FOLDER)
        .with_context(|| format!("cannot create {FOLDER}"))?;
    // Built on its own, so that run 1 is not measured on a machine that has just compiled.
    let build = [
        "build",
        "--release",
        "--locked",
        "-p",
        "koma-app",
        "--example",
        "perf",
    ];
    run_checked(sys, "cargo", &build)?;
    let mut runs: Vec<Sample> = Vec::new();
    for number in 1..=3 {
        let sample = measure(sys, number)?;
        check(&sample, runs.first()).map_err(|problem| anyhow!("run {number}: {problem}"))?;
        runs.push(sample);
    }
    let title = save.map_or_else(
        || "Frame times".to_owned(),
        |class| format!("Frame times: {class}"),
    );
    let table = report::render(&title, &runs);
    let _ = write!(out, "{table}");
    if let Some(class) = save {
        let path = format!("docs/testing/perf/{class}.md");
        sys.write(&path, &table)
            .with_context(|| format!("cannot write {path}"))?;
    }
    Ok(true)
}

/// Whether the name of a machine class can be a file name and holds nothing of a machine's owner by accident.
fn is_plain(class: &str) -> bool {
    // A leading - is a mistyped option.
    !class.is_empty()
        && !class.starts_with('-')
        && class
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

/// Makes run `number` and reads its sample.
fn measure(sys: &mut dyn System, number: u32) -> anyhow::Result<Sample> {
    let path = format!("{FOLDER}/run-{number}.tsv");
    // Emptied first, so that the sample of an earlier call is never read as this run's.
    sys.write(&path, "")
        .with_context(|| format!("cannot write {path}"))?;
    let args = [
        "run",
        "--release",
        "--locked",
        "-p",
        "koma-app",
        "--example",
        "perf",
        "--",
        &path,
    ];
    run_checked(sys, "cargo", &args)?;
    let text = sys
        .read_to_string(&path)
        .with_context(|| format!("cannot read {path}"))?;
    sample::parse(&text).map_err(|problem| anyhow!("run {number}: {problem}"))
}

/// Whether a run can stand beside the first one.
fn check(sample: &Sample, first: Option<&Sample>) -> Result<(), String> {
    if !sample.scenes.iter().map(|scene| &*scene.name).eq(SCENES) {
        return Err("the scenes are not those of this version".to_owned());
    }
    let hidden = |scene: &&sample::Scene| scene.name != IDLE && scene.frames.len() < LEAST_FRAMES;
    if let Some(scene) = sample.scenes.iter().find(hidden) {
        return Err(format!(
            "{} frames in {}; was the window hidden?",
            scene.frames.len(),
            scene.name
        ));
    }
    for scene in &sample.scenes {
        check_times(scene)?;
    }
    // The median of different drawings would mean nothing.
    if first.is_some_and(|first| first.gpu != sample.gpu || first.window != sample.window) {
        return Err("another GPU or window than in run 1".to_owned());
    }
    Ok(())
}

/// Whether the times of a scene can be believed.
fn check_times(scene: &sample::Scene) -> Result<(), String> {
    let name = &scene.name;
    if scene.frames.iter().map(|frame| frame.thread_us).max() == Some(0) {
        return Err(format!("no processor time in {name}; is the clock dead?"));
    }
    let shown = scene.presents.len();
    let answered = shown as u64 + scene.discarded;
    // No answer at all is a display that cannot tell when it showed a frame.
    if answered == 0 {
        return Ok(());
    }
    let frames = scene.frames.len() as u64;
    if answered != frames {
        return Err(format!(
            "{answered} of {frames} frames in {name} have a presentation time"
        ));
    }
    // Frames that were drawn but discarded were not seen.
    if *name != IDLE && shown < LEAST_FRAMES {
        return Err(format!(
            "{shown} frames shown in {name}; was the window hidden?"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use std::fmt::Write as _;

    const SAVED: &str = "docs/testing/perf/linux-laptop-amd.md";

    const WINDOW: &str = "window\t1440\t900\t1.33";

    /// A sample in which every frame of `name` got these answers: so many shown, then so many discarded.
    fn answered(name: &str, frames: usize, shown: usize, discarded: usize) -> String {
        let mut answers = String::new();
        for frame in 0..shown {
            let _ = writeln!(answers, "present\t{frame}\t{}\t6000", frame * 6000);
        }
        for frame in shown..shown + discarded {
            let _ = writeln!(answers, "discard\t{frame}");
        }
        let mut wanted = scenes();
        let index = SCENES.iter().position(|scene| *scene == name).unwrap();
        wanted[index].1 = frames;
        let text = sample("Test GPU", WINDOW, &wanted);
        let head = format!("scene\t{name}\n{}", FRAME.repeat(frames));
        text.replacen(&head, &(head.clone() + &answers), 1)
    }

    const FRAME: &str = "frame\t0\t1\t1000\t100\t0\n";

    fn sample(gpu: &str, window: &str, scenes: &[(&str, usize)]) -> String {
        let mut text = format!("koma-perf\t1\ngpu\t{gpu}\n{window}\n");
        for &(name, frames) in scenes {
            let _ = writeln!(text, "scene\t{name}");
            text += &FRAME.repeat(frames);
        }
        text + "memory\t2048\nend\n"
    }

    /// Every scene of this version with enough frames, and none in `idle`.
    fn scenes() -> Vec<(&'static str, usize)> {
        SCENES
            .map(|name| (name, if name == "idle" { 0 } else { 60 }))
            .to_vec()
    }

    fn good() -> String {
        sample("Test GPU", WINDOW, &scenes())
    }

    fn path(number: usize) -> String {
        format!("target/perf/run-{number}.tsv")
    }

    const BUILD: &str = "cargo build --release --locked -p koma-app --example perf";

    fn command(number: usize) -> String {
        format!(
            "cargo run --release --locked -p koma-app --example perf -- {}",
            path(number)
        )
    }

    /// A machine whose three runs write these files.
    fn machine(runs: &[String; 3]) -> FakeSystem {
        let mut sys = FakeSystem::default().with_ffmpeg_build();
        for (index, text) in runs.iter().enumerate() {
            let number = index + 1;
            sys = sys.with_run_writing(&command(number), &path(number), text);
        }
        sys
    }

    fn three_good() -> FakeSystem {
        machine(&[good(), good(), good()])
    }

    fn perf(sys: &mut FakeSystem, save: Option<&str>) -> (anyhow::Result<bool>, String) {
        let mut out = Vec::new();
        let result = run(HostOs::Linux, save, sys, &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    fn failure(sys: &mut FakeSystem, save: Option<&str>) -> String {
        let (result, out) = perf(sys, save);
        assert_eq!(out, "", "nothing is printed");
        result.unwrap_err().to_string()
    }

    fn started(sys: &FakeSystem) -> usize {
        sys.commands
            .iter()
            .filter(|command| command.starts_with("cargo run"))
            .count()
    }

    #[test]
    fn three_runs_are_made_and_printed() {
        let mut sys = three_good();
        let (result, out) = perf(&mut sys, None);
        assert!(result.unwrap());
        assert_eq!(
            sys.commands,
            [
                "[env] FFMPEG_DIR=/ws/.ffmpeg/install".to_owned(),
                "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib".to_owned(),
                "[mkdir] target/perf".to_owned(),
                BUILD.to_owned(),
                command(1),
                command(2),
                command(3),
            ]
        );
        let runs = [good(), good(), good()].map(|text| sample::parse(&text).unwrap());
        assert_eq!(out, report::render("Frame times", &runs));
    }

    #[test]
    fn perf_saves_only_when_asked() {
        let mut sys = three_good();
        assert!(perf(&mut sys, None).0.unwrap());
        assert!(sys.list_dir("docs").unwrap().is_empty());

        let mut sys = three_good();
        let (result, out) = perf(&mut sys, Some("linux-laptop-amd"));
        assert!(result.unwrap());
        assert_eq!(
            sys.list_dir("docs/testing/perf").unwrap(),
            ["linux-laptop-amd.md"]
        );
        assert!(
            out.starts_with("# Frame times: linux-laptop-amd\n"),
            "{out}"
        );
        assert_eq!(sys.read_to_string(SAVED).unwrap(), out);
    }

    #[test]
    fn the_class_is_a_plain_name() {
        for class in ["../x", "Linux", "a b", "", "a_b", "-h"] {
            let mut sys = three_good();
            assert_eq!(
                failure(&mut sys, Some(class)),
                "a class has only a to z, 0 to 9 and -, and does not start with -",
                "{class}"
            );
            assert!(sys.commands.is_empty(), "{class}");
        }
        assert!(perf(&mut three_good(), Some("a-0z9")).0.unwrap());
    }

    #[test]
    fn a_hidden_window_is_an_error() {
        let mut few = scenes();
        few[5] = ("tabs", 59);
        let hidden = sample("Test GPU", WINDOW, &few);
        let mut sys = machine(&[good(), hidden, good()]);
        assert_eq!(
            failure(&mut sys, Some("a")),
            "run 2: 59 frames in tabs; was the window hidden?"
        );
        assert_eq!(started(&sys), 2);
    }

    #[test]
    fn a_frame_without_an_answer_is_an_error() {
        let one_short = answered("tabs", 70, 69, 0);
        let mut sys = machine(&[good(), one_short, good()]);
        assert_eq!(
            failure(&mut sys, Some("a")),
            "run 2: 69 of 70 frames in tabs have a presentation time"
        );
        assert_eq!(started(&sys), 2);
    }

    #[test]
    fn a_discarded_frame_is_answered() {
        let full = answered("tabs", 70, 60, 10);
        assert!(perf(&mut machine(&[good(), full, good()]), None).0.unwrap());
    }

    #[test]
    fn frames_that_were_not_shown_mean_a_hidden_window() {
        for (frames, shown, discarded) in [(640, 20, 620), (70, 59, 11), (640, 0, 640)] {
            let text = answered("tabs", frames, shown, discarded);
            let mut sys = machine(&[good(), text, good()]);
            assert_eq!(
                failure(&mut sys, None),
                format!("run 2: {shown} frames shown in tabs; was the window hidden?")
            );
        }
        // Nothing moves in `idle`, so it may show few.
        let idle = answered("idle", 2, 1, 1);
        assert!(perf(&mut machine(&[idle, good(), good()]), None).0.unwrap());
    }

    #[test]
    fn a_clock_that_stands_still_is_an_error() {
        let head = format!("scene\ttabs\n{}", FRAME.repeat(60));
        let still = format!("scene\ttabs\n{}", "frame\t0\t1\t0\t100\t0\n".repeat(60));
        let text = good().replacen(&head, &still, 1);
        let mut sys = machine(&[text, good(), good()]);
        assert_eq!(
            failure(&mut sys, None),
            "run 1: no processor time in tabs; is the clock dead?"
        );
    }

    #[test]
    fn a_failed_build_starts_no_run() {
        let mut sys = three_good().with_run(BUILD, false, 1);
        assert_eq!(failure(&mut sys, Some("a")), format!("`{BUILD}` failed"));
        assert_eq!(started(&sys), 0);
        assert!(sys.list_dir("docs").unwrap().is_empty());
    }

    #[test]
    fn a_missing_scene_is_an_error() {
        let mut missing = scenes();
        missing.remove(6);
        let mut swapped = scenes();
        swapped.swap(0, 1);
        for wrong in [missing, swapped] {
            let text = sample("Test GPU", WINDOW, &wrong);
            let mut sys = machine(&[text, good(), good()]);
            assert_eq!(
                failure(&mut sys, None),
                "run 1: the scenes are not those of this version"
            );
            assert_eq!(started(&sys), 1);
        }
    }

    #[test]
    fn a_run_that_fails_ends_the_command() {
        let cut = good().replace("end\n", "");
        for (mut sys, error) in [
            (
                three_good().with_run(&command(2), false, 1),
                format!("`{}` failed", command(2)),
            ),
            (
                three_good().with_unstartable(&command(2)),
                format!("cannot start `{}`", command(2)),
            ),
            (
                machine(&[good(), cut, good()]),
                "run 2: the sample has no end: the run was cut off".to_owned(),
            ),
        ] {
            assert_eq!(failure(&mut sys, Some("a")), error);
            assert_eq!(started(&sys), 2, "{error}");
            assert!(sys.list_dir("docs").unwrap().is_empty(), "{error}");
        }
    }

    #[test]
    fn an_old_sample_is_never_read() {
        // The first run writes nothing, and a file of an earlier call lies there.
        let mut sys = FakeSystem::default()
            .with_ffmpeg_build()
            .with_file(&path(1), &good());
        assert_eq!(failure(&mut sys, None), "run 1: not a sample of version 1");
    }

    #[test]
    fn runs_on_different_windows_are_refused() {
        for other in [
            sample("Other GPU", WINDOW, &scenes()),
            sample("Test GPU", "window\t1441\t900\t1.33", &scenes()),
            sample("Test GPU", "window\t1440\t901\t1.33", &scenes()),
            sample("Test GPU", "window\t1440\t900\t1.5", &scenes()),
        ] {
            let mut sys = machine(&[good(), good(), other]);
            assert_eq!(
                failure(&mut sys, Some("a")),
                "run 3: another GPU or window than in run 1"
            );
            assert!(sys.list_dir("docs").unwrap().is_empty());
        }
    }

    #[test]
    fn a_file_that_cannot_be_used_is_an_error() {
        let saved = "docs/testing/perf/a.md";
        for (mut sys, error) in [
            (
                three_good().with_uncreatable("target/perf"),
                "cannot create target/perf".to_owned(),
            ),
            (
                three_good().with_unwritable(&path(1)),
                format!("cannot write {}", path(1)),
            ),
            (
                three_good().with_unreadable(&path(1)),
                format!("cannot read {}", path(1)),
            ),
        ] {
            assert_eq!(failure(&mut sys, Some("a")), error);
        }
        let mut sys = three_good().with_unwritable(saved);
        let (result, out) = perf(&mut sys, Some("a"));
        assert_eq!(
            result.unwrap_err().to_string(),
            format!("cannot write {saved}")
        );
        // The table is printed first, so it is not lost.
        assert!(out.starts_with("# Frame times: a\n"), "{out}");
    }

    #[test]
    fn perf_runs_on_linux_only() {
        for os in [HostOs::Windows, HostOs::MacOs] {
            let mut sys = three_good();
            let error = run(os, None, &mut sys, &mut Vec::new()).unwrap_err();
            assert_eq!(error.to_string(), "perf: runs on Linux only (V-26)");
            assert!(sys.commands.is_empty());
        }
    }

    #[test]
    fn perf_needs_ffmpeg() {
        let mut sys = FakeSystem::default();
        let (result, out) = perf(&mut sys, None);
        assert!(!result.unwrap());
        assert_eq!(out, "[FAILED] ffmpeg: cannot read xtask/ffmpeg.toml\n");
        assert!(sys.commands.is_empty());
    }
}
