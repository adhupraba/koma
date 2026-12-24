//! Reads one file or folder name on its own.

use std::ops::Range;

use super::tags::tag_at;
use super::token::{Bracket, Token, tokenize};
use super::{Episodes, MAX_NAME_BYTES, ParsedName};

/// The years a name can mean. Later numbers belong to the title.
const YEARS: Range<u16> = 1888..2040;

/// Words that mark a bonus file at the end of its name.
const EXTRA_WORDS: &[&str] = &[
    "sample",
    "trailer",
    "featurette",
    "behindthescenes",
    "deleted",
    "interview",
];

/// What the name belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// A file.
    File,
    /// A file directly in the folder of a season, where a number at the start is an episode.
    SeasonFile,
    /// A folder, which may name a season without an episode.
    Folder,
}

/// What one name says.
#[derive(Clone, Debug)]
pub(super) struct Name {
    /// The title is empty when the name has none.
    pub(super) parsed: ParsedName,
    /// The season, also of a folder without an episode number.
    pub(super) season: Option<u16>,
    /// Whether the year stands in brackets or before a tag, so that it is no part of the title.
    clear_year: bool,
}

impl Name {
    /// Whether a folder with this name is about one film or one episode.
    pub(super) fn is_clear(&self) -> bool {
        self.parsed.episodes.is_some() || (self.season.is_none() && self.clear_year)
    }
}

/// Reads `name`, a file name without its extension or a folder name.
pub(super) fn read(name: &str, place: Place) -> Name {
    let name = &name[..name.floor_char_boundary(MAX_NAME_BYTES)];
    let tokens = &tokenize(name)[..];
    let count = tokens.len();
    let start = tokens
        .iter()
        .position(|token| token.bracket.is_none())
        .unwrap_or(count);

    let marker = find_marker(tokens, start, place);
    let marker_words = marker.as_ref().map_or(count..count, |m| m.words.clone());
    let year = find_year(tokens, start, marker_words.start);
    let least = if part_at(&tokens[start..]).is_some() {
        start
    } else {
        start + 1
    };
    let mut title = start..run_end(tokens, least).min(marker_words.start);
    if let Some(year) = year.as_ref().filter(|year| year.at >= start) {
        title.end = title.end.min(year.at);
    }
    let episodes = marker.as_ref().and_then(|m| m.episodes);
    let mut episode_title = count..count;
    if episodes.is_some() {
        episode_title = marker_words.end..run_end(tokens, marker_words.end);
    }

    let body_end = if episodes.is_some() {
        episode_title.end
    } else {
        title.end
    };
    let extra_word = extra_word(tokens, marker_words.end, body_end);
    if let Some(at) = extra_word {
        title.end = title.end.min(at.max(least));
        episode_title.end = episode_title.end.min(at);
    }

    let mut parsed = ParsedName {
        title: text(name, tokens, title.clone()),
        year: year.as_ref().map(|year| year.value),
        episodes,
        episode_title: Some(text(name, tokens, episode_title.clone()))
            .filter(|title| !title.is_empty()),
        extra: extra_word.is_some() || starts_as_sample(tokens),
        ..ParsedName::default()
    };

    let mut known: Vec<bool> = (0..count)
        .map(|at| {
            title.contains(&at)
                || marker_words.contains(&at)
                || episode_title.contains(&at)
                || extra_word == Some(at)
                || year.as_ref().is_some_and(|year| year.at == at)
        })
        .collect();
    for at in 0..count {
        if known[at] {
            continue;
        }
        let rest = &tokens[at..];
        let words = if let Some((part, words)) = part_at(rest).or_else(|| weak_part_at(rest)) {
            parsed.part.get_or_insert(part);
            words
        } else if let Some(found) = tag_at(rest) {
            parsed.tags.add(found);
            found.words
        } else if let Some(crc) = crc_at(tokens, at) {
            parsed.crc.get_or_insert(crc);
            1
        } else {
            0
        };
        known[at..at + words].fill(true);
    }
    parsed.tags.group = find_group(name, tokens, &known);

    Name {
        parsed,
        season: marker.and_then(|m| m.season),
        clear_year: year.is_some_and(|year| year.clear),
    }
}

/// The text of `words` as a person would write it.
fn text(name: &str, tokens: &[Token<'_>], words: Range<usize>) -> String {
    match tokens.get(words) {
        Some([only]) => clean(only.text),
        Some([first, .., last]) => clean(&name[first.start..last.end()]),
        _ => String::new(),
    }
}

/// `name` without the separators around it, with single spaces, and with dots kept when it has spaces already.
pub(super) fn clean(name: &str) -> String {
    let keep_dots = name.contains(' ');
    let spaced = name.replace(|c| c == '_' || (c == '.' && !keep_dots), " ");
    let mut clean = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    // The closing bracket is no part of the last word.
    if clean.matches('(').count() > clean.matches(')').count() {
        clean.push(')');
    }
    clean
}

/// Where the title that may not end before `least` ends: at a strong tag, with the weak ones right before it, or at a
/// bracket that belongs to no title.
fn run_end(tokens: &[Token<'_>], least: usize) -> usize {
    let strong = |at: usize| tag_at(&tokens[at..]).is_some_and(|found| found.strong);
    let end = (least..tokens.len())
        .find(|&at| strong(at) || part_at(&tokens[at..]).is_some() || opens_note(tokens, at))
        .unwrap_or(tokens.len());
    if end == tokens.len() || !strong(end) {
        return end;
    }
    let weak = |&at: &usize| {
        // Every word from here to the strong tag is part of a weak one.
        let mut next = at;
        (at..end).all(|word| {
            if word == next {
                next += tag_at(&tokens[word..]).map_or(0, |found| found.words);
            }
            next > word
        })
    };
    (least..end).find(weak).unwrap_or(end)
}

/// Whether the word at `at` opens a bracket that is no part of a title: any but a round one, or a tag or year in it.
fn opens_note(tokens: &[Token<'_>], at: usize) -> bool {
    opened_at(tokens, at).is_some_and(|bracket| {
        !bracket.is_round() || tag_at(&tokens[at..]).is_some() || year(tokens[at].text).is_some()
    })
}

/// The bracket that the word at `at` is the first in.
fn opened_at(tokens: &[Token<'_>], at: usize) -> Option<Bracket> {
    let bracket = tokens[at].bracket?;
    let before = tokens[..at].last().and_then(|token| token.bracket);
    (before != Some(bracket)).then_some(bracket)
}

/// `text` as a number of at most `most` digits.
fn digits(text: &str, most: usize) -> Option<u16> {
    if text.len() > most || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn year(text: &str) -> Option<u16> {
    digits(text, 4).filter(|year| YEARS.contains(year))
}

struct Year {
    at: usize,
    value: u16,
    clear: bool,
}

/// The first year that opens a bracket, or else the last one between the first word and the first strong tag or
/// `marker`.
fn find_year(tokens: &[Token<'_>], start: usize, marker: usize) -> Option<Year> {
    let year_at = |at: usize| year(tokens.get(at)?.text);
    let bracketed =
        (0..tokens.len()).find(|&at| opened_at(tokens, at).is_some() && year_at(at).is_some());
    if let Some(at) = bracketed {
        // Two years are the span of a series.
        let clear = year_at(at + 1).is_none();
        return year_at(at).map(|value| Year { at, value, clear });
    }
    let at = (start + 1..marker)
        .take_while(|&at| tag_at(&tokens[at..]).is_none_or(|found| !found.strong))
        .filter(|&at| tokens[at].bracket.is_none() && year_at(at).is_some())
        .last()?;
    let clear = tokens.get(at + 1..).and_then(tag_at).is_some();
    year_at(at).map(|value| Year { at, value, clear })
}

/// Which words number the season and the episodes.
struct Marker {
    words: Range<usize>,
    season: Option<u16>,
    episodes: Option<Episodes>,
}

fn find_marker(tokens: &[Token<'_>], start: usize, place: Place) -> Option<Marker> {
    let count = tokens.len();
    let numbered = |at: usize, season: Option<u16>, first: u16, last: u16, words: usize| {
        let (last, words) = extend(tokens, at + words, season, last);
        Marker {
            words: at..words,
            season,
            episodes: Some(Episodes {
                season,
                first,
                last,
            }),
        }
    };
    let with_season = (0..count).find_map(|at| {
        let (season, (first, last), words) = season_and_episode(tokens, at)?;
        Some(numbered(at, Some(season), first, last, words))
    });
    if with_season.is_some() {
        return with_season;
    }
    if place == Place::Folder {
        return (0..count).find_map(|at| {
            let (season, words) = season_alone(tokens, at)?;
            Some(Marker {
                words: at..at + words,
                season: Some(season),
                episodes: None,
            })
        });
    }
    if place == Place::SeasonFile {
        let first = tokens.get(start).and_then(|token| digits(token.text, 3));
        if let Some(first) = first {
            return Some(numbered(start, None, first, first, 1));
        }
    }
    (start..count).find_map(|at| {
        let rest = &tokens[at..];
        let marker = if let Some(((first, last), words)) = episode_alone(rest) {
            numbered(at, None, first, last, words)
        } else {
            // "Show - 012 [1080p]": nothing but a tag, a bracket or another " - " may follow.
            let token = &tokens[at];
            if at == start || token.bracket.is_some() || !is_dashed(token) || token.text.len() < 2 {
                return None;
            }
            let number = digits(without_version(token.text), 4)?;
            let marker = numbered(at, None, number, number, 1);
            let next = &tokens[marker.words.end..];
            let ends = next.first().is_none_or(|token| {
                token.bracket.is_some()
                    || is_dashed(token)
                    || tag_at(next).is_some_and(|found| found.strong)
            });
            if !ends || year(token.text).is_some() {
                return None;
            }
            marker
        };
        // "Some Saga Episode 4 (1977)" is a film.
        let film = tokens[marker.words.end..]
            .iter()
            .any(|token| year(token.text).is_some());
        (!film).then_some(marker)
    })
}

/// Whether a hyphen with something around it, as in " - ", stands before the word.
fn is_dashed(token: &Token<'_>) -> bool {
    token.gap.contains('-') && token.gap.len() > 1
}

/// `05` for `05v2`, the second try at an episode.
fn without_version(text: &str) -> &str {
    match text.rsplit_once(['v', 'V']) {
        Some((number, version)) if digits(version, 1).is_some() => number,
        _ => text,
    }
}

/// The season, the first and last episode and the number of words of `S01E02`, `1x02` or `Season 1 Episode 2` at `at`, or of
/// `S1 - 02`.
fn season_and_episode(tokens: &[Token<'_>], at: usize) -> Option<(u16, (u16, u16), usize)> {
    let text = tokens[at].text;
    if let Some((season, episodes)) = after_s(text) {
        return if episodes.is_empty() {
            let next = tokens.get(at + 1)?;
            let dashed = || {
                let number = digits(next.text, 4).filter(|_| is_dashed(next))?;
                Some((number, number))
            };
            Some((season, episode_list(next.text).or_else(dashed)?, 2))
        } else {
            Some((season, episode_list(episodes)?, 1))
        };
    }
    if let Some((season, episodes)) = text.split_once(['x', 'X']) {
        let two_digits = episodes
            .split(['x', 'X'])
            .all(|number| (2..=3).contains(&number.len()));
        let season = digits(season, 2).filter(|_| two_digits)?;
        return Some((season, number_range(episodes, ['x', 'X'])?, 1));
    }
    let (season, words) = season_word(&tokens[at..])?;
    let (episodes, more) = episode_alone(&tokens[at + words..])?;
    Some((season, episodes, words + more))
}

/// The season and the number of words of a folder's `S01` or `Season 1` at `at`, or of `Specials` as the whole name.
fn season_alone(tokens: &[Token<'_>], at: usize) -> Option<(u16, usize)> {
    let text = tokens[at].text;
    if tokens.len() == 1 && text.eq_ignore_ascii_case("specials") {
        return Some((0, 1));
    }
    match after_s(text) {
        Some((season, "")) => Some((season, 1)),
        _ => season_word(&tokens[at..]),
    }
}

/// `Season 1`.
fn season_word(tokens: &[Token<'_>]) -> Option<(u16, usize)> {
    let [word, number, ..] = tokens else {
        return None;
    };
    let season = digits(number.text, 2)?;
    word.text
        .eq_ignore_ascii_case("season")
        .then_some((season, 2))
}

/// `E05`, `Episode 5` or `Ep 5`.
fn episode_alone(tokens: &[Token<'_>]) -> Option<((u16, u16), usize)> {
    let text = tokens.first()?.text;
    if let Some(number) = tokens.get(1).and_then(|token| digits(token.text, 4))
        && ["episode", "ep"]
            .iter()
            .any(|word| text.eq_ignore_ascii_case(word))
    {
        return Some(((number, number), 2));
    }
    // "E5" is more likely a word of a title.
    let episodes = episode_list(text).filter(|_| text.len() > 2)?;
    Some((episodes, 1))
}

/// The season of `S01E02` and what follows it.
fn after_s(text: &str) -> Option<(u16, &str)> {
    let rest = text.strip_prefix(['s', 'S'])?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (season, rest) = rest.split_at(end);
    Some((digits(season, 4)?, rest))
}

/// The first and last episode of `E01`, `EP01` or `E01E02`.
fn episode_list(text: &str) -> Option<(u16, u16)> {
    let list = without_version(text).strip_prefix(['e', 'E'])?;
    number_range(list.strip_prefix(['p', 'P']).unwrap_or(list), ['e', 'E'])
}

/// The first and last of the numbers between `separators`, if none is smaller than the one before.
fn number_range(text: &str, separators: [char; 2]) -> Option<(u16, u16)> {
    let numbers: Vec<u16> = text
        .split(separators)
        .map(|number| digits(number, 4))
        .collect::<Option<_>>()?;
    match numbers[..] {
        [only] => Some((only, only)),
        [first, .., last] if numbers.is_sorted() => Some((first, last)),
        _ => None,
    }
}

/// The last episode and the end of the marker when the word at `at` goes on with it: `-E03`, `-S01E03`, or `-02` right
/// after episode 1.
fn extend(tokens: &[Token<'_>], at: usize, season: Option<u16>, last: u16) -> (u16, usize) {
    let further = tokens.get(at).and_then(|token| {
        if token.gap == "-" && token.text.len() > 1 && digits(token.text, 4) == Some(last + 1) {
            return Some(last + 1);
        }
        let episodes = match after_s(token.text) {
            Some((again, episodes)) if Some(again) == season => episodes,
            _ => token.text,
        };
        episode_list(episodes)
            .map(|(_, further)| further)
            .filter(|&further| further > last)
    });
    further.map_or((last, at), |further| (further, at + 1))
}

/// The part and the number of words of `CD1` or `Disc 1`.
fn part_at(tokens: &[Token<'_>]) -> Option<(u8, usize)> {
    numbered_word(tokens, &["cd", "disc", "disk"])
}

/// `Part 1` or `pt1`, which could be words of a title.
fn weak_part_at(tokens: &[Token<'_>]) -> Option<(u8, usize)> {
    numbered_word(tokens, &["part", "pt"])
}

/// One of `words` with a number from 1 to 9, and how many words that takes.
fn numbered_word(tokens: &[Token<'_>], words: &[&str]) -> Option<(u8, usize)> {
    let text = tokens.first()?.text;
    let name = text.trim_end_matches(|c: char| c.is_ascii_digit());
    words.iter().find(|word| name.eq_ignore_ascii_case(word))?;
    let (number, taken) = match &text[name.len()..] {
        "" => (tokens.get(1)?.text, 2),
        number => (number, 1),
    };
    match number.as_bytes() {
        [digit @ b'1'..=b'9'] => Some((digit - b'0', taken)),
        _ => None,
    }
}

/// The word that marks a bonus file: the last one, after a hyphen or after `body_end`, or the only one. Right after the
/// episode number (`marker_end`) it is a title.
fn extra_word(tokens: &[Token<'_>], marker_end: usize, body_end: usize) -> Option<usize> {
    let last = tokens.last()?;
    let at = tokens.len() - 1;
    let marks = at == 0 || at >= body_end || (last.gap == "-" && at != marker_end);
    let word = EXTRA_WORDS
        .iter()
        .any(|word| last.text.eq_ignore_ascii_case(word));
    (marks && word).then_some(at)
}

/// Whether the name is like `sample-abc`.
fn starts_as_sample(tokens: &[Token<'_>]) -> bool {
    matches!(tokens, [first, second, ..] if first.text.eq_ignore_ascii_case("sample") && second.gap == "-")
}

/// The checksum of `[1A2B3C4D]`: eight hexadecimal digits alone in square brackets.
fn crc_at(tokens: &[Token<'_>], at: usize) -> Option<u32> {
    let token = &tokens[at];
    let alone = opened_at(tokens, at).is_some_and(Bracket::is_square)
        && tokens.get(at + 1).and_then(|next| next.bracket) != token.bracket;
    if !alone || token.text.len() != 8 {
        return None;
    }
    u32::from_str_radix(token.text, 16).ok()
}

/// The release group: a last word joined with a hyphen, or else the last square bracket of which nothing is `known`.
fn find_group(name: &str, tokens: &[Token<'_>], known: &[bool]) -> Option<String> {
    let outside = tokens.iter().rposition(|token| token.bracket.is_none());
    if let Some(at) = outside.filter(|&at| {
        // "x264-GROUP" or "[1080p]-GROUP".
        !known[at] && tokens[at].gap.trim_start_matches([')', ']', '}']) == "-"
    }) {
        return Some(tokens[at].text.to_owned());
    }
    let first = (0..tokens.len()).rev().find(|&at| {
        opened_at(tokens, at).is_some_and(Bracket::is_square)
            && !(at..tokens.len())
                .take_while(|&word| tokens[word].bracket == tokens[at].bracket)
                .any(|word| known[word])
    })?;
    tokens
        .iter()
        .rfind(|token| token.bracket == tokens[first].bracket)
        .map(|last| name[tokens[first].start..last.end()].to_owned())
}
