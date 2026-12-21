//! Shared cue model and parsing helpers.

use koma_core::MediaTime;

/// Maximum number of bytes of raw cue text kept when parsing one cue; any text beyond it is
/// truncated at a character boundary and the first part is kept without an error.
pub(crate) const MAX_CUE_TEXT_BYTES: usize = 64 * 1024;

/// A timed subtitle cue with styled text and optional placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    /// Start time of the cue on the subtitle timeline.
    pub start: MediaTime,
    /// End time of the cue on the subtitle timeline.
    pub end: MediaTime,
    /// Styled text spans and line breaks of the cue.
    pub text: Vec<Span>,
    /// Placement requested by the source format, if any.
    pub position: Option<Placement>,
}

/// One piece of a cue's text: either styled text or an explicit line break.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    /// Text with the style that applies to it.
    Text {
        /// The text content.
        text: String,
        /// The style applied to the text.
        style: SpanStyle,
    },
    /// A line break inside a cue.
    LineBreak,
}

/// Inline style of a text span.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpanStyle {
    /// Whether the text is italic.
    pub italic: bool,
    /// Whether the text is bold.
    pub bold: bool,
    /// Whether the text is underlined.
    pub underline: bool,
    /// The text colour, or `None` for the format's default colour.
    pub colour: Option<Colour>,
}

/// An sRGB colour with eight-bit channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    /// Red channel.
    pub red: u8,
    /// Green channel.
    pub green: u8,
    /// Blue channel.
    pub blue: u8,
}

impl Colour {
    /// Parses a CSS colour value: `#RGB`, `#RRGGBB`, `#RRGGBBAA` (alpha is ignored), one of the supported
    /// named colours, or `rgb(r,g,b)` / `rgba(r,g,b,a)` (alpha is validated and ignored).
    ///
    /// Hex and named values are case-insensitive. Spaces around the value, inside the `rgb`/`rgba`
    /// parentheses, and around the function's arguments are ignored. Anything else, including
    /// `transparent`, unsupported names, wrong component counts, and out-of-range values, returns
    /// `None`.
    #[must_use]
    pub fn parse_css(value: &str) -> Option<Colour> {
        let value = value.trim_matches(' ');
        if let Some(hex) = value.strip_prefix('#') {
            return parse_hex_colour(hex);
        }
        let lower = value.to_ascii_lowercase();
        match lower.as_str() {
            "black" => {
                return Some(Colour {
                    red: 0,
                    green: 0,
                    blue: 0,
                });
            }
            "white" => {
                return Some(Colour {
                    red: 255,
                    green: 255,
                    blue: 255,
                });
            }
            "red" => {
                return Some(Colour {
                    red: 255,
                    green: 0,
                    blue: 0,
                });
            }
            "green" => {
                return Some(Colour {
                    red: 0,
                    green: 128,
                    blue: 0,
                });
            }
            "lime" => {
                return Some(Colour {
                    red: 0,
                    green: 255,
                    blue: 0,
                });
            }
            "blue" => {
                return Some(Colour {
                    red: 0,
                    green: 0,
                    blue: 255,
                });
            }
            "yellow" => {
                return Some(Colour {
                    red: 255,
                    green: 255,
                    blue: 0,
                });
            }
            "cyan" => {
                return Some(Colour {
                    red: 0,
                    green: 255,
                    blue: 255,
                });
            }
            "magenta" => {
                return Some(Colour {
                    red: 255,
                    green: 0,
                    blue: 255,
                });
            }
            _ => {}
        }
        if let Some(arguments) = lower
            .strip_prefix("rgb(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            return parse_rgb_arguments(arguments, false);
        }
        if let Some(arguments) = lower
            .strip_prefix("rgba(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            return parse_rgb_arguments(arguments, true);
        }
        None
    }
}

fn parse_hex_colour(hex: &str) -> Option<Colour> {
    let bytes = hex.as_bytes();
    let (red, green, blue) = match bytes.len() {
        3 => (
            hex_digit(bytes[0])? * 17,
            hex_digit(bytes[1])? * 17,
            hex_digit(bytes[2])? * 17,
        ),
        6 => (
            hex_pair(bytes[0], bytes[1])?,
            hex_pair(bytes[2], bytes[3])?,
            hex_pair(bytes[4], bytes[5])?,
        ),
        8 => {
            let colour = (
                hex_pair(bytes[0], bytes[1])?,
                hex_pair(bytes[2], bytes[3])?,
                hex_pair(bytes[4], bytes[5])?,
            );
            hex_digit(bytes[6])?;
            hex_digit(bytes[7])?;
            colour
        }
        _ => return None,
    };
    Some(Colour { red, green, blue })
}

fn hex_pair(high: u8, low: u8) -> Option<u8> {
    Some(hex_digit(high)? * 16 + hex_digit(low)?)
}

fn hex_digit(byte: u8) -> Option<u8> {
    let value = match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => return None,
    };
    Some(value)
}

fn parse_rgb_arguments(arguments: &str, with_alpha: bool) -> Option<Colour> {
    let parts: Vec<&str> = arguments.split(',').collect();
    let expected = if with_alpha { 4 } else { 3 };
    if parts.len() != expected {
        return None;
    }
    if with_alpha {
        parse_alpha(parts[3])?;
    }
    Some(Colour {
        red: parse_component(parts[0])?,
        green: parse_component(parts[1])?,
        blue: parse_component(parts[2])?,
    })
}

fn parse_component(text: &str) -> Option<u8> {
    let text = text.trim_matches(' ');
    if !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u8>().ok()
}

fn parse_alpha(text: &str) -> Option<()> {
    let text = text.trim_matches(' ');
    let Some((whole, fraction)) = text.split_once('.') else {
        if !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value = text.parse::<u16>().ok()?;
        return if value <= 255 { Some(()) } else { None };
    };
    if fraction.is_empty()
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let digits = whole.trim_start_matches('0');
    match digits {
        "" => Some(()),
        "1" if fraction.bytes().all(|byte| byte == b'0') => Some(()),
        _ => None,
    }
}

/// Vertical placement of a cue's box at `Placement::line`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VerticalAnchor {
    /// The top edge of the box sits at the line.
    Top,
    /// The vertical centre of the box sits at the line.
    Center,
    /// The bottom edge of the box sits at the line.
    #[default]
    Bottom,
}

/// A cue placement expressed as percentages of the frame and an alignment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// Vertical position as a percentage from the top of the frame.
    pub line: Option<Percent>,
    /// Which part of the cue box is anchored at `line`.
    pub anchor: VerticalAnchor,
    /// Horizontal position as a percentage from the left of the frame.
    pub position: Option<Percent>,
    /// Horizontal alignment of the text inside the box.
    pub align: Align,
}

/// A percentage in hundredths of a percent, from `0` to `10_000`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Percent(u16);

impl Percent {
    /// Creates a percentage from hundredths of a percent, accepting `0..=10_000`.
    #[must_use]
    pub const fn from_hundredths(value: u16) -> Option<Percent> {
        if value <= 10_000 {
            Some(Percent(value))
        } else {
            None
        }
    }

    /// Returns the value in hundredths of a percent.
    #[must_use]
    pub const fn hundredths(self) -> u16 {
        self.0
    }
}

/// Horizontal alignment of cue text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    /// Align to the start of the box.
    Start,
    /// Centre the text in the box.
    #[default]
    Center,
    /// Align to the end of the box.
    End,
}

/// Removes a leading UTF-8 byte-order mark from `input`, if present.
#[must_use]
pub(crate) fn strip_bom(input: &str) -> &str {
    input.strip_prefix('\u{feff}').unwrap_or(input)
}

/// Sorts cues by start time, keeping equal starts in their input order and keeping overlaps.
pub(crate) fn sort_cues(cues: &mut [Cue]) {
    cues.sort_by_key(|cue| cue.start);
}

/// Appends text to `spans`, merging it into the last span when that span has the same style.
/// Empty text adds nothing.
pub(crate) fn push_text(spans: &mut Vec<Span>, style: SpanStyle, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Span::Text {
        text: existing,
        style: existing_style,
    }) = spans.last_mut()
        && *existing_style == style
    {
        existing.push_str(text);
    } else {
        spans.push(Span::Text {
            text: text.to_owned(),
            style,
        });
    }
}

/// Appends a line break, keeping consecutive breaks separate.
pub(crate) fn push_break(spans: &mut Vec<Span>) {
    spans.push(Span::LineBreak);
}

/// Removes leading and trailing line breaks, keeping interior breaks.
pub(crate) fn trim_breaks(spans: &mut Vec<Span>) {
    let leading = spans
        .iter()
        .take_while(|span| matches!(span, Span::LineBreak))
        .count();
    spans.drain(..leading);
    let trailing = spans
        .iter()
        .rev()
        .take_while(|span| matches!(span, Span::LineBreak))
        .count();
    spans.truncate(spans.len() - trailing);
}

/// Returns whether a line contains only whitespace.
pub(crate) fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// Returns whether a line contains the `-->` cue timing arrow.
pub(crate) fn is_timing_line(line: &str) -> bool {
    line.contains("-->")
}

/// Appends one line of cue text to `text`, keeping at most [`MAX_CUE_TEXT_BYTES`] bytes.
///
/// Returns whether further lines may still fit. A line that crosses the cap is truncated at a
/// character boundary and stops further appends.
pub(crate) fn append_capped_line(text: &mut String, line: &str) -> bool {
    if !text.is_empty() {
        text.push('\n');
    }
    let remaining = MAX_CUE_TEXT_BYTES - text.len();
    if line.len() <= remaining {
        text.push_str(line);
        return text.len() < MAX_CUE_TEXT_BYTES;
    }
    let mut end = 0;
    for (index, _) in line.char_indices() {
        if index > remaining {
            break;
        }
        end = index;
    }
    text.push_str(&line[..end]);
    false
}

/// A lazy iterator over the logical lines of a subtitle document.
#[derive(Clone)]
pub(crate) struct Lines<'a> {
    rest: &'a str,
    line_number: usize,
}

impl<'a> Iterator for Lines<'a> {
    type Item = (usize, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.rest;
        if rest.is_empty() {
            return None;
        }
        let number = self.line_number;
        self.line_number += 1;
        let (line, tail) = match rest.find(['\n', '\r']) {
            Some(end) => (&rest[..end], &rest[end..]),
            None => (rest, ""),
        };
        self.rest = if let Some(after_first_cr) = tail.strip_prefix('\r') {
            let after_cr_run = after_first_cr.trim_start_matches('\r');
            if let Some(after) = after_cr_run.strip_prefix('\n') {
                after
            } else {
                after_first_cr
            }
        } else if let Some(after) = tail.strip_prefix('\n') {
            after
        } else {
            tail
        };
        Some((number, line))
    }
}

/// Splits `input` on LF, CRLF (including one or more CRs before LF) and lone CR, returning a lazy
/// iterator of one-based line numbers and text without terminators. A trailing terminator does not
/// add an empty line.
#[must_use]
pub(crate) fn lines(input: &str) -> Lines<'_> {
    Lines {
        rest: input,
        line_number: 1,
    }
}

/// Parses a subtitle timestamp in `HH:MM:SS[,|.]F`, `H:MM:SS[,|.]F` or `MM:SS[,|.]F` form.
///
/// The fraction has one to three digits and scales to milliseconds; minutes and seconds are in
/// `00..=59`; hours may have any number of digits but must fit in `MediaTime`.
#[must_use]
pub(crate) fn parse_timestamp(text: &str) -> Option<MediaTime> {
    let trimmed = text.trim();
    let parts: Vec<&str> = trimmed.split(':').collect();
    let (hours, minutes, seconds_field) = match parts.as_slice() {
        [minutes, seconds] => (0_i64, *minutes, *seconds),
        [hours, minutes, seconds] => {
            if !hours.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let hours = hours.parse::<i64>().ok()?;
            (hours, *minutes, *seconds)
        }
        _ => return None,
    };
    let minutes = parse_two_digit_field(minutes)?;
    let (seconds, millis) = parse_seconds_field(seconds_field)?;
    let total_millis = hours
        .checked_mul(3_600_000)?
        .checked_add(i64::from(minutes) * 60_000)?
        .checked_add(i64::from(seconds) * 1_000)?
        .checked_add(i64::from(millis))?;
    MediaTime::from_millis(total_millis)
}

fn parse_two_digit_field(field: &str) -> Option<u8> {
    let bytes = field.as_bytes();
    if bytes.len() != 2 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = (bytes[0] - b'0') * 10 + (bytes[1] - b'0');
    if value > 59 { None } else { Some(value) }
}

fn parse_seconds_field(field: &str) -> Option<(u8, u16)> {
    let separator = field.find([',', '.'])?;
    let (seconds, fraction_with_separator) = field.split_at(separator);
    let fraction = &fraction_with_separator[1..];
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let seconds = parse_two_digit_field(seconds)?;
    let raw_fraction = fraction.parse::<u16>().ok()?;
    let millis = match fraction.len() {
        1 => raw_fraction * 100,
        2 => raw_fraction * 10,
        3 => raw_fraction,
        _ => return None,
    };
    Some((seconds, millis))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: i64) -> Option<MediaTime> {
        MediaTime::from_millis(millis)
    }

    fn colour(red: u8, green: u8, blue: u8) -> Colour {
        Colour { red, green, blue }
    }

    fn cue(start: i64, end: i64, text: &str) -> Cue {
        Cue {
            start: MediaTime::from_millis(start).unwrap(),
            end: MediaTime::from_millis(end).unwrap(),
            text: vec![Span::Text {
                text: text.to_owned(),
                style: SpanStyle::default(),
            }],
            position: None,
        }
    }

    #[test]
    fn max_cue_text_bytes_is_64_kib() {
        assert_eq!(MAX_CUE_TEXT_BYTES, 64 * 1024);
        assert_eq!(MAX_CUE_TEXT_BYTES, 65_536);
    }

    #[test]
    fn cues_sort_by_start_and_keep_overlaps() {
        let mut cues = vec![cue(2, 4, "late"), cue(1, 3, "first"), cue(1, 2, "second")];
        sort_cues(&mut cues);
        assert_eq!(
            cues,
            vec![cue(1, 3, "first"), cue(1, 2, "second"), cue(2, 4, "late")]
        );
        assert_eq!(cues.len(), 3);
    }

    #[test]
    fn percent_is_hundredths_of_a_percent_and_rejects_above_100() {
        let half = Percent::from_hundredths(5000).unwrap();
        assert_eq!(half.hundredths(), 5000);
        assert_eq!(
            Percent::from_hundredths(0).map(Percent::hundredths),
            Some(0)
        );
        assert_eq!(
            Percent::from_hundredths(10_000).map(Percent::hundredths),
            Some(10_000)
        );
        assert_eq!(Percent::from_hundredths(10_001), None);
        assert_eq!(Percent::from_hundredths(u16::MAX), None);
    }

    #[test]
    fn vertical_anchor_and_align_defaults() {
        assert_eq!(VerticalAnchor::default(), VerticalAnchor::Bottom);
        assert_eq!(Align::default(), Align::Center);
    }

    #[test]
    fn colour_parses_nonzero_hex_digits_in_every_position() {
        assert_eq!(Colour::parse_css("#123"), Some(colour(17, 34, 51)));
        assert_eq!(Colour::parse_css("#0a5"), Some(colour(0, 170, 85)));
        assert_eq!(Colour::parse_css("#123456"), Some(colour(18, 52, 86)));
        assert_eq!(Colour::parse_css("#13579b"), Some(colour(19, 87, 155)));
    }

    #[test]
    fn colour_parses_hex_named_rgb_and_eight_digit_values() {
        assert_eq!(Colour::parse_css("#f80"), Some(colour(255, 136, 0)));
        assert_eq!(Colour::parse_css("#102030"), Some(colour(16, 32, 48)));
        assert_eq!(Colour::parse_css("#10203040"), Some(colour(16, 32, 48)));
        assert_eq!(Colour::parse_css("Yellow"), Some(colour(255, 255, 0)));
        assert_eq!(Colour::parse_css("Green"), Some(colour(0, 128, 0)));
        assert_eq!(Colour::parse_css("Lime"), Some(colour(0, 255, 0)));
        assert_eq!(
            Colour::parse_css("rgb(16, 32, 48)"),
            Some(colour(16, 32, 48))
        );
        assert_eq!(
            Colour::parse_css("rgba(16,32,48,0.5)"),
            Some(colour(16, 32, 48))
        );
        assert_eq!(Colour::parse_css("#12"), None);
        assert_eq!(Colour::parse_css("transparent"), None);
        assert_eq!(Colour::parse_css("rgb(1,2)"), None);
        assert_eq!(Colour::parse_css("rgb(300,0,0)"), None);
    }

    #[test]
    fn colour_parses_every_named_value_and_hex_case() {
        let named = [
            ("black", colour(0, 0, 0)),
            ("white", colour(255, 255, 255)),
            ("red", colour(255, 0, 0)),
            ("green", colour(0, 128, 0)),
            ("lime", colour(0, 255, 0)),
            ("blue", colour(0, 0, 255)),
            ("yellow", colour(255, 255, 0)),
            ("cyan", colour(0, 255, 255)),
            ("magenta", colour(255, 0, 255)),
        ];
        for (name, expected) in named {
            assert_eq!(Colour::parse_css(name), Some(expected));
        }
        assert_eq!(Colour::parse_css("BLACK"), Some(colour(0, 0, 0)));
        assert_eq!(Colour::parse_css("#FF8000"), Some(colour(255, 128, 0)));
        assert_eq!(Colour::parse_css("#AbCdEf"), Some(colour(171, 205, 239)));
        assert_eq!(Colour::parse_css("#FF8000AA"), Some(colour(255, 128, 0)));
        assert_eq!(Colour::parse_css("#123456"), Some(colour(18, 52, 86)));
        assert_eq!(Colour::parse_css("#789abc"), Some(colour(120, 154, 188)));
        assert_eq!(Colour::parse_css("#abcdef"), Some(colour(171, 205, 239)));
        assert_eq!(Colour::parse_css("#ABCDEF"), Some(colour(171, 205, 239)));
        assert_eq!(Colour::parse_css("#1020304"), None);
        assert_eq!(Colour::parse_css("#1020304g"), None);
        assert_eq!(Colour::parse_css("#102030g0"), None);
        assert_eq!(Colour::parse_css("#g0203040"), None);
        assert_eq!(Colour::parse_css("#10g03040"), None);
        assert_eq!(Colour::parse_css("#1020g040"), None);
        assert_eq!(Colour::parse_css("#10203g"), None);
        assert_eq!(Colour::parse_css("#1020g0"), None);
        assert_eq!(Colour::parse_css("#102g30"), None);
        assert_eq!(Colour::parse_css("#10g030"), None);
        assert_eq!(Colour::parse_css("#1g2030"), None);
        assert_eq!(Colour::parse_css("#g02030"), None);
        assert_eq!(Colour::parse_css("#"), None);
        assert_eq!(Colour::parse_css("#f-2"), None);
        assert_eq!(Colour::parse_css("#f8-"), None);
        assert_eq!(Colour::parse_css("#-12"), None);
        assert_eq!(Colour::parse_css(""), None);
    }

    #[test]
    fn colour_parses_rgb_and_rgba_boundaries() {
        assert_eq!(
            Colour::parse_css(" rgb( 0 , 255 , 128 ) "),
            Some(colour(0, 255, 128))
        );
        assert_eq!(Colour::parse_css("RGB(1,2,3)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css("rgba(1,2,3,0)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css("rgba(1,2,3,1)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css("rgba(1,2,3,1.0)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css("rgba(1,2,3,.5)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css("rgba(1,2,3,255)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css("rgba(1,2,3,2)"), Some(colour(1, 2, 3)));
        assert_eq!(
            Colour::parse_css("rgba(1, 2, 3, 0.5)"),
            Some(colour(1, 2, 3))
        );
        assert_eq!(
            Colour::parse_css("rgba(1,2,3,000255)"),
            Some(colour(1, 2, 3))
        );
        assert_eq!(Colour::parse_css("rgba(1,2,3,00.5)"), Some(colour(1, 2, 3)));
        assert_eq!(Colour::parse_css(" #ff8000 "), Some(colour(255, 128, 0)));
        assert_eq!(Colour::parse_css(" Yellow "), Some(colour(255, 255, 0)));
        for invalid in [
            "rgb(1,2,3,4)",
            "rgba(1,2,3)",
            "rgba(1,2,3,4,5)",
            "rgb()",
            "rgb(1,2,3",
            "rgb(1,2,3))",
            "rgb (1,2,3)",
            "rgb(-1,0,0)",
            "rgb(1, 2a, 3)",
            "rgb(1,,3)",
            "rgb(65536,0,0)",
            "rgb(1,2,300)",
            "rgba(1,2,3,)",
            "rgba(1,2,3, )",
            "rgba(1,2,3,256)",
            "rgba(1,2,3,1000)",
            "rgba(1,2,3,1.5)",
            "rgba(1,2,3,-1)",
            "rgba(1,2,3,+1)",
            "rgba(1,2,3,-0.5)",
            "rgba(1,2,3,a.5)",
            "rgba(1,2,3,+0.5)",
            "rgba(1,2,3,.5.5)",
            "rgba(1,2,3,0.)",
            "rgba(1,2,3,.5x)",
            "rgba(1,2,3,1.001)",
            "rgba(1,2,3,999999999999999999999999)",
        ] {
            assert_eq!(Colour::parse_css(invalid), None, "input: {invalid}");
        }
    }

    #[test]
    fn push_text_merges_adjacent_text_with_the_same_style() {
        let italic = SpanStyle {
            italic: true,
            ..SpanStyle::default()
        };
        let bold = SpanStyle {
            bold: true,
            ..italic
        };
        let mut spans = Vec::new();
        push_text(&mut spans, italic, "a");
        push_text(&mut spans, italic, "b");
        assert_eq!(
            spans,
            vec![Span::Text {
                text: "ab".to_owned(),
                style: italic,
            }]
        );
        push_text(&mut spans, italic, "");
        assert_eq!(spans.len(), 1);
        push_text(&mut spans, bold, "c");
        assert_eq!(
            spans,
            vec![
                Span::Text {
                    text: "ab".to_owned(),
                    style: italic,
                },
                Span::Text {
                    text: "c".to_owned(),
                    style: bold,
                },
            ]
        );
        push_break(&mut spans);
        push_text(&mut spans, bold, "d");
        assert_eq!(
            spans,
            vec![
                Span::Text {
                    text: "ab".to_owned(),
                    style: italic,
                },
                Span::Text {
                    text: "c".to_owned(),
                    style: bold,
                },
                Span::LineBreak,
                Span::Text {
                    text: "d".to_owned(),
                    style: bold,
                },
            ]
        );
        let mut empty = Vec::new();
        push_text(&mut empty, SpanStyle::default(), "");
        assert!(empty.is_empty());
    }

    #[test]
    fn push_break_keeps_consecutive_breaks_and_trim_breaks_removes_edges() {
        let mut breaks = Vec::new();
        push_break(&mut breaks);
        push_break(&mut breaks);
        assert_eq!(breaks, vec![Span::LineBreak, Span::LineBreak]);
        trim_breaks(&mut breaks);
        assert!(breaks.is_empty());

        let style = SpanStyle::default();
        let mut interior = Vec::new();
        push_text(&mut interior, style, "a");
        push_break(&mut interior);
        push_break(&mut interior);
        push_text(&mut interior, style, "b");
        let before = interior.clone();
        trim_breaks(&mut interior);
        assert_eq!(interior, before);

        let mut edges = Vec::new();
        push_break(&mut edges);
        push_break(&mut edges);
        push_text(&mut edges, style, "a");
        push_break(&mut edges);
        push_break(&mut edges);
        push_text(&mut edges, style, "b");
        push_break(&mut edges);
        trim_breaks(&mut edges);
        assert_eq!(
            edges,
            vec![
                Span::Text {
                    text: "a".to_owned(),
                    style,
                },
                Span::LineBreak,
                Span::LineBreak,
                Span::Text {
                    text: "b".to_owned(),
                    style,
                },
            ]
        );

        let mut text_only = vec![Span::Text {
            text: "x".to_owned(),
            style,
        }];
        let before = text_only.clone();
        trim_breaks(&mut text_only);
        assert_eq!(text_only, before);

        let mut empty = Vec::new();
        trim_breaks(&mut empty);
        assert!(empty.is_empty());
    }

    #[test]
    fn lines_splits_lf_crlf_and_cr() {
        assert_eq!(
            lines("a\r\nb\nc\rd\n").collect::<Vec<_>>(),
            vec![(1, "a"), (2, "b"), (3, "c"), (4, "d")]
        );
        assert_eq!(lines("").collect::<Vec<_>>(), Vec::<(usize, &str)>::new());
        assert_eq!(
            lines("a\r\rb").collect::<Vec<_>>(),
            vec![(1, "a"), (2, ""), (3, "b")]
        );
        assert_eq!(
            lines("a\r\r\nb\r\r\n\r\r\nc\r\rd").collect::<Vec<_>>(),
            vec![(1, "a"), (2, "b"), (3, ""), (4, "c"), (5, ""), (6, "d"),]
        );
    }

    #[test]
    fn lines_handles_terminator_edges_and_unicode() {
        assert_eq!(lines("a").collect::<Vec<_>>(), vec![(1, "a")]);
        assert_eq!(
            lines("a\r\nb").collect::<Vec<_>>(),
            vec![(1, "a"), (2, "b")]
        );
        assert_eq!(lines("a\r").collect::<Vec<_>>(), vec![(1, "a")]);
        assert_eq!(lines("a\n").collect::<Vec<_>>(), vec![(1, "a")]);
        assert_eq!(lines("\n").collect::<Vec<_>>(), vec![(1, "")]);
        assert_eq!(lines("\r\n").collect::<Vec<_>>(), vec![(1, "")]);
        assert_eq!(lines("\r").collect::<Vec<_>>(), vec![(1, "")]);
        assert_eq!(
            lines("a\r\n\r\nb").collect::<Vec<_>>(),
            vec![(1, "a"), (2, ""), (3, "b")]
        );
        assert_eq!(
            lines("a\n\nb").collect::<Vec<_>>(),
            vec![(1, "a"), (2, ""), (3, "b")]
        );
        assert_eq!(
            lines("é\r\n漢").collect::<Vec<_>>(),
            vec![(1, "é"), (2, "漢")]
        );
    }

    #[test]
    fn lines_yields_lines_lazily_with_one_based_numbers() {
        let mut iter = lines("a\nb\r\nc\rd");
        assert_eq!(iter.next(), Some((1, "a")));
        assert_eq!(iter.next(), Some((2, "b")));
        assert_eq!(iter.next(), Some((3, "c")));
        assert_eq!(iter.next(), Some((4, "d")));
        assert_eq!(iter.next(), None);
    }

    #[test]
    fn strip_bom_removes_only_a_leading_bom() {
        assert_eq!(strip_bom("\u{feff}a\u{feff}"), "a\u{feff}");
        assert_eq!(strip_bom("a\u{feff}"), "a\u{feff}");
        assert_eq!(strip_bom("abc"), "abc");
        assert_eq!(strip_bom("\u{feff}"), "");
        assert_eq!(strip_bom(""), "");
    }

    #[test]
    fn parse_timestamp_accepts_comma_dot_and_optional_hours() {
        assert_eq!(parse_timestamp("00:01:02,345"), ms(62_345));
        assert_eq!(parse_timestamp("00:01:02.345"), ms(62_345));
        assert_eq!(parse_timestamp("01:02,345"), ms(62_345));
        assert_eq!(parse_timestamp("00:59:59,999"), ms(3_599_999));
        assert_eq!(parse_timestamp("01:02,5"), ms(62_500));
        assert_eq!(parse_timestamp("01:02.05"), ms(62_050));
        assert_eq!(parse_timestamp("1:02:03,004"), ms(3_723_004));
        assert_eq!(parse_timestamp("  01:02,345  "), ms(62_345));
        assert_eq!(parse_timestamp("00:00:00,000"), ms(0));
        assert_eq!(parse_timestamp("00:00:00.005"), ms(5));
        assert_eq!(parse_timestamp("123:00:00,000"), ms(442_800_000));
        assert_eq!(parse_timestamp("2562047:47:16,854"), ms(9_223_372_036_854));
    }

    #[test]
    fn parse_timestamp_rejects_bad_fields_and_overflow() {
        assert_eq!(parse_timestamp("00:60:00,000"), None);
        assert_eq!(parse_timestamp("00:00:60,000"), None);
        assert_eq!(parse_timestamp("01:02:03"), None);
        assert_eq!(parse_timestamp("-00:00:01,000"), None);
        assert_eq!(parse_timestamp("00:00:00.1234"), None);
        assert_eq!(parse_timestamp("x"), None);
        assert_eq!(parse_timestamp("99999999999999999999:00:00,000"), None);
        assert_eq!(parse_timestamp("9223372036854775808:00:00,000"), None);
        assert_eq!(parse_timestamp("3000000000000:00:00,000"), None);
        assert_eq!(parse_timestamp("3000000000:00:00,000"), None);
        assert_eq!(parse_timestamp("2562047788015:13:00,000"), None);
        assert_eq!(parse_timestamp("2562047788015:12:56,000"), None);
        assert_eq!(parse_timestamp("2562047788015:12:55,808"), None);
        assert_eq!(parse_timestamp("2562047:47:16,855"), None);
        for invalid in [
            "",
            "   ",
            "00:00:00,",
            "00:00:00,.",
            "00:00:00;000",
            ":00,000",
            "00:0,000",
            "0:00,000",
            "00:00:0a,000",
            "00:00:00,00a",
            "+00:00:01,000",
            "00:00:01,000:00",
            "00:00:01.000.5",
            "00:00:01,000,5",
            "::00,000",
            "0a:00:00,000",
            "0a:00,000",
            "00:0a:00,000",
            "00:00:00,000:",
            "00:00:00.",
            "00:00:00,",
            "00:00:00.12345",
            "00:00:00.99999999",
            "00:00:00,+1",
            "00:000,000",
            "000:00,000",
        ] {
            assert_eq!(parse_timestamp(invalid), None, "input: {invalid}");
        }
    }
}
