//! Shared inline-markup parsing for text subtitle formats.

use crate::cue::{Colour, Span, SpanStyle, push_break, push_text};

static ENTITIES: [(&str, char); 7] = [
    ("amp;", '&'),
    ("lt;", '<'),
    ("gt;", '>'),
    ("quot;", '"'),
    ("nbsp;", '\u{00A0}'),
    ("lrm;", '\u{200E}'),
    ("rlm;", '\u{200F}'),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenTag {
    Italic,
    Bold,
    Underline,
    Font(Option<Colour>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseTag {
    Italic,
    Bold,
    Underline,
    Font,
}

enum Tag {
    Break,
    Open(OpenTag),
    Close(CloseTag),
}

#[derive(Default)]
struct MarkupState {
    style: SpanStyle,
    italic: usize,
    bold: usize,
    underline: usize,
    fonts: Vec<Option<Colour>>,
}

impl MarkupState {
    fn open(&mut self, tag: OpenTag) {
        match tag {
            OpenTag::Italic => {
                self.italic += 1;
                self.style.italic = true;
            }
            OpenTag::Bold => {
                self.bold += 1;
                self.style.bold = true;
            }
            OpenTag::Underline => {
                self.underline += 1;
                self.style.underline = true;
            }
            OpenTag::Font(colour) => {
                self.fonts.push(self.style.colour);
                if let Some(colour) = colour {
                    self.style.colour = Some(colour);
                }
            }
        }
    }

    fn close(&mut self, tag: CloseTag) {
        match tag {
            CloseTag::Italic => {
                self.italic = self.italic.saturating_sub(1);
                self.style.italic = self.italic != 0;
            }
            CloseTag::Bold => {
                self.bold = self.bold.saturating_sub(1);
                self.style.bold = self.bold != 0;
            }
            CloseTag::Underline => {
                self.underline = self.underline.saturating_sub(1);
                self.style.underline = self.underline != 0;
            }
            CloseTag::Font => {
                if let Some(previous) = self.fonts.pop() {
                    self.style.colour = previous;
                }
            }
        }
    }
}

/// Parses the inline markup shared by subtitle formats into styled spans.
///
/// Supports case-insensitive `<i>`, `<b>`, `<u>` and `<font ...>` tags with single-quoted,
/// double-quoted or unquoted attributes, their closing tags, `<br>`/`<br/>`, every newline as a
/// line break, the HTML entities `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&nbsp;`, `&lrm;` and `&rlm;`,
/// nested styles and unclosed tags that apply to the end. Unmatched closing tags are ignored and
/// unknown markup is kept as literal text.
#[must_use]
pub(crate) fn parse_tagged(input: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut state = MarkupState::default();
    let mut rest = input;
    while let Some(offset) = rest.find('<') {
        push_decoded_text(&mut spans, state.style, &rest[..offset]);
        let at_tag = &rest[offset..];
        let after_open = &at_tag[1..];
        let Some((inner, after_tag)) = after_open.split_once('>') else {
            push_decoded_text(&mut spans, state.style, at_tag);
            return spans;
        };
        if let Some(last_open) = inner.rfind('<') {
            push_text(&mut spans, state.style, "<");
            push_decoded_text(&mut spans, state.style, &inner[..last_open]);
            rest = &after_open[last_open..];
            continue;
        }
        if let Some(tag) = parse_tag(inner) {
            match tag {
                Tag::Break => push_break(&mut spans),
                Tag::Open(tag) => state.open(tag),
                Tag::Close(tag) => state.close(tag),
            }
            rest = after_tag;
        } else {
            push_text(&mut spans, state.style, "<");
            rest = after_open;
        }
    }
    push_decoded_text(&mut spans, state.style, rest);
    spans
}

fn parse_tag(inner: &str) -> Option<Tag> {
    let trimmed = inner.trim();
    if let Some(closing) = trimmed.strip_prefix('/') {
        let name = closing.trim();
        let tag = if name.eq_ignore_ascii_case("i") {
            CloseTag::Italic
        } else if name.eq_ignore_ascii_case("b") {
            CloseTag::Bold
        } else if name.eq_ignore_ascii_case("u") {
            CloseTag::Underline
        } else if name.eq_ignore_ascii_case("font") {
            CloseTag::Font
        } else {
            return None;
        };
        return Some(Tag::Close(tag));
    }
    if trimmed.eq_ignore_ascii_case("i") {
        return Some(Tag::Open(OpenTag::Italic));
    }
    if trimmed.eq_ignore_ascii_case("b") {
        return Some(Tag::Open(OpenTag::Bold));
    }
    if trimmed.eq_ignore_ascii_case("u") {
        return Some(Tag::Open(OpenTag::Underline));
    }
    if let Some(attributes) = font_attributes(trimmed) {
        return Some(Tag::Open(OpenTag::Font(parse_font_colour(attributes))));
    }
    let without_slash = trimmed.strip_suffix('/').unwrap_or(trimmed).trim();
    if without_slash.eq_ignore_ascii_case("br") {
        return Some(Tag::Break);
    }
    None
}

fn font_attributes(trimmed: &str) -> Option<&str> {
    if trimmed.len() < 4 || !trimmed.as_bytes()[..4].eq_ignore_ascii_case(b"font") {
        return None;
    }
    let rest = &trimmed[4..];
    if rest.is_empty() {
        return Some("");
    }
    if rest.as_bytes()[0].is_ascii_whitespace() {
        Some(rest)
    } else {
        None
    }
}

fn parse_font_colour(attrs: &str) -> Option<Colour> {
    let mut remaining = attrs;
    let mut result = None;
    for _ in 0..attrs.len() {
        let current = remaining.trim_start();
        if current.is_empty() {
            break;
        }
        let name_end = current
            .find(|c: char| c.is_ascii_whitespace() || c == '=')
            .unwrap_or(current.len());
        let name = &current[..name_end];
        let after_name = current[name_end..].trim_start();
        let (value, next) = if let Some(after_eq) = after_name.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            if let Some(quote @ ('"' | '\'')) = after_eq.chars().next() {
                let after_quote = &after_eq[quote.len_utf8()..];
                match after_quote.find(quote) {
                    Some(end) => (
                        Some(&after_quote[..end]),
                        &after_quote[end + quote.len_utf8()..],
                    ),
                    None => (None, ""),
                }
            } else {
                let end = after_eq
                    .find(|c: char| c.is_ascii_whitespace())
                    .unwrap_or(after_eq.len());
                (Some(&after_eq[..end]), &after_eq[end..])
            }
        } else {
            (None, after_name)
        };
        if name.eq_ignore_ascii_case("color") {
            result = value.and_then(Colour::parse_css);
            break;
        }
        remaining = next;
    }
    result
}

fn push_decoded_text(spans: &mut Vec<Span>, style: SpanStyle, text: &str) {
    let mut rest = text;
    while let Some(offset) = rest.find(['\n', '\r', '&']) {
        push_text(spans, style, &rest[..offset]);
        let at = &rest[offset..];
        if let Some(after_ampersand) = at.strip_prefix('&') {
            rest = after_ampersand;
            if let Some(&(body, decoded)) = decode_entity(after_ampersand) {
                let mut buffer = [0_u8; 4];
                push_text(spans, style, decoded.encode_utf8(&mut buffer));
                rest = after_ampersand
                    .strip_prefix(body)
                    .unwrap_or(after_ampersand);
            } else {
                push_text(spans, style, "&");
            }
        } else {
            push_break(spans);
            rest = at.strip_prefix("\r\n").unwrap_or(&at[1..]);
        }
    }
    push_text(spans, style, rest);
}

fn decode_entity(rest: &str) -> Option<&'static (&'static str, char)> {
    ENTITIES.iter().find(|entry| rest.starts_with(entry.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str, style: SpanStyle) -> Span {
        Span::Text {
            text: text.to_owned(),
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

    fn coloured(colour: Colour) -> SpanStyle {
        SpanStyle {
            colour: Some(colour),
            ..SpanStyle::default()
        }
    }

    fn red() -> Colour {
        Colour {
            red: 255,
            green: 0,
            blue: 0,
        }
    }

    fn blue() -> Colour {
        Colour {
            red: 0,
            green: 0,
            blue: 255,
        }
    }

    #[test]
    fn markup_tags_nest_and_unclosed_tags_apply_to_the_end() {
        assert_eq!(
            parse_tagged("<i>a <b>b</b> c"),
            vec![
                text("a ", italic()),
                text(
                    "b",
                    SpanStyle {
                        bold: true,
                        ..italic()
                    }
                ),
                text(" c", italic()),
            ]
        );
        assert_eq!(parse_tagged("<i>a"), vec![text("a", italic())]);
        assert_eq!(parse_tagged("a</i>b"), vec![plain("ab")]);
    }

    #[test]
    fn markup_reads_font_colour_line_breaks_and_entities() {
        assert_eq!(
            parse_tagged("<font color=\"#ff0000\">x</font><br>y &amp; z"),
            vec![text("x", coloured(red())), Span::LineBreak, plain("y & z"),]
        );
        assert_eq!(
            parse_tagged("&lrm;a&rlm;"),
            vec![plain("\u{200E}a\u{200F}")]
        );
        assert_eq!(
            parse_tagged("<font color=\"bogus\">x</font>"),
            vec![plain("x")]
        );
    }

    #[test]
    fn markup_handles_unquoted_multiple_font_attributes_and_nested_fonts() {
        assert_eq!(
            parse_tagged("<font color=#ff0000>a</font>"),
            vec![text("a", coloured(red()))]
        );
        assert_eq!(
            parse_tagged("<font face='x' color='red'>b</font>"),
            vec![text("b", coloured(red()))]
        );
        assert_eq!(
            parse_tagged("<font color=red><font face='x'>c</font>d</font>"),
            vec![text("cd", coloured(red()))]
        );
    }

    #[test]
    fn markup_keeps_unknown_tags_literal() {
        assert_eq!(
            parse_tagged("<span class=\"x\">a</span>"),
            vec![plain("<span class=\"x\">a</span>")]
        );
        assert_eq!(parse_tagged("<x>a</x>"), vec![plain("<x>a</x>")]);
        assert_eq!(
            parse_tagged("<span >a</span>"),
            vec![plain("<span >a</span>")]
        );
    }

    #[test]
    fn markup_reads_all_supported_entities_and_keeps_unknown_ones_literal() {
        assert_eq!(
            parse_tagged("&amp;&lt;&gt;&quot;&nbsp;&lrm;&rlm;&bogus;&amp&unknown;"),
            vec![plain("&<>\"\u{00A0}\u{200E}\u{200F}&bogus;&amp&unknown;")]
        );
        assert_eq!(
            parse_tagged("&lt;b&gt;x&lt;/b&gt;"),
            vec![plain("<b>x</b>")]
        );
    }

    #[test]
    fn markup_treats_newlines_and_breaks_as_line_breaks() {
        assert_eq!(
            parse_tagged("a\nb\r\nc\rd"),
            vec![
                plain("a"),
                Span::LineBreak,
                plain("b"),
                Span::LineBreak,
                plain("c"),
                Span::LineBreak,
                plain("d"),
            ]
        );
        assert_eq!(
            parse_tagged("a<br><br>b"),
            vec![plain("a"), Span::LineBreak, Span::LineBreak, plain("b"),]
        );
        assert_eq!(
            parse_tagged("<BR/>x<br />y"),
            vec![Span::LineBreak, plain("x"), Span::LineBreak, plain("y")]
        );
        assert_eq!(parse_tagged("\na"), vec![Span::LineBreak, plain("a")]);
    }

    #[test]
    fn markup_handles_case_and_tag_boundaries() {
        assert_eq!(
            parse_tagged("<I>a</I><B>b</B><U>u</U><FONT COLOR=\"blue\">x</FONT>"),
            vec![
                text("a", italic()),
                text("b", bold()),
                text("u", underlined()),
                text("x", coloured(blue())),
            ]
        );
        assert_eq!(
            parse_tagged("<italic>a</italic>"),
            vec![plain("<italic>a</italic>")]
        );
        assert_eq!(
            parse_tagged("<fontcolor=red>x</fontcolor=red>"),
            vec![plain("<fontcolor=red>x</fontcolor=red>")]
        );
        assert_eq!(
            parse_tagged("<fontx>y</fontx>"),
            vec![plain("<fontx>y</fontx>")]
        );
        assert_eq!(parse_tagged("<i<i<i"), vec![plain("<i<i<i")]);
        assert_eq!(
            parse_tagged("<i<i>a"),
            vec![plain("<i"), text("a", italic())]
        );
        assert_eq!(parse_tagged("a < b"), vec![plain("a < b")]);
        assert_eq!(parse_tagged("a <"), vec![plain("a <")]);
        assert_eq!(parse_tagged("< i >a</ i >"), vec![text("a", italic())]);
    }

    #[test]
    fn markup_nested_styles_restore_previous_style() {
        assert_eq!(
            parse_tagged("<b><i>both</i>still</b>after"),
            vec![
                text(
                    "both",
                    SpanStyle {
                        bold: true,
                        ..italic()
                    }
                ),
                text("still", bold()),
                plain("after"),
            ]
        );
        assert_eq!(
            parse_tagged("<font color=red>a<font color=blue>b</font>c</font>d"),
            vec![
                text("a", coloured(red())),
                text("b", coloured(blue())),
                text("c", coloured(red())),
                plain("d"),
            ]
        );
        assert_eq!(
            parse_tagged("<i><i>x</i>y</i>z"),
            vec![text("xy", italic()), plain("z")]
        );
        assert_eq!(
            parse_tagged("<b><b>x</b>y</b>z"),
            vec![text("xy", bold()), plain("z")]
        );
        assert_eq!(
            parse_tagged("<u><u>x</u>y</u>z"),
            vec![text("xy", underlined()), plain("z")]
        );
        assert_eq!(
            parse_tagged("<i><b>x</i>y</b>z"),
            vec![
                text(
                    "x",
                    SpanStyle {
                        bold: true,
                        ..italic()
                    }
                ),
                text("y", bold()),
                plain("z"),
            ]
        );
        assert_eq!(
            parse_tagged("<font color=red><i>x</font>y</i>z"),
            vec![
                text(
                    "x",
                    SpanStyle {
                        colour: Some(red()),
                        ..italic()
                    }
                ),
                text("y", italic()),
                plain("z"),
            ]
        );
    }

    #[test]
    fn markup_ignores_unmatched_closers_and_handles_missing_closers() {
        assert_eq!(parse_tagged("</i></b></u></font>x"), vec![plain("x")]);
        assert_eq!(parse_tagged("<b>b"), vec![text("b", bold())]);
        assert_eq!(parse_tagged("<u>u"), vec![text("u", underlined())]);
        assert_eq!(
            parse_tagged("<font color=blue>f"),
            vec![text("f", coloured(blue()))]
        );
        assert_eq!(parse_tagged("<b>a</i>b"), vec![text("ab", bold())]);
        assert_eq!(
            parse_tagged("<font color=red>a</b>b</font>"),
            vec![text("ab", coloured(red()))]
        );
    }

    #[test]
    fn markup_font_attributes_and_malformed_tags() {
        assert_eq!(
            parse_tagged("<font color = \"red\">a</font>"),
            vec![text("a", coloured(red()))]
        );
        assert_eq!(
            parse_tagged("<font face=\"x\" color=\"blue\">b</font>"),
            vec![text("b", coloured(blue()))]
        );
        assert_eq!(
            parse_tagged("<font face='x'color=red>a</font>"),
            vec![text("a", coloured(red()))]
        );
        assert_eq!(
            parse_tagged("<font face=\"x\"color=\"blue\">b</font>"),
            vec![text("b", coloured(blue()))]
        );
        assert_eq!(
            parse_tagged("<font color='#00ff00'>c</font>"),
            vec![text(
                "c",
                coloured(Colour {
                    red: 0,
                    green: 255,
                    blue: 0,
                })
            )]
        );
        assert_eq!(
            parse_tagged("<font data=\"a=b\" color=red>d</font>"),
            vec![text("d", coloured(red()))]
        );
        assert_eq!(
            parse_tagged("<font / color=red>e</font>"),
            vec![text("e", coloured(red()))]
        );
        assert_eq!(parse_tagged("<font>f</font>"), vec![plain("f")]);
        assert_eq!(parse_tagged("<font face=x>g</font>"), vec![plain("g")]);
        assert_eq!(parse_tagged("<font color>h</font>"), vec![plain("h")]);
        assert_eq!(parse_tagged("<font color=bogus>i</font>"), vec![plain("i")]);
        assert_eq!(parse_tagged("<font color=\"red>j</font>"), vec![plain("j")]);
        assert_eq!(parse_tagged("<font color='red>k</font>"), vec![plain("k")]);
        assert_eq!(
            parse_tagged("<font disabled color=red>l</font>"),
            vec![text("l", coloured(red()))]
        );
        assert_eq!(
            parse_tagged("<font face=x color=red>m</font>"),
            vec![text("m", coloured(red()))]
        );
        assert_eq!(parse_tagged("<font color=>n</font>"), vec![plain("n")]);
    }

    #[test]
    fn long_runs_of_unclosed_or_nested_angle_brackets_stay_literal() {
        let angles = "<".repeat(200_000);
        assert_eq!(parse_tagged(&angles), vec![plain(&angles)]);
        let x_tags = "<x".repeat(100_000);
        assert_eq!(parse_tagged(&x_tags), vec![plain(&x_tags)]);
        let mixed = format!("{}<>", "<".repeat(199_998));
        assert_eq!(parse_tagged(&mixed), vec![plain(&mixed)]);
    }

    #[test]
    fn markup_handles_empty_and_plain_text() {
        assert!(parse_tagged("").is_empty());
        assert_eq!(parse_tagged("plain"), vec![plain("plain")]);
        assert_eq!(parse_tagged("a<i>"), vec![plain("a")]);
        assert_eq!(parse_tagged("x</font>"), vec![plain("x")]);
    }
}
