//! Tables of made-up names. Each row is a path and what `parse` reads, written by `show`.

use super::*;

/// Everything `name` holds, in one line: title, year, episodes, episode title, part, extra, tags, group, checksum.
fn show(name: &ParsedName) -> String {
    let mut line = name.title.clone();
    let mut add = |text: String| {
        line.push_str(" | ");
        line.push_str(&text);
    };
    if let Some(year) = name.year {
        add(year.to_string());
    }
    if let Some(Episodes {
        season,
        first,
        last,
    }) = name.episodes
    {
        let season = season.map_or(String::new(), |season| format!("s{season}"));
        add(format!("{season}e{first}-{last}"));
    }
    if let Some(title) = &name.episode_title {
        add(format!("'{title}'"));
    }
    if let Some(part) = name.part {
        add(format!("part {part}"));
    }
    if name.extra {
        add("extra".to_owned());
    }
    let tags = &name.tags;
    if let Some(resolution) = tags.resolution {
        add(format!("{resolution}p"));
    }
    if let Some(source) = tags.source {
        add(format!("{source:?}"));
    }
    if let Some(video) = tags.video {
        add(format!("{video:?}"));
    }
    if let Some(depth) = tags.bit_depth {
        add(format!("{depth}bit"));
    }
    if let Some(audio) = tags.audio {
        add(format!("{audio:?}"));
    }
    if let Some(edition) = tags.edition {
        add(format!("{edition:?}"));
    }
    if let Some(group) = &tags.group {
        add(format!("by {group}"));
    }
    if let Some(crc) = name.crc {
        add(format!("{crc:08X}"));
    }
    line
}

#[track_caller]
fn check(rows: &[(&str, &str)]) {
    let wrong: Vec<String> = rows
        .iter()
        .map(|(path, expected)| (path, expected, show(&parse(path))))
        .filter(|(_, expected, read)| *expected != read)
        .map(|(path, expected, read)| format!("{path}\n  expected {expected}\n  read     {read}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn films_in_the_shapes_of_the_sample_media() {
    check(&[
        (
            "Paper.Lantern.2026.1080p.BluRay.x264.AAC5.1-[GROUP].mp4",
            "Paper Lantern | 2026 | 1080p | BluRay | H264 | Aac | by GROUP",
        ),
        (
            "Paper Lantern (2026) [1080p] [WEBRip] [x265] [10bit] [GROUP - GROUP2]/Paper.Lantern.2026.1080p.WEBRip.x265.10bit.AAC-[GROUP - GROUP2].mp4",
            "Paper Lantern | 2026 | 1080p | WebRip | Hevc | 10bit | Aac | by GROUP - GROUP2",
        ),
        (
            "Glass Harbour (1981) [REPACK] [1080p] [BluRay] [GROUP].mkv",
            "Glass Harbour | 1981 | 1080p | BluRay | by GROUP",
        ),
        (
            "Glass Harbour (1994) [1080p].mkv",
            "Glass Harbour | 1994 | 1080p",
        ),
        (
            "Glass.Harbour.1994.2160p.WEB-DL.DDP5.1.H.265-GROUP.mkv",
            "Glass Harbour | 1994 | 2160p | Web | Hevc | Eac3 | by GROUP",
        ),
    ]);
}

#[test]
fn episodes_in_the_shapes_of_the_sample_media() {
    let folders = "Tin Comet 1080p Dual Audio BDRip x265-GROUP/Tin Comet S02 1080p Dual Audio BDRip 10 bits DD+ x265-GROUP";
    let tags = "1080p | BluRay | Hevc | 10bit | Eac3 | by GROUP | 1A2B3C4D";
    check(&[
        (
            &format!("{folders}/S02E01-First Light [1A2B3C4D].mkv"),
            &format!("Tin Comet | s2e1-1 | 'First Light' | {tags}"),
        ),
        (
            &format!("{folders}/S02E02-First Light, First Light 2 [1A2B3C4D].mkv"),
            &format!("Tin Comet | s2e2-2 | 'First Light, First Light 2' | {tags}"),
        ),
    ]);
}

#[test]
fn titles_keep_their_own_dots_and_hyphens() {
    check(&[
        ("Dr. Example (1994).mkv", "Dr. Example | 1994"),
        ("Dr._Example_(1994).mkv", "Dr Example | 1994"),
        ("Moth-Man.Returns.1994.mkv", "Moth-Man Returns | 1994"),
        ("Glass   Harbour - (1994).mkv", "Glass Harbour | 1994"),
        (
            "Glass Harbour, Again! (1994).mkv",
            "Glass Harbour, Again! | 1994",
        ),
        (
            "Glass Harbour (Second Tide) (1994).mkv",
            "Glass Harbour (Second Tide) | 1994",
        ),
        (
            "Glass Harbour (Second Tide.mkv",
            "Glass Harbour (Second Tide)",
        ),
        ("Été à Paris (1994).mkv", "Été à Paris | 1994"),
        ("玻璃港.1994.1080p.mkv", "玻璃港 | 1994 | 1080p"),
        ("Glass Harbour.mkv", "Glass Harbour"),
        ("Glass Harbour {id-7}.mkv", "Glass Harbour"),
        (
            "Glass Harbour [Some Note].mkv",
            "Glass Harbour | by Some Note",
        ),
        ("Glass Harbour", "Glass Harbour"),
    ]);
}

#[test]
fn a_name_without_a_title_still_gets_one() {
    check(&[
        ("[Glass Harbour].mkv", "[Glass Harbour] | by Glass Harbour"),
        ("___.mkv", "___.mkv"),
        (".mkv", "mkv"),
        ("1080p.mkv", "1080p"),
        ("Glass Harbour/[1080p].mkv", "Glass Harbour | 1080p"),
        ("Glass Harbour/", "Glass Harbour"),
        ("", ""),
    ]);
}

#[test]
fn the_year_is_the_bracketed_one_or_the_last_before_the_tags() {
    check(&[
        (
            "2003.A.Paper.Moth.1971.1080p.mkv",
            "2003 A Paper Moth | 1971 | 1080p",
        ),
        ("Harbour.2049.2017.1080p.mkv", "Harbour 2049 | 2017 | 1080p"),
        ("Harbour 2049.mkv", "Harbour 2049"),
        ("1985.1080p.mkv", "1985 | 1080p"),
        ("2013 (2008).mkv", "2013 | 2008"),
        ("Harbour 2013 (2008) 2015.mkv", "Harbour 2013 | 2008"),
        ("Harbour.1080p.1994.mkv", "Harbour | 1080p"),
        ("Harbour 1080p (1994).mkv", "Harbour | 1994 | 1080p"),
        ("(1994) Harbour.mkv", "Harbour | 1994"),
        (
            "Harbour (1994 1080p BluRay).mkv",
            "Harbour | 1994 | 1080p | BluRay",
        ),
        ("Harbour.1888.mkv", "Harbour | 1888"),
        ("Harbour.1887.mkv", "Harbour 1887"),
        ("Harbour.2039.mkv", "Harbour | 2039"),
        ("Harbour.2040.mkv", "Harbour 2040"),
        ("Harbour.01994.mkv", "Harbour 01994"),
    ]);
}

#[test]
fn seasons_and_episodes() {
    check(&[
        ("Tin.Comet.S01E02.mkv", "Tin Comet | s1e2-2"),
        ("tin comet s1e2.mkv", "tin comet | s1e2-2"),
        ("Tin Comet S01.E02.mkv", "Tin Comet | s1e2-2"),
        ("Tin Comet S01EP02.mkv", "Tin Comet | s1e2-2"),
        ("Tin Comet S2005E1015.mkv", "Tin Comet | s2005e1015-1015"),
        ("Tin Comet S00E03.mkv", "Tin Comet | s0e3-3"),
        (
            "[Group] Tin Comet S2 - 05 [720p].mkv",
            "Tin Comet | s2e5-5 | 720p | by Group",
        ),
        ("Tin Comet S2 05.mkv", "Tin Comet S2 05"),
        ("Tin Comet S2 - Dusk.mkv", "Tin Comet S2 - Dusk"),
        ("Tin Comet S01E02v2.mkv", "Tin Comet | s1e2-2"),
        ("Tin Comet 1x02.mkv", "Tin Comet | s1e2-2"),
        ("Tin Comet 1x02x03.mkv", "Tin Comet | s1e2-3"),
        ("Tin Comet Season 1 Episode 2.mkv", "Tin Comet | s1e2-2"),
        (
            "Tin Comet - Season 1, Ep. 2 - Dusk.mkv",
            "Tin Comet | s1e2-2 | 'Dusk'",
        ),
        ("Tin Comet Season 1 E02.mkv", "Tin Comet | s1e2-2"),
        (
            "Tin Comet Two Season 1 Episode 2.mkv",
            "Tin Comet Two | s1e2-2",
        ),
        ("Tin Comet (2005) S01E02.mkv", "Tin Comet | 2005 | s1e2-2"),
        (
            "Tin Comet 2005 S01E02 1999.mkv",
            "Tin Comet | 2005 | s1e2-2 | '1999'",
        ),
        ("Tin Comet (US) S01E02.mkv", "Tin Comet (US) | s1e2-2"),
        ("[S01E02] Dusk.mkv", "[S01E02] Dusk | s1e2-2 | 'Dusk'"),
        (
            "Tin Comet S01E02 Dusk S01E03.mkv",
            "Tin Comet | s1e2-2 | 'Dusk S01E03'",
        ),
        (
            "Tin.Comet.S01E02.Dusk.Falls.1080p.WEB.h264-GROUP.mkv",
            "Tin Comet | s1e2-2 | 'Dusk Falls' | 1080p | Web | H264 | by GROUP",
        ),
        (
            "Tin.Comet.S01E02.PROPER.720p.HDTV.mkv",
            "Tin Comet | s1e2-2 | 720p | Tv",
        ),
    ]);
}

#[test]
fn several_episodes_in_one_file() {
    check(&[
        ("Tin Comet S01E01E02.mkv", "Tin Comet | s1e1-2"),
        ("Tin Comet S01E01E02E03.mkv", "Tin Comet | s1e1-3"),
        ("Tin Comet S01E01-E03.mkv", "Tin Comet | s1e1-3"),
        (
            "Tin Comet S01E01-S01E03 Dusk.mkv",
            "Tin Comet | s1e1-3 | 'Dusk'",
        ),
        (
            "Tin Comet S01E01-S02E03.mkv",
            "Tin Comet | s1e1-1 | 'S02E03'",
        ),
        ("Tin Comet S01E01.E02.mkv", "Tin Comet | s1e1-2"),
        (
            "Tin Comet S01E01-02 Dusk.mkv",
            "Tin Comet | s1e1-2 | 'Dusk'",
        ),
        ("Tin Comet 1x01-02.mkv", "Tin Comet | s1e1-2"),
        // Without an E, only the next number with two digits right after a hyphen is an episode.
        (
            "Tin Comet S01E01-24 Moths.mkv",
            "Tin Comet | s1e1-1 | '24 Moths'",
        ),
        (
            "Tin Comet S01E01-2 Hours.mkv",
            "Tin Comet | s1e1-1 | '2 Hours'",
        ),
        (
            "Tin Comet S01E01 02 Hours.mkv",
            "Tin Comet | s1e1-1 | '02 Hours'",
        ),
        // Numbers that go backwards or stand still are no range.
        ("Tin Comet S01E03-E02.mkv", "Tin Comet | s1e3-3 | 'E02'"),
        ("Tin Comet S01E03-E03.mkv", "Tin Comet | s1e3-3 | 'E03'"),
        ("Tin Comet S01E03E02.mkv", "Tin Comet S01E03E02"),
    ]);
}

#[test]
fn words_that_only_look_like_episodes() {
    check(&[
        ("Glass Harbour 1920x1080.mkv", "Glass Harbour | 1080p"),
        ("Glass Harbour 4x4.mkv", "Glass Harbour 4x4"),
        ("Glass Harbour 123x45.mkv", "Glass Harbour 123x45"),
        ("Glass Harbour 1x0234.mkv", "Glass Harbour 1x0234"),
        ("Glass Harbour x02.mkv", "Glass Harbour x02"),
        ("Glass Harbour 1x03x02.mkv", "Glass Harbour 1x03x02"),
        ("Glass Harbour S01.mkv", "Glass Harbour S01"),
        (
            "Glass Harbour Season 2 (2008).mkv",
            "Glass Harbour Season 2 | 2008",
        ),
        ("Glass Harbour Season Two.mkv", "Glass Harbour Season Two"),
        (
            "Glass Harbour S01 Extended.mkv",
            "Glass Harbour S01 Extended",
        ),
        ("Glass Harbour E5.mkv", "Glass Harbour E5"),
        ("Glass Harbour Episode.mkv", "Glass Harbour Episode"),
        ("Glass Harbour S01E02a.mkv", "Glass Harbour S01E02a"),
        ("Glass Harbour S01E12345.mkv", "Glass Harbour S01E12345"),
        ("Glass Harbour S01E02va.mkv", "Glass Harbour S01E02va"),
        (
            "Glass Harbour Episode 4 (1979).mkv",
            "Glass Harbour Episode 4 | 1979",
        ),
        ("Glass Harbour - 12 (1979).mkv", "Glass Harbour - 12 | 1979"),
    ]);
}

#[test]
fn episodes_counted_through_all_seasons() {
    check(&[
        (
            "[Group] Tin Comet - 012 [1080p][1A2B3C4D].mkv",
            "Tin Comet | e12-12 | 1080p | by Group | 1A2B3C4D",
        ),
        (
            "[Group]_Tin_Comet_-_05v2_(720p).mkv",
            "Tin Comet | e5-5 | 720p | by Group",
        ),
        (
            "Tin Comet/[Group] - 05 [720p].mkv",
            "Tin Comet | e5-5 | 720p | by Group",
        ),
        ("Tin Comet - 05.mkv", "Tin Comet | e5-5"),
        ("Tin Comet - 05 - Dusk.mkv", "Tin Comet | e5-5 | 'Dusk'"),
        ("Tin Comet - 05 1080p.mkv", "Tin Comet | e5-5 | 1080p"),
        ("Tin Comet - 05-06 [1080p].mkv", "Tin Comet | e5-6 | 1080p"),
        ("Tin Comet - 1015.mkv", "Tin Comet | e1015-1015"),
        ("Tin Comet E05.mkv", "Tin Comet | e5-5"),
        ("Tin Comet Episode 5.mkv", "Tin Comet | e5-5"),
        // No episodes: more words follow, one digit, no hyphen with spaces, a year.
        ("Tin Comet - 05 Dusk.mkv", "Tin Comet - 05 Dusk"),
        ("Tin Comet - 5.mkv", "Tin Comet - 5"),
        ("Tin Comet-05.mkv", "Tin Comet-05"),
        ("Tin Comet 05.mkv", "Tin Comet 05"),
        ("Tin Comet - 1994.mkv", "Tin Comet | 1994"),
        ("Tin Comet - [05].mkv", "Tin Comet | by 05"),
        ("05 - Dusk.mkv", "05 - Dusk"),
    ]);
}

#[test]
fn folders_name_the_show_and_the_season() {
    check(&[
        (
            "Tin Comet (2005)/Season 1/S01E02.mkv",
            "Tin Comet | 2005 | s1e2-2",
        ),
        (
            "Tin Comet (2005)/Season 01/Tin Comet S01E02.mkv",
            "Tin Comet | 2005 | s1e2-2",
        ),
        (
            "Other Show (2005)/Tin Comet S01E02.mkv",
            "Tin Comet | s1e2-2",
        ),
        (
            "Tin Comet/Season 2/05 - Dusk.mkv",
            "Tin Comet | s2e5-5 | 'Dusk'",
        ),
        ("Tin Comet/S02/05.mkv", "Tin Comet | s2e5-5"),
        (
            "Tin Comet Two Moons Season 2 1080p BluRay/E05.mkv",
            "Tin Comet Two Moons | s2e5-5 | 1080p | BluRay",
        ),
        (
            "Tin Comet/Season 2/05-06 Dusk.mkv",
            "Tin Comet | s2e5-6 | 'Dusk'",
        ),
        ("Tin Comet/Season 2/1005 Nights.mkv", "1005 Nights"),
        ("Tin Comet/05 - Dusk.mkv", "05 - Dusk"),
        (
            "Tin Comet/Season 2/Tin Comet - 05.mkv",
            "Tin Comet | s2e5-5",
        ),
        ("Tin Comet/Season 2/S03E05.mkv", "Tin Comet | s3e5-5"),
        (
            "Tin Comet/Specials/05 - Dusk.mkv",
            "Tin Comet | s0e5-5 | 'Dusk'",
        ),
        (
            "Tin Comet S02 (2005) 1080p/E05.mkv",
            "Tin Comet | 2005 | s2e5-5 | 1080p",
        ),
        (
            "Tin Comet S02E05 1080p/abc.mkv",
            "Tin Comet | s2e5-5 | 1080p",
        ),
        (
            "Tin Comet/S02E05-Dusk/abc.mkv",
            "Tin Comet | s2e5-5 | 'Dusk'",
        ),
    ]);
}

#[test]
fn folders_name_the_film() {
    check(&[
        ("Glass Harbour (1994)/gh-cd.mkv", "Glass Harbour | 1994"),
        (
            "Glass.Harbour.1994.1080p.BluRay-GROUP/gh.mkv",
            "Glass Harbour | 1994 | 1080p | BluRay | by GROUP",
        ),
        (
            "Glass Harbour 1994/glass_harbour.mkv",
            "glass harbour | 1994",
        ),
        // Not clearly one film: a loose year, a range, a season.
        ("Films 1994/Harbour.mkv", "Harbour"),
        ("Harbour Trilogy (1994-1999)/Harbour.mkv", "Harbour"),
        ("Tin Comet Season 1 (1994)/Harbour.mkv", "Harbour"),
        // The file's own year and tags win.
        (
            "Glass Harbour (1994)/Paper Moth (1971).mkv",
            "Paper Moth | 1971",
        ),
        (
            "Glass Harbour (1994) [720p] [x265] [GROUP]/Glass Harbour (1994) [1080p].mkv",
            "Glass Harbour | 1994 | 1080p | Hevc | by GROUP",
        ),
        (
            "Paper Moth [720p]/Glass Harbour (1994).mkv",
            "Glass Harbour | 1994",
        ),
        // Only the nearest four folders are read.
        (
            "Glass Harbour (1994)/CD1/CD1/CD1/a.mkv",
            "Glass Harbour | 1994 | part 1",
        ),
        ("Glass Harbour (1994)/CD1/CD1/CD1/CD1/a.mkv", "a | part 1"),
        ("Glass Harbour (1994)//a.mkv", "Glass Harbour | 1994"),
    ]);
}

#[test]
fn parts_of_a_film() {
    check(&[
        ("Glass Harbour CD1.avi", "Glass Harbour | part 1"),
        (
            "Glass.Harbour.1994.CD2.avi",
            "Glass Harbour | 1994 | part 2",
        ),
        (
            "Glass Harbour (1994) Disc 3.avi",
            "Glass Harbour | 1994 | part 3",
        ),
        ("Glass Harbour disk2.avi", "Glass Harbour | part 2"),
        (
            "Glass Harbour (1994) - part1.avi",
            "Glass Harbour | 1994 | part 1",
        ),
        (
            "Glass Harbour (1994) pt 2.avi",
            "Glass Harbour | 1994 | part 2",
        ),
        ("Glass Harbour Part 2.avi", "Glass Harbour Part 2"),
        (
            "Glass Harbour Part 2 (1994).avi",
            "Glass Harbour Part 2 | 1994",
        ),
        ("Glass Harbour (Part 2).avi", "Glass Harbour (Part 2)"),
        ("Glass Harbour CD0.avi", "Glass Harbour CD0"),
        ("Glass Harbour CD10.avi", "Glass Harbour CD10"),
        ("Glass Harbour CD.avi", "Glass Harbour CD"),
        ("Glass Harbour Disc Two.avi", "Glass Harbour Disc Two"),
        (
            "Glass Harbour (1994)/CD2/gh.avi",
            "Glass Harbour | 1994 | part 2",
        ),
        (
            "Glass Harbour (1994)/CD1.avi",
            "Glass Harbour | 1994 | part 1",
        ),
        ("Glass Harbour/CD1.avi", "Glass Harbour | part 1"),
        (
            "Glass Harbour (1994) CD1 CD2.avi",
            "Glass Harbour | 1994 | part 1",
        ),
        (
            "Tin Comet S01E02 Dusk Part 1.mkv",
            "Tin Comet | s1e2-2 | 'Dusk Part 1'",
        ),
    ]);
}

#[test]
fn samples_trailers_and_other_bonus_files() {
    check(&[
        (
            "Glass Harbour (1994)/Extras/Making Of.mkv",
            "Making Of | extra",
        ),
        (
            "Glass Harbour (1994)/Behind.The.Scenes/Making Of.mkv",
            "Making Of | extra",
        ),
        ("Glass Harbour (1994)/Sample/gh.mkv", "gh | extra"),
        ("Glass Harbour (1994)/sample.mkv", "sample | extra"),
        ("sample-gh.mkv", "sample-gh | extra"),
        (
            "Glass Harbour (1994)-trailer.mkv",
            "Glass Harbour | 1994 | extra",
        ),
        ("Glass Harbour-Trailer.mkv", "Glass Harbour | extra"),
        (
            "Glass.Harbour.1994.Trailer.mkv",
            "Glass Harbour | 1994 | extra",
        ),
        (
            "Glass.Harbour.1080p.x264-GROUP-sample.mkv",
            "Glass Harbour | extra | 1080p | H264",
        ),
        (
            "Tin Comet S01E02 1080p sample.mkv",
            "Tin Comet | s1e2-2 | extra | 1080p",
        ),
        (
            "Tin Comet S01E02 Dusk-trailer.mkv",
            "Tin Comet | s1e2-2 | 'Dusk' | extra",
        ),
        // Not bonus files.
        ("The Long Interview.mkv", "The Long Interview"),
        ("The Moth Sample (2019).mkv", "The Moth Sample | 2019"),
        ("Sample Moths (2019).mkv", "Sample Moths | 2019"),
        (
            "Tin Comet S01E02-Trailer.mkv",
            "Tin Comet | s1e2-2 | 'Trailer'",
        ),
        ("Samples/Season 1/S01E02.mkv", "Samples | s1e2-2"),
    ]);
}

#[test]
fn weak_tags_count_only_where_they_cannot_be_the_title() {
    check(&[
        ("Extended Web.mkv", "Extended Web"),
        ("The Extended Web (1994).mkv", "The Extended Web | 1994"),
        (
            "Glass.Harbour.Extended.Cut.1080p.mkv",
            "Glass Harbour | 1080p | Extended",
        ),
        (
            "Glass.Harbour.PROPER.Uncut.1080p.mkv",
            "Glass Harbour | 1080p | Uncut",
        ),
        ("Uncut.1080p.mkv", "Uncut | 1080p"),
        ("Glass Harbour (Uncut).mkv", "Glass Harbour | Uncut"),
        (
            "Glass Harbour (1994) Uncut.mkv",
            "Glass Harbour | 1994 | Uncut",
        ),
        (
            "Glass Harbour [Web] [Uncut Edges].mkv",
            "Glass Harbour | Web | Uncut",
        ),
        (
            "Glass Harbour 1994 [Dolby] Vision.mkv",
            "Glass Harbour | 1994 | by Dolby",
        ),
    ]);
}

#[test]
fn release_groups_and_checksums() {
    check(&[
        (
            "Glass.Harbour.1994-GROUP.mkv",
            "Glass Harbour | 1994 | by GROUP",
        ),
        (
            "Glass.Harbour.1994.x264-GROUP [1A2B3C4D].mkv",
            "Glass Harbour | 1994 | H264 | by GROUP | 1A2B3C4D",
        ),
        (
            "Glass.Harbour.1994.x264.GROUP.mkv",
            "Glass Harbour | 1994 | H264",
        ),
        (
            "Glass Harbour (1994) [1080p]-GROUP.mkv",
            "Glass Harbour | 1994 | 1080p | by GROUP",
        ),
        ("Glass Harbour (1994) - Tide.mkv", "Glass Harbour | 1994"),
        (
            "Glass.Harbour.1994.WEB-DL.mkv",
            "Glass Harbour | 1994 | Web",
        ),
        (
            "Glass.Harbour.1994.DTS-HD.mkv",
            "Glass Harbour | 1994 | DtsHd",
        ),
        (
            "[First] Glass Harbour (1994) [Last].mkv",
            "Glass Harbour | 1994 | by Last",
        ),
        (
            "[First] Glass Harbour (1994) [1080p].mkv",
            "Glass Harbour | 1994 | 1080p | by First",
        ),
        ("Glass Harbour (1994) (Note).mkv", "Glass Harbour | 1994"),
        ("Glass Harbour (1994) [].mkv", "Glass Harbour | 1994"),
        (
            "Glass Harbour (1994) [1a2b3c4d].mkv",
            "Glass Harbour | 1994 | 1A2B3C4D",
        ),
        (
            "Glass Harbour (1994) [1A2B3C4G].mkv",
            "Glass Harbour | 1994 | by 1A2B3C4G",
        ),
        (
            "Glass Harbour (1994) [1A2B3C].mkv",
            "Glass Harbour | 1994 | by 1A2B3C",
        ),
        (
            "Glass Harbour (1994) [1A2B3C4D Note].mkv",
            "Glass Harbour | 1994 | by 1A2B3C4D Note",
        ),
        (
            "Glass Harbour (1994) [Mixed (Up] Note.mkv",
            "Glass Harbour | 1994 | by Mixed (Up",
        ),
    ]);
}

#[test]
fn every_tag_is_read_after_a_year() {
    for (tags, expected) in [
        ("480p", "480p"),
        ("576i", "576p"),
        ("576p", "576p"),
        ("480i", "480p"),
        ("720p", "720p"),
        ("1280x720", "720p"),
        ("1080i", "1080p"),
        ("1440p", "1440p"),
        ("4K", "2160p"),
        ("UHD", "2160p"),
        ("3840x2160", "2160p"),
        ("4320p", "4320p"),
        ("Blu-ray", "BluRay"),
        ("BRRip", "BluRay"),
        ("BD", "BluRay"),
        ("BDRemux", "BluRay"),
        ("WEBDL", "Web"),
        ("WEB-Rip", "WebRip"),
        ("PDTV", "Tv"),
        ("DVDRip", "Dvd"),
        ("DVD-Rip", "Dvd"),
        ("DVD", "Dvd"),
        ("AVC", "H264"),
        ("H264", "H264"),
        ("HEVC", "Hevc"),
        ("H265", "Hevc"),
        ("AV1", "Av1"),
        ("VP9", "Vp9"),
        ("VC-1", "Vc1"),
        ("VC1", "Vc1"),
        ("MPEG2", "Mpeg2"),
        ("MPEG-2", "Mpeg2"),
        ("XviD", "Mpeg4"),
        ("DivX", "Mpeg4"),
        ("8bit", "8bit"),
        ("8-bit", "8bit"),
        ("10-bit", "10bit"),
        ("10bits", "10bit"),
        ("Hi10P", "10bit"),
        ("12bit", "12bit"),
        ("AC3", "Ac3"),
        ("AC-3", "Ac3"),
        ("DD2.0", "Ac3"),
        ("EAC3", "Eac3"),
        ("E-AC-3", "Eac3"),
        ("E-AC3", "Eac3"),
        ("DDP", "Eac3"),
        ("DD+5.1", "Eac3"),
        ("TrueHD.7.1.Atmos", "TrueHd"),
        ("DTS", "Dts"),
        ("DTS-HD.MA.5.1", "DtsHd"),
        ("DTS-X", "DtsHd"),
        ("DTSHD", "DtsHd"),
        ("FLAC", "Flac"),
        ("Opus", "Opus"),
        ("MP3", "Mp3"),
        ("LPCM", "Pcm"),
        ("PCM", "Pcm"),
        ("Extended.Edition", "Extended"),
        ("Extended.Cut", "Extended"),
        ("Extended", "Extended"),
        ("Director's.Cut", "DirectorsCut"),
        ("Director’s.Cut", "DirectorsCut"),
        ("Directors.Cut", "DirectorsCut"),
        ("Theatrical.Cut", "Theatrical"),
        ("Theatrical", "Theatrical"),
        ("Final.Cut", "FinalCut"),
        ("Uncut", "Uncut"),
        ("Unrated", "Unrated"),
        ("Remastered", "Remastered"),
        ("IMAX", "Imax"),
        ("Special.Edition", "Special"),
        ("Ultimate.Edition", "Ultimate"),
    ] {
        // The group shows that the whole tag was understood: a word left over would be the group instead.
        check(&[
            (
                &format!("Harbour.1994.{tags}-GROUP.mkv"),
                &format!("Harbour | 1994 | {expected} | by GROUP"),
            ),
            (
                &format!("Harbour (1994) [{tags}].mkv"),
                &format!("Harbour | 1994 | {expected}"),
            ),
        ]);
    }
}

#[test]
fn tags_that_are_known_but_not_reported() {
    for tag in [
        "REPACK",
        "PROPER",
        "INTERNAL",
        "LIMITED",
        "COMPLETE",
        "REMUX",
        "HDR",
        "HDR10",
        "HDR10+",
        "DV",
        "DoVi",
        "Dolby Vision",
        "HLG",
        "SDR",
        "Atmos",
        "Dual Audio",
        "Multi",
        "Subbed",
        "Dubbed",
        "5.1",
        "7.1",
        "2.0",
    ] {
        check(&[(&format!("Harbour (1994) [{tag}].mkv"), "Harbour | 1994")]);
    }
}

#[test]
fn only_a_channel_layout_keeps_its_dot() {
    check(&[
        (
            "Harbour.1994.AAC.5.1-GROUP.mkv",
            "Harbour | 1994 | Aac | by GROUP",
        ),
        ("Harbour.1994 [AAC5.1].mkv", "Harbour | 1994 | Aac"),
        ("Harbour.1994 [AAC5.4].mkv", "Harbour | 1994 | by AAC5.4"),
        ("Harbour.1994 [AAC15.1].mkv", "Harbour | 1994 | by AAC15.1"),
        ("Harbour.1994 [AAC5.10].mkv", "Harbour | 1994 | by AAC5.10"),
        ("Harbour.5.10.mkv", "Harbour 5 10"),
    ]);
}

#[test]
fn only_the_start_of_a_very_long_name_is_read() {
    let long = "a".repeat(MAX_NAME_BYTES - 5);
    check(&[
        (&format!("{long}.1994.mkv"), &format!("{long} | 1994")),
        (&format!("{long}b.1994.mkv"), &format!("{long}b 199")),
        (&format!("{long}é 1994 é.mkv"), &format!("{long}é 19")),
    ]);
}

#[test]
fn a_file_in_a_season_folder_is_no_film_named_like_the_show() {
    check(&[
        (
            "Tin Comet (2005)/Season 1/Tin Comet - Dusk.mkv",
            "Tin Comet - Dusk",
        ),
        ("Tin Comet (2005)/Season 1/dusk.mkv", "dusk"),
        ("Tin Comet (2005)/Season 1/Disc 1/dusk.mkv", "dusk | part 1"),
    ]);
}

#[test]
fn a_season_folder_makes_a_number_at_the_end_an_episode() {
    check(&[
        (
            "Glass Harbour/Season 01/Glass Harbour 01.mkv",
            "Glass Harbour | s1e1-1",
        ),
        (
            "Tin Comet/Season 1/[Group] Tin Comet 05 [1080p].mkv",
            "Tin Comet | s1e5-5 | 1080p | by Group",
        ),
        (
            "Tin Comet/Season 1/Tin Comet 05 - Dusk (1999).mkv",
            "Tin Comet | s1e5-5 | 'Dusk'",
        ),
        (
            "Tin Comet/Season 1/Tin Comet 05-06.mkv",
            "Tin Comet | s1e5-6",
        ),
        (
            "Tin Comet 22/Season 1/Tin Comet 22 - 05.mkv",
            "Tin Comet 22 | s1e5-5",
        ),
        ("Tin Comet/Season 1/Tin Comet 5.mkv", "Tin Comet 5"),
        (
            "Tin Comet/Season 1/Tin Comet 05 Moths.mkv",
            "Tin Comet 05 Moths",
        ),
        // The disc of a season is no part of an episode.
        (
            "Tin Comet/Season 1/Disc 2/01 - Dusk.mkv",
            "Tin Comet | s1e1-1 | 'Dusk'",
        ),
    ]);
}

#[test]
fn a_clear_episode_number_wins_over_a_number_at_the_start() {
    check(&[
        ("77/Season 1/77 - 05 - Dusk.mkv", "77 | s1e5-5 | 'Dusk'"),
        ("77/Season 1/77 E05.mkv", "77 | s1e5-5"),
        (
            "Tin Comet/Season 1/05 - 24 Moths.mkv",
            "Tin Comet | s1e5-5 | '24 Moths'",
        ),
    ]);
}

#[test]
fn a_year_after_the_episode_number_is_not_the_year_of_the_show() {
    check(&[
        (
            "Tin Comet (2005) S01E02 Dusk (1999).mkv",
            "Tin Comet | 2005 | s1e2-2 | 'Dusk'",
        ),
        (
            "Tin Comet (2005)/Season 1/Tin Comet S01E02 Dusk (1999).mkv",
            "Tin Comet | 2005 | s1e2-2 | 'Dusk'",
        ),
        ("Tin Comet S01E02 (1999).mkv", "Tin Comet | s1e2-2"),
    ]);
}

#[test]
fn a_number_after_a_season_must_stand_alone() {
    check(&[
        (
            "Tin Comet S01 - 2005 [1080p].mkv",
            "Tin Comet S01 | 2005 | 1080p",
        ),
        (
            "Tin Comet S01 - 2005 [1080p]/E02.mkv",
            "Tin Comet | 2005 | s1e2-2 | 1080p",
        ),
        (
            "Tin Comet S01 - 10 bit/E02.mkv",
            "Tin Comet | s1e2-2 | 10bit",
        ),
        (
            "Tin Comet S1 - 05-06 [720p].mkv",
            "Tin Comet | s1e5-6 | 720p",
        ),
        ("Tin Comet S1 - 05v2.mkv", "Tin Comet | s1e5-5"),
    ]);
}

#[test]
fn every_episode_of_a_chain_counts() {
    check(&[
        (
            "Tin Comet S01E01-E02-E03 Dusk.mkv",
            "Tin Comet | s1e1-3 | 'Dusk'",
        ),
        ("Tin Comet S01E01-02-03.mkv", "Tin Comet | s1e1-3"),
        ("Tin Comet 1x01-1x02.mkv", "Tin Comet | s1e1-2"),
        ("Tin Comet 1x01-2x02.mkv", "Tin Comet | s1e1-1 | '2x02'"),
    ]);
}

#[test]
fn a_bracket_at_the_start_can_be_the_title() {
    check(&[
        (
            "(700) Moths of Winter (2011).mkv",
            "(700) Moths of Winter | 2011",
        ),
        ("(700).2011.mkv", "(700) | 2011"),
        (
            "[Moth].2007.1080p.BluRay-GROUP.mkv",
            "Moth | 2007 | 1080p | BluRay | by GROUP",
        ),
        ("[Moth] 1080p.mkv", "Moth | 1080p"),
        ("[Group] 2013 (2008).mkv", "2013 | 2008 | by Group"),
        ("[1080p] 2013 BluRay.mkv", "2013 | 1080p | BluRay"),
        (
            "Tin Comet S01E02 (Dusk) Falls.mkv",
            "Tin Comet | s1e2-2 | '(Dusk) Falls'",
        ),
    ]);
}

#[test]
fn the_year_of_a_new_version_is_not_the_year_of_the_film() {
    check(&[
        (
            "Harbour.1982.Remastered.2007.1080p.mkv",
            "Harbour | 1982 | 1080p | Remastered",
        ),
        (
            "Harbour.1982.2007.Remaster.1080p.mkv",
            "Harbour | 1982 | 1080p | Remastered",
        ),
        (
            "Harbour 1982 (2007 Remaster).mkv",
            "Harbour | 1982 | Remastered",
        ),
        (
            "Harbour (1982) (2007 Remaster).mkv",
            "Harbour | 1982 | Remastered",
        ),
        (
            "Harbour.1982.Remastered.1080p.mkv",
            "Harbour | 1982 | 1080p | Remastered",
        ),
        (
            "Harbour (1982 Remastered).mkv",
            "Harbour | 1982 | Remastered",
        ),
        ("Harbour.1999.2017.1080p.mkv", "Harbour 1999 | 2017 | 1080p"),
        (
            "Harbour.Uncut.1982.1080p.mkv",
            "Harbour Uncut | 1982 | 1080p",
        ),
    ]);
}

#[test]
fn a_folder_with_the_same_episode_has_the_better_title() {
    check(&[
        (
            "Glass.Harbour.S01E03.1080p-GRP/grp-gh.s01e03.mkv",
            "Glass Harbour | s1e3-3 | 1080p | by GRP",
        ),
        (
            "Glass Harbour (2005) S01E03 Dusk/gh.s01e03.mkv",
            "Glass Harbour | 2005 | s1e3-3 | 'Dusk'",
        ),
        (
            "Glass Harbour S01E03/Tin Comet S01E04.mkv",
            "Tin Comet | s1e4-4",
        ),
        (
            "Glass Harbour S01E03 Dusk/gh.s01e03.dawn.mkv",
            "Glass Harbour | s1e3-3 | 'dawn'",
        ),
        ("S01E03/Tin Comet S01E03.mkv", "Tin Comet | s1e3-3"),
        ("Glass Harbour/Tin Comet E03.mkv", "Tin Comet | e3-3"),
    ]);
}

#[test]
fn a_film_folder_names_only_files_with_short_names() {
    check(&[
        ("Movies/Watched (2024)/Glass Harbour.mkv", "Glass Harbour"),
        (
            "Glass Harbour (1994)/grp-gh-1080p.mkv",
            "Glass Harbour | 1994 | 1080p",
        ),
        (
            "Glass Harbour (1994)/Glass.Harbour.mkv",
            "Glass Harbour | 1994",
        ),
    ]);
}

#[test]
fn no_part_of_a_very_long_name_escapes_the_limit() {
    let long = "_".repeat(3 * MAX_NAME_BYTES);
    assert_eq!(parse(&long).title.len(), MAX_NAME_BYTES);
    assert_eq!(parse(&format!("[{long}].mkv")).title.len(), 1);
    let brackets = "[a]".repeat(MAX_NAME_BYTES);
    assert_eq!(
        parse(&format!("{brackets}.mkv")).title.len(),
        MAX_NAME_BYTES
    );
}

#[test]
fn notes_that_are_no_checksum_and_no_group() {
    check(&[
        (
            "Harbour (1994) [+1A2B3C4].mkv",
            "Harbour | 1994 | by +1A2B3C4",
        ),
        ("Harbour (1994) [20240131].mkv", "Harbour | 1994"),
        ("Harbour (1994) [20241301].mkv", "Harbour | 1994 | 20241301"),
        ("Harbour (1994) [20240132].mkv", "Harbour | 1994 | 20240132"),
        ("Harbour (1994) [20240001].mkv", "Harbour | 1994 | 20240001"),
        ("Harbour (1994) [20241200].mkv", "Harbour | 1994 | 20241200"),
        ("Harbour (1994) [30240131].mkv", "Harbour | 1994 | 30240131"),
        ("Harbour (1994) [2024AB31].mkv", "Harbour | 1994 | 2024AB31"),
        ("Harbour (1994) [tmdbid-123].mkv", "Harbour | 1994"),
        (
            "Harbour (1994) [imdbid-tt0000001] [GROUP].mkv",
            "Harbour | 1994 | by GROUP",
        ),
        ("Harbour [tvdb-123].mkv", "Harbour"),
    ]);
}

#[test]
fn a_hyphenated_title_is_no_bonus_file() {
    check(&[
        ("Long-Interview.mkv", "Long-Interview"),
        ("Glass Harbour-Interview.mkv", "Glass Harbour | extra"),
        ("harbour-trailer.mkv", "harbour | extra"),
    ]);
}

#[test]
fn a_size_before_the_year_is_a_title() {
    check(&[
        ("12x34 (2012).mkv", "12x34 | 2012"),
        ("12x34.2012.1080p.mkv", "12x34 | 2012 | 1080p"),
        (
            "1x02 Dusk 1999.mkv",
            "1x02 Dusk 1999 | s1e2-2 | 'Dusk 1999'",
        ),
        ("Tin Comet 1x02 (1999).mkv", "Tin Comet | s1e2-2"),
    ]);
}

#[test]
fn an_en_dash_is_a_hyphen() {
    check(&[
        ("Tin Comet – 05 – Dusk.mkv", "Tin Comet | e5-5 | 'Dusk'"),
        ("Tin Comet–05.mkv", "Tin Comet–05"),
        ("Tin Comet S01E01–E02.mkv", "Tin Comet | s1e1-2"),
        ("Tin Comet S01E01–02.mkv", "Tin Comet | s1e1-2"),
        ("Glass Harbour–trailer.mkv", "Glass Harbour | extra"),
    ]);
}

#[test]
fn a_year_after_the_group_can_start_the_title() {
    check(&[
        (
            "[Group] 2012 Moths S01E05.mkv",
            "2012 Moths | s1e5-5 | by Group",
        ),
        (
            "[Group] 1985 Harbour - 05 [1080p].mkv",
            "1985 Harbour | e5-5 | 1080p | by Group",
        ),
        ("[Moth].2007.mkv", "Moth | 2007"),
    ]);
}

#[test]
fn a_number_at_the_start_wins_in_a_season_folder_unless_the_show_starts_with_it() {
    check(&[
        (
            "Tin Comet/Season 1/01 - 02 - Dusk.mkv",
            "Tin Comet | s1e1-1 | '02 - Dusk'",
        ),
        (
            "Tin Comet/Season 1/05 - 24.mkv",
            "Tin Comet | s1e5-5 | '24'",
        ),
        (
            "Tin Comet/Season 1/05 - Episode 12.mkv",
            "Tin Comet | s1e5-5 | 'Episode 12'",
        ),
        (
            "Tin Comet/Season 1/05 - Dusk E10.mkv",
            "Tin Comet | s1e5-5 | 'Dusk E10'",
        ),
        ("Season 1/05 - 24.mkv", "05 - 24 | s1e5-5 | '24'"),
        ("77/Season 1/77 05.mkv", "77 | s1e5-5"),
        ("24 Moths/Season 1/24 Moths - 05.mkv", "24 Moths | s1e5-5"),
        (
            "24 Moths/Season 1/24 - Dusk.mkv",
            "24 Moths | s1e24-24 | 'Dusk'",
        ),
        ("77/Season 1/77 - Dusk.mkv", "77 - Dusk"),
        ("Tin Comet/Season 1/1015.mkv", "Tin Comet | s1e1015-1015"),
    ]);
}

#[test]
fn an_episode_title_may_follow_the_number_after_a_season() {
    check(&[
        (
            "Tin Comet S02 - 05 Dusk Falls [1080p].mkv",
            "Tin Comet | s2e5-5 | 'Dusk Falls' | 1080p",
        ),
        ("Tin Comet S2 - 05 END.mkv", "Tin Comet | s2e5-5 | 'END'"),
        ("Tin Comet S01 - 5.mkv", "Tin Comet | s1e5-5"),
        ("Tin Comet S01 - [05].mkv", "Tin Comet S01 | by 05"),
    ]);
}

#[test]
fn a_remaster_outside_the_bracket_does_not_take_its_year() {
    check(&[(
        "Harbour 2013 (2008) Remastered.mkv",
        "Harbour 2013 | 2008 | Remastered",
    )]);
}

#[test]
fn a_version_named_after_its_film_folder_gets_the_year() {
    check(&[
        (
            "Glass Harbour (1994)/Glass Harbour - Uncut.mkv",
            "Glass Harbour | 1994 | Uncut",
        ),
        (
            "Glass Harbour (1994)/Glass Harbour - 4K.mkv",
            "Glass Harbour | 1994 | 2160p",
        ),
        (
            "Glass Harbour (1994)/Glass Harbour Directors Cut.mkv",
            "Glass Harbour | 1994 | DirectorsCut",
        ),
        (
            "Glass Harbour (1994)/Glass Harbour - Part 1.mkv",
            "Glass Harbour | 1994 | part 1",
        ),
        (
            "Glass Harbour Moths (1994)/[Group] Glass Harbour Moths - Uncut.mkv",
            "Glass Harbour Moths | 1994 | Uncut | by Group",
        ),
        (
            "Glass Harbour (1994)/Extended Cut.mkv",
            "Glass Harbour | 1994 | Extended",
        ),
        // Another film: other words, its own year, or a folder of several films or of a show.
        (
            "Glass Harbour (1994)/Glass Harbour Uncut Moths.mkv",
            "Glass Harbour Uncut Moths",
        ),
        (
            "Glass Harbour (1994)/Glass Harbour Part 2 (1997).mkv",
            "Glass Harbour Part 2 | 1997",
        ),
        (
            "Glass Harbour/Glass Harbour Part 2.mkv",
            "Glass Harbour Part 2",
        ),
        (
            "Tin Comet (2005)/Season 1/Tin Comet Uncut.mkv",
            "Tin Comet Uncut",
        ),
        (
            "Glass Harbour S01E02/Glass Harbour Uncut.mkv",
            "Glass Harbour Uncut",
        ),
    ]);
}

#[test]
fn a_season_folder_holds_no_film_with_a_size_for_a_name() {
    check(&[("Tin Comet/Season 1/1x05 (2006).mkv", "Tin Comet | s1e5-5")]);
}
