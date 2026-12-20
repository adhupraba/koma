//! `SubRip` (SRT) subtitle parsing.

use crate::ParseError;
use crate::cue::{
    Align, Cue, Lines, MAX_CUE_TEXT_BYTES, Placement, VerticalAnchor, lines, parse_timestamp,
    sort_cues, strip_bom, trim_breaks,
};
use crate::markup::parse_tagged;
use koma_core::MediaTime;
use std::iter::Peekable;

/// Parses a `SubRip` (SRT) subtitle document into cues sorted by start time.
///
/// The parser accepts missing blank lines, UTF-8 byte-order marks, comma or dot millisecond
/// separators, stale numeric indices and trailing timing coordinates. Override blocks beginning
/// with `{\` are removed and a leading `\an1`..`\an9` sets the cue placement. Malformed timing
/// lines and cues with a non-positive duration are skipped.
///
/// # Errors
///
/// Returns [`ParseError::InvalidTiming`] with the first bad timing line when no cue survives and
/// at least one timing line was unusable, or [`ParseError::Malformed`] with the first non-blank
/// line when no line contains `-->`. Empty or whitespace-only input returns an empty list.
pub fn parse(input: &str) -> Result<Vec<Cue>, ParseError> {
    let mut lines = lines(strip_bom(input)).peekable();
    let mut cues = Vec::new();
    let mut first_bad = None;
    let mut first_nonblank = None;
    while let Some((number, line)) = lines.next() {
        if is_blank(line) {
            continue;
        }
        if first_nonblank.is_none() {
            first_nonblank = Some(number);
        }

        let Some((left, right)) = line.split_once("-->") else {
            continue;
        };
        let Some((start, end)) = parse_timing(left, right) else {
            if first_bad.is_none() {
                first_bad = Some(number);
            }
            continue;
        };
        let mut raw_text = String::new();
        let mut accepting_text = true;
        while let Some((_, next)) = lines.peek().copied() {
            if is_blank(next)
                || is_timing_line(next)
                || (is_index_line(next) && is_index_before_timing(&lines))
            {
                break;
            }
            lines.next();
            if accepting_text {
                accepting_text = append_capped_line(&mut raw_text, next);
            }
        }
        let (cleaned, position) = strip_ass_overrides(&raw_text);
        let mut spans = parse_tagged(&cleaned);
        trim_breaks(&mut spans);
        cues.push(Cue {
            start,
            end,
            text: spans,
            position,
        });
    }

    if !cues.is_empty() {
        sort_cues(&mut cues);
        Ok(cues)
    } else if let Some(line) = first_bad {
        Err(ParseError::InvalidTiming { line })
    } else if let Some(line) = first_nonblank {
        Err(ParseError::Malformed { line })
    } else {
        Ok(Vec::new())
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

fn parse_timing(start: &str, end: &str) -> Option<(MediaTime, MediaTime)> {
    let start = parse_timestamp(start)?;
    let end = parse_timestamp(end.split_whitespace().next()?)?;
    (end > start).then_some((start, end))
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn is_timing_line(line: &str) -> bool {
    line.contains("-->")
}

fn is_index_line(line: &str) -> bool {
    line.trim().bytes().all(|byte| byte.is_ascii_digit())
}

fn is_index_before_timing(lines: &Peekable<Lines<'_>>) -> bool {
    Peekable::clone(lines)
        .nth(1)
        .is_some_and(|(_, line)| is_timing_line(line))
}

fn strip_ass_overrides(input: &str) -> (String, Option<Placement>) {
    let mut cleaned = String::with_capacity(input.len());
    let mut placement = None;
    let mut leading = true;
    let mut rest = input;
    while let Some((before, after_open)) = rest.split_once('{') {
        cleaned.push_str(before);
        if !before.trim().is_empty() {
            leading = false;
        }
        let Some(block_after_slash) = after_open.strip_prefix('\\') else {
            cleaned.push('{');
            leading = false;
            rest = after_open;
            continue;
        };
        let Some((block, after_close)) = block_after_slash.split_once('}') else {
            // No later `}` exists, so no later block can close either.
            cleaned.push('{');
            rest = after_open;
            break;
        };
        if leading && placement.is_none() {
            placement = placement_for_block(block);
        }
        rest = after_close;
    }
    cleaned.push_str(rest);
    (cleaned, placement)
}

fn placement_for_block(block: &str) -> Option<Placement> {
    block.split('\\').find_map(|tag| {
        let rest = tag.strip_prefix("an")?;
        let mut chars = rest.chars();
        let digit = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        placement_for_numpad(digit)
    })
}

fn placement_for_numpad(digit: char) -> Option<Placement> {
    let (anchor, align) = match digit {
        '1' => (VerticalAnchor::Bottom, Align::Start),
        '2' => (VerticalAnchor::Bottom, Align::Center),
        '3' => (VerticalAnchor::Bottom, Align::End),
        '4' => (VerticalAnchor::Center, Align::Start),
        '5' => (VerticalAnchor::Center, Align::Center),
        '6' => (VerticalAnchor::Center, Align::End),
        '7' => (VerticalAnchor::Top, Align::Start),
        '8' => (VerticalAnchor::Top, Align::Center),
        '9' => (VerticalAnchor::Top, Align::End),
        _ => return None,
    };
    Some(Placement {
        line: None,
        anchor,
        position: None,
        align,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ParseError;
    use crate::cue::{Align, Colour, Placement, Span, SpanStyle, VerticalAnchor};
    use koma_core::MediaTime;

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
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

    fn yellow() -> SpanStyle {
        SpanStyle {
            colour: Some(Colour {
                red: 255,
                green: 255,
                blue: 0,
            }),
            ..SpanStyle::default()
        }
    }

    fn make_cue(start: i64, end: i64, text: Vec<Span>, position: Option<Placement>) -> Cue {
        Cue {
            start: ms(start),
            end: ms(end),
            text,
            position,
        }
    }

    fn aligned(anchor: VerticalAnchor, align: Align) -> Placement {
        Placement {
            line: None,
            anchor,
            position: None,
            align,
        }
    }

    #[test]
    fn parses_standard_cues_with_crlf_and_comma_milliseconds() {
        let input = concat!(
            "1\r\n",
            "00:00:01,250 --> 00:00:03,500\r\n",
            "First line\r\n",
            "Second line\r\n",
            "\r\n",
            "2\r\n",
            "00:01:02,345 --> 01:02:03,456\r\n",
            "Other\r\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(
                    1_250,
                    3_500,
                    vec![plain("First line"), Span::LineBreak, plain("Second line"),],
                    None,
                ),
                make_cue(62_345, 3_723_456, vec![plain("Other")], None),
            ]
        );
    }

    #[test]
    fn accepts_dot_milliseconds_bom_and_missing_blank_lines() {
        let input = concat!(
            "\u{feff}00:00:01.000 --> 00:00:02.000\n",
            "First\n",
            "00:00:03.500 --> 00:00:04.000\n",
            "Second\n",
            "3\n",
            "00:00:05.000 --> 00:00:06.000\n",
            "Third\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("First")], None),
                make_cue(3_500, 4_000, vec![plain("Second")], None),
                make_cue(5_000, 6_000, vec![plain("Third")], None),
            ]
        );
    }

    #[test]
    fn numeric_cue_text_that_is_not_an_index_is_kept() {
        let only_number = concat!("1\n", "00:00:01,000 --> 00:00:02,000\n", "42\n",);
        assert_eq!(
            parse(only_number).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("42")], None)]
        );

        let number_before_next_timing = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "42\n",
            "\n",
            "2\n",
            "00:00:03,000 --> 00:00:04,000\n",
            "Kept\n",
            "3\n",
            "00:00:05,000 --> 00:00:06,000\n",
            "Last\n",
        );
        assert_eq!(
            parse(number_before_next_timing).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("42")], None),
                make_cue(3_000, 4_000, vec![plain("Kept")], None),
                make_cue(5_000, 6_000, vec![plain("Last")], None),
            ]
        );
    }

    #[test]
    fn cr_only_files_parse_like_lf() {
        let lf = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,500\n",
            "One\n",
            "Two\n",
            "\n",
            "2\n",
            "00:00:03,000 --> 00:00:04,000\n",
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
        assert_eq!(parse(lf).unwrap(), expected);
        assert_eq!(parse(&cr).unwrap(), expected);
    }

    #[test]
    fn double_cr_before_lf_parses_like_lf() {
        let lf = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,500\n",
            "One\n",
            "Two\n",
            "\n",
            "2\n",
            "00:00:03,000 --> 00:00:04,000\n",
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
        let double_cr = lf.replace('\n', "\r\r\n");
        assert_eq!(parse(lf).unwrap(), expected);
        assert_eq!(parse(&double_cr).unwrap(), expected);
    }

    #[test]
    fn inline_tags_become_spans_and_unknown_markup_stays_text() {
        let input = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "<i>italic</i> <b>bold</b> <u>under</u> <font color=\"#ffff00\">yellow</font>\n",
            "next <span class=\"x\">kept</span>\n",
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
                    text("yellow", yellow()),
                    Span::LineBreak,
                    plain("next <span class=\"x\">kept</span>"),
                ],
                None,
            )]
        );
    }

    #[test]
    fn timing_lines_with_trailing_coordinates_are_accepted() {
        let input = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000  X1:100 X2:600 Y1:50 Y2:80\n",
            "Coordinated\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("Coordinated")], None,)]
        );
    }

    #[test]
    fn srt_ass_overrides_become_placement_and_are_dropped() {
        let combined = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "{\\an8}{\\pos(1,2)}Hi\n",
        );
        assert_eq!(
            parse(combined).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("Hi")],
                Some(aligned(VerticalAnchor::Top, Align::Center)),
            )]
        );

        let mappings = [
            ('1', VerticalAnchor::Bottom, Align::Start),
            ('2', VerticalAnchor::Bottom, Align::Center),
            ('3', VerticalAnchor::Bottom, Align::End),
            ('4', VerticalAnchor::Center, Align::Start),
            ('5', VerticalAnchor::Center, Align::Center),
            ('6', VerticalAnchor::Center, Align::End),
            ('7', VerticalAnchor::Top, Align::Start),
            ('8', VerticalAnchor::Top, Align::Center),
            ('9', VerticalAnchor::Top, Align::End),
        ];
        for (digit, anchor, align) in mappings {
            let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{{\\an{digit}}}Hi\n");
            assert_eq!(
                parse(&input).unwrap(),
                vec![make_cue(
                    1_000,
                    2_000,
                    vec![plain("Hi")],
                    Some(aligned(anchor, align)),
                )],
                "digit {digit}"
            );
        }

        for marker in ["{\\an0}", "{\\pos(1,2)}", "{\\fs20}"] {
            let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{marker}Hi\n");
            assert_eq!(
                parse(&input).unwrap(),
                vec![make_cue(1_000, 2_000, vec![plain("Hi")], None)],
                "marker {marker}"
            );
        }
    }

    #[test]
    fn leading_and_trailing_line_breaks_are_trimmed() {
        let edged = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "<br>Hello<br><br>\n",
        );
        assert_eq!(
            parse(edged).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("Hello")], None)]
        );

        let interior = concat!("1\n", "00:00:01,000 --> 00:00:02,000\n", "a<br><br>b\n",);
        assert_eq!(
            parse(interior).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("a"), Span::LineBreak, Span::LineBreak, plain("b"),],
                None,
            )]
        );
    }

    #[test]
    fn malformed_timing_line_is_skipped_and_reported_when_no_cue_survives() {
        let mixed = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "Good\n",
            "\n",
            "2\n",
            "00:00:03,000 --> bad\n",
            "Broken text\n",
            "\n",
            "3\n",
            "00:00:04,000 --> 00:00:05,000\n",
            "Also good\n",
        );
        assert_eq!(
            parse(mixed).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("Good")], None),
                make_cue(4_000, 5_000, vec![plain("Also good")], None),
            ]
        );

        let only_bad = concat!(
            "1\n",
            "00:00:01,000 --> bad\n",
            "broken text\n",
            "\n",
            "2\n",
            "also --> broken\n",
        );
        assert_eq!(parse(only_bad), Err(ParseError::InvalidTiming { line: 2 }));
    }

    #[test]
    fn text_without_any_timing_is_malformed() {
        assert_eq!(
            parse("just some text\n"),
            Err(ParseError::Malformed { line: 1 })
        );
        assert_eq!(
            parse("first line\nsecond line\n"),
            Err(ParseError::Malformed { line: 1 })
        );
        assert_eq!(
            parse("\n \njust some text\n"),
            Err(ParseError::Malformed { line: 3 })
        );
        assert_eq!(parse(""), Ok(Vec::new()));
        assert_eq!(parse(" \n\t\r\n"), Ok(Vec::new()));
    }

    #[test]
    fn zero_length_and_reversed_cues_are_skipped() {
        let mixed = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "Good\n",
            "\n",
            "2\n",
            "00:00:03,000 --> 00:00:03,000\n",
            "Zero\n",
            "\n",
            "3\n",
            "00:00:05,000 --> 00:00:04,000\n",
            "Reversed\n",
            "\n",
            "4\n",
            "00:00:06,000 --> 00:00:07,000\n",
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
            "1\n",
            "00:00:01,000 --> 00:00:01,000\n",
            "Zero\n",
            "\n",
            "2\n",
            "00:00:05,000 --> 00:00:04,000\n",
            "Reversed\n",
        );
        assert_eq!(parse(only_bad), Err(ParseError::InvalidTiming { line: 2 }));
    }

    #[test]
    fn cues_are_sorted_and_overlaps_are_kept() {
        let input = concat!(
            "1\n",
            "00:00:05,000 --> 00:00:06,000\n",
            "Late\n",
            "\n",
            "2\n",
            "00:00:01,000 --> 00:00:04,000\n",
            "Long first\n",
            "\n",
            "3\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "Short first\n",
            "\n",
            "4\n",
            "00:00:03,000 --> 00:00:07,000\n",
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
    fn numeric_index_boundaries_and_whitespace_lines_are_handled() {
        let non_digits = concat!(
            " 1 \n",
            "00:00:01,000 --> 00:00:02,000\n",
            "42a\n",
            "00:00:03,000 --> 00:00:04,000\n",
            "Next\n",
        );
        assert_eq!(
            parse(non_digits).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("42a")], None),
                make_cue(3_000, 4_000, vec![plain("Next")], None),
            ]
        );

        let spaced_index = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "First\n",
            " 2 \n",
            "00:00:03,000 --> 00:00:04,000\n",
            "Second\n",
        );
        assert_eq!(
            parse(spaced_index).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("First")], None),
                make_cue(3_000, 4_000, vec![plain("Second")], None),
            ]
        );

        let whitespace_blank = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "One\n",
            "   \t\n",
            "2\n",
            "00:00:03,000 --> 00:00:04,000\n",
            "Two\n",
        );
        assert_eq!(
            parse(whitespace_blank).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("One")], None),
                make_cue(3_000, 4_000, vec![plain("Two")], None),
            ]
        );
    }

    #[test]
    fn timing_whitespace_missing_end_and_empty_cues_are_handled() {
        let tight_and_tabbed = concat!(
            "00:00:01,000-->00:00:02,000\n",
            "Tight\n",
            "00:00:03,000\t-->\t00:00:04,000\tX1:0\n",
            "Tabbed\n",
        );
        assert_eq!(
            parse(tight_and_tabbed).unwrap(),
            vec![
                make_cue(1_000, 2_000, vec![plain("Tight")], None),
                make_cue(3_000, 4_000, vec![plain("Tabbed")], None),
            ]
        );

        let missing_end_before_good = concat!(
            "1\n",
            "00:00:01,000 -->\n",
            "Missing\n",
            "\n",
            "2\n",
            "00:00:02,000 --> 00:00:03,000\n",
            "Good\n",
        );
        assert_eq!(
            parse(missing_end_before_good).unwrap(),
            vec![make_cue(2_000, 3_000, vec![plain("Good")], None)]
        );
        assert_eq!(
            parse("1\n00:00:01,000 -->\n"),
            Err(ParseError::InvalidTiming { line: 2 })
        );

        let no_text = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "\n",
            "2\n",
            "00:00:03,000 --> 00:00:04,000\n",
        );
        assert_eq!(
            parse(no_text).unwrap(),
            vec![
                make_cue(1_000, 2_000, Vec::new(), None),
                make_cue(3_000, 4_000, Vec::new(), None),
            ]
        );
    }

    #[test]
    fn override_blocks_are_dropped_and_only_leading_anchors_apply() {
        let after_text = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "Hi{\\an8}There{\\pos(1,2)}\n",
        );
        assert_eq!(
            parse(after_text).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("HiThere")], None,)]
        );

        let leading_then_block = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "{\\an8}Hi{\\an7}\n",
        );
        assert_eq!(
            parse(leading_then_block).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("Hi")],
                Some(aligned(VerticalAnchor::Top, Align::Center)),
            )]
        );

        let indented = concat!("1\n", "00:00:01,000 --> 00:00:02,000\n", "  {\\an8}Hi\n",);
        assert_eq!(
            parse(indented).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("  Hi")],
                Some(aligned(VerticalAnchor::Top, Align::Center)),
            )]
        );

        let combined_block = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "{\\pos(1,2)\\an8}Hi\n",
        );
        assert_eq!(
            parse(combined_block).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("Hi")],
                Some(aligned(VerticalAnchor::Top, Align::Center)),
            )]
        );

        for marker in ["{\\an}", "{\\an10}", "{\\an8x}"] {
            let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{marker}Hi\n");
            assert_eq!(
                parse(&input).unwrap(),
                vec![make_cue(1_000, 2_000, vec![plain("Hi")], None)],
                "marker {marker}"
            );
        }

        let first_leading_block_wins = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "{\\an8}{\\an2}Hi\n",
        );
        assert_eq!(
            parse(first_leading_block_wins).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("Hi")],
                Some(aligned(VerticalAnchor::Top, Align::Center)),
            )]
        );
    }

    #[test]
    fn override_braces_and_unclosed_blocks_stay_literal() {
        let literal_braces = concat!(
            "1\n",
            "00:00:01,000 --> 00:00:02,000\n",
            "{literal} {{x}} Hi\n",
        );
        assert_eq!(
            parse(literal_braces).unwrap(),
            vec![make_cue(
                1_000,
                2_000,
                vec![plain("{literal} {{x}} Hi")],
                None,
            )]
        );

        let literal_before_override =
            concat!("1\n", "00:00:01,000 --> 00:00:02,000\n", "{x}{\\an8}Hi\n",);
        assert_eq!(
            parse(literal_before_override).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("{x}Hi")], None,)]
        );

        let unclosed = concat!("1\n", "00:00:01,000 --> 00:00:02,000\n", "{\\an8Hi\n",);
        assert_eq!(
            parse(unclosed).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("{\\an8Hi")], None,)]
        );

        let literal_brace_before_block =
            concat!("1\n", "00:00:01,000 --> 00:00:02,000\n", "{{\\an8}Hi\n",);
        assert_eq!(
            parse(literal_brace_before_block).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain("{Hi")], None,)]
        );
    }

    #[test]
    fn long_run_of_unclosed_override_blocks_stays_literal() {
        let literal = "{\\".repeat(32_000);
        let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{literal}\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&literal)], None)]
        );
    }

    #[test]
    fn cue_text_at_the_byte_cap_keeps_exactly_the_cap_and_drops_later_lines() {
        let line = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{line}\nlater\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&line)], None)]
        );
    }

    #[test]
    fn cue_text_one_byte_over_the_cap_is_truncated() {
        let line = "a".repeat(MAX_CUE_TEXT_BYTES + 1);
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES);
        let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{line}\nlater\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&kept)], None)]
        );
    }

    #[test]
    fn cue_text_truncates_at_a_multibyte_character_boundary() {
        let kept = "a".repeat(MAX_CUE_TEXT_BYTES - 1);
        let line = format!("{kept}éb");
        let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{line}\nlater\n");
        assert_eq!(
            parse(&input).unwrap(),
            vec![make_cue(1_000, 2_000, vec![plain(&kept)], None)]
        );
    }

    #[test]
    fn one_mib_cue_of_repeated_lines_is_capped() {
        let body = "a\n".repeat(512 * 1024);
        let input = format!("1\n00:00:01,000 --> 00:00:02,000\n{body}");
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

    #[test]
    fn bad_cue_scanning_stops_at_the_next_index_before_timing() {
        let input = concat!(
            "1\n",
            "00:00:01,000 --> bad\n",
            "junk\n",
            "2\n",
            "00:00:02,000 --> 00:00:03,000\n",
            "Good\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![make_cue(2_000, 3_000, vec![plain("Good")], None)]
        );
    }

    #[test]
    fn bad_timing_line_without_blank_before_next_cue_is_skipped() {
        let input = concat!(
            "00:00:01,000 --> bad\n",
            "00:00:02,000 --> 00:00:03,000\n",
            "Good\n",
        );
        assert_eq!(
            parse(input).unwrap(),
            vec![make_cue(2_000, 3_000, vec![plain("Good")], None)]
        );
    }

    #[test]
    fn fixture_sample_srt_parses_expected_cues() {
        let cues = parse(include_str!("../tests/fixtures/formats/sample.srt")).unwrap();
        assert_eq!(
            cues,
            vec![
                make_cue(
                    1_000,
                    4_000,
                    vec![text("A quiet street in the rain", italic())],
                    None,
                ),
                make_cue(
                    3_500,
                    6_250,
                    vec![plain("The lantern glows by the door")],
                    None,
                ),
            ]
        );
    }
}
