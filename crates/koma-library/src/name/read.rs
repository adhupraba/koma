//! Reads one file or folder name on its own.

use std::ops::Range;

use super::tags::{Found, tag_at};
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

/// Those of them that a title with hyphens between all its words may end with.
const TITLE_WORDS: &[&str] = &["deleted", "interview"];

/// What the name belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place<'a> {
    /// A file, with the title of the film that its folder is clearly about.
    File { film: Option<&'a str> },
    /// A file in the folder of a season, where a number at the start or end of the title is an episode, with the title
    /// of the show, which is empty when no folder names it.
    SeasonFile { show: &'a str },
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

    /// Whether a folder with this name only holds a part, as `CD1` does.
    pub(super) fn is_part(&self) -> bool {
        self.parsed.title.is_empty() && self.parsed.part.is_some()
    }
}

/// Reads `name`, a file name without its extension or a folder name, shortened with [`limited`].
pub(super) fn read(name: &str, place: Place<'_>) -> Name {
    let tokens = &tokenize(name)[..];
    let count = tokens.len();
    let start = title_start(tokens);

    let marker = find_marker(tokens, start, place);
    let marker_words = marker.as_ref().map_or(count..count, |m| m.words.clone());
    let episodes = marker.as_ref().and_then(|m| m.episodes);
    // A year after the episode number is not the year of the show.
    let year_limit = episodes.map_or(count, |_| marker_words.start);
    let year = find_year(tokens, start, year_limit);
    let least = if part_at(&tokens[start..]).is_some() {
        start
    } else {
        start + 1
    };
    let mut title = start..run_end(tokens, least).min(marker_words.start);
    if let Some(year) = year.as_ref().filter(|year| year.at >= start) {
        title.end = title.end.min(year.at);
    }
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

    // "Glass Harbour - Uncut" in "Glass Harbour (1994)" is a version of that film.
    if let Place::File { film: Some(film) } = place
        && year.is_none()
    {
        let own = tokens.get(title.clone()).unwrap_or_default();
        let words = words_of(own, film);
        let note = |rest: &[Token<'_>]| {
            let part = part_at(rest).or_else(|| weak_part_at(rest));
            part.map_or_else(|| tag_words(rest), |(_, words)| words)
        };
        if words > 0 && all_taken(&own[words..], note) {
            title.end = start + words;
        }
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
            // A date is no checksum, and no release group either.
            if !is_date(rest[0].text) {
                parsed.crc.get_or_insert(crc);
            }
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

/// The start of `name`, at most [`MAX_NAME_BYTES`] long.
pub(super) fn limited(name: &str) -> &str {
    &name[..name.floor_char_boundary(MAX_NAME_BYTES)]
}

/// The first word that may belong to the title: the first one outside brackets, or the first of all when its bracket
/// is a round one like "(700) Moths", or when a strong tag follows it, or a year with a strong tag or nothing after it, as in
/// "[Moth].2007.1080p".
fn title_start(tokens: &[Token<'_>]) -> usize {
    let count = tokens.len();
    let outside = tokens
        .iter()
        .position(|token| token.bracket.is_none())
        .unwrap_or(count);
    let Some(next) = tokens.get(outside) else {
        return count;
    };
    let note = tag_at(tokens).is_some() || year(tokens[0].text).is_some();
    let round = tokens[0].bracket.is_some_and(Bracket::is_round);
    let strong = |rest: &[Token<'_>]| tag_at(rest).is_some_and(|found| found.strong);
    let after = &tokens[outside + 1..];
    let bare = strong(&tokens[outside..])
        || (year(next.text).is_some() && (after.is_empty() || strong(after)));
    if !note && (round || bare) { 0 } else { outside }
}

/// The text of `words` as a person would write it.
fn text(name: &str, tokens: &[Token<'_>], words: Range<usize>) -> String {
    let Some(words @ [first, ..]) = tokens.get(words) else {
        return String::new();
    };
    let start = first.start - usize::from(first.gap.ends_with('('));
    let last = words.last().unwrap_or(first);
    clean(&name[start..last.end()])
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
    (least..end)
        .find(|&at| all_taken(&tokens[at..end], tag_words))
        .unwrap_or(end)
}

/// How many words the tag at the start of `tokens` takes.
fn tag_words(tokens: &[Token<'_>]) -> usize {
    tag_at(tokens).map_or(0, |found| found.words)
}

/// Whether notes take all of `tokens`, when `words` gives the number of words of the note at the start of its tokens.
fn all_taken(tokens: &[Token<'_>], words: impl Fn(&[Token<'_>]) -> usize) -> bool {
    let mut next = 0;
    (0..tokens.len()).all(|at| {
        if at == next {
            next += words(&tokens[at..]);
        }
        next > at
    })
}

/// How many words `title` takes at the start of `tokens`, or 0 when they start with something else.
fn words_of(tokens: &[Token<'_>], title: &str) -> usize {
    let title = tokenize(title);
    let same = tokens.len() >= title.len()
        && tokens
            .iter()
            .zip(&title)
            .all(|(own, word)| own.text.to_lowercase() == word.text.to_lowercase());
    if same { title.len() } else { 0 }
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

/// The year among the words before `limit`: the first one that opens a bracket, or else the last one after the first
/// word and before the tags. The year of a remaster, as in "(2007 Remaster)", counts only when there is no other.
fn find_year(tokens: &[Token<'_>], start: usize, limit: usize) -> Option<Year> {
    let year_at = |at: usize| year(tokens.get(at)?.text);
    let tag_after = |at: usize| tokens.get(at + 1..).and_then(tag_at);
    let remaster = |at: usize| {
        tokens
            .get(at + 1)
            .is_some_and(|next| next.bracket == tokens[at].bracket)
            && tag_after(at).is_some_and(Found::is_remaster)
    };
    let bracketed: Vec<usize> = (0..limit)
        .filter(|&at| opened_at(tokens, at).is_some() && year_at(at).is_some())
        .collect();
    let mut loose = Vec::new();
    for at in start + 1..limit {
        // A weak tag ends the search once there is a year; before that it may be a word of the title.
        if tag_at(&tokens[at..]).is_some_and(|found| found.strong || !loose.is_empty()) {
            break;
        }
        if tokens[at].bracket.is_none() && year_at(at).is_some() {
            loose.push(at);
        }
    }
    let original = |at: &&usize| !remaster(**at);
    let at = *bracketed
        .iter()
        .find(original)
        .or_else(|| loose.iter().rfind(original))
        .or_else(|| bracketed.first())
        .or_else(|| loose.first())?;
    let clear = if bracketed.contains(&at) {
        // Two years are the span of a series.
        year_at(at + 1).is_none()
    } else {
        tag_after(at).is_some()
    };
    year_at(at).map(|value| Year { at, value, clear })
}

/// Which words number the season and the episodes.
struct Marker {
    words: Range<usize>,
    season: Option<u16>,
    episodes: Option<Episodes>,
}

fn find_marker(tokens: &[Token<'_>], start: usize, place: Place<'_>) -> Option<Marker> {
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
    let show = match place {
        Place::SeasonFile { show } => Some(show),
        _ => None,
    };
    let with_season = (0..count).find_map(|at| {
        // "12x34 (2012)" is a film, but not in the folder of a season.
        let film = at == 0 && tokens.get(1).is_some_and(|next| year(next.text).is_some());
        if show.is_none() && film && crossed(tokens[0].text).is_some() {
            return None;
        }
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
    let show_words = show.map_or(0, |show| words_of(&tokens[start..], show));
    // In the folder of a season a number at the start is the episode, unless the show itself starts with it.
    if show.is_some()
        && show_words == 0
        && let Some(first) = tokens.get(start).and_then(|token| digits(token.text, 3))
    {
        return Some(numbered(start, None, first, first, 1));
    }
    // "Some Saga Episode 4 (1979)" is a film, but not in the folder of a season.
    let no_film = |marker: &Marker| {
        show.is_some()
            || tokens[marker.words.end..]
                .iter()
                .all(|token| year(token.text).is_none())
    };
    let plain = |at: usize| {
        let number = plain_number(tokens, at)?;
        Some(numbered(at, None, number, number, 1))
    };
    let explicit = (start..count).find_map(|at| {
        if let Some(((first, last), words)) = episode_alone(&tokens[at..]) {
            return Some(numbered(at, None, first, last, words)).filter(no_film);
        }
        // "Show - 012 [1080p]"
        is_dashed(&tokens[at])
            .then(|| plain(at))
            .flatten()
            .filter(no_film)
    });
    if explicit.is_some() || show.is_none() {
        return explicit;
    }
    (start + show_words..count).find_map(plain)
}

/// Whether a hyphen stands before the word and nothing else.
fn is_joined(token: &Token<'_>) -> bool {
    matches!(token.gap, "-" | "–")
}

/// Whether a hyphen with something around it, as in " - ", stands before the word.
fn is_dashed(token: &Token<'_>) -> bool {
    token.gap.contains(['-', '–']) && !is_joined(token)
}

/// The episode in "- 012 [1080p]": a number of two to four digits outside brackets that is no year, with nothing but a
/// strong tag, a bracket or " - " after it and the numbers joined to it.
fn plain_number(tokens: &[Token<'_>], at: usize) -> Option<u16> {
    let token = &tokens[at];
    let text = without_version(token.text);
    if token.bracket.is_some() || text.len() < 2 || year(text).is_some() {
        return None;
    }
    let number = digits(text, 4)?;
    let (_, end) = extend(tokens, at + 1, None, number);
    let rest = &tokens[end..];
    rest.first()
        .is_none_or(|next| {
            next.bracket.is_some()
                || is_dashed(next)
                || tag_at(rest).is_some_and(|found| found.strong)
        })
        .then_some(number)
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
                // Not "S01 - 2005" or "S01 - 10 bit".
                let number = digits(without_version(next.text), 4)?;
                let other = year(next.text).is_some() || tag_at(&tokens[at + 1..]).is_some();
                (is_dashed(next) && next.bracket.is_none() && !other).then_some((number, number))
            };
            Some((season, episode_list(next.text).or_else(dashed)?, 2))
        } else {
            Some((season, episode_list(episodes)?, 1))
        };
    }
    if let Some((season, episodes)) = crossed(text) {
        return Some((season, episodes, 1));
    }
    let (season, words) = season_word(&tokens[at..])?;
    let (episodes, more) = episode_alone(&tokens[at + words..])?;
    Some((season, episodes, words + more))
}

/// The season and the first and last episode of `1x02` or `1x02x03`.
fn crossed(text: &str) -> Option<(u16, (u16, u16))> {
    let (season, episodes) = text.split_once(['x', 'X'])?;
    let two_digits = episodes
        .split(['x', 'X'])
        .all(|number| (2..=3).contains(&number.len()));
    let season = digits(season, 2).filter(|_| two_digits)?;
    Some((season, number_range(episodes, ['x', 'X'])?))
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

/// The last episode and the end of the marker when the words from `start` on go on with it: `-E03`, `-S01E03`, `-1x03`,
/// or `-02` right after episode 1.
fn extend(tokens: &[Token<'_>], start: usize, season: Option<u16>, last: u16) -> (u16, usize) {
    let mut reached = (last, start);
    for token in tokens.iter().skip(start) {
        let Some(further) = further(token, season, reached.0) else {
            break;
        };
        reached = (further, reached.1 + 1);
    }
    reached
}

/// The episode after `last` that the word goes on to.
fn further(token: &Token<'_>, season: Option<u16>, last: u16) -> Option<u16> {
    let text = token.text;
    if is_joined(token) && text.len() > 1 && digits(text, 4) == Some(last + 1) {
        return Some(last + 1);
    }
    let episodes = match (after_s(text), crossed(text)) {
        (Some((again, episodes)), _) if Some(again) == season => episode_list(episodes),
        (_, Some((again, episodes))) if Some(again) == season => Some(episodes),
        _ => episode_list(text),
    };
    episodes
        .map(|(_, further)| further)
        .filter(|&further| further > last)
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
    let is_one_of = |words: &[&str]| {
        words
            .iter()
            .any(|word| last.text.eq_ignore_ascii_case(word))
    };
    // In "Long-Interview" the hyphen is the space between the words.
    let title = tokens[1..].iter().all(is_joined) && is_one_of(TITLE_WORDS);
    let marks = at == 0 || at >= body_end || (is_joined(last) && at != marker_end && !title);
    (marks && is_one_of(EXTRA_WORDS)).then_some(at)
}

/// Whether the name is like `sample-abc`.
fn starts_as_sample(tokens: &[Token<'_>]) -> bool {
    matches!(tokens, [first, second, ..] if first.text.eq_ignore_ascii_case("sample") && is_joined(second))
}

/// The checksum of `[1A2B3C4D]`: eight hexadecimal digits alone in square brackets.
fn crc_at(tokens: &[Token<'_>], at: usize) -> Option<u32> {
    let token = &tokens[at];
    let alone = opened_at(tokens, at).is_some_and(Bracket::is_square)
        && tokens.get(at + 1).and_then(|next| next.bracket) != token.bracket;
    if !alone || token.text.len() != 8 || token.text.starts_with('+') {
        return None;
    }
    u32::from_str_radix(token.text, 16).ok()
}

/// Whether eight digits are a day, as in `20240131`.
fn is_date(text: &str) -> bool {
    let part = |range: Range<usize>| text.get(range).and_then(|digit| digits(digit, 4));
    part(0..4).is_some_and(|value| YEARS.contains(&value))
        && part(4..6).is_some_and(|month| (1..=12).contains(&month))
        && part(6..8).is_some_and(|day| (1..=31).contains(&day))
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
