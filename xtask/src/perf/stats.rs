//! Frame times of a scene, and of the same scene over several runs.

use super::sample::{Frame, Scene};

/// The nearest-rank percentile; 0 without values.
#[must_use]
pub fn percentile(values: &[u64], percent: usize) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (sorted.len() * percent).div_ceil(100);
    sorted.get(rank.saturating_sub(1)).copied().unwrap_or(0)
}

/// The refreshes that passed without a new frame while something moved; `None` when no frame was shown with a
/// known refresh time, or when one that ends an interval has none: what passed before it cannot be counted.
#[must_use]
pub fn missed(scene: &Scene) -> Option<u64> {
    let mut shown = scene.presents.clone();
    shown.sort_unstable_by_key(|present| present.time_ns);
    shown.iter().find(|present| present.refresh_ns > 0)?;
    let mut missed = 0;
    for pair in shown.windows(2) {
        let (before, after) = (pair[0], pair[1]);
        let delta = after.time_ns - before.time_ns;
        // The frames from the one shown to the next one shown, those never shown between them included.
        let moving = scene
            .frames
            .get(before.frame..after.frame)
            .is_some_and(|frames| frames.iter().any(|frame| frame.moving));
        let refreshes = (delta + after.refresh_ns / 2).checked_div(after.refresh_ns)?;
        if moving {
            missed += refreshes.saturating_sub(1);
        }
    }
    Some(missed)
}

/// Intervals between the beginnings of frames over 1.5 times their median, each after a moving frame.
#[must_use]
pub fn late(scene: &Scene) -> u64 {
    let intervals: Vec<(u64, bool)> = scene
        .frames
        .windows(2)
        .map(|pair| {
            let interval = pair[1].begin_us.saturating_sub(pair[0].begin_us);
            (interval, pair[0].moving)
        })
        .collect();
    let all: Vec<u64> = intervals.iter().map(|&(interval, _)| interval).collect();
    let median = percentile(&all, 50);
    intervals
        .iter()
        .filter(|&&(interval, moving)| moving && 2 * interval > 3 * median)
        .count() as u64
}

/// The numbers of one scene in one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneStats {
    /// How many frames were drawn.
    pub frames: u64,
    /// The median processor time of the UI thread per frame.
    pub thread_p50_us: u64,
    /// Its 99th percentile.
    pub thread_p99_us: u64,
    /// The largest: the one frame that creates a page, sheet or menu, which the percentiles leave out.
    pub thread_worst_us: u64,
    /// The 99th percentile of the picture hook.
    pub pictures_p99_us: u64,
    /// See [`missed`].
    pub missed: Option<u64>,
    /// See [`late`].
    pub late: u64,
}

/// Summarises one scene of one run.
#[must_use]
pub fn summarise(scene: &Scene) -> SceneStats {
    let of = |time: fn(&Frame) -> u64| scene.frames.iter().map(time).collect::<Vec<_>>();
    let thread = of(|frame| frame.thread_us);
    SceneStats {
        frames: scene.frames.len() as u64,
        thread_p50_us: percentile(&thread, 50),
        thread_p99_us: percentile(&thread, 99),
        thread_worst_us: percentile(&thread, 100),
        pictures_p99_us: percentile(&of(|frame| frame.pictures_us), 99),
        missed: missed(scene),
        late: late(scene),
    }
}

/// One number over several runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spread {
    /// The nearest-rank median.
    pub median: u64,
    /// The largest.
    pub worst: u64,
}

/// The median and the worst, which is the largest; `None` without values.
#[must_use]
pub fn spread(values: &[u64]) -> Option<Spread> {
    values.iter().max().map(|&worst| Spread {
        median: percentile(values, 50),
        worst,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perf::sample::Present;

    const REFRESH: u64 = 6_000_000;

    fn frame(begin_us: u64, moving: bool) -> Frame {
        Frame {
            begin_us,
            drawing_us: 0,
            thread_us: 0,
            pictures_us: 0,
            moving,
        }
    }

    fn present(frame: usize, time_ns: u64) -> Present {
        Present {
            frame,
            time_ns,
            refresh_ns: REFRESH,
        }
    }

    /// A scene whose frames were shown at `times`; frame `still` did not move.
    fn shown(times: &[u64], still: Option<usize>) -> Scene {
        Scene {
            frames: (0..times.len())
                .map(|index| frame(0, Some(index) != still))
                .collect(),
            presents: times
                .iter()
                .enumerate()
                .map(|(index, &time)| present(index, time))
                .collect(),
            ..Scene::default()
        }
    }

    fn began(begins: &[u64], still: Option<usize>) -> Scene {
        Scene {
            frames: begins
                .iter()
                .enumerate()
                .map(|(index, &begin)| frame(begin, Some(index) != still))
                .collect(),
            ..Scene::default()
        }
    }

    #[test]
    fn percentile_takes_the_nearest_rank() {
        let hundred: Vec<u64> = (1..=100).rev().collect();
        assert_eq!(percentile(&hundred, 50), 50);
        assert_eq!(percentile(&hundred, 99), 99);
        let more: Vec<u64> = (1..=101).collect();
        assert_eq!(percentile(&more, 99), 100);
        assert_eq!(percentile(&[7], 50), 7);
        assert_eq!(percentile(&[7], 0), 7);
        assert_eq!(percentile(&[], 99), 0);
    }

    #[test]
    fn missed_counts_skipped_refreshes_while_something_moved() {
        let times = [0, 6_000_000, 18_100_000, 24_000_000];
        assert_eq!(missed(&shown(&times, None)), Some(1));
        assert_eq!(missed(&shown(&times, Some(1))), Some(0));
        let slower = [0, 6_000_000, 30_100_000, 36_000_000];
        assert_eq!(missed(&shown(&slower, None)), Some(3));
    }

    #[test]
    fn missed_rounds_to_whole_refreshes() {
        assert_eq!(missed(&shown(&[0, 8_900_000], None)), Some(0));
        assert_eq!(missed(&shown(&[0, 9_100_000], None)), Some(1));
    }

    #[test]
    fn a_discarded_frame_is_no_presentation() {
        let scene = Scene {
            frames: vec![frame(0, true), frame(0, false), frame(0, false)],
            // The answers need not arrive in the order of the frames.
            presents: vec![present(2, 12_000_000), present(0, 0)],
            discarded: 1,
            ..Scene::default()
        };
        assert_eq!(missed(&scene), Some(1));
    }

    #[test]
    fn missed_needs_presentation_times() {
        assert_eq!(missed(&began(&[0, 6000], None)), None);
        let mut unknown = shown(&[0, 18_000_000], None);
        unknown.presents[0].refresh_ns = 0;
        // The later frame's refresh time counts.
        assert_eq!(missed(&unknown), Some(2));
        unknown.presents[1].refresh_ns = 0;
        assert_eq!(missed(&unknown), None);
        let mut alone = shown(&[0], None);
        alone.presents[0].refresh_ns = 0;
        assert_eq!(missed(&alone), None);
    }

    #[test]
    fn one_interval_without_a_refresh_time_leaves_nothing_to_count() {
        // Four refreshes passed, which the other intervals alone would not show.
        let mut scene = shown(&[0, 30_000_000, 36_000_000], None);
        scene.presents[1].refresh_ns = 0;
        assert_eq!(missed(&scene), None);
    }

    #[test]
    fn movement_of_a_discarded_frame_counts() {
        let scene = Scene {
            frames: vec![frame(0, false), frame(0, true), frame(0, false)],
            presents: vec![present(0, 0), present(2, 18_000_000)],
            discarded: 1,
            ..Scene::default()
        };
        assert_eq!(missed(&scene), Some(2));
    }

    #[test]
    fn frames_shown_out_of_their_order_are_no_fault() {
        let scene = Scene {
            frames: vec![frame(0, true), frame(0, true)],
            presents: vec![present(1, 0), present(0, 18_000_000)],
            ..Scene::default()
        };
        assert_eq!(missed(&scene), Some(0));
    }

    #[test]
    fn late_counts_intervals_over_one_and_a_half_medians() {
        let on_time = [0, 6000, 12000, 18000, 27000];
        assert_eq!(late(&began(&on_time, None)), 0);
        let behind = [0, 6000, 12000, 18000, 27001];
        assert_eq!(late(&began(&behind, None)), 1);
        assert_eq!(late(&began(&behind, Some(3))), 0);
    }

    #[test]
    fn a_scene_is_summarised() {
        let scene = Scene {
            frames: [(0, 11, 1), (6000, 33, 3), (24000, 22, 2)]
                .map(|(begin_us, thread_us, pictures_us)| Frame {
                    begin_us,
                    drawing_us: 900,
                    thread_us,
                    pictures_us,
                    moving: true,
                })
                .to_vec(),
            presents: vec![present(0, 0), present(1, 18_000_000)],
            ..Scene::default()
        };
        assert_eq!(
            summarise(&scene),
            SceneStats {
                frames: 3,
                thread_p50_us: 22,
                thread_p99_us: 33,
                thread_worst_us: 33,
                pictures_p99_us: 3,
                missed: Some(2),
                late: 1,
            }
        );
        assert_eq!(
            summarise(&Scene::default()),
            SceneStats {
                frames: 0,
                thread_p50_us: 0,
                thread_p99_us: 0,
                thread_worst_us: 0,
                pictures_p99_us: 0,
                missed: None,
                late: 0,
            }
        );
    }

    #[test]
    fn one_long_frame_shows_in_the_worst_and_not_in_the_p99() {
        let mut scene = began(&[0; 200], None);
        for frame in &mut scene.frames {
            frame.thread_us = 10;
        }
        scene.frames[0].thread_us = 900;
        let stats = summarise(&scene);
        assert_eq!((stats.thread_p99_us, stats.thread_worst_us), (10, 900));
    }

    #[test]
    fn median_and_worst_of_three_runs() {
        assert_eq!(
            spread(&[1820, 2400, 1790]),
            Some(Spread {
                median: 1820,
                worst: 2400,
            })
        );
        assert_eq!(spread(&[]), None);
    }
}
