//! Property tests of the file name parser.

use koma_library::name::{Episodes, parse};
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

proptest! {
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
