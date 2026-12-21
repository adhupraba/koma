//! `MicroDVD` subtitle parsing.

use crate::ParseError;
use crate::cue::{
    Colour, Cue, MAX_CUE_TEXT_BYTES, Span, SpanStyle, lines, push_break as push_span_break,
    push_text, sort_cues, strip_bom, trim_breaks,
};
use koma_core::MediaTime;

/// The exclusive upper bound of a signed 64-bit integer as an `f64`; exactly `2^63`.
const I64_LIMIT: f64 = 9_223_372_036_854_775_808.0;

/// Parses a `MicroDVD` subtitle document using the frame rate from its `{1}{1}fps` line.
///
/// The first non-empty line must be an fps marker such as `{1}{1}25.000`; later lines are cues.
/// Frame numbers are converted to nanoseconds with the marker's frame rate, styling codes are
/// mapped to spans, `|` becomes a line break and `{n}{}` ends at the next cue's start.
///
/// # Errors
///
/// Returns [`ParseError::MissingFrameRate`] when no fps marker exists,
/// [`ParseError::InvalidFrameRate`] when the marker is not finite and positive,
/// [`ParseError::InvalidTiming`] with the first bad line when no cue survives and a line had a
/// timing error, or [`ParseError::Malformed`] with the first bad line when no cue survives and the
/// remaining non-empty input is malformed. Blank input without an fps marker is missing a frame
/// rate.
pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError> {
    parse_document(input, None)
}

/// Parses a `MicroDVD` subtitle document, using `frame_rate` when no `{1}{1}fps` line exists.
///
/// An fps line overrides `frame_rate`. The parser follows the same rules and error behaviour as
/// [`parse`].
///
/// # Errors
///
/// Returns [`ParseError::InvalidFrameRate`] when `frame_rate` or an fps line is not finite and
/// positive, or [`ParseError::InvalidTiming`]/[`ParseError::Malformed`] as described for [`parse`].
pub fn parse_with_frame_rate(input: &str, frame_rate: f64) -> Result<Vec<Cue>, ParseError> {
    if !valid_rate(frame_rate) {
        return Err(ParseError::InvalidFrameRate);
    }
    parse_document(input, Some(frame_rate))
}

fn parse_document(input: &str, fallback_rate: Option<f64>) -> Result<Vec<Cue>, ParseError> {
    let text = strip_bom(input);
    let mut source_lines = lines(text);
    let mut fps_line = None;
    let mut first_line = None;
    loop {
        match source_lines.next() {
            Some((_, line)) if line.trim().is_empty() => {}
            Some((number, line)) => {
                if let Some(rate) = fps_from_line(line) {
                    if !valid_rate(rate) {
                        return Err(ParseError::InvalidFrameRate);
                    }
                    fps_line = Some(rate);
                } else {
                    first_line = Some((number, line));
                }
                break;
            }
            None => break,
        }
    }

    let frame_rate = match fps_line {
        Some(rate) => rate,
        None => match fallback_rate {
            Some(rate) => rate,
            None => return Err(ParseError::MissingFrameRate),
        },
    };

    let mut entries = Vec::new();
    let mut first_timing = None;
    let mut first_malformed = None;
    for (number, line) in first_line.into_iter().chain(source_lines) {
        if line.trim().is_empty() {
            continue;
        }
        match parse_cue_line(number, line) {
            LineResult::Entry(entry) => entries.push(entry),
            LineResult::TimingError => record_timing(&mut first_timing, number),
            LineResult::Malformed => {
                if first_malformed.is_none() {
                    first_malformed = Some(number);
                }
            }
        }
    }

    entries.sort_by_key(|entry| entry.start);
    let mut cues = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let end_frames = match entry.end {
            Some(end) => end,
            None => {
                if let Some(next) = entries.get(index + 1) {
                    next.start
                } else {
                    record_timing(&mut first_timing, entry.line);
                    continue;
                }
            }
        };
        let Some(start) = frame_to_time(entry.start, frame_rate) else {
            record_timing(&mut first_timing, entry.line);
            continue;
        };
        let Some(end) = frame_to_time(end_frames, frame_rate) else {
            record_timing(&mut first_timing, entry.line);
            continue;
        };
        if end <= start {
            record_timing(&mut first_timing, entry.line);
            continue;
        }
        let mut spans = parse_text(entry.text);
        trim_breaks(&mut spans);
        cues.push(Cue {
            start,
            end,
            text: spans,
            position: None,
        });
    }

    if !cues.is_empty() {
        sort_cues(&mut cues);
        Ok(cues)
    } else if let Some(line) = first_timing {
        Err(ParseError::InvalidTiming { line })
    } else if let Some(line) = first_malformed {
        Err(ParseError::Malformed { line })
    } else {
        Ok(Vec::new())
    }
}

fn valid_rate(rate: f64) -> bool {
    rate.is_finite() && rate > 0.0
}

fn fps_from_line(line: &str) -> Option<f64> {
    let rest = line.strip_prefix("{1}{1}")?;
    rest.trim().parse::<f64>().ok()
}

fn record_timing(first: &mut Option<usize>, line: usize) {
    *first = Some(match *first {
        Some(existing) => existing.min(line),
        None => line,
    });
}

struct Entry<'a> {
    line: usize,
    start: i64,
    end: Option<i64>,
    text: &'a str,
}

enum LineResult<'a> {
    Entry(Entry<'a>),
    TimingError,
    Malformed,
}

enum IntField {
    Value(i64),
    Overflow,
}

fn parse_frame_field(field: &str) -> Option<IntField> {
    let digits = field.strip_prefix('-').unwrap_or(field);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(match field.parse::<i64>() {
        Ok(value) => IntField::Value(value),
        Err(_) => IntField::Overflow,
    })
}

fn parse_cue_line(number: usize, line: &str) -> LineResult<'_> {
    let Some(after_start) = line.strip_prefix('{') else {
        return LineResult::Malformed;
    };
    let Some((start_field, after_start_close)) = after_start.split_once('}') else {
        return LineResult::Malformed;
    };
    let Some(after_end_open) = after_start_close.strip_prefix('{') else {
        return LineResult::Malformed;
    };
    let Some((end_field, text)) = after_end_open.split_once('}') else {
        return LineResult::Malformed;
    };

    let Some(start_parsed) = parse_frame_field(start_field) else {
        return LineResult::Malformed;
    };
    let end_parsed = if end_field.is_empty() {
        None
    } else {
        let Some(end) = parse_frame_field(end_field) else {
            return LineResult::Malformed;
        };
        Some(end)
    };
    let start = match start_parsed {
        IntField::Value(value) => value,
        IntField::Overflow => return LineResult::TimingError,
    };
    let end = match end_parsed {
        None => None,
        Some(IntField::Overflow) => return LineResult::TimingError,
        Some(IntField::Value(value)) => Some(value),
    };
    LineResult::Entry(Entry {
        line: number,
        start,
        end,
        text,
    })
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "frame counts and rounded nanosecond times are exactly range-checked against I64_LIMIT before the cast"
)]
fn frame_to_time(frame: i64, frame_rate: f64) -> Option<MediaTime> {
    let value = ((frame as f64) * 1_000_000_000.0 / frame_rate).round();
    if (-I64_LIMIT..I64_LIMIT).contains(&value) {
        Some(MediaTime::from_nanos(value as i64))
    } else {
        None
    }
}

struct CueText {
    spans: Vec<Span>,
    bytes: usize,
}

impl CueText {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            bytes: 0,
        }
    }

    fn push_text(&mut self, style: SpanStyle, text: &str) {
        let remaining = MAX_CUE_TEXT_BYTES - self.bytes;
        if text.len() <= remaining {
            push_text(&mut self.spans, style, text);
            self.bytes += text.len();
            return;
        }
        let mut end = 0;
        for (index, _) in text.char_indices() {
            if index > remaining {
                break;
            }
            end = index;
        }
        push_text(&mut self.spans, style, &text[..end]);
        self.bytes = MAX_CUE_TEXT_BYTES;
    }

    fn push_break(&mut self) {
        if self.bytes == MAX_CUE_TEXT_BYTES {
            return;
        }
        push_span_break(&mut self.spans);
        self.bytes += 1;
    }
}

fn merged_style(cue: SpanStyle, line: SpanStyle) -> SpanStyle {
    SpanStyle {
        italic: cue.italic || line.italic,
        bold: cue.bold || line.bold,
        underline: cue.underline || line.underline,
        colour: line.colour.or(cue.colour),
    }
}

fn parse_text(raw: &str) -> Vec<Span> {
    let mut out = CueText::new();
    let mut cue_style = SpanStyle::default();
    let mut line_style = SpanStyle::default();
    let mut rest = raw;
    let mut at_line_start = true;
    while let Some(first) = rest.chars().next() {
        if at_line_start && let Some(after_slash) = rest.strip_prefix('/') {
            line_style.italic = true;
            at_line_start = false;
            rest = after_slash;
            continue;
        }
        match first {
            '|' => {
                out.push_break();
                line_style = SpanStyle::default();
                at_line_start = true;
                rest = &rest[1..];
            }
            '{' => {
                let after_open = &rest[1..];
                if let Some(offset) = after_open.find(['}', '{', '|']) {
                    let (inner, tail) = after_open.split_at(offset);
                    let style = merged_style(cue_style, line_style);
                    if let Some(after_close) = tail.strip_prefix('}') {
                        if matches!(inner.as_bytes(), [tag, b':', ..] if tag.is_ascii_alphabetic())
                        {
                            apply_code(inner, &mut cue_style, &mut line_style);
                        } else {
                            out.push_text(style, "{");
                            out.push_text(style, inner);
                            out.push_text(style, "}");
                            at_line_start = false;
                        }
                        rest = after_close;
                    } else {
                        out.push_text(style, "{");
                        out.push_text(style, inner);
                        at_line_start = false;
                        rest = tail;
                    }
                } else {
                    out.push_text(merged_style(cue_style, line_style), rest);
                    break;
                }
            }
            _ => {
                let after_first = &rest[first.len_utf8()..];
                let (chunk, tail) = match after_first.find(['{', '|']) {
                    Some(offset) => {
                        let tail = &after_first[offset..];
                        (&rest[..rest.len() - tail.len()], tail)
                    }
                    None => (rest, ""),
                };
                out.push_text(merged_style(cue_style, line_style), chunk);
                at_line_start = false;
                rest = tail;
            }
        }
    }
    out.spans
}

fn apply_code(block: &str, cue: &mut SpanStyle, line: &mut SpanStyle) {
    match block {
        "y:i" => line.italic = true,
        "y:b" => line.bold = true,
        "y:u" => line.underline = true,
        "Y:i" => cue.italic = true,
        "Y:b" => cue.bold = true,
        "Y:u" => cue.underline = true,
        _ => apply_colour_code(block, cue, line),
    }
}

fn apply_colour_code(block: &str, cue: &mut SpanStyle, line: &mut SpanStyle) {
    if let Some(hex) = block.strip_prefix("c:$") {
        set_colour(&mut line.colour, hex);
    } else if let Some(hex) = block.strip_prefix("C:$") {
        set_colour(&mut cue.colour, hex);
    }
}

fn set_colour(target: &mut Option<Colour>, hex: &str) {
    if let Some(colour) = parse_bgr_hex(hex) {
        *target = Some(colour);
    }
}

fn parse_bgr_hex(value: &str) -> Option<Colour> {
    let bytes = value.as_bytes();
    if bytes.len() != 6 {
        return None;
    }
    Some(Colour {
        red: hex_byte(bytes[4], bytes[5])?,
        green: hex_byte(bytes[2], bytes[3])?,
        blue: hex_byte(bytes[0], bytes[1])?,
    })
}

fn hex_byte(high: u8, low: u8) -> Option<u8> {
    Some(hex_digit(high)? * 16 + hex_digit(low)?)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ParseError;
    use crate::cue::{Colour, MAX_CUE_TEXT_BYTES, Span, SpanStyle};
    use koma_core::MediaTime;

    fn ns(nanos: i64) -> MediaTime {
        MediaTime::from_nanos(nanos)
    }

    fn text(value: &str, style: SpanStyle) -> Span {
        Span::Text {
            text: value.to_owned(),
            style,
        }
    }

    fn plain(value: &str) -> Span {
        text(value, SpanStyle::default())
    }

    fn italic() -> SpanStyle {
        SpanStyle {
            italic: true,
            ..SpanStyle::default()
        }
    }

    fn bold() -> SpanStyle {
        SpanStyle {
            bold: true,
            ..SpanStyle::default()
        }
    }

    fn underlined() -> SpanStyle {
        SpanStyle {
            underline: true,
            ..SpanStyle::default()
        }
    }

    fn coloured(red: u8, green: u8, blue: u8) -> SpanStyle {
        SpanStyle {
            colour: Some(Colour { red, green, blue }),
            ..SpanStyle::default()
        }
    }

    fn red() -> SpanStyle {
        coloured(255, 0, 0)
    }

    fn green() -> SpanStyle {
        coloured(0, 255, 0)
    }

    fn bold_green() -> SpanStyle {
        SpanStyle {
            bold: true,
            ..green()
        }
    }

    fn italic_bold() -> SpanStyle {
        SpanStyle {
            italic: true,
            ..bold()
        }
    }

    fn cue(start: i64, end: i64, text: Vec<Span>) -> Cue {
        Cue {
            start: ns(start),
            end: ns(end),
            text,
            position: None,
        }
    }

    fn frames(start: i64, end: i64, text: Vec<Span>) -> Cue {
        cue(start * 40_000_000, end * 40_000_000, text)
    }

    fn parse_25(input: &str) -> Result<Vec<Cue>, ParseError> {
        parse_with_frame_rate(input, 25.0)
    }

    #[test]
    fn fps_line_sets_the_frame_rate_and_is_not_a_cue() {
        let cues = parse("{1}{1}25.000\n{25}{50}Hello\n").unwrap();
        assert_eq!(cues, vec![frames(25, 50, vec![plain("Hello")])]);
        let cues = parse("{1}{1}25.000 \n{25}{50}Hello\n").unwrap();
        assert_eq!(cues, vec![frames(25, 50, vec![plain("Hello")])]);
    }

    #[test]
    fn explicit_frame_rate_is_used_when_no_fps_line_exists() {
        assert_eq!(
            parse_with_frame_rate("{25}{50}Hello\n", 25.0).unwrap(),
            vec![frames(25, 50, vec![plain("Hello")])]
        );
        assert_eq!(
            parse_with_frame_rate("{30}{60}Hello\n", 29.97).unwrap(),
            vec![cue(1_001_001_001, 2_002_002_002, vec![plain("Hello")])]
        );
        assert_eq!(
            parse_with_frame_rate("{1}{1}25.000\n{25}{50}Hello\n", 50.0).unwrap(),
            vec![frames(25, 50, vec![plain("Hello")])]
        );
    }

    #[test]
    fn frames_convert_to_media_time_rounded_to_the_nearest_nanosecond() {
        assert_eq!(
            parse_with_frame_rate("{24}{48}Hello\n", 23.976).unwrap(),
            vec![cue(1_001_001_001, 2_002_002_002, vec![plain("Hello")])]
        );
        assert_eq!(
            parse_with_frame_rate("{1}{2}Hello\n", 25.0).unwrap(),
            vec![cue(40_000_000, 80_000_000, vec![plain("Hello")])]
        );
        assert_eq!(
            parse_with_frame_rate("{0}{1}Hello\n", 25.0).unwrap(),
            vec![cue(0, 40_000_000, vec![plain("Hello")])]
        );
        assert_eq!(
            parse_with_frame_rate("{1}{2}Hello\n", 3.0).unwrap(),
            vec![cue(333_333_333, 666_666_667, vec![plain("Hello")])]
        );
        assert_eq!(
            parse_with_frame_rate("{0}{9223372036854775807}Hello\n", 25.0),
            Err(ParseError::InvalidTiming { line: 1 })
        );
    }

    #[test]
    fn pipe_is_a_line_break_and_microdvd_codes_map_styles() {
        assert_eq!(
            parse_25("{0}{25}Hello|world\n").unwrap()[0].text,
            vec![plain("Hello"), Span::LineBreak, plain("world")]
        );
        assert_eq!(
            parse_25("{0}{25}{y:i}italic\n").unwrap()[0].text,
            vec![text("italic", italic())]
        );
        assert_eq!(
            parse_25("{0}{25}{Y:b}bold\n").unwrap()[0].text,
            vec![text("bold", bold())]
        );
        assert_eq!(
            parse_25("{0}{25}{y:u}under\n").unwrap()[0].text,
            vec![text("under", underlined())]
        );
        assert_eq!(
            parse_25("{0}{25}{c:$0000FF}red\n").unwrap()[0].text,
            vec![text("red", red())]
        );
        assert_eq!(
            parse_25("{0}{25}/italic|plain|/also\n").unwrap()[0].text,
            vec![
                text("italic", italic()),
                Span::LineBreak,
                plain("plain"),
                Span::LineBreak,
                text("also", italic()),
            ]
        );
        assert_eq!(
            parse_25("{0}{25}{f:Arial}{s:12}{P:1,2}visible{f:Other}\n").unwrap()[0].text,
            vec![plain("visible")]
        );
        assert_eq!(
            parse_25("{0}{25}Meet at {10:30}\n").unwrap()[0].text,
            vec![plain("Meet at {10:30}")]
        );
        assert_eq!(
            parse_25("{0}{25}{1:2}\n").unwrap()[0].text,
            vec![plain("{1:2}")]
        );
        assert_eq!(
            parse_25("{0}{25}{f:Arial}{s:12}{P:1,2}{q:x}visible\n").unwrap()[0].text,
            vec![plain("visible")]
        );
    }

    #[test]
    fn lowercase_codes_apply_to_current_line_and_uppercase_to_the_cue() {
        for (code, style) in [("y:i", italic()), ("y:b", bold()), ("y:u", underlined())] {
            let input = format!("{{0}}{{25}}{{{code}}}One|Two\n");
            assert_eq!(
                parse_25(&input).unwrap()[0].text,
                vec![text("One", style), Span::LineBreak, plain("Two")],
                "line code {code}"
            );
        }
        for (code, style) in [("Y:i", italic()), ("Y:b", bold()), ("Y:u", underlined())] {
            let input = format!("{{0}}{{25}}{{{code}}}One|Two\n");
            assert_eq!(
                parse_25(&input).unwrap()[0].text,
                vec![text("One", style), Span::LineBreak, text("Two", style),],
                "cue code {code}"
            );
        }

        assert_eq!(
            parse_25("{0}{25}{c:$0000FF}One|Two\n").unwrap()[0].text,
            vec![text("One", red()), Span::LineBreak, plain("Two")]
        );
        assert_eq!(
            parse_25("{0}{25}{C:$0000FF}One|Two\n").unwrap()[0].text,
            vec![text("One", red()), Span::LineBreak, text("Two", red()),]
        );
        assert_eq!(
            parse_25("{0}{25}{C:$0000FF}One|{c:$00FF00}Two|Three\n").unwrap()[0].text,
            vec![
                text("One", red()),
                Span::LineBreak,
                text("Two", green()),
                Span::LineBreak,
                text("Three", red()),
            ]
        );

        let cues = parse_25("{0}{25}{Y:i}{C:$0000FF}First\n{25}{50}Second\n").unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(
            cues[0].text,
            vec![text(
                "First",
                SpanStyle {
                    italic: true,
                    ..red()
                }
            )]
        );
        assert_eq!(cues[1].text, vec![plain("Second")]);
    }

    #[test]
    fn empty_end_frame_ends_at_the_next_cue_start() {
        assert_eq!(
            parse_25("{10}{}Hello\n{25}{30}Next\n").unwrap(),
            vec![
                frames(10, 25, vec![plain("Hello")]),
                frames(25, 30, vec![plain("Next")]),
            ]
        );
        assert_eq!(
            parse_25("{10}{}First\n{25}{}Second\n{30}{40}Third\n").unwrap(),
            vec![
                frames(10, 25, vec![plain("First")]),
                frames(25, 30, vec![plain("Second")]),
                frames(30, 40, vec![plain("Third")]),
            ]
        );
        assert_eq!(
            parse_25("{10}{}Hello\n{10}{30}Next\n").unwrap(),
            vec![frames(10, 30, vec![plain("Next")])]
        );
        assert_eq!(
            parse_25("{25}{}Hello\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{0}{25}Good\n{25}{}Open\n").unwrap(),
            vec![frames(0, 25, vec![plain("Good")])]
        );
        assert_eq!(
            parse_25("{25}{30}Next\n{10}{}Hello\n").unwrap(),
            vec![
                frames(10, 25, vec![plain("Hello")]),
                frames(25, 30, vec![plain("Next")]),
            ]
        );
    }

    #[test]
    fn missing_fps_line_and_rate_is_refused() {
        assert_eq!(parse("{0}{25}Hello\n"), Err(ParseError::MissingFrameRate));
        assert_eq!(parse(""), Err(ParseError::MissingFrameRate));
        assert_eq!(parse(" \n\t\n"), Err(ParseError::MissingFrameRate));
        assert_eq!(parse("hello\n"), Err(ParseError::MissingFrameRate));
        assert_eq!(parse("{1}{1}25.000\n"), Ok(Vec::new()));
    }

    #[test]
    fn zero_nan_infinite_and_negative_rates_are_refused() {
        for rate in [0.0, -0.0, -25.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                parse_with_frame_rate("{0}{25}Hello\n", rate),
                Err(ParseError::InvalidFrameRate),
                "rate {rate}"
            );
        }
        for marker in [
            "{1}{1}0",
            "{1}{1}-0",
            "{1}{1}-25",
            "{1}{1}nan",
            "{1}{1}NaN",
            "{1}{1}inf",
            "{1}{1}-inf",
            "{1}{1}1e999",
        ] {
            let input = format!("{marker}\n{{0}}{{25}}Hello\n");
            assert_eq!(
                parse(&input),
                Err(ParseError::InvalidFrameRate),
                "marker {marker}"
            );
        }
    }

    #[test]
    fn malformed_and_timing_error_lines_are_classified_separately() {
        let good = frames(0, 25, vec![plain("Good")]);
        for input in [
            "{0}{25}Good\n{10}{5}Reversed\n",
            "{0}{25}Good\n{99999999999999999999}{1}Overflow\n",
            "{0}{25}Good\n{9223372036854775808}{1}Overflow\n",
            "{0}{25}Good\n{-9223372036854775809}{1}Underflow\n",
            "{0}{25}Good\n{9223372036854775807}{0}TooLate\n",
            "{0}{25}Good\n{9223372036854775807}{9223372036854775807}Convert\n",
            "{0}{25}Good\n{0}{9223372036854775807}EndOverflow\n",
            "{0}{25}Good\n{10}{}Unresolved\n",
        ] {
            assert_eq!(
                parse_25(input).unwrap(),
                vec![good.clone()],
                "input {input:?}"
            );
        }
        assert_eq!(
            parse_25("{0}{25}Good\n{99999999999999999999}{1}x\n").unwrap(),
            vec![good.clone()]
        );

        assert_eq!(
            parse_25("{10}{5}First\n\n{99999999999999999999}{1}Second\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{30}{20}FirstBad\n\n{10}{5}SecondBad\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{99999999999999999999}{1}FirstBad\n{10}{5}SecondBad\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("garbage\n{10}{5}Bad\n"),
            Err(ParseError::InvalidTiming { line: 2 })
        );
        assert_eq!(
            parse("{1}{1}25.000\n\n{10}{5}Bad\n"),
            Err(ParseError::InvalidTiming { line: 3 })
        );

        for bad in [
            "hello",
            "{abc}{10}x",
            "{10}{abc}x",
            "{10}text",
            "{10",
            "{10}{20",
            "{10{20}",
            "{}{10}x",
            "{+1}{10}x",
            "{1}{+10}x",
            "{ 1}{10}x",
            "{1 }{10}x",
            "{1}{10 }x",
            " {1}{10}x",
            "}10{20}x",
            "{-}{10}x",
            "{99999999999999999999}{abc}x",
            "{abc}{9223372036854775808}x",
        ] {
            assert_eq!(
                parse_25(&format!("{bad}\n")),
                Err(ParseError::Malformed { line: 1 }),
                "input {bad}"
            );
        }
        assert_eq!(
            parse_25("hello\n{abc}{10}x\n"),
            Err(ParseError::Malformed { line: 1 })
        );
        assert_eq!(
            parse_25("\n  \nnot a cue\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(
            parse("{1}{1}25.000\n\nhello\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(
            parse_25("{9223372036854775807}{0}TooLate\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{99999999999999999999}{9223372036854775808}x\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{1}{99999999999999999999}x\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{99999999999999999999}{}\n"),
            Err(ParseError::InvalidTiming { line: 1 })
        );
        assert_eq!(
            parse_25("{-10}{-5}Negative\n").unwrap(),
            vec![cue(-400_000_000, -200_000_000, vec![plain("Negative")])]
        );
        assert_eq!(parse_25("\n \n\t\n"), Ok(Vec::new()));
    }

    #[test]
    fn leading_and_trailing_line_breaks_are_trimmed() {
        assert_eq!(
            parse_25("{0}{25}|Hello|\n").unwrap()[0].text,
            vec![plain("Hello")]
        );
        assert_eq!(
            parse_25("{0}{25}a||b\n").unwrap()[0].text,
            vec![plain("a"), Span::LineBreak, Span::LineBreak, plain("b"),]
        );
        assert_eq!(parse_25("{0}{25}|||\n").unwrap()[0].text, Vec::new());
    }

    #[test]
    fn cr_only_files_parse_like_lf() {
        let lf = "{1}{1}25.000\n{0}{25}One|Two\n{25}{50}Three\n";
        let expected = parse(lf).unwrap();
        let cr = lf.replace('\n', "\r");
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(parse(lf).unwrap(), expected);
        assert_eq!(parse(&cr).unwrap(), expected);
        assert_eq!(parse(&crlf).unwrap(), expected);
    }

    #[test]
    fn cues_are_sorted_and_overlaps_are_kept() {
        let input = concat!(
            "{25}{75}Late\n",
            "{0}{50}First long\n",
            "{0}{25}First short\n",
            "{10}{80}Overlap\n",
        );
        assert_eq!(
            parse_25(input).unwrap(),
            vec![
                frames(0, 50, vec![plain("First long")]),
                frames(0, 25, vec![plain("First short")]),
                frames(10, 80, vec![plain("Overlap")]),
                frames(25, 75, vec![plain("Late")]),
            ]
        );
    }

    #[test]
    fn fixture_sample_sub_parses_expected_cues() {
        let cues = parse(include_str!("../tests/fixtures/formats/sample.sub")).unwrap();
        assert_eq!(
            cues,
            vec![
                frames(
                    25,
                    75,
                    vec![
                        text("A quiet street", italic()),
                        Span::LineBreak,
                        plain("in the rain"),
                    ],
                ),
                frames(
                    75,
                    125,
                    vec![
                        text("The lantern ", bold()),
                        text("glows", bold_green()),
                        Span::LineBreak,
                        text("by the door", bold()),
                    ],
                ),
            ]
        );
    }

    #[test]
    fn bom_and_leading_blank_lines_are_handled_and_only_the_first_fps_line_counts() {
        let input = "\u{feff}\n \t\n{1}{1}25.000\n\n{25}{50}Bom\n{1}{1}30\n";
        assert_eq!(
            parse(input).unwrap(),
            vec![frames(25, 50, vec![plain("Bom")])]
        );
        assert_eq!(
            parse("\u{feff}{1}{1}25.000\n{25}{50}Attached\n").unwrap(),
            vec![frames(25, 50, vec![plain("Attached")])]
        );
        assert_eq!(
            parse_with_frame_rate("\u{feff}\n\n{25}{50}Bom\n", 25.0).unwrap(),
            vec![frames(25, 50, vec![plain("Bom")])]
        );
        assert_eq!(
            parse_with_frame_rate("{0}{25}First\n\n  \n{25}{50}Second\n", 25.0).unwrap(),
            vec![
                frames(0, 25, vec![plain("First")]),
                frames(25, 50, vec![plain("Second")]),
            ]
        );
    }

    #[test]
    fn non_numeric_first_line_is_not_an_fps_marker() {
        assert_eq!(
            parse("{1}{1}hello\n{0}{25}Hi\n"),
            Err(ParseError::MissingFrameRate)
        );
        assert_eq!(
            parse_with_frame_rate("{1}{1}hello\n{0}{25}Hi\n", 25.0).unwrap(),
            vec![frames(0, 25, vec![plain("Hi")])]
        );
    }

    #[test]
    fn unusual_text_braces_slashes_and_colours_are_handled() {
        assert_eq!(
            parse_25("{0}{25}a/b\n").unwrap()[0].text,
            vec![plain("a/b")]
        );
        assert_eq!(
            parse_25("{0}{25}{y:b}/a\n").unwrap()[0].text,
            vec![text("a", italic_bold())]
        );
        assert_eq!(
            parse_25("{0}{25}{not a code}\n").unwrap()[0].text,
            vec![plain("{not a code}")]
        );
        assert_eq!(parse_25("{0}{25}{}\n").unwrap()[0].text, vec![plain("{}")]);
        assert_eq!(
            parse_25("{0}{25}{unclosed\n").unwrap()[0].text,
            vec![plain("{unclosed")]
        );
        assert_eq!(
            parse_25("{0}{25}a{b|c\n").unwrap()[0].text,
            vec![plain("a{b"), Span::LineBreak, plain("c"),]
        );
        assert_eq!(
            parse_25("{0}{25}{unclosed|/italic|tail\n").unwrap()[0].text,
            vec![
                plain("{unclosed"),
                Span::LineBreak,
                text("italic", italic()),
                Span::LineBreak,
                plain("tail"),
            ]
        );
        assert_eq!(
            parse_25("{0}{25}{unclosed||x\n").unwrap()[0].text,
            vec![
                plain("{unclosed"),
                Span::LineBreak,
                Span::LineBreak,
                plain("x"),
            ]
        );
        assert_eq!(
            parse_25("{0}{25}{unclosed|//y\n").unwrap()[0].text,
            vec![plain("{unclosed"), Span::LineBreak, text("/y", italic()),]
        );
        assert_eq!(
            parse_25("{0}{25}//a\n").unwrap()[0].text,
            vec![text("/a", italic())]
        );
        assert_eq!(
            parse_25("{0}{25}{q:x}kept\n").unwrap()[0].text,
            vec![plain("kept")]
        );
        assert_eq!(
            parse_25("{0}{25}{c:$112233}blue\n").unwrap()[0].text,
            vec![text("blue", coloured(51, 34, 17))]
        );
        assert_eq!(
            parse_25("{0}{25}{C:$ABCDEF}blue\n").unwrap()[0].text,
            vec![text("blue", coloured(239, 205, 171))]
        );
        assert_eq!(
            parse_25("{0}{25}{c:$aabbcc}lower\n").unwrap()[0].text,
            vec![text("lower", coloured(204, 187, 170))]
        );
        for bad_colour in [
            "{c:$12345}",
            "{c:$1234567}",
            "{c:$}",
            "{c:$G00000}",
            "{c:$0G0000}",
            "{c:$0000GG}",
            "{c:$00GG00}",
            "{c:$GG0000}",
            "{C:$GGGGGG}",
            "{C:$00}",
        ] {
            assert_eq!(
                parse_25(&format!("{{0}}{{25}}{bad_colour}kept\n")).unwrap()[0].text,
                vec![plain("kept")],
                "colour {bad_colour}"
            );
        }
    }

    #[test]
    fn unclosed_braces_keep_following_text_breaks_and_codes() {
        assert_eq!(
            parse_25("{0}{25}{unclosed|line2{y:i}italic\n").unwrap()[0].text,
            vec![
                plain("{unclosed"),
                Span::LineBreak,
                plain("line2"),
                text("italic", italic()),
            ]
        );
        assert_eq!(
            parse_25("{0}{25}a {b {y:i}c\n").unwrap()[0].text,
            vec![plain("a {b "), text("c", italic())]
        );
        assert_eq!(
            parse_25("{0}{25}{a|b}\n").unwrap()[0].text,
            vec![plain("{a"), Span::LineBreak, plain("b}")]
        );
        assert_eq!(
            parse_25("{0}{25}{not a code}/a\n").unwrap()[0].text,
            vec![plain("{not a code}/a")]
        );
        assert_eq!(
            parse_25("{0}{25}{unclosed{y:i}/b\n").unwrap()[0].text,
            vec![plain("{unclosed"), text("/b", italic())]
        );
    }

    #[test]
    fn cue_text_at_the_byte_cap_keeps_exactly_the_cap() {
        let line = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("{{0}}{{25}}{line}\n");
        assert_eq!(parse_25(&input).unwrap()[0].text, vec![plain(&line)]);

        let with_pipe = format!("{{0}}{{25}}{line}|b\n");
        assert_eq!(parse_25(&with_pipe).unwrap()[0].text, vec![plain(&line)]);

        let one_over = "a".repeat(MAX_CUE_TEXT_BYTES + 1);
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("{{0}}{{25}}{one_over}\n");
        assert_eq!(parse_25(&input).unwrap()[0].text, vec![plain(&kept)]);
    }

    #[test]
    fn cue_text_truncates_at_a_multibyte_character_boundary() {
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let line = format!("{kept}éb");
        let input = format!("{{0}}{{25}}{line}\n");
        assert_eq!(parse_25(&input).unwrap()[0].text, vec![plain(&kept)]);

        let boundary = format!("{}b", "a".repeat(MAX_CUE_TEXT_BYTES));
        let full = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("{{0}}{{25}}{boundary}\n");
        assert_eq!(parse_25(&input).unwrap()[0].text, vec![plain(&full)]);
    }

    #[test]
    fn line_breaks_count_toward_the_cue_text_cap() {
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let input = format!("{{0}}{{25}}{kept}|b\n");
        assert_eq!(parse_25(&input).unwrap()[0].text, vec![plain(&kept)]);
    }

    #[test]
    fn frame_to_time_checks_exact_bounds_non_finite_and_negative_values() {
        assert_eq!(frame_to_time(0, 25.0), Some(ns(0)));
        assert_eq!(frame_to_time(1, 1.0), Some(ns(1_000_000_000)));
        assert_eq!(frame_to_time(-1, 1.0), Some(ns(-1_000_000_000)));
        assert_eq!(frame_to_time(1, 2_000_000_000.0), Some(ns(1)));
        assert_eq!(frame_to_time(-1, 2_000_000_000.0), Some(ns(-1)));
        assert_eq!(frame_to_time(i64::MIN, 1_000_000_000.0), Some(ns(i64::MIN)));
        assert_eq!(frame_to_time(i64::MAX, 1_000_000_000.0), None);
        assert_eq!(frame_to_time(1, 1e9 / I64_LIMIT), None);
        assert_eq!(frame_to_time(-1, 1e9 / I64_LIMIT), Some(ns(i64::MIN)));
        assert_eq!(frame_to_time(i64::MIN, 999_999_999.9), None);
        assert_eq!(frame_to_time(1, f64::MIN_POSITIVE), None);
        assert_eq!(frame_to_time(-1, f64::MIN_POSITIVE), None);
        assert_eq!(frame_to_time(1, f64::NAN), None);
        assert_eq!(
            frame_to_time(i64::MAX, 1_000_000_000.1),
            Some(ns(9_223_372_035_932_438_528))
        );
        assert_eq!(
            parse_with_frame_rate("{0}{1}x\n", f64::MIN_POSITIVE),
            Err(ParseError::InvalidTiming { line: 1 })
        );
    }
}
