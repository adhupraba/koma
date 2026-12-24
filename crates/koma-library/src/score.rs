//! The matcher's scoring: which search result is the film or show that a file's name means. Pure, no IO
//! (docs/superpowers/specs/2026-12-24-match-scoring-design.md).

#[cfg(test)]
mod tests;

use crate::name::ParsedName;
use crate::title::plain;

// Every number here is a [Call], to be tuned on real answers in step 9. A score starts at how alike the titles are, from
// 0 to 100, and loses the points below.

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
/// The titles have different numbers, as those of a film and its sequel.
const NUMBER: usize = 40;
/// One is a film and the other a show.
const KIND: usize = 40;

/// The articles that a title is also found without. Only English ones: "die" is one in German.
const ARTICLES: &[&str] = &["the", "a", "an"];

/// Roman numbers that are no words or initials of a title, as `i`, `v` and `x` can be.
const ROMAN: &[(&str, &str)] = &[
    ("ii", "2"),
    ("iii", "3"),
    ("iv", "4"),
    ("vi", "6"),
    ("vii", "7"),
    ("viii", "8"),
    ("ix", "9"),
];

/// The most characters of a title that are compared, because the time grows with the square of it.
const MAX_CHARS: usize = 200;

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

/// Decides between `candidates`, the different results of a search for `name`, in any order.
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

/// How alike two titles are, from 0 to 100.
fn title_score(a: &str, b: &str) -> usize {
    let (a, b) = (words(a), words(b));
    let bare = alike(without_article(&a), without_article(&b));
    alike(&a, &b).max(bare.saturating_sub(ARTICLE))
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

fn without_article(words: &[String]) -> &[String] {
    match words {
        [first, rest @ ..] if !rest.is_empty() && ARTICLES.contains(&first.as_str()) => rest,
        _ => words,
    }
}

/// How much of the longer text stays when one is changed into the other, from 0 to 100. Spaces do not count, so
/// "Spinner-Moth" is "Spinnermoth".
fn alike(a: &[String], b: &[String]) -> usize {
    let chars = |words: &[String]| -> Vec<char> {
        words
            .iter()
            .flat_map(|word| word.chars())
            .take(MAX_CHARS)
            .collect()
    };
    let (a, b) = (chars(a), chars(b));
    let longest = a.len().max(b.len());
    let same = longest - distance(&a, &b);
    let alike = (100 * same).checked_div(longest).unwrap_or(0);
    let digits =
        |text: &[char]| -> Vec<char> { text.iter().copied().filter(|c| c.is_numeric()).collect() };
    if digits(&a) == digits(&b) {
        alike
    } else {
        alike.saturating_sub(NUMBER)
    }
}

/// How many characters must be added, removed or replaced to turn `a` into `b` (Levenshtein).
fn distance(a: &[char], b: &[char]) -> usize {
    // The distances from the part of `a` read so far to every start of `b`.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = i;
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let replaced = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = replaced.min(row[j].min(diagonal) + 1);
        }
    }
    row[b.len()]
}
