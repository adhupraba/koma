//! `WebVTT` subtitle parsing.

use crate::ParseError;
use crate::cue::{
    Align, Cue, Lines, MAX_CUE_TEXT_BYTES, Percent, Placement, VerticalAnchor, lines,
    parse_timestamp, sort_cues, strip_bom, trim_breaks,
};
use crate::markup::parse_tagged;
use koma_core::MediaTime;
use std::iter::Peekable;

/// Parses a `WebVTT` subtitle document into cues sorted by start time.
///
/// A leading UTF-8 byte-order mark is ignored, and the first non-empty line must start with
/// `WEBVTT`. `NOTE`, `STYLE` and `REGION` blocks are skipped even when they contain arrows.
/// Cue identifiers are ignored, timestamps may omit the hours, and comma millisecond separators
/// are accepted. Supported cue settings are percentage `line` (with its `start`, `center`/`middle`
/// or `end` alignment), percentage `position` and `align`; numeric `line` positions and `vertical`
/// settings are ignored. Inline `WebVTT` tags are preprocessed before the shared inline-markup
/// parser runs. Malformed timing lines and non-positive cue durations are skipped.
///
/// # Errors
///
/// Returns [`ParseError::Malformed`] with the first non-empty line when the `WEBVTT` header is
/// missing or with the first non-blank text line when input other than skipped blocks yields no
/// cue, and [`ParseError::InvalidTiming`] with the first bad timing line when no cue survives and
/// at least one timing line was unusable. Empty input returns an empty list.
pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError> {
    let mut lines = lines(strip_bom(input)).peekable();
    let Some((header_line, header)) = lines.find(|(_, line)| !is_blank(line)) else {
        return Ok(Vec::new());
    };
    if !header.starts_with("WEBVTT") {
        return Err(ParseError::Malformed { line: header_line });
    }
    skip_header_metadata(&mut lines);

    let mut cues = Vec::new();
    let mut first_bad = None;
    let mut first_text_line = None;

    while let Some((number, line)) = lines.next() {
        if is_blank(line) {
            continue;
        }
        if is_skipped_block(line) {
            skip_block(&mut lines);
            continue;
        }
        if let Some((left, right)) = line.split_once("-->") {
            process_timing(number, left, right, &mut lines, &mut cues, &mut first_bad);
            continue;
        }
        match lines.next() {
            Some((next_number, next_line)) => {
                if let Some((left, right)) = next_line.split_once("-->") {
                    process_timing(
                        next_number,
                        left,
                        right,
                        &mut lines,
                        &mut cues,
                        &mut first_bad,
                    );
                } else {
                    if first_text_line.is_none() {
                        first_text_line = Some(number);
                    }
                    if !is_blank(next_line) {
                        skip_cue_text(&mut lines);
                    }
                }
            }
            None => {
                if first_text_line.is_none() {
                    first_text_line = Some(number);
                }
            }
        }
    }

    if !cues.is_empty() {
        sort_cues(&mut cues);
        Ok(cues)
    } else if let Some(line) = first_bad {
        Err(ParseError::InvalidTiming { line })
    } else if let Some(line) = first_text_line {
        Err(ParseError::Malformed { line })
    } else {
        Ok(Vec::new())
    }
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn is_timing_line(line: &str) -> bool {
    line.contains("-->")
}

fn is_skipped_block(line: &str) -> bool {
    matches!(
        line.split_whitespace().next(),
        Some("NOTE" | "STYLE" | "REGION")
    )
}

fn skip_header_metadata(lines: &mut Peekable<Lines<'_>>) {
    while let Some(&(_, line)) = lines.peek() {
        if is_blank(line) {
            lines.next();
            break;
        }
        if is_timing_line(line) || is_skipped_block(line) {
            break;
        }
        lines.next();
    }
}

fn skip_block(lines: &mut Peekable<Lines<'_>>) {
    for (_, line) in lines.by_ref() {
        if is_blank(line) {
            break;
        }
    }
}

fn process_timing(
    number: usize,
    left: &str,
    right: &str,
    lines: &mut Peekable<Lines<'_>>,
    cues: &mut Vec<Cue>,
    first_bad: &mut Option<usize>,
) {
    let Some((start, end, placement)) = parse_timing(left, right) else {
        if first_bad.is_none() {
            *first_bad = Some(number);
        }
        skip_cue_text(lines);
        return;
    };
    let mut raw_text = String::new();
    let mut accepting_text = true;
    while let Some(&(_, next)) = lines.peek() {
        if is_blank(next) || is_timing_line(next) {
            break;
        }
        lines.next();
        if accepting_text {
            accepting_text = append_capped_line(&mut raw_text, next);
        }
    }
    let mut spans = parse_tagged(&preprocess(&raw_text));
    trim_breaks(&mut spans);
    cues.push(Cue {
        start,
        end,
        text: spans,
        position: placement,
    });
}

fn skip_cue_text(lines: &mut Peekable<Lines<'_>>) {
    while let Some(&(_, next)) = lines.peek() {
        if is_blank(next) || is_timing_line(next) {
            break;
        }
        lines.next();
    }
}

fn parse_timing(left: &str, right: &str) -> Option<(MediaTime, MediaTime, Option<Placement>)> {
    let start = parse_timestamp(left)?;
    let mut tokens = right.split_whitespace();
    let end = parse_timestamp(tokens.next()?)?;
    if end <= start {
        return None;
    }
    Some((start, end, parse_settings(tokens)))
}

fn parse_settings<'a>(tokens: impl Iterator<Item = &'a str>) -> Option<Placement> {
    let mut line = None;
    let mut anchor = VerticalAnchor::Bottom;
    let mut position = None;
    let mut align = Align::Center;
    let mut any_supported = false;
    for token in tokens {
        let Some((key, value)) = token.split_once(':') else {
            continue;
        };
        match key {
            "line" => {
                if let Some((value, line_anchor)) = parse_line_setting(value) {
                    line = Some(value);
                    anchor = line_anchor;
                    any_supported = true;
                }
            }
            "position" => {
                if let Some(value) = parse_position_setting(value) {
                    position = Some(value);
                    any_supported = true;
                }
            }
            "align" => {
                if let Some(value) = parse_align(value) {
                    align = value;
                    any_supported = true;
                }
            }
            _ => {}
        }
    }
    any_supported.then_some(Placement {
        line,
        anchor,
        position,
        align,
    })
}

fn parse_line_setting(value: &str) -> Option<(Percent, VerticalAnchor)> {
    let (percent, alignment) = match value.split_once(',') {
        Some((percent, alignment)) => (percent, Some(alignment)),
        None => (value, None),
    };
    let percent = parse_percent(percent)?;
    let anchor = match alignment {
        None | Some("start") => VerticalAnchor::Top,
        Some("center" | "middle") => VerticalAnchor::Center,
        Some("end") => VerticalAnchor::Bottom,
        Some(_) => return None,
    };
    Some((percent, anchor))
}

fn parse_position_setting(value: &str) -> Option<Percent> {
    let (percent, alignment) = match value.split_once(',') {
        Some((percent, alignment)) => (percent, Some(alignment)),
        None => (value, None),
    };
    match alignment {
        None | Some("line-left" | "center" | "line-right") => parse_percent(percent),
        Some(_) => None,
    }
}

fn parse_percent(text: &str) -> Option<Percent> {
    let number = text.strip_suffix('%')?;
    let (whole_text, fraction_text) = match number.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (number, None),
    };
    let whole = parse_digits(whole_text)?;
    let fraction = match fraction_text {
        None => 0,
        Some(digits) => {
            if !is_digits(digits) {
                return None;
            }
            if whole == 100 && digits.bytes().any(|byte| byte != b'0') {
                return None;
            }
            let tens = u32::from(digits.as_bytes()[0] - b'0');
            let units = digits
                .as_bytes()
                .get(1)
                .map_or(0, |byte| u32::from(byte - b'0'));
            tens * 10 + units
        }
    };
    let total = whole.checked_mul(100)?.checked_add(fraction)?;
    Percent::from_hundredths(u16::try_from(total).ok()?)
}

fn parse_digits(text: &str) -> Option<u32> {
    if !is_digits(text) {
        return None;
    }
    text.parse::<u32>().ok()
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_align(value: &str) -> Option<Align> {
    match value {
        "start" | "left" => Some(Align::Start),
        "center" | "middle" => Some(Align::Center),
        "end" | "right" => Some(Align::End),
        _ => None,
    }
}

/// Appends one line of cue text to `text`, keeping at most [`MAX_CUE_TEXT_BYTES`] bytes.
///
/// Returns whether further lines may still fit. A line that crosses the cap is truncated at a
/// character boundary and stops further appends.
fn append_capped_line(text: &mut String, line: &str) -> bool {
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

fn preprocess(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((before, after_open)) = rest.split_once('<') {
        output.push_str(before);
        let Some((inner, after_tag)) = after_open.split_once('>') else {
            output.push('<');
            output.push_str(after_open);
            return output;
        };
        if let Some(last_open) = inner.rfind('<') {
            output.push('<');
            output.push_str(&inner[..last_open]);
            rest = &after_open[last_open..];
            continue;
        }
        let trimmed = inner.trim();
        if parse_timestamp(trimmed).is_some() {
            rest = after_tag;
            continue;
        }
        if let Some(closing) = trimmed.strip_prefix('/') {
            let name = closing.trim();
            if name.eq_ignore_ascii_case("c") {
                output.push_str("</font>");
            } else if is_dropped_closing(name) {
                // Structural closing tags carry no text.
            } else {
                push_raw_tag(&mut output, inner);
            }
            rest = after_tag;
            continue;
        }
        let (name, suffix) = split_tag_name(trimmed);
        if name.eq_ignore_ascii_case("v")
            || name.eq_ignore_ascii_case("lang")
            || name.eq_ignore_ascii_case("ruby")
        {
            rest = after_tag;
            continue;
        }
        if name.eq_ignore_ascii_case("rt") {
            rest = match after_rt_close(after_tag) {
                Some(remaining) => remaining,
                None => return output,
            };
            continue;
        }
        if name.eq_ignore_ascii_case("c") && (suffix.is_empty() || suffix.starts_with('.')) {
            let colour = if let Some(classes) = suffix.strip_prefix('.') {
                colour_class(classes)
            } else {
                None
            };
            if let Some(colour) = colour {
                output.push_str("<font color=");
                output.push_str(colour);
                output.push('>');
            } else {
                output.push_str("<font>");
            }
            rest = after_tag;
            continue;
        }
        if let Some(tag_name) = style_tag_with_classes(name, suffix) {
            output.push('<');
            output.push_str(tag_name);
            output.push('>');
            rest = after_tag;
            continue;
        }
        push_raw_tag(&mut output, inner);
        rest = after_tag;
    }
    output.push_str(rest);
    output
}

fn push_raw_tag(output: &mut String, inner: &str) {
    output.push('<');
    output.push_str(inner);
    output.push('>');
}

fn split_tag_name(trimmed: &str) -> (&str, &str) {
    let end = trimmed
        .find(|character: char| character == '.' || character.is_whitespace())
        .unwrap_or(trimmed.len());
    (&trimmed[..end], &trimmed[end..])
}

fn is_dropped_closing(name: &str) -> bool {
    name.eq_ignore_ascii_case("v")
        || name.eq_ignore_ascii_case("lang")
        || name.eq_ignore_ascii_case("ruby")
        || name.eq_ignore_ascii_case("rt")
}

fn after_rt_close(text: &str) -> Option<&str> {
    for (index, _) in text.match_indices("</") {
        let rest = &text[index + 2..];
        let bytes = rest.as_bytes();
        if bytes
            .first_chunk::<3>()
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"rt>"))
        {
            return Some(&rest[3..]);
        }
        if bytes
            .first_chunk::<5>()
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"ruby>"))
        {
            return Some(&rest[5..]);
        }
    }
    None
}

fn colour_class(classes: &str) -> Option<&str> {
    classes.split('.').find(|class| {
        matches!(
            *class,
            "white" | "lime" | "cyan" | "red" | "yellow" | "magenta" | "blue" | "black"
        )
    })
}

fn style_tag_with_classes<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    if !suffix.starts_with('.') {
        return None;
    }
    if name.eq_ignore_ascii_case("i") {
        Some("i")
    } else if name.eq_ignore_ascii_case("b") {
        Some("b")
    } else if name.eq_ignore_ascii_case("u") {
        Some("u")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ParseError;
    use crate::cue::{
        Align, Colour, MAX_CUE_TEXT_BYTES, Percent, Placement, Span, SpanStyle, VerticalAnchor,
    };
    use koma_core::MediaTime;

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    fn pct(hundredths: u16) -> Percent {
        Percent::from_hundredths(hundredths).unwrap()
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

    fn yellow_style() -> SpanStyle {
        coloured(255, 255, 0)
    }

    fn make_cue(start: i64, end: i64, text: Vec<Span>, position: Option<Placement>) -> Cue {
        Cue {
            start: ms(start),
            end: ms(end),
            text,
            position,
        }
    }

    fn place(
        line: Option<u16>,
        anchor: VerticalAnchor,
        position: Option<u16>,
        align: Align,
    ) -> Placement {
        Placement {
            line: line.map(pct),
            anchor,
            position: position.map(pct),
            align,
        }
    }

    fn aligned(anchor: VerticalAnchor, align: Align) -> Placement {
        place(None, anchor, None, align)
    }

    fn parse_single_cue(input: &str) -> Cue {
        let mut cues = parse(input).unwrap();
        assert_eq!(cues.len(), 1);
        cues.remove(0)
    }

    fn parse_one_text(body: &str) -> Vec<Span> {
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{body}\n");
        parse_single_cue(&input).text
    }

    fn placement_for(settings: &str) -> Option<Placement> {
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000 {settings}\nText\n");
        parse_single_cue(&input).position
    }

    #[test]
    fn parses_header_identifiers_short_timestamps_and_cue_settings() {
        let input = concat!(
            "WEBVTT - Synthetic title\n",
            "Kind: captions\n",
            "Language: en\n",
            "\n",
            "intro\n",
            "00:01.000 --> 00:02.500 line:80% position:20% align:start\n",
            "Short\n",
            "\n",
            "second-id\n",
            "00:00:03.000 --> 00:00:04.000 line:80%,end\n",
            "End anchor\n",
            "\n",
            "00:00:05.000 --> 00:00:06.000 line:80%,center\n",
            "Center anchor\n",
            "\n",
            "id6\n",
            "00:00:11.000 --> 00:00:12.000 align:end\n",
            "Align end\n",
            "\n",
            "id7\n",
            "00:00:13.000 --> 00:00:14.000 align:center\n",
            "Align center\n",
            "\n",
            "id10\n",
            "00:00:19.000 --> 00:00:20.000\n",
            "No settings\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(
                    1_000,
                    2_500,
                    vec![plain("Short")],
                    Some(place(
                        Some(8_000),
                        VerticalAnchor::Top,
                        Some(2_000),
                        Align::Start
                    )),
                ),
                make_cue(
                    3_000,
                    4_000,
                    vec![plain("End anchor")],
                    Some(place(
                        Some(8_000),
                        VerticalAnchor::Bottom,
                        None,
                        Align::Center
                    )),
                ),
                make_cue(
                    5_000,
                    6_000,
                    vec![plain("Center anchor")],
                    Some(place(
                        Some(8_000),
                        VerticalAnchor::Center,
                        None,
                        Align::Center
                    )),
                ),
                make_cue(
                    11_000,
                    12_000,
                    vec![plain("Align end")],
                    Some(aligned(VerticalAnchor::Bottom, Align::End)),
                ),
                make_cue(
                    13_000,
                    14_000,
                    vec![plain("Align center")],
                    Some(aligned(VerticalAnchor::Bottom, Align::Center)),
                ),
                make_cue(19_000, 20_000, vec![plain("No settings")], None),
            ]
        );
    }

    #[test]
    fn numeric_line_and_vertical_settings_are_ignored_without_failing() {
        let input = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000 line:-1 vertical:rl\n",
            "Numeric line\n",
            "\n",
            "00:00:03.000 --> 00:00:04.000 line:-1 vertical:rl align:center\n",
            "With align\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("Numeric line")], None),
                make_cue(
                    3_000,
                    4_000,
                    vec![plain("With align")],
                    Some(aligned(VerticalAnchor::Bottom, Align::Center)),
                ),
            ]
        );
    }

    #[test]
    fn ignores_note_style_and_region_blocks_even_with_arrows() {
        let input = concat!(
            "WEBVTT\n\n",
            "NOTE\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "A note with an arrow.\n",
            "\n",
            "NOTE 00:00:02.000 --> 00:00:03.000 inline note\n",
            "still part of the note\n",
            "\n",
            "STYLE\n",
            "::cue { color: yellow; }\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "\n",
            "REGION\n",
            "id:r1\n",
            "00:00:05.000 --> 00:00:06.000\n",
            "\n",
            "00:00:07.000 --> 00:00:08.000\n",
            "Visible\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![make_cue(7_000, 8_000, vec![plain("Visible")], None)]
        );

        let no_blank_after_header = concat!(
            "WEBVTT\n",
            "NOTE\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "still skipped\n",
            "\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "Visible\n",
        );
        assert_eq!(
            parse(no_blank_after_header).unwrap(),
            vec![make_cue(3_000, 4_000, vec![plain("Visible")], None)]
        );
    }

    #[test]
    fn parses_inline_tags_entities_colour_and_newlines() {
        let input = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "<i>italic</i> <b>bold</b> <u>under</u> <font color=\"#00ff00\">green</font>\n",
            "&amp; &lt; &gt; &quot; &nbsp; &lrm; &rlm;\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![
                    text("italic", italic()),
                    plain(" "),
                    text("bold", bold()),
                    plain(" "),
                    text("under", underlined()),
                    plain(" "),
                    text("green", coloured(0, 255, 0)),
                    Span::LineBreak,
                    plain("& < > \" \u{00A0} \u{200E} \u{200F}"),
                ],
                None,
            )]
        );
    }

    #[test]
    fn webvtt_default_colour_classes_map_colours() {
        let colours = [
            ("white", (255, 255, 255)),
            ("lime", (0, 255, 0)),
            ("cyan", (0, 255, 255)),
            ("red", (255, 0, 0)),
            ("yellow", (255, 255, 0)),
            ("magenta", (255, 0, 255)),
            ("blue", (0, 0, 255)),
            ("black", (0, 0, 0)),
        ];
        for (class, (red, green, blue)) in colours {
            let body = format!("<c.{class}>x</c>");
            assert_eq!(
                parse_one_text(&body),
                vec![text("x", coloured(red, green, blue))],
                "class {class}"
            );
        }
        assert_eq!(
            parse_one_text("<c.bg_black.yellow>y</c>"),
            vec![text("y", yellow_style())]
        );
        assert_eq!(parse_one_text("<c.foo>z</c>"), vec![plain("z")]);
        assert_eq!(parse_one_text("<c>plain</c>"), vec![plain("plain")]);
        assert_eq!(parse_one_text("<c.bg_black>q</c>"), vec![plain("q")]);
    }

    #[test]
    fn webvtt_class_suffixes_and_nested_colour_tags_are_preprocessed() {
        let body = concat!(
            "<c.yellow><c.foo>z</c>w</c>\n",
            "<i.x>a</i>\n",
            "<b.y>b</b><u.z>u</u>\n",
            "<v Speaker>hi</v> <lang en>there</lang>\n",
            "<V Speaker>hi</V><LANG en>there</LANG>\n",
        );
        assert_eq!(
            parse_one_text(body),
            vec![
                text("zw", yellow_style()),
                Span::LineBreak,
                text("a", italic()),
                Span::LineBreak,
                text("b", bold()),
                text("u", underlined()),
                Span::LineBreak,
                plain("hi there"),
                Span::LineBreak,
                plain("hithere"),
            ]
        );
    }

    #[test]
    fn webvtt_karaoke_timestamps_and_ruby_text_are_dropped() {
        assert_eq!(
            parse_one_text("<00:00:01.000>Hi <01:02.345><ruby>漢<rt>kan</rt></ruby>"),
            vec![plain("Hi 漢")]
        );
    }

    #[test]
    fn ruby_end_tag_closes_an_open_rt_span() {
        assert_eq!(
            parse_one_text("<ruby>A<rt>a</ruby> after"),
            vec![plain("A after")]
        );
        assert_eq!(
            parse_one_text("<ruby>A<rt>a</ruby>B<ruby>C<rt>c</rt></ruby>D"),
            vec![plain("ABCD")]
        );
        assert_eq!(
            parse_one_text("<ruby>A<rt>a</RUBY> after"),
            vec![plain("A after")]
        );
    }

    #[test]
    fn stray_less_than_before_a_tag_keeps_the_tag_preprocessed() {
        assert_eq!(
            parse_one_text("a < <c.yellow>b</c>"),
            vec![plain("a < "), text("b", yellow_style())]
        );
        assert_eq!(
            parse_one_text("Is 3 < 4? <00:00:01.500>yes"),
            vec![plain("Is 3 < 4? yes")]
        );
        assert_eq!(
            parse_one_text("1 < 2 <v Bob>hi</v>"),
            vec![plain("1 < 2 hi")]
        );
    }

    #[test]
    fn accepts_missing_blank_lines_bom_and_comma_milliseconds() {
        let input = concat!(
            "\u{feff}WEBVTT\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "First\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "Second\n",
            " \t\n",
            "00:00:05.000 --> 00:00:06.000\n",
            "Third\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("First")], None),
                make_cue(3_000, 4_000, vec![plain("Second")], None),
                make_cue(5_000, 6_000, vec![plain("Third")], None),
            ]
        );
    }

    #[test]
    fn cr_only_files_parse_like_lf() {
        let lf = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.500\n",
            "One\n",
            "Two\n",
            "\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "Three\n",
        );
        let expected = vec![
            make_cue(
                1_000,
                2_500,
                vec![plain("One"), Span::LineBreak, plain("Two")],
                None,
            ),
            make_cue(3_000, 4_000, vec![plain("Three")], None),
        ];
        let cr = lf.replace('\n', "\r");
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(parse(lf).unwrap(), expected);
        assert_eq!(parse(&cr).unwrap(), expected);
        assert_eq!(parse(&crlf).unwrap(), expected);
    }

    #[test]
    fn missing_webvtt_header_and_malformed_timing_are_refused() {
        assert_eq!(
            parse("not a header\n"),
            Err(ParseError::Malformed { line: 1 })
        );
        assert_eq!(
            parse("\n\nnot a header\n"),
            Err(ParseError::Malformed { line: 3 })
        );

        let mixed = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "Good\n",
            "\n",
            "00:00:03.000 --> bad\n",
            "Broken\n",
            "\n",
            "bad --> 00:00:04.000\n",
            "Bad start\n",
            "\n",
            "00:00:05.000 -->\n",
            "Missing end\n",
            "\n",
            "00:00:06.000 --> 00:00:07.000\n",
            "Also good\n",
        );
        assert_eq!(
            parse(mixed).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("Good")], None),
                make_cue(6_000, 7_000, vec![plain("Also good")], None),
            ]
        );

        let only_bad = concat!(
            "WEBVTT\n\n",
            "id\n",
            "00:00:01.000 --> bad\n",
            "broken\n",
            "\n",
            "00:00:03.000 --> 00:00:02.000\n",
            "reversed\n",
        );
        assert_eq!(parse(only_bad), Err(ParseError::InvalidTiming { line: 4 }));

        let adjacent = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> bad\n",
            "broken\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "Good\n",
        );
        assert_eq!(
            parse(adjacent).unwrap(),
            vec![make_cue(3_000, 4_000, vec![plain("Good")], None)]
        );

        let text_then_bad = concat!(
            "WEBVTT\n\n",
            "just text\n",
            "\n",
            "00:00:01.000 --> bad\n",
            "broken\n",
        );
        assert_eq!(
            parse(text_then_bad),
            Err(ParseError::InvalidTiming { line: 5 })
        );
    }

    #[test]
    fn header_only_and_note_style_region_only_files_are_empty() {
        assert_eq!(parse(""), Ok(Vec::new()));
        assert_eq!(parse(" \n\t\n"), Ok(Vec::new()));
        assert_eq!(parse("WEBVTT\n"), Ok(Vec::new()));
        assert_eq!(parse("WEBVTT\n\n"), Ok(Vec::new()));
        assert_eq!(parse("WEBVTT\n\n\n"), Ok(Vec::new()));
        assert_eq!(parse("WEBVTT\n\n \n"), Ok(Vec::new()));
        assert_eq!(
            parse("WEBVTT\nKind: captions\nLanguage: en\n\n"),
            Ok(Vec::new())
        );
        assert_eq!(parse("WEBVTT\n\nNOTE x\n"), Ok(Vec::new()));
        assert_eq!(
            parse("WEBVTT\n\nSTYLE\n::cue {}\n\nREGION\nid:r\n"),
            Ok(Vec::new())
        );
    }

    #[test]
    fn text_blocks_without_any_timing_are_malformed() {
        assert_eq!(
            parse("WEBVTT\n\njust text\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(
            parse("WEBVTT\n\njust text\n\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(
            parse("WEBVTT\n\nfirst\nsecond\n\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(
            parse("WEBVTT\n\nfirst text\n\nsecond text\n\nthird text\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(
            parse("WEBVTT\n\njust text\n\n00:00:01.000 --> 00:00:02.000\nGood\n").unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("Good")], None)]
        );
        assert_eq!(
            parse("WEBVTT\n\nfirst\nsecond\n00:00:01.000 --> 00:00:02.000\nGood\n").unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("Good")], None)]
        );
    }

    #[test]
    fn timing_line_after_stray_text_starts_a_new_cue() {
        let stray = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "One\n",
            "\n",
            "stray one\n",
            "stray two\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "Kept?\n",
        );
        assert_eq!(
            parse(stray).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("One")], None),
                make_cue(3_000, 4_000, vec![plain("Kept?")], None),
            ]
        );
        assert_eq!(
            parse("WEBVTT\n\ntext\n\nNOTE\n00:00:01.000 --> 00:00:02.000\n"),
            Err(ParseError::Malformed { line: 3 })
        );
    }

    #[test]
    fn bad_timing_skips_its_whole_cue_text_before_the_next_cue() {
        let input = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> bad\n",
            "NOTE looks like a comment\n",
            "second line\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "Good\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![make_cue(3_000, 4_000, vec![plain("Good")], None)]
        );
    }

    #[test]
    fn leading_and_trailing_line_breaks_are_trimmed() {
        let input = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "<br>Hello<br><br>\n",
            "\n",
            "00:00:03.000 --> 00:00:04.000\n",
            "a<br><br>b\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("Hello")], None),
                make_cue(
                    3_000,
                    4_000,
                    vec![plain("a"), Span::LineBreak, Span::LineBreak, plain("b")],
                    None,
                ),
            ]
        );
    }

    #[test]
    fn zero_length_and_reversed_cues_are_skipped() {
        let mixed = concat!(
            "WEBVTT\n\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "Good\n",
            "\n",
            "00:00:03.000 --> 00:00:03.000\n",
            "Zero\n",
            "\n",
            "00:00:05.000 --> 00:00:04.000\n",
            "Reversed\n",
            "\n",
            "00:00:06.000 --> 00:00:07.000\n",
            "Also good\n",
        );
        assert_eq!(
            parse(mixed).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("Good")], None),
                make_cue(6_000, 7_000, vec![plain("Also good")], None),
            ]
        );
        assert_eq!(
            parse("WEBVTT\n\n00:00:01.000 --> 00:00:01.000\nZero\n"),
            Err(ParseError::InvalidTiming { line: 3 })
        );
        assert_eq!(
            parse("WEBVTT\n\n00:00:05.000 --> 00:00:04.000\nReversed\n"),
            Err(ParseError::InvalidTiming { line: 3 })
        );
    }

    #[test]
    fn cues_are_sorted_and_overlaps_are_kept() {
        let input = concat!(
            "WEBVTT\n\n",
            "00:00:05.000 --> 00:00:06.000\n",
            "Late\n",
            "\n",
            "00:00:01.000 --> 00:00:04.000\n",
            "Long first\n",
            "\n",
            "00:00:01.000 --> 00:00:02.000\n",
            "Short first\n",
            "\n",
            "00:00:03.000 --> 00:00:07.000\n",
            "Overlap\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(1_000, 4_000, vec![plain("Long first")], None),
                make_cue(1_000, 2_000, vec![plain("Short first")], None),
                make_cue(3_000, 7_000, vec![plain("Overlap")], None),
                make_cue(5_000, 6_000, vec![plain("Late")], None),
            ]
        );
    }

    #[test]
    fn fixture_sample_vtt_parses_expected_placement_and_spans() {
        let cues = parse(include_str!("../tests/fixtures/formats/sample.vtt")).unwrap();
        assert_eq!(
            cues,
            vec![make_cue(
                1_000,
                4_000,
                vec![
                    text("A quiet street", italic()),
                    plain(" "),
                    text("in the rain", yellow_style()),
                    Span::LineBreak,
                    plain("Second "),
                    text("line", bold()),
                ],
                Some(place(
                    Some(8_000),
                    VerticalAnchor::Top,
                    Some(2_000),
                    Align::Start
                )),
            )]
        );
    }

    #[test]
    fn setting_synonyms_and_percent_boundaries_are_parsed() {
        let cases: &[(&str, Option<Placement>)] = &[
            (
                "line:80%,start",
                Some(place(Some(8_000), VerticalAnchor::Top, None, Align::Center)),
            ),
            (
                "line:80%,middle",
                Some(place(
                    Some(8_000),
                    VerticalAnchor::Center,
                    None,
                    Align::Center,
                )),
            ),
            (
                "line:80.5%,start",
                Some(place(Some(8_050), VerticalAnchor::Top, None, Align::Center)),
            ),
            (
                "align:end",
                Some(aligned(VerticalAnchor::Bottom, Align::End)),
            ),
            (
                "align:center",
                Some(aligned(VerticalAnchor::Bottom, Align::Center)),
            ),
            (
                "align:middle",
                Some(aligned(VerticalAnchor::Bottom, Align::Center)),
            ),
            (
                "align:left",
                Some(aligned(VerticalAnchor::Bottom, Align::Start)),
            ),
            (
                "align:right",
                Some(aligned(VerticalAnchor::Bottom, Align::End)),
            ),
            (
                "position:25%",
                Some(place(
                    None,
                    VerticalAnchor::Bottom,
                    Some(2_500),
                    Align::Center,
                )),
            ),
            (
                "position:33.5%",
                Some(place(
                    None,
                    VerticalAnchor::Bottom,
                    Some(3_350),
                    Align::Center,
                )),
            ),
            (
                "position:33.33%",
                Some(place(
                    None,
                    VerticalAnchor::Bottom,
                    Some(3_333),
                    Align::Center,
                )),
            ),
            (
                "position:0%",
                Some(place(None, VerticalAnchor::Bottom, Some(0), Align::Center)),
            ),
            (
                "position:100%",
                Some(place(
                    None,
                    VerticalAnchor::Bottom,
                    Some(10_000),
                    Align::Center,
                )),
            ),
        ];
        for (settings, expected) in cases {
            assert_eq!(placement_for(settings), *expected, "settings: {settings}");
        }
    }

    #[test]
    fn position_alignment_and_fraction_truncation_are_parsed() {
        let centered = |hundredths: u16| {
            Some(place(
                None,
                VerticalAnchor::Bottom,
                Some(hundredths),
                Align::Center,
            ))
        };
        let cases: &[(&str, Option<Placement>)] = &[
            ("position:50.123%", centered(5_012)),
            ("position:100.00%", centered(10_000)),
            ("position:20%,line-left", centered(2_000)),
            ("position:20%,center", centered(2_000)),
            ("position:20%,line-right", centered(2_000)),
        ];
        for (settings, expected) in cases {
            assert_eq!(placement_for(settings), *expected, "settings: {settings}");
        }
    }

    #[test]
    fn invalid_settings_are_ignored() {
        let cases: &[(&str, Option<Placement>)] = &[
            ("position:100.01%", None),
            ("position:100.001%", None),
            ("position:+50%", None),
            ("position:5.+5%", None),
            ("position:20%,bogus", None),
            ("position:20%,", None),
            ("position:50", None),
            ("position:abc%", None),
            ("position:%", None),
            ("position:50.%", None),
            ("position:50.a%", None),
            ("position:50.ab%", None),
            ("position:42949673%", None),
            ("position:42949672.96%", None),
            ("position:655.36%", None),
            ("position:99999999999999999999%", None),
            ("line:-1", None),
            ("line:101%", None),
            ("line:80%,bogus", None),
            ("line:80%,", None),
            ("align:bogus", None),
            ("vertical:rl", None),
            ("garbage", None),
            ("=:value", None),
            (
                "vertical:rl position:25% align:start",
                Some(place(
                    None,
                    VerticalAnchor::Bottom,
                    Some(2_500),
                    Align::Start,
                )),
            ),
            (
                "garbage line:80%",
                Some(place(Some(8_000), VerticalAnchor::Top, None, Align::Center)),
            ),
            (
                "position:20% align:start",
                Some(place(
                    None,
                    VerticalAnchor::Bottom,
                    Some(2_000),
                    Align::Start,
                )),
            ),
            (
                "line:-1 vertical:rl align:center",
                Some(aligned(VerticalAnchor::Bottom, Align::Center)),
            ),
        ];
        for (settings, expected) in cases {
            assert_eq!(placement_for(settings), *expected, "settings: {settings}");
        }
    }

    #[test]
    fn cue_without_text_lines_is_kept() {
        assert_eq!(
            parse("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n"),
            Ok(vec![make_cue(1_000, 2_000, Vec::new(), None)])
        );
        assert_eq!(
            parse("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n\n"),
            Ok(vec![make_cue(1_000, 2_000, Vec::new(), None)])
        );
    }

    #[test]
    fn unknown_and_malformed_markup_is_kept_literal() {
        assert_eq!(
            parse_one_text("<font color=\"#102030\">f</font>"),
            vec![text("f", coloured(16, 32, 48))]
        );
        assert_eq!(
            parse_one_text("<span>x</span>"),
            vec![plain("<span>x</span>")]
        );
        assert_eq!(
            parse_one_text("<foo.bar>y</foo.bar>"),
            vec![plain("<foo.bar>y</foo.bar>")]
        );
        assert_eq!(parse_one_text("<c foo>q"), vec![plain("<c foo>q")]);
        assert_eq!(
            parse_one_text("<video>v</video>"),
            vec![plain("<video>v</video>")]
        );
        assert_eq!(
            parse_one_text("<i class=x>i</i>"),
            vec![plain("<i class=x>i")]
        );
        assert_eq!(parse_one_text("a<x<y>b"), vec![plain("a<x<y>b")]);
        assert_eq!(parse_one_text("broken <"), vec![plain("broken <")]);
        assert_eq!(parse_one_text("a</rt>b"), vec![plain("ab")]);
        assert_eq!(parse_one_text("Keep <rt>drop me"), vec![plain("Keep ")]);
        assert_eq!(parse_one_text("<rt>drop</rt>keep"), vec![plain("keep")]);
        assert_eq!(parse_one_text("<rt>12345</rt>keep"), vec![plain("keep")]);
        assert_eq!(parse_one_text("<RT>drop</RT>keep"), vec![plain("keep")]);
    }

    #[test]
    fn unclosed_and_repeated_constructs_are_bounded_and_linear() {
        let many_rt = format!(
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{}\n",
            "<rt>".repeat(32_000)
        );
        assert_eq!(
            parse(&many_rt).unwrap(),
            vec![make_cue(1_000, 2_000, Vec::new(), None)]
        );

        let repeated = "<i.x>a</i>".repeat(5_000);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{repeated}\n");
        let expected = "a".repeat(5_000);
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![text(&expected, italic())],
                None
            )]
        );

        let ruby = "<ruby>a<rt>x</rt></ruby>".repeat(5_000);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{ruby}\n");
        // The cue text cap keeps 2,730 complete ruby groups plus the base text of the next one.
        let kept = "a".repeat(2_731);
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&kept)], None)]
        );

        let repeated_rt = "<rt></rt>".repeat(10_000);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{repeated_rt}\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, Vec::new(), None)]
        );

        let angles = "<".repeat(60_000);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{angles}\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&angles)], None)]
        );
    }

    #[test]
    fn cue_text_at_the_byte_cap_keeps_exactly_the_cap_and_drops_later_lines() {
        let line = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{line}\nlater\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&line)], None)]
        );
    }

    #[test]
    fn cue_text_one_byte_over_the_cap_is_truncated() {
        let line = "a".repeat(MAX_CUE_TEXT_BYTES + 1);
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{line}\nlater\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&kept)], None)]
        );
    }

    #[test]
    fn cue_text_truncates_at_a_multibyte_character_boundary() {
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let line = format!("{kept}éb");
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{line}\nlater\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&kept)], None)]
        );
    }

    #[test]
    fn one_mib_cue_of_repeated_lines_is_capped() {
        let body = "a\n".repeat(512 * 1024);
        let input = format!("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n{body}");
        let mut expected = Vec::new();
        for index in 0..(MAX_CUE_TEXT_BYTES / 2) {
            if index > 0 {
                expected.push(Span::LineBreak);
            }
            expected.push(plain("a"));
        }
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, expected, None)]
        );
    }
}
