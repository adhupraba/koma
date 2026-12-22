//! Writing parsed cues as an ASS script.
//!
//! [Verify] V-95: the escaping (`\{`, `\}`, `\` followed by U+2060, `\h`), placement tags and
//! the `Default` style are assumed to render in libass 0.17.5 as the tests expect; U+2060 is
//! assumed to render invisibly with the bundled Instrument Sans and placement tags are assumed
//! to land as computed. Basis checked 2026-12-20 against libass 0.17.5 `ass_parse.c` and
//! `ass_render.c` and FFmpeg 9.1 `libavcodec/ass.c`. Resolved by 6b Task 5's libass round-trip
//! render test and the spec §7 cue-to-libass event proptest.

use crate::cue::{Align, Cue, Percent, Placement, Span, SpanStyle, VerticalAnchor};
use crate::style;
use koma_core::{MediaTime, TextStyle};
use std::fmt::Write as _;

const NANOS_PER_CENTISECOND: i64 = 10_000_000;
const HALF_CENTISECOND: i64 = 5_000_000;
const PERCENT_FULL: u32 = 10_000;
const WORD_JOINER: char = '\u{2060}';
// What libass assumes for a script that states neither `PlayResX` nor `PlayResY`.
const DEFAULT_PLAY_RES: (u32, u32) = (384, 288);

/// Writes `cues` as an ASS script using `style` for the single `Default` style.
///
/// Every cue becomes one `Dialogue: ` line in input order. Cue times are rounded to
/// centiseconds, negative times are clamped to zero, and a cue shorter than one centisecond is
/// given a one-centisecond duration. Text is escaped for libass, spans become override tags and
/// placement becomes an alignment and optional position tag.
#[must_use]
pub fn write(cues: &[Cue], style: TextStyle) -> String {
    let mut out = stream_header(style, (style::PLAY_RES_X, style::PLAY_RES_Y));
    out.reserve(cues.len().saturating_mul(128));

    for cue in cues {
        let start = centiseconds(cue.start);
        let mut end = centiseconds(cue.end);
        if end <= start {
            end = start + 1;
        }
        out.push_str("Dialogue: 0,");
        write_time(&mut out, start);
        out.push(',');
        write_time(&mut out, end);
        out.push_str(",Default,,0,0,0,,");
        write_cue_text(&mut out, cue, style);
        out.push('\n');
    }
    out
}

/// Writes an ASS script up to and including the `[Events]` `Format:` line for `style`, for a script
/// resolution of `play_res` (`PlayResX`, `PlayResY`).
///
/// The font size, outline and vertical margin are scaled from the reference size by the height,
/// the horizontal margins by the width. The font size and outline keep two decimals when they are
/// not whole; margins are rounded. `Dialogue:` lines or Matroska event chunks can follow.
#[must_use]
pub fn stream_header(style: TextStyle, play_res: (u32, u32)) -> String {
    let mut out = String::with_capacity(512);
    let primary = ass_colour(0, style::colour_rgb(style));
    let (border_style, border_rgb, border_alpha) = style::background_style(style);
    let outline_colour = ass_colour(border_alpha, border_rgb);
    let font_name = style::FONT_NAME;
    let (play_res_x, play_res_y) = play_res;
    let by_height = |value: u32| decimal(scaled(value * 100, play_res_y, style::PLAY_RES_Y));
    let font_size = by_height(style::size_points(style));
    let outline_width = by_height(style::OUTLINE_WIDTH);
    let margin_horizontal = scaled(style::MARGIN_HORIZONTAL, play_res_x, style::PLAY_RES_X);
    let margin_vertical = scaled(style::MARGIN_VERTICAL, play_res_y, style::PLAY_RES_Y);

    let _ = write!(
        out,
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {play_res_x}\nPlayResY: {play_res_y}\nWrapStyle: 0\nScaledBorderAndShadow: yes\nYCbCr Matrix: None\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
    );
    let _ = writeln!(
        out,
        "Style: Default,{font_name},{font_size},{primary},{primary},{outline_colour},&H00000000,0,0,0,0,100,100,0,0,{border_style},{outline_width},0,2,{margin_horizontal},{margin_horizontal},{margin_vertical},1"
    );
    let _ = write!(
        out,
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    out
}

/// The `PlayResX` and `PlayResY` in the `[Script Info]` section of an ASS header, with 384 and 288
/// for what is missing or not in `1..=i32::MAX`.
///
/// This is for the headers of FFmpeg's text subtitle decoders, which state both: unlike libass, it
/// does not derive a missing axis from the other one.
#[must_use]
pub fn play_res(header: &[u8]) -> (u32, u32) {
    let number = |text: &[u8]| {
        std::str::from_utf8(text.trim_ascii())
            .ok()
            .and_then(|text| text.parse::<i32>().ok())
            .and_then(|number| u32::try_from(number).ok())
            .filter(|&number| number > 0)
    };
    let (mut width, mut height) = (None, None);
    let mut in_script_info = false;
    let header = header.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(header);
    for line in header.split(|&byte| byte == b'\n') {
        let line = line.trim_ascii();
        if line.starts_with(b"[") {
            in_script_info = line.eq_ignore_ascii_case(b"[Script Info]");
        } else if in_script_info {
            if let Some(text) = line.strip_prefix(b"PlayResX:") {
                width = number(text);
            } else if let Some(text) = line.strip_prefix(b"PlayResY:") {
                height = number(text);
            }
        }
    }
    (
        width.unwrap_or(DEFAULT_PLAY_RES.0),
        height.unwrap_or(DEFAULT_PLAY_RES.1),
    )
}

/// `value * to / from`, rounded half up.
fn scaled(value: u32, to: u32, from: u32) -> u64 {
    (u64::from(value) * u64::from(to) + u64::from(from) / 2) / u64::from(from)
}

/// A number of hundredths as a decimal, without decimals when it is whole.
fn decimal(hundredths: u64) -> String {
    let (whole, fraction) = (hundredths / 100, hundredths % 100);
    if fraction == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{fraction:02}")
    }
}

fn ass_colour(alpha: u8, (red, green, blue): (u8, u8, u8)) -> String {
    let mut colour = String::with_capacity(10);
    let _ = write!(colour, "&H{alpha:02X}{blue:02X}{green:02X}{red:02X}");
    colour
}

fn centiseconds(time: MediaTime) -> i64 {
    let positive = time.as_nanos().max(0);
    let whole = positive / NANOS_PER_CENTISECOND;
    let remainder = positive % NANOS_PER_CENTISECOND;
    if remainder >= HALF_CENTISECOND {
        whole + 1
    } else {
        whole
    }
}

fn write_time(out: &mut String, centiseconds: i64) {
    let total_seconds = centiseconds / 100;
    let fraction = centiseconds % 100;
    let seconds = total_seconds % 60;
    let total_minutes = total_seconds / 60;
    let minutes = total_minutes % 60;
    let hours = total_minutes / 60;
    let _ = write!(out, "{hours}:{minutes:02}:{seconds:02}.{fraction:02}");
}

fn write_cue_text(out: &mut String, cue: &Cue, style: TextStyle) {
    if let Some(placement) = cue.position {
        write_placement(out, placement);
    }
    let mut current = SpanStyle::default();
    let mut line_start = true;
    for span in &cue.text {
        match span {
            Span::Text {
                text,
                style: span_style,
            } => {
                if *span_style != current {
                    write_style_change(out, current, *span_style, style);
                    current = *span_style;
                }
                write_escaped_text(out, text, &mut line_start);
            }
            Span::LineBreak => {
                out.push_str("\\N");
                line_start = true;
            }
        }
    }
}

fn write_style_change(out: &mut String, from: SpanStyle, to: SpanStyle, style: TextStyle) {
    out.push('{');
    if from.italic != to.italic {
        out.push_str(if to.italic { "\\i1" } else { "\\i0" });
    }
    if from.bold != to.bold {
        out.push_str(if to.bold { "\\b1" } else { "\\b0" });
    }
    if from.underline != to.underline {
        out.push_str(if to.underline { "\\u1" } else { "\\u0" });
    }
    if from.colour != to.colour {
        match to.colour {
            Some(colour) => write_inline_colour(out, (colour.red, colour.green, colour.blue)),
            None => write_inline_colour(out, style::colour_rgb(style)),
        }
    }
    out.push('}');
}

fn write_inline_colour(out: &mut String, (red, green, blue): (u8, u8, u8)) {
    let _ = write!(out, "\\c&H{blue:02X}{green:02X}{red:02X}&");
}

fn write_escaped_text(out: &mut String, text: &str, line_start: &mut bool) {
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '\r' && chars.peek() == Some(&'\n') {
            let _ = chars.next();
        }
        if matches!(character, '\r' | '\n') {
            out.push_str("\\N");
            *line_start = true;
            continue;
        }
        let mapped = if character == '\t' { ' ' } else { character };
        if matches!(mapped, '\u{0000}'..='\u{001F}') {
            continue;
        }
        if mapped == ' ' {
            if *line_start {
                out.push_str("\\h");
            } else {
                out.push(' ');
            }
            continue;
        }
        *line_start = false;
        match mapped {
            '\\' => {
                out.push('\\');
                out.push(WORD_JOINER);
            }
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            _ => out.push(mapped),
        }
    }
}

fn write_placement(out: &mut String, placement: Placement) {
    let row = match placement.anchor {
        VerticalAnchor::Bottom => 1_u8,
        VerticalAnchor::Center => 4,
        VerticalAnchor::Top => 7,
    };
    let column = match placement.align {
        Align::Start => 0_u8,
        Align::Center => 1,
        Align::End => 2,
    };
    let number = row + column;
    let _ = write!(out, "{{\\an{number}");
    if let Some(line) = placement.line {
        let y = percent_of(line, style::PLAY_RES_Y);
        let x = match placement.position {
            Some(position) => percent_of(position, style::PLAY_RES_X),
            None => match placement.align {
                Align::Start => style::MARGIN_HORIZONTAL,
                Align::Center => style::PLAY_RES_X / 2,
                Align::End => style::PLAY_RES_X - style::MARGIN_HORIZONTAL,
            },
        };
        let _ = write!(out, "\\pos({x},{y})");
    } else if let Some(position) = placement.position {
        let x = percent_of(position, style::PLAY_RES_X);
        let y = style::PLAY_RES_Y - style::MARGIN_VERTICAL;
        let _ = write!(out, "\\pos({x},{y})");
    }
    out.push('}');
}

fn percent_of(percent: Percent, extent: u32) -> u32 {
    u32::from(percent.hundredths()) * extent / PERCENT_FULL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cue::{Align, Colour, Cue, Percent, Placement, Span, SpanStyle, VerticalAnchor};
    use crate::style;
    use koma_core::{MediaTime, SubtitleBackground, SubtitleColour, SubtitleSize, TextStyle};
    use proptest::prelude::*;

    fn cue(start_ns: i64, end_ns: i64, text: &str) -> Cue {
        Cue {
            start: MediaTime::from_nanos(start_ns),
            end: MediaTime::from_nanos(end_ns),
            text: vec![Span::Text {
                text: text.to_owned(),
                style: SpanStyle::default(),
            }],
            position: None,
        }
    }

    fn span(text: &str, style: SpanStyle) -> Span {
        Span::Text {
            text: text.to_owned(),
            style,
        }
    }

    fn cue_with_spans(start_ns: i64, end_ns: i64, spans: Vec<Span>) -> Cue {
        Cue {
            start: MediaTime::from_nanos(start_ns),
            end: MediaTime::from_nanos(end_ns),
            text: spans,
            position: None,
        }
    }

    fn placement_cue(placement: Option<Placement>) -> Cue {
        let mut cue = cue(0, 1_000_000_000, "x");
        cue.position = placement;
        cue
    }

    fn percent(hundredths: u16) -> Percent {
        Percent::from_hundredths(hundredths).unwrap()
    }

    fn single_dialogue(script: &str) -> (&str, &str, &str) {
        let lines: Vec<&str> = script
            .lines()
            .filter(|line| line.starts_with("Dialogue: "))
            .collect();
        assert_eq!(lines.len(), 1);
        let fields: Vec<&str> = lines[0]
            .strip_prefix("Dialogue: ")
            .unwrap()
            .splitn(10, ',')
            .collect();
        assert_eq!(fields.len(), 10);
        (fields[1], fields[2], fields[9])
    }

    fn expected_style_line(style: TextStyle) -> String {
        let (primary, outline_colour, border_style) = match (style.colour, style.background) {
            (SubtitleColour::White, SubtitleBackground::Outline) => ("&H00FFFFFF", "&H26000000", 1),
            (SubtitleColour::White, SubtitleBackground::Box) => ("&H00FFFFFF", "&H4009060C", 3),
            (SubtitleColour::Yellow, SubtitleBackground::Outline) => {
                ("&H007AE2FF", "&H26000000", 1)
            }
            (SubtitleColour::Yellow, SubtitleBackground::Box) => ("&H007AE2FF", "&H4009060C", 3),
        };
        format!(
            "Style: Default,{},{},{primary},{primary},{outline_colour},&H00000000,0,0,0,0,100,100,0,0,{border_style},{},0,2,{},{},{},1",
            style::FONT_NAME,
            style::size_points(style),
            style::OUTLINE_WIDTH,
            style::MARGIN_HORIZONTAL,
            style::MARGIN_HORIZONTAL,
            style::MARGIN_VERTICAL,
        )
    }

    #[test]
    fn writes_script_info_default_style_and_event_format() {
        let script = write(&[cue(0, 1_000_000_000, "Hello")], TextStyle::default());
        let expected = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: {}\nPlayResY: {}\nWrapStyle: 0\nScaledBorderAndShadow: yes\nYCbCr Matrix: None\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n{}\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello\n",
            style::PLAY_RES_X,
            style::PLAY_RES_Y,
            expected_style_line(TextStyle::default()),
        );
        assert_eq!(script, expected);
    }

    #[test]
    fn style_reflects_size_colour_and_background() {
        for size in [
            SubtitleSize::Small,
            SubtitleSize::Medium,
            SubtitleSize::Large,
        ] {
            for colour in [SubtitleColour::White, SubtitleColour::Yellow] {
                for background in [SubtitleBackground::Outline, SubtitleBackground::Box] {
                    let style = TextStyle {
                        size,
                        colour,
                        background,
                    };
                    let script = write(&[], style);
                    assert_eq!(script.matches("Style: Default,").count(), 1);
                    assert!(script.contains(&expected_style_line(style)));
                }
            }
        }
    }

    #[test]
    fn escapes_braces_backslashes_control_chars_and_leading_spaces() {
        let script = write(
            &[cue(0, 1_000_000_000, "  a{b}\\c\nd\t\x01e")],
            TextStyle::default(),
        );
        let (_, _, payload) = single_dialogue(&script);
        assert_eq!(payload, "\\h\\ha\\{b\\}\\\u{2060}c\\Nd e");
        assert!(!payload.contains('\n'));
        assert!(!payload.contains('\r'));
        for (index, character) in payload.char_indices() {
            if matches!(character, '{' | '}') {
                assert!(
                    payload[..index].ends_with('\\'),
                    "unescaped brace in {payload:?}"
                );
            }
        }

        let tab_script = write(&[cue(0, 1_000_000_000, "\tx")], TextStyle::default());
        assert_eq!(single_dialogue(&tab_script).2, "\\hx");

        let indented_script = write(&[cue(0, 1_000_000_000, "a\n  b")], TextStyle::default());
        assert_eq!(single_dialogue(&indented_script).2, "a\\N\\h\\hb");
    }

    #[test]
    fn escaping_handles_newline_forms_controls_and_line_starts() {
        let cases = [
            ("a\r\nb\rc\nd", "a\\Nb\\Nc\\Nd"),
            (
                "\u{0000}\u{0008}\u{000B}\u{000C}\u{001F}x\u{007F}",
                "x\u{007F}",
            ),
            ("\u{0001} x", "\\hx"),
            ("a\tb", "a b"),
            ("\t x", "\\h\\hx"),
            ("a  b", "a  b"),
            ("\u{00A0} b", "\u{00A0} b"),
            ("a\\", "a\\\u{2060}"),
            ("{\\an8}", "\\{\\\u{2060}an8\\}"),
        ];
        for (input, expected) in cases {
            let script = write(&[cue(0, 1_000_000_000, input)], TextStyle::default());
            assert_eq!(single_dialogue(&script).2, expected, "input {input:?}");
        }
    }

    #[test]
    fn line_breaks_and_leading_spaces_across_spans() {
        let italic = SpanStyle {
            italic: true,
            ..SpanStyle::default()
        };
        let spans = vec![
            span("  a", italic),
            Span::LineBreak,
            span(" b", italic),
            Span::LineBreak,
            Span::LineBreak,
            span("c", italic),
        ];
        let script = write(
            &[cue_with_spans(0, 1_000_000_000, spans)],
            TextStyle::default(),
        );
        assert_eq!(single_dialogue(&script).2, "{\\i1}\\h\\ha\\N\\hb\\N\\Nc");
    }

    #[test]
    fn span_changes_emit_override_tags_and_reset() {
        let italic = SpanStyle {
            italic: true,
            ..SpanStyle::default()
        };
        let bold = SpanStyle {
            bold: true,
            ..italic
        };
        let underline = SpanStyle {
            underline: true,
            ..bold
        };
        let red = SpanStyle {
            colour: Some(Colour {
                red: 255,
                green: 0,
                blue: 0,
            }),
            ..underline
        };
        let green = SpanStyle {
            colour: Some(Colour {
                red: 0,
                green: 255,
                blue: 0,
            }),
            ..SpanStyle::default()
        };
        let spans = vec![
            span("a", italic),
            span("b", bold),
            span("c", underline),
            span("d", red),
            span("e", SpanStyle::default()),
            span("f", green),
            span("g", SpanStyle::default()),
        ];
        let style = TextStyle {
            colour: SubtitleColour::Yellow,
            ..TextStyle::default()
        };
        let script = write(&[cue_with_spans(0, 1_000_000_000, spans)], style);
        assert_eq!(
            single_dialogue(&script).2,
            "{\\i1}a{\\b1}b{\\u1}c{\\c&H0000FF&}d{\\i0\\b0\\u0\\c&H7AE2FF&}e{\\c&H00FF00&}f{\\c&H7AE2FF&}g"
        );
    }

    #[test]
    fn span_colour_changes_and_restore_use_style_primary() {
        let red = SpanStyle {
            colour: Some(Colour {
                red: 255,
                green: 0,
                blue: 0,
            }),
            ..SpanStyle::default()
        };
        let green = SpanStyle {
            colour: Some(Colour {
                red: 0,
                green: 255,
                blue: 0,
            }),
            ..SpanStyle::default()
        };
        let spans = vec![
            span("a", red),
            span("b", green),
            span("c", SpanStyle::default()),
        ];
        let white_script = write(
            &[cue_with_spans(0, 1_000_000_000, spans.clone())],
            TextStyle::default(),
        );
        assert_eq!(
            single_dialogue(&white_script).2,
            "{\\c&H0000FF&}a{\\c&H00FF00&}b{\\c&HFFFFFF&}c"
        );
        let yellow_script = write(
            &[cue_with_spans(0, 1_000_000_000, spans)],
            TextStyle {
                colour: SubtitleColour::Yellow,
                ..TextStyle::default()
            },
        );
        assert_eq!(
            single_dialogue(&yellow_script).2,
            "{\\c&H0000FF&}a{\\c&H00FF00&}b{\\c&H7AE2FF&}c"
        );
    }

    #[test]
    fn placement_writes_alignment_and_position_tags() {
        let cases = [
            (
                Placement {
                    line: Some(percent(8000)),
                    anchor: VerticalAnchor::Bottom,
                    position: Some(percent(2000)),
                    align: Align::Start,
                },
                "{\\an1\\pos(384,864)}x",
            ),
            (
                Placement {
                    line: Some(percent(2500)),
                    anchor: VerticalAnchor::Top,
                    position: None,
                    align: Align::Center,
                },
                "{\\an8\\pos(960,270)}x",
            ),
            (
                Placement {
                    line: None,
                    anchor: VerticalAnchor::Bottom,
                    position: Some(percent(2000)),
                    align: Align::Start,
                },
                "{\\an1\\pos(384,1000)}x",
            ),
            (
                Placement {
                    line: None,
                    anchor: VerticalAnchor::Bottom,
                    position: None,
                    align: Align::Center,
                },
                "{\\an2}x",
            ),
            (
                Placement {
                    line: Some(percent(0)),
                    anchor: VerticalAnchor::Center,
                    position: None,
                    align: Align::End,
                },
                "{\\an6\\pos(1872,0)}x",
            ),
            (
                Placement {
                    line: Some(percent(10_000)),
                    anchor: VerticalAnchor::Top,
                    position: None,
                    align: Align::Start,
                },
                "{\\an7\\pos(48,1080)}x",
            ),
            (
                Placement {
                    line: Some(percent(3333)),
                    anchor: VerticalAnchor::Center,
                    position: Some(percent(3333)),
                    align: Align::End,
                },
                "{\\an6\\pos(639,359)}x",
            ),
            (
                Placement {
                    line: None,
                    anchor: VerticalAnchor::Bottom,
                    position: Some(percent(10_000)),
                    align: Align::End,
                },
                "{\\an3\\pos(1920,1000)}x",
            ),
            (
                Placement {
                    line: None,
                    anchor: VerticalAnchor::Bottom,
                    position: Some(percent(0)),
                    align: Align::Center,
                },
                "{\\an2\\pos(0,1000)}x",
            ),
        ];
        for (placement, expected) in cases {
            let script = write(&[placement_cue(Some(placement))], TextStyle::default());
            assert_eq!(
                single_dialogue(&script).2,
                expected,
                "placement {placement:?}"
            );
        }

        let script = write(&[placement_cue(None)], TextStyle::default());
        assert_eq!(single_dialogue(&script).2, "x");
        assert!(!script.contains("{\\an"));
    }

    #[test]
    fn placement_alignment_covers_all_nine_anchors_and_alignments() {
        let cases = [
            (VerticalAnchor::Bottom, Align::Start, 1),
            (VerticalAnchor::Bottom, Align::Center, 2),
            (VerticalAnchor::Bottom, Align::End, 3),
            (VerticalAnchor::Center, Align::Start, 4),
            (VerticalAnchor::Center, Align::Center, 5),
            (VerticalAnchor::Center, Align::End, 6),
            (VerticalAnchor::Top, Align::Start, 7),
            (VerticalAnchor::Top, Align::Center, 8),
            (VerticalAnchor::Top, Align::End, 9),
        ];
        for (anchor, align, number) in cases {
            let placement = Placement {
                line: None,
                anchor,
                position: None,
                align,
            };
            let script = write(&[placement_cue(Some(placement))], TextStyle::default());
            assert_eq!(single_dialogue(&script).2, format!("{{\\an{number}}}x"));
        }
    }

    #[test]
    fn placement_uses_alignment_defaults_when_position_is_missing() {
        let cases = [
            (Align::Start, "{\\an1\\pos(48,540)}x"),
            (Align::Center, "{\\an2\\pos(960,540)}x"),
            (Align::End, "{\\an3\\pos(1872,540)}x"),
        ];
        for (align, expected) in cases {
            let placement = Placement {
                line: Some(percent(5000)),
                anchor: VerticalAnchor::Bottom,
                position: None,
                align,
            };
            let script = write(&[placement_cue(Some(placement))], TextStyle::default());
            assert_eq!(single_dialogue(&script).2, expected);
        }
    }

    fn assert_times(start_ns: i64, end_ns: i64, expected_start: &str, expected_end: &str) {
        let script = write(&[cue(start_ns, end_ns, "x")], TextStyle::default());
        let (start, end, _) = single_dialogue(&script);
        assert_eq!(
            (start, end),
            (expected_start, expected_end),
            "times {start_ns}..{end_ns}"
        );
    }

    #[test]
    fn times_round_to_centiseconds() {
        assert_times(0, 1_234_567_890, "0:00:00.00", "0:00:01.23");
        assert_times(0, 1_235_000_000, "0:00:00.00", "0:00:01.24");
        assert_times(0, 1_234_999_999, "0:00:00.00", "0:00:01.23");
        assert_times(1_000_000_000, 1_004_999_999, "0:00:01.00", "0:00:01.01");
        assert_times(1_000_000_000, 1_005_000_000, "0:00:01.00", "0:00:01.01");
        assert_times(0, 1_000_000, "0:00:00.00", "0:00:00.01");
        assert_times(0, 0, "0:00:00.00", "0:00:00.01");
        assert_times(-1_000_000_000, -500_000_000, "0:00:00.00", "0:00:00.01");
        assert_times(-100_000_000, 50_000_000, "0:00:00.00", "0:00:00.05");
        assert_times(2_000_000_000, 1_000_000_000, "0:00:02.00", "0:00:02.01");
        assert_times(0, 59_995_000_000, "0:00:00.00", "0:01:00.00");
        assert_times(0, 3_599_995_000_000, "0:00:00.00", "1:00:00.00");
        assert_times(0, 36_000_000_000_000, "0:00:00.00", "10:00:00.00");
        assert_times(0, 360_000_000_000_000, "0:00:00.00", "100:00:00.00");
        assert_times(i64::MAX, i64::MAX, "2562047:47:16.85", "2562047:47:16.86");
    }

    #[test]
    fn empty_cues_write_a_valid_empty_events_section() {
        let script = write(&[], TextStyle::default());
        assert!(script.contains(
            "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        ));
        assert!(!script.contains("Dialogue:"));
        assert!(script.ends_with("Effect, Text\n"));
        assert!(script.contains(&expected_style_line(TextStyle::default())));
    }

    fn style_line(script: &str) -> &str {
        script
            .lines()
            .find(|line| line.starts_with("Style: Default,"))
            .unwrap()
    }

    #[test]
    fn a_header_at_the_reference_size_is_what_write_starts_with() {
        for size in [
            SubtitleSize::Small,
            SubtitleSize::Medium,
            SubtitleSize::Large,
        ] {
            let style = TextStyle {
                size,
                ..TextStyle::default()
            };
            let header = stream_header(style, (1920, 1080));
            assert_eq!(write(&[], style), header);
            assert!(header.ends_with("Effect, Text\n"));
            assert_eq!(style_line(&header), expected_style_line(style));
            let script = write(&[cue(0, 1_000_000_000, "x")], style);
            assert_eq!(
                script.strip_prefix(&header).unwrap(),
                "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,x\n"
            );
        }
    }

    #[test]
    fn a_header_scales_with_its_play_res() {
        let header = stream_header(TextStyle::default(), (384, 288));
        assert!(header.contains("\nPlayResX: 384\nPlayResY: 288\n"));
        assert_eq!(
            style_line(&header),
            "Style: Default,Instrument Sans,11.47,&H00FFFFFF,&H00FFFFFF,&H26000000,&H00000000,0,0,0,0,100,100,0,0,1,1.33,0,2,10,10,21,1"
        );
    }

    #[test]
    fn scaled_values_are_rounded_and_whole_ones_have_no_decimals() {
        // (PlayResX, PlayResY) -> (Fontsize, Outline, MarginL, MarginV) for the medium size.
        let cases = [
            ((3840, 2160), ["86", "10", "96", "160"]),
            ((19, 6), ["0.24", "0.03", "0", "0"]),
            ((20, 7), ["0.28", "0.03", "1", "1"]),
            ((1920, 27), ["1.08", "0.13", "48", "2"]),
            ((1920, 217), ["8.64", "1", "48", "16"]),
            ((1920, 218), ["8.68", "1.01", "48", "16"]),
            (
                (u32::MAX, u32::MAX),
                ["171003327.49", "19884107.85", "107374182", "318145726"],
            ),
        ];
        for (play_res, [font_size, outline, horizontal, vertical]) in cases {
            let header = stream_header(TextStyle::default(), play_res);
            let fields: Vec<&str> = style_line(&header).split(',').collect();
            assert_eq!(
                [fields[2], fields[16], fields[19], fields[20], fields[21]],
                [font_size, outline, horizontal, horizontal, vertical],
                "play_res {play_res:?}"
            );
        }
    }

    #[test]
    fn play_res_is_read_or_defaulted() {
        let cases: [(&[u8], (u32, u32)); 13] = [
            (
                b"[Script Info]\r\nPlayResX: 640\r\nPlayResY: 480\r\n",
                (640, 480),
            ),
            (
                b"\xEF\xBB\xBF[script info]\nPlayResX:1280\nPlayResY:  720 ",
                (1280, 720),
            ),
            (b"", (384, 288)),
            (b"[Script Info]\nPlayResX: 640\n", (640, 288)),
            (b"[Script Info]\nPlayResY: 480", (384, 480)),
            (b"[Script Info]\nPlayResX: 0\nPlayResY: 0\n", (384, 288)),
            (b"[Script Info]\nPlayResX: -1\nPlayResY: tall\n", (384, 288)),
            (
                b"[Script Info]\n; PlayResX: 5\nTitle: PlayResY: 6\n",
                (384, 288),
            ),
            (
                b"[Script Info]\nTitle: \xFF\nPlayResX: 1\nPlayResX: 2\nPlayResY: \xFF\n",
                (2, 288),
            ),
            (
                b"[Script Info]\nPlayResX: 2147483647\nPlayResY: 2147483648\n",
                (2_147_483_647, 288),
            ),
            (b"PlayResX: 640\nPlayResY: 480\n", (384, 288)),
            (
                b"[V4+ Styles]\nPlayResX: 640\n[Events]\nPlayResY: 480\n",
                (384, 288),
            ),
            (
                b"[Script Info]\nPlayResX: 640\n[V4+ Styles]\nPlayResX: 9\n",
                (640, 288),
            ),
        ];
        for (header, expected) in cases {
            assert_eq!(play_res(header), expected, "header {header:?}");
        }
    }

    fn round_centiseconds(nanoseconds: i64) -> i64 {
        let whole = nanoseconds / 10_000_000;
        let remainder = nanoseconds % 10_000_000;
        if remainder >= 5_000_000 {
            whole + 1
        } else {
            whole
        }
    }

    fn parse_time_centiseconds(text: &str) -> i64 {
        let (clock, fraction) = text.split_once('.').unwrap();
        let parts: Vec<&str> = clock.split(':').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(fraction.len(), 2);
        let hours: i64 = parts[0].parse().unwrap();
        let minutes: i64 = parts[1].parse().unwrap();
        let seconds: i64 = parts[2].parse().unwrap();
        let centiseconds: i64 = fraction.parse().unwrap();
        hours * 360_000 + minutes * 6_000 + seconds * 100 + centiseconds
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn generated_cue_times_round_trip_to_centiseconds(
            pairs in prop::collection::vec((0_i64..=i64::MAX, 0_i64..=i64::MAX), 0..=8),
        ) {
            let cues: Vec<Cue> = pairs
                .iter()
                .map(|&(start, end)| cue(start, end, "x"))
                .collect();
            let script = write(&cues, TextStyle::default());
            let dialogue_lines: Vec<&str> = script
                .lines()
                .filter(|line| line.starts_with("Dialogue: "))
                .collect();
            prop_assert_eq!(dialogue_lines.len(), cues.len());
            for (&(start_ns, end_ns), line) in pairs.iter().zip(dialogue_lines.iter()) {
                let fields: Vec<&str> = line
                    .strip_prefix("Dialogue: ")
                    .unwrap()
                    .splitn(10, ',')
                    .collect();
                prop_assert_eq!(fields.len(), 10);
                let start_cs = parse_time_centiseconds(fields[1]);
                let end_cs = parse_time_centiseconds(fields[2]);
                let expected_start = round_centiseconds(start_ns);
                let mut expected_end = round_centiseconds(end_ns);
                if expected_end <= expected_start {
                    expected_end = expected_start + 1;
                }
                prop_assert_eq!(start_cs, expected_start);
                prop_assert_eq!(end_cs, expected_end);
            }
        }
    }
}
