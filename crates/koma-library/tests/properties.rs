//! Property tests of the file name parser and the scoring.

use koma_library::name::{Episodes, ParsedName, parse};
use koma_library::score::{Candidate, Decision, Kind, decide, score};
use proptest::prelude::*;

/// A title of one to four words that are no tags.
fn title() -> impl Strategy<Value = Vec<String>> {
    prop::collection::vec("Zo[a-z]{1,6}", 1..=4)
}

/// The space, dot or underscore between the words of a name.
fn separator() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![" ", ".", "_"])
}

/// Text made of the pieces that the parser looks for, so that they meet in every order.
fn pieces() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "S01", "E02", "S1E2", "1x02", "-", " - ", ".", " ", "_", "/", "(", ")", "[", "]", "{", "}",
        "1994", "2049", "05", "5", "1", "v2", "x", "CD1", "Part", "Season", "Episode", "sample",
        "trailer", "Extras/", "1080p", "WEB", "DL", "AAC5.1", "DTS", "HD", "Extended", "Cut",
        "1A2B3C4D", "Zorin", "é", "玻", ".mkv",
    ]);
    prop::collection::vec(piece, 0..24).prop_map(|pieces| pieces.concat())
}

/// What holds for every path.
fn check_any(path: &str) -> Result<(), TestCaseError> {
    let name = parse(path);
    let file = path.rsplit('/').next().unwrap_or_default();
    prop_assert!(file.is_empty() || !name.title.is_empty());
    prop_assert!(name.year.is_none_or(|year| (1888..2040).contains(&year)));
    prop_assert!(name.part.is_none_or(|part| (1..=9).contains(&part)));
    prop_assert!(
        name.episodes
            .is_none_or(|episodes| episodes.first <= episodes.last)
    );
    prop_assert!(name.episode_title.is_none_or(|title| !title.is_empty()));
    Ok(())
}

fn film(title: &str, year: Option<u16>) -> Candidate {
    Candidate {
        title: title.to_owned(),
        original_title: None,
        year,
        kind: Kind::Film,
    }
}

fn film_name(title: &str, year: Option<u16>) -> ParsedName {
    ParsedName {
        title: title.to_owned(),
        year,
        ..ParsedName::default()
    }
}

proptest! {
    #[test]
    fn any_two_titles_score_the_same_both_ways(
        a in any::<String>(),
        b in any::<String>(),
        year in any::<Option<u16>>(),
        other in any::<Option<u16>>(),
    ) {
        let one = score(&film_name(&a, year), &film(&b, other));
        prop_assert!(one <= 100);
        prop_assert_eq!(one, score(&film_name(&b, other), &film(&a, year)));
    }

    #[test]
    fn a_film_is_found_among_other_years(title in title(), year in 1900u16..2030) {
        let name = parse(&format!("{}.{year}.1080p.mkv", title.join(".")));
        let title = title.join(" ");
        let results = [year - 1, year + 2, year, year + 1].map(|year| film(&title, Some(year)));
        prop_assert_eq!(decide(&name, &results), Decision::Accepted(2));
        prop_assert_eq!(decide(&name, &results[..2]), Decision::Accepted(0));
        prop_assert_eq!(decide(&name, &results[1..2]), Decision::NeedsReview);
    }

    #[test]
    fn titles_with_different_numbers_are_never_accepted(
        title in title(),
        a in prop::collection::vec(0u16..200, 0..4),
        mut b in prop::collection::vec(0u16..200, 0..4),
        separator in prop::sample::select(vec![" ", "-", ".", ": "]),
        year in any::<Option<u16>>(),
    ) {
        if a == b {
            b.push(0);
        }
        let titled = |numbers: &[u16]| {
            let numbers: Vec<String> = numbers.iter().map(u16::to_string).collect();
            format!("{} {}", title.join(" "), numbers.join(separator))
        };
        let results = [film(&titled(&b), year)];
        prop_assert_eq!(decide(&film_name(&titled(&a), year), &results), Decision::NeedsReview);
    }

    #[test]
    fn the_same_digits_in_other_numbers_are_never_accepted(
        title in title(),
        digits in "[0-9]{2,6}",
        a in 0usize..6,
        further in 0usize..5,
    ) {
        // A cut at 0 leaves the number whole.
        let a = a % digits.len();
        let b = (a + 1 + further % (digits.len() - 1)) % digits.len();
        let titled = |cut: usize| format!("{} {} {}", title.join(" "), &digits[..cut], &digits[cut..]);
        let results = [film(&titled(b), None)];
        prop_assert_eq!(decide(&film_name(&titled(a), None), &results), Decision::NeedsReview);
    }

    #[test]
    fn any_text_is_read_without_a_panic(path in any::<String>()) {
        check_any(&path)?;
    }

    #[test]
    fn known_pieces_in_any_order_are_read_without_a_panic(path in pieces()) {
        check_any(&path)?;
    }

    #[test]
    fn a_film_is_read_back(
        title in title(),
        separator in separator(),
        year in 1888u16..2040,
        height in prop::sample::select(vec![480u16, 576, 720, 1080, 2160]),
    ) {
        let words = title.join(separator);
        let name = parse(&format!("{words}{separator}{year}{separator}{height}p{separator}BluRay-GROUP.mkv"));
        prop_assert_eq!(name.title, title.join(" "));
        prop_assert_eq!(name.year, Some(year));
        prop_assert_eq!(name.tags.resolution, Some(height));
        prop_assert_eq!(name.tags.group.as_deref(), Some("GROUP"));
        prop_assert_eq!(name.episodes, None);
    }

    #[test]
    fn an_episode_is_read_back(
        title in title(),
        episode_title in title(),
        separator in separator(),
        season in 0u16..100,
        first in 0u16..1000,
        more in 0u16..5,
    ) {
        let last = first + more;
        let words = title.join(separator);
        let ending = if more == 0 { String::new() } else { format!("-E{last:02}") };
        let after = episode_title.join(separator);
        let name = parse(&format!("{words}{separator}S{season:02}E{first:02}{ending}{separator}{after}.mkv"));
        prop_assert_eq!(name.title, title.join(" "));
        prop_assert_eq!(name.episodes, Some(Episodes { season: Some(season), first, last }));
        prop_assert_eq!(name.episode_title, Some(episode_title.join(" ")));
    }
}
