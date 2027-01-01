//! The table of a measurement, as Markdown.

use super::IDLE;
use super::sample::Sample;
use super::stats::{SceneStats, Spread, spread, summarise};
use std::fmt::Write;

/// The budgets of `docs/testing/performance.md`: the median of the runs is bold above them.
const UI_THREAD_P99_US: u64 = 2000;
const PICTURES_P99_US: u64 = 500;
const MISSED_VSYNCS: u64 = 0;
const IDLE_FRAMES: u64 = 0;
/// 400 MB.
const MEMORY_KIB: u64 = 390_625;

/// The Markdown that is printed and saved, from runs that played the same scenes in the same window; empty without
/// runs.
#[must_use]
pub fn render(title: &str, runs: &[Sample]) -> String {
    let Some(first) = runs.first() else {
        return String::new();
    };
    let window = &first.window;
    let mut text = format!(
        "# {title}\n\nGPU: {}. Window: {} × {} pixels at scale {}. Each value is the median (worst) of {} runs; \
         times are in ms.\n\n\
         | Scene | Frames | UI thread p50 | UI thread p99 | UI thread worst | Pictures p99 | Missed vsyncs | Late frames |\n\
         |---|---|---|---|---|---|---|---|\n",
        first.gpu,
        window.width,
        window.height,
        window.scale,
        runs.len()
    );
    for (index, scene) in first.scenes.iter().enumerate() {
        let stats: Vec<SceneStats> = runs
            .iter()
            .filter_map(|run| run.scenes.get(index))
            .map(summarise)
            .collect();
        let of = |value: fn(&SceneStats) -> u64| stats.iter().map(value).collect::<Vec<_>>();
        // One run without presentation times leaves nothing to compare.
        let missed: Option<Vec<u64>> = stats.iter().map(|stats| stats.missed).collect();
        let frames = (scene.name == IDLE).then_some(IDLE_FRAMES);
        let frames = cell(&of(|stats| stats.frames), frames, count);
        // A scene that no run drew has no times to show.
        if stats.iter().all(|stats| stats.frames == 0) {
            let _ = writeln!(
                text,
                "| {} | {frames} | – | – | – | – | – | – |",
                scene.name
            );
            continue;
        }
        let cells = [
            cell(&of(|stats| stats.thread_p50_us), None, milliseconds),
            cell(
                &of(|stats| stats.thread_p99_us),
                Some(UI_THREAD_P99_US),
                milliseconds,
            ),
            cell(&of(|stats| stats.thread_worst_us), None, milliseconds),
            cell(
                &of(|stats| stats.pictures_p99_us),
                Some(PICTURES_P99_US),
                milliseconds,
            ),
            cell(&missed.unwrap_or_default(), Some(MISSED_VSYNCS), count),
            cell(&of(|stats| stats.late), None, count),
        ];
        let _ = writeln!(
            text,
            "| {} | {frames} | {} |",
            scene.name,
            cells.join(" | ")
        );
    }
    let memory: Vec<u64> = runs.iter().map(|run| run.memory_kib).collect();
    let memory = cell(&memory, Some(MEMORY_KIB), megabytes);
    let _ = writeln!(text, "\nResident memory: {memory} MB.");
    text
}

/// `median (worst)`, the median bold above its budget; "not measured" without values.
fn cell(values: &[u64], budget: Option<u64>, show: fn(u64) -> String) -> String {
    let Some(Spread { median, worst }) = spread(values) else {
        return "not measured".to_owned();
    };
    let mark = if budget.is_some_and(|budget| median > budget) {
        "**"
    } else {
        ""
    };
    format!("{mark}{}{mark} ({})", show(median), show(worst))
}

fn count(value: u64) -> String {
    value.to_string()
}

/// Microseconds as milliseconds with two decimals.
fn milliseconds(us: u64) -> String {
    let hundredths = (us + 5) / 10;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

/// KiB as MB with one decimal.
fn megabytes(kib: u64) -> String {
    let tenths = (kib * 1024 + 50_000) / 100_000;
    format!("{}.{}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perf::sample::{Frame, Present, Scene, Window};

    /// A scene of `frames` equal frames; with `shown`, two of them reached the display that many ns apart.
    fn scene(
        name: &str,
        frames: u64,
        thread_us: u64,
        pictures_us: u64,
        shown: Option<u64>,
    ) -> Scene {
        let frame = |index| Frame {
            begin_us: index * 6000,
            drawing_us: 0,
            thread_us,
            pictures_us,
            moving: true,
        };
        let present = |(frame, time_ns)| Present {
            frame,
            time_ns,
            refresh_ns: 6_000_000,
        };
        Scene {
            name: name.to_owned(),
            frames: (0..frames).map(frame).collect(),
            presents: shown
                .map(|apart| [(0, 0), (1, apart)].map(present).to_vec())
                .unwrap_or_default(),
            discarded: 0,
        }
    }

    fn run(scenes: Vec<Scene>, memory_kib: u64) -> Sample {
        Sample {
            gpu: "Test GPU".to_owned(),
            window: Window {
                width: 1440,
                height: 900,
                scale: "1.33".to_owned(),
            },
            scenes,
            memory_kib,
        }
    }

    const TABLE: &str = "# Frame times

GPU: Test GPU. Window: 1440 × 900 pixels at scale 1.33. Each value is the median (worst) of 3 runs; times are in ms.

| Scene | Frames | UI thread p50 | UI thread p99 | UI thread worst | Pictures p99 | Missed vsyncs | Late frames |
|---|---|---|---|---|---|---|---|
| grid-wheel | 3 (4) | 2.01 (2.40) | **2.01** (2.40) | 2.01 (2.40) | 0.50 (0.60) | **1** (2) | 0 (0) |
| list-wheel | 2 (2) | 1.20 (1.21) | 2.00 (2.00) | 2.00 (2.00) | **0.51** (0.51) | 0 (0) | 0 (0) |
| tabs | 2 (2) | 0.00 (0.00) | 0.00 (0.00) | 0.00 (0.00) | 0.00 (0.00) | not measured | 0 (0) |
| add-sheet | 5 (5) | 1.00 (1.00) | 1.00 (1.00) | 1.00 (1.00) | 0.10 (0.10) | not measured | 1 (2) |
| folder-push | 0 (0) | – | – | – | – | – | – |
| idle | **1** (1) | 0.01 (0.01) | 0.01 (0.01) | 0.01 (0.01) | 0.00 (0.00) | not measured | 0 (0) |

Resident memory: 400.0 (524.3) MB.
";

    #[test]
    fn the_table_shows_median_and_worst() {
        let one = |grid_frames, grid_us, grid_pictures, grid_shown, list_us, shown| {
            let mut list = scene("list-wheel", 2, list_us, 506, Some(6_000_000));
            list.frames[1].thread_us = 2000;
            vec![
                scene(
                    "grid-wheel",
                    grid_frames,
                    grid_us,
                    grid_pictures,
                    Some(grid_shown),
                ),
                list,
                scene("tabs", 2, 0, 0, shown),
                scene("add-sheet", 5, 1000, 100, None),
                scene("folder-push", 0, 0, 0, None),
                scene("idle", 1, 14, 0, None),
            ]
        };
        let mut runs = [
            run(
                one(3, 2005, 500, 12_000_000, 1195, Some(6_000_000)),
                390_625,
            ),
            run(one(4, 2400, 600, 18_000_000, 1204, None), 512_000),
            run(one(3, 1790, 400, 6_000_000, 1214, Some(6_000_000)), 204_800),
        ];
        // Late frames in `add-sheet`: one in the first run, two in the third.
        runs[0].scenes[3].frames[4].begin_us += 6000;
        runs[2].scenes[3].frames[2].begin_us += 6000;
        runs[2].scenes[3].frames[3].begin_us += 6000;
        runs[2].scenes[3].frames[4].begin_us += 12_000;
        runs[1].scenes[3].frames[4].begin_us += 6000;
        assert_eq!(render("Frame times", &runs), TABLE);
    }

    #[test]
    fn a_scene_that_one_run_drew_keeps_its_numbers() {
        let runs = [0, 2, 0].map(|frames| run(vec![scene("idle", frames, 10, 0, None)], 1));
        let table = render("t", &runs);
        assert!(table.contains("| idle | 0 (2) | 0.00 (0.01) |"), "{table}");
    }

    #[test]
    fn the_worst_frame_has_a_column_of_its_own() {
        let mut long = scene("add-sheet", 200, 10, 0, None);
        long.frames[0].thread_us = 5000;
        let table = render("t", &[run(vec![long], 1)]);
        assert!(
            table.contains("| add-sheet | 200 (200) | 0.01 (0.01) | 0.01 (0.01) | 5.00 (5.00) |"),
            "{table}"
        );
    }

    #[test]
    fn memory_over_its_budget_is_bold() {
        let table = render("t", &[run(Vec::new(), 390_626)]);
        assert!(
            table.ends_with("\nResident memory: **400.0** (400.0) MB.\n"),
            "{table}"
        );
    }

    #[test]
    fn no_runs_give_no_table() {
        assert_eq!(render("t", &[]), "");
    }
}
