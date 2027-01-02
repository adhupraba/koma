//! The tests that Wine cannot run, and the source files whose mutants only those tests catch.

use crate::system::System;
use std::collections::BTreeSet;

/// A test left out under Wine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// Its full path in the test binary, such as `watch::tests::name`.
    pub test: &'static str,
    /// The source file that declares it.
    pub file: &'static str,
    /// Further source files whose coverage depends on it.
    pub also: &'static [&'static str],
    /// What Wine does not do.
    pub reason: &'static str,
}

const WATCH: &str = "Wine does not report changes in the subfolders of a watched folder";
const NAME: &str = "Wine cannot create a file whose name is not Unicode";
const LINK: &str = "Wine cannot make links to folders, which the test needs";
const GPU: &str = "it needs a test GPU adapter, and Wine opens no D3D12 device";

/// The tests found to fail under Wine 10.0 (2026-12-28). A row goes when Wine learns to run its test.
pub const GAPS: &[Gap] = &[
    Gap {
        test: "watch::tests::a_copy_a_rename_and_a_deletion_are_seen_in_real_folders",
        file: "crates/koma-library/src/watch.rs",
        also: &[],
        reason: WATCH,
    },
    Gap {
        test: "folder_to_pictures_and_back",
        file: "crates/koma-app/tests/library.rs",
        also: &[],
        reason: WATCH,
    },
    Gap {
        test: "local::tests::listing_skips_a_name_that_is_not_unicode",
        file: "crates/koma-sources/src/local.rs",
        also: &[],
        reason: NAME,
    },
    Gap {
        test: "local::tests::list_does_not_follow_links",
        file: "crates/koma-sources/src/local.rs",
        also: &[],
        reason: LINK,
    },
    Gap {
        test: "local::tests::list_with_stat_tells_what_links_lead_to",
        file: "crates/koma-sources/src/local.rs",
        also: &[],
        reason: LINK,
    },
    Gap {
        test: "sidecars::tests::a_linked_subs_folder_is_followed",
        file: "crates/koma-app/src/sidecars.rs",
        also: &[],
        reason: LINK,
    },
    Gap {
        test: "sidecars::tests::links_to_folders_are_left_out",
        file: "crates/koma-app/src/sidecars.rs",
        also: &[],
        reason: LINK,
    },
    Gap {
        test: "sidecars::tests::discover_follows_a_linked_subs_folder",
        file: "crates/koma-viewer/src/sidecars.rs",
        also: &[],
        reason: LINK,
    },
    Gap {
        test: "sidecars::tests::discover_leaves_out_links_to_folders",
        file: "crates/koma-viewer/src/sidecars.rs",
        also: &[],
        reason: LINK,
    },
    Gap {
        test: "player::tests::player_with_video_stages_frames_and_defers_release",
        file: "crates/koma-player/src/player/tests.rs",
        also: &[
            "crates/koma-player/src/frames.rs",
            "crates/koma-player/src/player.rs",
            "crates/koma-player/src/test_media.rs",
        ],
        reason: GPU,
    },
    Gap {
        test: "player::tests::staged_subtitles_come_once_and_closing_waits_for_their_thread",
        file: "crates/koma-player/src/player/tests.rs",
        also: &[
            "crates/koma-player/src/player.rs",
            "crates/koma-player/src/subtitles/worker.rs",
            "crates/koma-player/src/test_media.rs",
        ],
        reason: GPU,
    },
    Gap {
        test: "player::tests::a_drawn_surface_is_held_until_the_gpu_is_done",
        file: "crates/koma-player/src/player/tests.rs",
        also: &[
            "crates/koma-player/src/frames.rs",
            "crates/koma-player/src/player.rs",
            "crates/koma-player/src/test_media.rs",
        ],
        reason: GPU,
    },
    Gap {
        test: "player::tests::a_surface_that_was_not_drawn_is_not_held",
        file: "crates/koma-player/src/player/tests.rs",
        also: &[
            "crates/koma-player/src/frames.rs",
            "crates/koma-player/src/player.rs",
            "crates/koma-player/src/test_media.rs",
        ],
        reason: GPU,
    },
    Gap {
        test: "player::tests::a_software_picture_has_no_surface",
        file: "crates/koma-player/src/player/tests.rs",
        also: &[
            "crates/koma-player/src/frames.rs",
            "crates/koma-player/src/player.rs",
            "crates/koma-player/src/test_media.rs",
        ],
        reason: GPU,
    },
    Gap {
        test: "subtitles::queue::tests::a_staged_canvas_comes_with_the_take_that_shows_it",
        file: "crates/koma-player/src/subtitles/queue.rs",
        also: &[],
        reason: GPU,
    },
    Gap {
        test: "subtitles::queue::tests::upload_buffers_that_are_not_shown_go_back",
        file: "crates/koma-player/src/subtitles/queue.rs",
        also: &[],
        reason: GPU,
    },
    Gap {
        test: "subtitles::tests::a_canvas_is_staged_when_there_is_a_device",
        file: "crates/koma-player/src/subtitles/tests.rs",
        also: &["crates/koma-player/src/subtitles/worker.rs"],
        reason: GPU,
    },
    Gap {
        test: "subtitles::tests::another_size_keeps_the_upload_buffers_that_are_large_enough",
        file: "crates/koma-player/src/subtitles/tests.rs",
        also: &["crates/koma-player/src/subtitles/worker.rs"],
        reason: GPU,
    },
    Gap {
        test: "subtitles::tests::switching_off_lets_the_upload_buffers_go",
        file: "crates/koma-player/src/subtitles/tests.rs",
        also: &["crates/koma-player/src/subtitles/worker.rs"],
        reason: GPU,
    },
    Gap {
        test: "subtitles::tests::without_a_free_upload_buffer_the_canvas_still_shows",
        file: "crates/koma-player/src/subtitles/tests.rs",
        also: &["crates/koma-player/src/subtitles/worker.rs"],
        reason: GPU,
    },
    Gap {
        test: "video::tests::a_full_staging_ring_still_advances_software_pictures_for_direct_upload",
        file: "crates/koma-player/src/video/tests.rs",
        also: &[
            "crates/koma-player/src/frames.rs",
            "crates/koma-player/src/video.rs",
        ],
        reason: GPU,
    },
    Gap {
        test: "video::tests::staging_stages_software_frames_rebuilds_on_format_change_and_handles_full_ring",
        file: "crates/koma-player/src/video/tests.rs",
        also: &[
            "crates/koma-player/src/frames.rs",
            "crates/koma-player/src/video.rs",
        ],
        reason: GPU,
    },
];

/// The arguments that make a test binary leave the tests out.
#[must_use]
pub fn skip_args() -> Vec<String> {
    GAPS.iter()
        .flat_map(|gap| ["--skip", gap.test])
        .map(str::to_owned)
        .collect()
}

/// The source files whose mutants would be reported as missed without the tests, sorted and each once.
#[must_use]
pub fn files() -> Vec<&'static str> {
    GAPS.iter()
        .flat_map(|gap| [gap.file].into_iter().chain(gap.also.iter().copied()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The rows whose test is gone, for example renamed: it would run again, or its files would stay left out for
/// nothing.
#[must_use]
pub fn stale(sys: &dyn System) -> Vec<String> {
    GAPS.iter()
        .filter(|gap| !is_declared(sys, gap))
        .map(|gap| format!("{} ({})", gap.test, gap.file))
        .collect()
}

/// Whether the row's file can be read and has a function with the test's name.
fn is_declared(sys: &dyn System, gap: &Gap) -> bool {
    let name = gap
        .test
        .rsplit_once("::")
        .map_or(gap.test, |(_, name)| name);
    sys.read_to_string(gap.file)
        .is_ok_and(|text| text.contains(&format!("fn {name}(")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use std::collections::BTreeMap;
    use std::fmt::Write as _;

    const ROW: Gap = Gap {
        test: "a::tests::links_work",
        file: "crates/a/src/a.rs",
        also: &[],
        reason: "r",
    };

    /// A system whose files declare every test of the list, except the one named `without`.
    pub(crate) fn declared(without: &str) -> FakeSystem {
        let mut files: BTreeMap<&str, String> = BTreeMap::new();
        for gap in GAPS {
            let name = gap.test.rsplit("::").next().unwrap();
            if name != without {
                let _ = writeln!(files.entry(gap.file).or_default(), "    fn {name}() {{}}");
            }
        }
        files
            .into_iter()
            .fold(FakeSystem::default(), |sys, (path, text)| {
                sys.with_file(path, &text)
            })
    }

    #[test]
    fn no_test_is_listed_twice_and_every_one_has_a_reason() {
        let tests: BTreeSet<&str> = GAPS.iter().map(|gap| gap.test).collect();
        assert_eq!(tests.len(), GAPS.len());
        assert!(GAPS.iter().all(|gap| !gap.reason.is_empty()));
        assert_eq!(GAPS.len(), 22);
    }

    #[test]
    fn every_test_is_skipped_by_its_full_name() {
        let args = skip_args();
        assert_eq!(args.len(), 2 * GAPS.len());
        for (pair, gap) in args.chunks(2).zip(GAPS) {
            assert_eq!(pair, ["--skip", gap.test]);
        }
    }

    #[test]
    fn the_files_are_those_of_the_tests_once_each_and_sorted() {
        assert_eq!(
            files(),
            [
                "crates/koma-app/src/sidecars.rs",
                "crates/koma-app/tests/library.rs",
                "crates/koma-library/src/watch.rs",
                "crates/koma-player/src/frames.rs",
                "crates/koma-player/src/player.rs",
                "crates/koma-player/src/player/tests.rs",
                "crates/koma-player/src/subtitles/queue.rs",
                "crates/koma-player/src/subtitles/tests.rs",
                "crates/koma-player/src/subtitles/worker.rs",
                "crates/koma-player/src/test_media.rs",
                "crates/koma-player/src/video.rs",
                "crates/koma-player/src/video/tests.rs",
                "crates/koma-sources/src/local.rs",
                "crates/koma-viewer/src/sidecars.rs",
            ]
        );
    }

    #[test]
    fn a_row_is_current_while_its_file_declares_the_test() {
        let with = |text| FakeSystem::default().with_file(ROW.file, text);
        assert!(is_declared(&with("#[test]\nfn links_work() {}\n"), &ROW));
        assert!(!is_declared(&with("fn links_work_too() {}\n"), &ROW));
        assert!(!is_declared(&with("// links_work()\n"), &ROW));
        assert!(!is_declared(&FakeSystem::default(), &ROW));
    }

    #[test]
    fn a_renamed_test_is_named_as_stale() {
        assert_eq!(stale(&declared("")), Vec::<String>::new());
        assert_eq!(
            stale(&declared("list_does_not_follow_links")),
            ["local::tests::list_does_not_follow_links (crates/koma-sources/src/local.rs)"]
        );
        assert_eq!(stale(&FakeSystem::default()).len(), GAPS.len());
    }
}
