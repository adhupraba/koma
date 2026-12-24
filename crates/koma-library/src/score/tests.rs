use super::{Candidate, Decision, Kind, MAX_CHARS, decide, score};
use crate::name::{Episodes, ParsedName};

fn film(title: &str, year: impl Into<Option<u16>>) -> Candidate {
    Candidate {
        title: title.to_owned(),
        original_title: None,
        year: year.into(),
        kind: Kind::Film,
    }
}

fn show(title: &str, year: impl Into<Option<u16>>) -> Candidate {
    Candidate {
        kind: Kind::Show,
        ..film(title, year)
    }
}

fn film_file(title: &str, year: impl Into<Option<u16>>) -> ParsedName {
    ParsedName {
        title: title.to_owned(),
        year: year.into(),
        ..ParsedName::default()
    }
}

fn episode_file(title: &str, year: impl Into<Option<u16>>) -> ParsedName {
    ParsedName {
        episodes: Some(Episodes {
            season: Some(1),
            first: 2,
            last: 2,
        }),
        ..film_file(title, year)
    }
}

/// The score of two titles with the same year.
fn titles(name: &str, candidate: &str) -> usize {
    score(&film_file(name, 1994), &film(candidate, 1994))
}

#[test]
fn spellings_of_one_title_are_the_same() {
    for (name, candidate) in [
        ("glass harbour", "Glass Harbour"),
        ("Zoes Harbour", "Zoé's Harbour"),
        ("Spinner Moth", "Spinner-Moth"),
        ("Spinnermoth", "Spinner-Moth"),
        ("Tin and Comet", "Tin & Comet"),
        ("Tin&Comet", "Tin & Comet"),
        ("Harbour The Dusk", "Harbour: The Dusk"),
        ("Harbour, The", "The Harbour"),
        ("The Harbour", "Harbour, The"),
        ("The Tin and Comet", "Tin & Comet, The"),
        ("Harbour II", "Harbour 2"),
        ("Harbour iii", "Harbour 3"),
        ("Harbour IV", "Harbour 4"),
        ("Harbour VI", "Harbour 6"),
        ("Harbour VII", "Harbour 7"),
        ("Harbour VIII", "Harbour 8"),
        ("Harbour IX", "Harbour 9"),
        ("カ\u{3099}ラスの港", "ガラスの港"),
        ("玻璃港 第2部", "玻璃港：第2部"),
        ("???", "???"),
        ("The", "The"),
    ] {
        assert_eq!(titles(name, candidate), 100, "{name} / {candidate}");
    }
}

#[test]
fn different_titles_lose_points() {
    for (name, candidate, expected) in [
        // One of ten letters is missing, added or replaced.
        ("abcdefghi", "abcdefghij", 90),
        ("abcdefghij", "abcdefghi", 90),
        ("bcdefghijk", "abcdefghijk", 90),
        ("abcdefghij", "abcdexghij", 90),
        ("abcdefghij", "badcefghij", 70),
        ("kitten", "sitting", 57),
        ("Moth", "Dusk", 0),
        // An article on one side only.
        ("Glass Harbour", "The Glass Harbour", 98),
        ("An Harbour", "Harbour", 98),
        ("A Harbour", "The Harbour", 98),
        ("The", "Moth", 25),
        ("Harbour, Moth", "Moth Harbour", 27),
        // Sequels.
        ("Harbour 2", "Harbour 3", 47),
        ("Harbour II", "Harbour III", 47),
        ("Harbour", "Harbour 2", 47),
        // Vowels of other scripts are no accents.
        ("घाट", "घट", 66),
        ("", "Moth", 0),
        ("Moth", "", 0),
        ("", "", 0),
    ] {
        assert_eq!(titles(name, candidate), expected, "{name} / {candidate}");
    }
}

#[test]
fn only_the_start_of_a_long_title_is_compared() {
    let same = "z".repeat(MAX_CHARS);
    assert_eq!(titles(&format!("{same}a"), &format!("{same}b")), 100);
    let nearly = "z".repeat(MAX_CHARS - 1);
    assert_eq!(titles(&format!("{nearly}a"), &format!("{nearly}b")), 99);
}

#[test]
fn the_better_of_the_two_titles_counts() {
    let candidate = Candidate {
        original_title: Some("Le Port de Verre".to_owned()),
        ..film("Glass Harbour", 1994)
    };
    for title in ["Glass Harbour", "Le port de verre"] {
        assert_eq!(score(&film_file(title, 1994), &candidate), 100, "{title}");
    }
}

#[test]
fn years_and_kinds_that_differ_lose_points() {
    let harbour = "Harbour";
    for (name, candidate, expected) in [
        (film_file(harbour, 1994), film(harbour, 1993), 97),
        (film_file(harbour, 1994), film(harbour, 1995), 97),
        (film_file(harbour, 1994), film(harbour, 1996), 60),
        (film_file(harbour, 1994), film(harbour, None), 96),
        (film_file(harbour, None), film(harbour, 1994), 96),
        (film_file(harbour, None), film(harbour, None), 96),
        (film_file(harbour, 1994), show(harbour, 1994), 60),
        (episode_file(harbour, 1994), film(harbour, 1994), 60),
        (episode_file(harbour, 1994), show(harbour, 1994), 100),
        (film_file(harbour, 1994), show(harbour, 1996), 20),
        (film_file("Moth", 1994), show("Dusk", 1996), 0),
    ] {
        assert_eq!(score(&name, &candidate), expected, "{name:?} {candidate:?}");
    }
}

#[test]
fn a_clear_result_is_accepted_wherever_it_stands() {
    let harbour = film("Harbour", 1994);
    for (name, candidates, expected) in [
        (film_file("Harbour", 1994), vec![harbour.clone()], 0),
        (
            film_file("Harbour", 1994),
            vec![film("Harbour", 1961), harbour.clone(), film("Moth", 1994)],
            1,
        ),
        // The exact year beats the one next to it.
        (
            film_file("Harbour", 1994),
            vec![film("Harbour", 1995), harbour.clone()],
            1,
        ),
        (
            film_file("Harbour", 1994),
            vec![show("Harbour", 1994), harbour.clone()],
            1,
        ),
        // The lowest score that is accepted: no year and no article.
        (
            film_file("Harbour", None),
            vec![film("The Harbour", 1994)],
            0,
        ),
        (
            episode_file("Tin Comet", None),
            vec![film("Tin Comet", 1994), show("Tin Comet", 2005)],
            1,
        ),
    ] {
        assert_eq!(
            decide(&name, &candidates),
            Decision::Accepted(expected),
            "{name:?}"
        );
    }
}

#[test]
fn an_unclear_result_needs_review() {
    for (name, candidates) in [
        (film_file("Harbour", 1994), vec![]),
        // Another year, another kind, a sequel, a shorter title.
        (film_file("Harbour", 1994), vec![film("Harbour", 1961)]),
        (film_file("Harbour", 1994), vec![show("Harbour", 1994)]),
        (film_file("Harbour 2", None), vec![film("Harbour", 1994)]),
        (
            film_file("Harbour", 1994),
            vec![film("Harbour: Dusk", 1994)],
        ),
        // One point too few: the year next to it and one of 26 letters.
        (
            film_file("abcdefghijklmnopqrstuvwxyz", 1994),
            vec![film("abcdefghijklmnopqrstuvwxy", 1995)],
        ),
        // Two results that are about as good.
        (
            film_file("Harbour", None),
            vec![film("Harbour", 1961), film("Harbour", 1994)],
        ),
        (
            film_file("Harbour", 1994),
            vec![film("Harbour", 1993), film("Harbour", 1995)],
        ),
        (
            film_file("Harbour", 1994),
            vec![film("Harbour", 1994), film("The Harbour", 1994)],
        ),
        (film_file("", None), vec![film("Harbour", 1994)]),
    ] {
        assert_eq!(
            decide(&name, &candidates),
            Decision::NeedsReview,
            "{name:?}"
        );
    }
}
