//! The matcher's scoring: which search result is the film or show that a file's name means. Pure, no IO
//! (docs/superpowers/specs/2026-12-24-match-scoring-design.md).

#[cfg(test)]
mod tests;

use crate::name::ParsedName;
use crate::title::plain;

// Every number here is a [Call], to be tuned on real answers in step 9. Equal titles start at 100 and lose the points
// below; different titles score nothing, because a wrong match is worse than a question.

/// The least score that is accepted without asking.
const ACCEPT: usize = 94;
/// How far the best result must be ahead of the next one.
const LEAD: usize = 3;
/// Only one of the titles starts with an article.
const ARTICLE: usize = 2;
/// The years are next to each other, as those of a festival and of the release in cinemas can be.
const YEAR_NEAR: usize = 3;
/// The name or the result has no year.
const YEAR_UNKNOWN: usize = 4;
/// The years are further apart.
const YEAR_OTHER: usize = 40;
/// One is a film and the other a show.
const KIND: usize = 40;

/// The articles that a title is also found without. Only English ones: "die" is one in German.
const ARTICLES: &[&str] = &["the", "a", "an"];

/// Roman numbers that are read as digits. `i`, `v`, `vi` and `x` can be words, names or initials.
const ROMAN: &[(&str, &str)] = &[
    ("ii", "2"),
    ("iii", "3"),
    ("iv", "4"),
    ("vii", "7"),
    ("viii", "8"),
    ("ix", "9"),
];

/// Whether a search result is a film or a show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A film.
    Film,
    /// A show.
    Show,
}

/// A search result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The title in the language of the search.
    pub title: String,
    /// The title in the language it was made in.
    pub original_title: Option<String>,
    /// The year of the film, or the first year of the show.
    pub year: Option<u16>,
    /// Whether it is a film or a show.
    pub kind: Kind,
}

/// What the scores say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The result at this place in the list is the one.
    Accepted(usize),
    /// No result is good enough, or two are about as good.
    NeedsReview,
}

/// Decides between `candidates`, the results of a search for `name`, in any order.
///
/// The caller leaves out bonus files ([`ParsedName::extra`]), gives each film or show once, and gives all results: a second
/// film with the same title can only be seen when it is in the list.
///
/// ```
/// use koma_library::name::parse;
/// use koma_library::score::{Candidate, Decision, Kind, decide};
///
/// let film = |year| Candidate {
///     title: "Glass Harbour".to_owned(),
///     original_title: None,
///     year: Some(year),
///     kind: Kind::Film,
/// };
/// let name = parse("Glass.Harbour.1994.1080p.mkv");
/// assert_eq!(decide(&name, &[film(1961), film(1994)]), Decision::Accepted(1));
/// assert_eq!(decide(&name, &[film(1961)]), Decision::NeedsReview);
/// ```
#[must_use]
pub fn decide(name: &ParsedName, candidates: &[Candidate]) -> Decision {
    let mut scores: Vec<(usize, usize)> = candidates
        .iter()
        .enumerate()
        .map(|(at, candidate)| (score(name, candidate), at))
        .collect();
    scores.sort_unstable_by(|a, b| b.cmp(a));
    let next = scores.get(1).map_or(0, |&(score, _)| score);
    match scores.first() {
        Some(&(best, at)) if best >= ACCEPT && best >= next + LEAD => Decision::Accepted(at),
        _ => Decision::NeedsReview,
    }
}

/// How well `candidate` fits `name`, from 0 to 100.
#[must_use]
pub fn score(name: &ParsedName, candidate: &Candidate) -> usize {
    let original = candidate.original_title.as_deref().unwrap_or_default();
    let title = title_score(&name.title, &candidate.title).max(title_score(&name.title, original));
    let year = match (name.year, candidate.year) {
        (Some(a), Some(b)) => match a.abs_diff(b) {
            0 => 0,
            1 => YEAR_NEAR,
            _ => YEAR_OTHER,
        },
        _ => YEAR_UNKNOWN,
    };
    let kind = if name.episodes.is_some() {
        Kind::Show
    } else {
        Kind::Film
    };
    let kind = if kind == candidate.kind { 0 } else { KIND };
    title.saturating_sub(year + kind)
}

/// 100 for equal titles, a little less when only one of them has an article, and 0 for different ones.
fn title_score(a: &str, b: &str) -> usize {
    let (a, b) = (words(a), words(b));
    if same(&a, &b) {
        return 100;
    }
    let same_but_article = match (without_article(&a), without_article(&b)) {
        (Some(a), None) => same(a, &b),
        (None, Some(b)) => same(&a, b),
        // Two articles that differ make two titles: "A Moth" is not "The Moth".
        _ => false,
    };
    if same_but_article { 100 - ARTICLE } else { 0 }
}

/// The words of the plain title, with `&` as "and", numbers in digits and the article of "Harbour, The" in front.
fn words(title: &str) -> Vec<String> {
    let title = title.replace('&', " and ");
    let title = match title.rsplit_once(',') {
        Some((rest, last)) if ARTICLES.contains(&plain(last).as_str()) => format!("{last} {rest}"),
        _ => title,
    };
    plain(&title)
        .split_whitespace()
        .map(|word| {
            let number = ROMAN.iter().find(|(roman, _)| *roman == word);
            number.map_or(word, |(_, digits)| digits).to_owned()
        })
        .collect()
}

/// The words after the article, if there is one with words after it.
fn without_article(words: &[String]) -> Option<&[String]> {
    match words {
        [first, rest @ ..] if !rest.is_empty() && ARTICLES.contains(&first.as_str()) => Some(rest),
        _ => None,
    }
}

/// Whether two titles have the same text and the same numbers. Spaces do not count, so "Spinner-Moth" is "Spinnermoth",
/// but they do between digits: "9-11" is not "911".
fn same(a: &[String], b: &[String]) -> bool {
    !a.is_empty() && a.concat() == b.concat() && numbers(a) == numbers(b)
}

fn numbers(words: &[String]) -> Vec<&str> {
    words
        .iter()
        .flat_map(|word| word.split(|c: char| !c.is_numeric()))
        .filter(|number| !number.is_empty())
        .collect()
}
