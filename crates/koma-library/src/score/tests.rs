use super::{Candidate, Decision, Kind, decide, score};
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
        ("Harbour VI", "Harbour VI"),
        ("Area51", "Area 51"),
        ("9/11", "9-11"),
        // Known: only signs, spaces or accents tell these apart.
        ("Harbour?", "Harbour!"),
        ("An Other Moth", "Another Moth"),
        ("Résumé", "Resume"),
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
fn an_article_on_one_side_only_loses_points() {
    for (name, candidate) in [
        ("Glass Harbour", "The Glass Harbour"),
        ("The Glass Harbour", "Glass Harbour"),
        ("Moth, The", "Moth"),
    ] {
        assert_eq!(titles(name, candidate), 98, "{name} / {candidate}");
    }
}

#[test]
fn different_titles_score_nothing() {
    let long = "z".repeat(300);
    let (long_a, long_b) = (format!("{long}a"), format!("{long}b"));
    for (name, candidate) in [
        ("Moth", "Dusk"),
        // One letter, however long the title is.
        ("The Long Harbour of Glass", "The Song Harbour of Glass"),
        ("Glass Harbours of Winter", "Glass Harbour of Winter"),
        (&long_a, &long_b),
        // "A" and "An" can be a letter or a part of the name.
        ("A.I.", "I"),
        ("A-10", "10"),
        ("A-Team", "Team"),
        ("A Harbour", "Harbour"),
        ("Harbour", "An Harbour"),
        // Two articles are two titles.
        ("A Moth", "The Moth"),
        ("Moth, A", "The Moth"),
        ("The", "A"),
        ("The", "Moth"),
        ("Harbour, Moth", "Moth Harbour"),
        // Sequels.
        ("Harbour 2", "Harbour 3"),
        ("Harbour II", "Harbour III"),
        ("Harbour", "Harbour 2"),
        ("Harbour Part Two", "Harbour Part Three"),
        ("Harbour Part Two", "Harbour Part 2"),
        ("Harbour V", "Harbour IV"),
        // A name as well as a number.
        ("Vi", "6"),
        ("Harbour VI", "Harbour 6"),
        // The same digits in other numbers.
        ("9-11", "911"),
        ("Harbour 1 2", "Harbour 12"),
        ("The Harbour 1 2", "Harbour 12"),
        ("Harbour 1 21", "Harbour 12 1"),
        ("Harbour I I", "Harbour II"),
        // Digits in other forms and scripts.
        ("Harbour²", "Harbour 2"),
        ("Harbour ２", "Harbour 2"),
        ("Harbour २", "Harbour 2"),
        // Vowels of other scripts are no accents.
        ("घाट", "घट"),
        ("???", "!!!"),
        ("", "Moth"),
        ("Moth", ""),
        ("", ""),
    ] {
        assert_eq!(titles(name, candidate), 0, "{name} / {candidate}");
    }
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
        // One wrong letter, and an article that differs.
        (
            film_file("The Long Harbour of Glass", 1994),
            vec![film("The Song Harbour of Glass", 1994)],
        ),
        (film_file("A Moth", 1994), vec![film("The Moth", 1994)]),
        (film_file("Moth", None), vec![show("The Moth", 1994)]),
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
