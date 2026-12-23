//! `lint-tokens`: no colour, length or duration literals in `.slint` files outside the theme folder (ADR-0007), and
//! no user-visible text outside the `Strings` global (docs/i18n.md).

use crate::system::{System, list_files};
use anyhow::Context;
use regex::Regex;
use std::io::Write;
use std::path::Path;
use std::sync::LazyLock;

/// What a forbidden literal stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
    /// A hex colour, a colour function or a named colour.
    Colour,
    /// A number with a length unit.
    Length,
    /// A number with a time unit.
    Duration,
    /// A string given to a property the user sees or hears.
    Text,
}

/// A forbidden literal and where it starts (1-based line and character column).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// Line number, from 1.
    pub line: usize,
    /// Column in characters, from 1.
    pub column: usize,
    /// The literal as written.
    pub literal: String,
    /// What it stands for.
    pub kind: LiteralKind,
}

/// Where the theme tokens live; files under it may hold literals.
pub const THEME_FOLDER: &str = "crates/koma-ui/ui/theme/";

/// The `Strings` global, the one Koma file with user-visible text.
const STRINGS_FILE: &str = "crates/koma-ui/ui/strings.slint";

// Invariant: these patterns are constants and compile; every test runs them.
#[allow(clippy::expect_used)] // invariant: constant pattern
static COLOUR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{4}|[0-9a-fA-F]{3})\b|\b(?:rgba|rgb|hsv)\s*\(|\bColors\.[A-Za-z_][A-Za-z0-9_-]*")
        .expect("invariant: constant pattern")
});

// A number with a unit. `lint_source` drops matches that are part of an identifier.
#[allow(clippy::expect_used)] // invariant: constant pattern
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-?(?:\d+(?:\.\d+)?|\.\d+)(?:px|phx|pt|in|mm|cm|rem|ms|s)\b")
        .expect("invariant: constant pattern")
});

// A user-visible property that is bound (`:`) or assigned (`=`, `+=`). Slint reads `_` in names as `-`.
#[allow(clippy::expect_used)] // invariant: constant pattern
static VISIBLE_PROPERTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[^\w-])(?:text|title|placeholder[-_]text|accessible[-_](?:label|description|value))\s*(?::|\+?=)")
        .expect("invariant: constant pattern")
});

// A string after `blank_comments_and_strings`, up to the line end when it is not closed.
#[allow(clippy::expect_used)] // invariant: constant pattern
static STRING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""[^"\r\n]*"?"#).expect("invariant: constant pattern"));

/// Finds every forbidden colour, length and duration in Slint source, ignoring comments and strings.
#[must_use]
pub fn lint_source(source: &str) -> Vec<Violation> {
    let code = blank_comments_and_strings(source);
    let mut violations = Vec::new();
    for (index, line) in code.lines().enumerate() {
        let column = |byte: usize| line[..byte].chars().count() + 1;
        for found in COLOUR.find_iter(line) {
            violations.push(Violation {
                line: index + 1,
                column: column(found.start()),
                literal: found.as_str().to_owned(),
                kind: LiteralKind::Colour,
            });
        }
        for found in QUANTITY.find_iter(line) {
            // Slint identifiers contain letters, digits, `_` and `-`, as in `item-16px`.
            let before = line[..found.start()].chars().next_back();
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                continue;
            }
            let text = found.as_str();
            let (number, unit) = text.split_at(
                text.trim_end_matches(|c: char| c.is_ascii_alphabetic())
                    .len(),
            );
            if number.trim_start_matches(['-', '0', '.']).is_empty() {
                continue;
            }
            let kind = if matches!(unit, "ms" | "s") {
                LiteralKind::Duration
            } else {
                LiteralKind::Length
            };
            violations.push(Violation {
                line: index + 1,
                column: column(found.start()),
                literal: text.to_owned(),
                kind,
            });
        }
    }
    violations.sort_by_key(|violation| (violation.line, violation.column));
    violations
}

/// Finds every non-empty string given to a user-visible property. Strings that are compared are ids and pass.
#[must_use]
pub fn lint_text(source: &str) -> Vec<Violation> {
    let code = blank_comments_and_strings(source);
    let mut violations = Vec::new();
    let mut position = 0;
    while let Some(property) = VISIBLE_PROPERTY.find_at(&code, position) {
        position = property.end();
        // `text == …` is a comparison and `text := …` names an element.
        if code[position..].starts_with('=') {
            continue;
        }
        let end = position + value_length(&code[position..]);
        for found in STRING.find_iter(&code[position..end]) {
            let start = position + found.start();
            let before = code[..start].trim_end();
            let after = code[position + found.end()..].trim_start();
            let is_empty = found.as_str().trim_matches('"').is_empty();
            let is_compared = ["==", "!="]
                .iter()
                .any(|operator| before.ends_with(operator) || after.starts_with(operator));
            if is_empty || is_compared {
                continue;
            }
            let line_start = code[..start].rfind('\n').map_or(0, |newline| newline + 1);
            // Blanking keeps the number of characters, not of bytes.
            violations.push(Violation {
                line: code[..start].matches('\n').count() + 1,
                column: code[line_start..start].chars().count() + 1,
                literal: source
                    .chars()
                    .skip(code[..start].chars().count())
                    .take(found.as_str().chars().count())
                    .collect(),
                kind: LiteralKind::Text,
            });
        }
        position = end;
    }
    violations
}

/// The length in bytes of the property value that `code` starts with: up to its `;` or `,`, the end of its own block,
/// or the bracket that closes what is around it.
fn value_length(code: &str) -> usize {
    let mut depth = 0_usize;
    for (index, current) in code.char_indices() {
        match current {
            ';' | ',' | ')' | ']' | '}' if depth == 0 => return index,
            '}' if depth == 1 => return index,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    code.len()
}

/// Whether a file may hold user-visible text (either path separator): the `Strings` global, whose defaults Rust
/// replaces, the development viewer, which has no translations (ADR-0046), and the test fixtures and the gallery of
/// `koma-ui`.
fn may_hold_text(path: &str) -> bool {
    let path = path.replace('\\', "/");
    path == STRINGS_FILE
        || path.starts_with("crates/koma-viewer/")
        || path.starts_with("crates/koma-ui/tests/")
        || path.starts_with("crates/koma-ui/examples/")
}

/// Whether a file is a theme file, where literals belong (either path separator).
#[must_use]
pub fn is_theme_file(path: &str) -> bool {
    path.replace('\\', "/").starts_with(THEME_FOLDER)
}

/// Whether `lint-tokens` reads a file: `.slint` files outside the theme folder.
fn is_linted(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension == "slint")
        && !is_theme_file(path)
}

/// Lints every `.slint` file outside the theme folder and reports each literal.
///
/// # Errors
/// Fails when git cannot list the files or a file cannot be read.
pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    let mut clean = true;
    for path in list_files(sys)?.into_iter().filter(|path| is_linted(path)) {
        let source = sys
            .read_to_string(&path)
            .with_context(|| format!("cannot read {path}"))?;
        let mut violations = lint_source(&source);
        if !may_hold_text(&path) {
            violations.extend(lint_text(&source));
        }
        for violation in violations {
            clean = false;
            let (kind, advice) = match violation.kind {
                LiteralKind::Colour => ("colour", "a theme token"),
                LiteralKind::Length => ("length", "a theme token"),
                LiteralKind::Duration => ("duration", "a theme token"),
                LiteralKind::Text => ("text", "the Strings global"),
            };
            let _ = writeln!(
                out,
                "{path}:{}:{}: {kind} literal {}; use {advice}",
                violation.line, violation.column, violation.literal
            );
        }
    }
    Ok(clean)
}

/// Replaces `//` and `/* */` comments and what is between the quotes of `"…"` strings with spaces, keeping line
/// breaks, so line and column numbers stay the same.
fn blank_comments_and_strings(source: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Code,
        LineComment,
        BlockComment,
        Text,
        Escape,
    }
    let mut state = State::Code;
    let mut result = String::with_capacity(source.len());
    let mut chars = source.chars().peekable();
    while let Some(current) = chars.next() {
        let next = chars.peek().copied();
        let (keep, next_state) = match (state, current, next) {
            (State::LineComment | State::Text | State::Escape, '\n' | '\r', _) => {
                (true, State::Code)
            }
            (State::Code, '/', Some('/')) => (false, State::LineComment),
            (State::Code, '/', Some('*')) => (false, State::BlockComment),
            (State::Code, '"', _) => (true, State::Text),
            (State::Escape, _, _) => (false, State::Text),
            (State::Code, _, _) | (State::Text, '"', _) => (true, State::Code),
            (State::BlockComment, '*', Some('/')) => {
                chars.next();
                result.push_str("  ");
                state = State::Code;
                continue;
            }
            (State::Text, '\\', _) => (false, State::Escape),
            (other, _, _) => (false, other),
        };
        result.push(if keep || current == '\n' || current == '\r' {
            current
        } else {
            ' '
        });
        state = next_state;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const LS_FILES: &str = "git ls-files --cached --others --exclude-standard";

    fn found(source: &str) -> Vec<(usize, usize, String, LiteralKind)> {
        lint_source(source)
            .into_iter()
            .map(|v| (v.line, v.column, v.literal, v.kind))
            .collect()
    }

    fn literals(source: &str) -> Vec<String> {
        lint_source(source).into_iter().map(|v| v.literal).collect()
    }

    #[test]
    fn flags_hex_colour() {
        assert_eq!(
            found("background: #1a1018;"),
            vec![(1, 13, "#1a1018".to_owned(), LiteralKind::Colour)]
        );
    }

    #[test]
    fn flags_short_and_long_hex() {
        assert_eq!(
            literals("a: #abc; b: #ABCD; c: #11223344;"),
            vec!["#abc", "#ABCD", "#11223344"]
        );
        assert!(literals("a: #12345;").is_empty());
    }

    #[test]
    fn flags_rgb_function() {
        assert_eq!(found("c: rgba(1, 2, 3, 50%);")[0].3, LiteralKind::Colour);
        assert_eq!(
            literals("c: rgb (1,2,3); d: hsv(1, 1, 1);"),
            vec!["rgb (", "hsv("]
        );
    }

    #[test]
    fn flags_named_colour() {
        assert_eq!(
            found("c: Colors.red;"),
            vec![(1, 4, "Colors.red".to_owned(), LiteralKind::Colour)]
        );
    }

    #[test]
    fn flags_length_px() {
        assert_eq!(
            found("width: 16px;"),
            vec![(1, 8, "16px".to_owned(), LiteralKind::Length)]
        );
        assert_eq!(
            literals("a: 1phx; b: 2pt; c: 3in; d: 4mm; e: 5cm; f: 6rem;").len(),
            6
        );
    }

    #[test]
    fn flags_fractional_length() {
        assert_eq!(literals("a: 1.5px; b: .5phx;"), vec!["1.5px", ".5phx"]);
    }

    #[test]
    fn flags_negative_length() {
        assert_eq!(literals("x: -16px;"), vec!["-16px"]);
        assert_eq!(literals("x: a - 16px;"), vec!["16px"]);
    }

    #[test]
    fn flags_duration_ms_and_s() {
        assert_eq!(found("duration: 120ms;")[0].3, LiteralKind::Duration);
        assert_eq!(
            literals("a: 120ms; b: .3s; c: 2s;"),
            vec!["120ms", ".3s", "2s"]
        );
    }

    #[test]
    fn allows_zero_length_and_duration() {
        assert!(literals("a: 0px; b: 0ms; c: 0.0s; d: -0px;").is_empty());
    }

    #[test]
    fn allows_percent_degrees_and_plain_numbers() {
        assert!(literals("w: 100%; r: 90deg; o: 0.5; z: 2;").is_empty());
    }

    #[test]
    fn ignores_comments_and_strings() {
        let source = "// 16px #fff\n/* 120ms\n Colors.red */ t: \"12px \\\" #abc\"; w: 4px;";
        assert_eq!(
            found(source),
            vec![(3, 38, "4px".to_owned(), LiteralKind::Length)]
        );
    }

    #[test]
    fn unterminated_string_ends_at_line_end() {
        assert_eq!(found("t: \"abc\nw: 4px;")[0].0, 2);
        assert_eq!(found("t: \"abc\\\nw: 4px;")[0].0, 2);
    }

    #[test]
    fn ignores_identifiers_with_digits() {
        assert!(literals("a: item-16px; b: x2; c: h1; d: my_2s; e: c3px;").is_empty());
    }

    #[test]
    fn requires_a_unit_boundary() {
        assert!(literals("a: 16pxa; b: 2sec;").is_empty());
    }

    #[test]
    fn reports_line_and_column_with_crlf() {
        assert_eq!(
            found("a: 1;\r\nb: 2px;"),
            vec![(2, 4, "2px".to_owned(), LiteralKind::Length)]
        );
    }

    #[test]
    fn columns_count_characters() {
        assert_eq!(found("// ü\nt: \"ü\"; w: 2px;")[0].1, 12);
    }

    fn texts(source: &str) -> Vec<(usize, usize, String)> {
        lint_text(source)
            .into_iter()
            .map(|v| {
                assert_eq!(v.kind, LiteralKind::Text);
                (v.line, v.column, v.literal)
            })
            .collect()
    }

    fn text_literals(source: &str) -> Vec<String> {
        lint_text(source).into_iter().map(|v| v.literal).collect()
    }

    #[test]
    fn flags_text_on_every_visible_property() {
        for property in [
            "text",
            "title",
            "placeholder-text",
            "accessible-label",
            "accessible-description",
            "accessible-value",
            "accessible_label",
        ] {
            let source = format!("Text {{ {property}: \"Play\"; }}");
            assert_eq!(
                texts(&source),
                vec![(1, property.len() + 10, "\"Play\"".to_owned())],
                "{property}"
            );
        }
    }

    #[test]
    fn allows_text_that_is_not_visible() {
        for source in [
            "text: \"\";",
            "text: Strings.play;",
            "id: \"home\";",
            "page-title: \"home\";",
            "subtitle: \"home\";",
            "source: @image-url(\"play.svg\");",
            "// text: \"Play\";\n/* title: \"Play\"; */",
            "text: /* \"Play\" */ Strings.play;",
        ] {
            assert!(text_literals(source).is_empty(), "{source}");
        }
    }

    #[test]
    fn flags_text_in_expressions() {
        assert_eq!(
            text_literals("text: playing ? \"Pause\" : (muted ? \"\" : \"Play\");"),
            vec!["\"Pause\"", "\"Play\""]
        );
        assert_eq!(
            text_literals("text: { if (a) { return \"One\"; } \"Two\" } id: \"three\";"),
            vec!["\"One\"", "\"Two\""]
        );
        assert_eq!(text_literals("text: @tr(\"Play\");"), vec!["\"Play\""]);
        assert_eq!(
            text_literals("text: \"\\{n} items\";"),
            vec!["\"\\{n} items\""]
        );
    }

    #[test]
    fn allows_ids_compared_in_expressions() {
        assert!(text_literals("text: kind == \"film\" ? Strings.film : Strings.show;").is_empty());
        assert!(text_literals("text: \"film\" != kind ? Strings.show : Strings.film;").is_empty());
        assert_eq!(
            text_literals("text: kind != \"film\" ? \"Show\" : \"film\" == kind ? \"Film\" : t;"),
            vec!["\"Show\"", "\"Film\""]
        );
    }

    #[test]
    fn flags_text_in_assignments_but_not_comparisons_or_element_names() {
        assert_eq!(
            text_literals("clicked => { label.text = \"One\"; label.text += \"Two\"; }"),
            vec!["\"One\"", "\"Two\""]
        );
        assert!(text_literals("visible: root.text == \"id\";").is_empty());
        assert!(text_literals("title := Item { id: \"home\"; }").is_empty());
    }

    #[test]
    fn a_text_value_ends_with_its_property() {
        assert!(text_literals("text: a; id: \"b\";").is_empty());
        assert!(text_literals("[{ text: a, id: \"b\" }]").is_empty());
        assert!(text_literals("Text { text: a } Item { id: \"b\"; }").is_empty());
        assert!(text_literals("function f(text: string) { g(\"b\"); }").is_empty());
        assert!(text_literals("text: f(a, b[0]); id: \"c\";").is_empty());
        assert_eq!(
            text_literals("text: f(a, b[0], \"c\"); title: \"d\""),
            vec!["\"c\"", "\"d\""]
        );
        assert_eq!(
            text_literals("text: \"a;}\" + \"b\";"),
            vec!["\"a;}\"", "\"b\""]
        );
    }

    #[test]
    fn flags_unterminated_text() {
        assert_eq!(texts("text: \"Play\nid"), vec![(1, 7, "\"Play".to_owned())]);
    }

    #[test]
    fn text_positions_count_lines_and_characters() {
        assert_eq!(
            texts("// ü\r\nid: \"ü\";\r\nid: \"ü\"; text: a +\r\n  \"ü\" + \"é\";"),
            vec![(4, 3, "\"ü\"".to_owned()), (4, 9, "\"é\"".to_owned())]
        );
    }

    #[test]
    fn strings_viewer_test_and_gallery_files_may_hold_text() {
        assert!(may_hold_text("crates/koma-ui/ui/strings.slint"));
        assert!(may_hold_text(r"crates\koma-viewer\ui\viewer.slint"));
        assert!(may_hold_text("crates/koma-ui/tests/probe.slint"));
        assert!(may_hold_text("crates/koma-ui/examples/gallery.slint"));
        assert!(!may_hold_text("crates/koma-ui/ui/app.slint"));
        assert!(!may_hold_text("crates/koma-ui/ui/strings.slint/x.slint"));
    }

    #[test]
    fn check_reports_text_outside_the_exempt_files() {
        let mut sys = FakeSystem::default()
            .with_capture(LS_FILES, "a.slint\ncrates/koma-ui/ui/strings.slint\n")
            .with_file("a.slint", "text: \"Play\";\n")
            .with_file("crates/koma-ui/ui/strings.slint", "title: \"Play\";\n");
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "a.slint:1:7: text literal \"Play\"; use the Strings global\n"
        );
    }

    #[test]
    fn theme_files_are_exempt() {
        assert!(is_theme_file("crates/koma-ui/ui/theme/palette.slint"));
        assert!(is_theme_file(r"crates\koma-ui\ui\theme\palette.slint"));
        assert!(!is_theme_file("crates/koma-ui/ui/screens/home.slint"));
    }

    #[test]
    fn check_fails_on_violation_outside_theme() {
        let mut sys = FakeSystem::default()
            .with_capture(
                LS_FILES,
                "crates/koma-ui/ui/home.slint\ncrates/koma-ui/ui/theme/palette.slint\nREADME.md\n",
            )
            .with_file("crates/koma-ui/ui/home.slint", "a: 1;\nb: #fff;\n")
            .with_file("crates/koma-ui/ui/theme/palette.slint", "c: #000;\n");
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "crates/koma-ui/ui/home.slint:2:4: colour literal #fff; use a theme token\n"
        );
    }

    #[test]
    fn check_names_lengths_and_durations() {
        let mut sys = FakeSystem::default()
            .with_capture(LS_FILES, "a.slint\n")
            .with_file("a.slint", "w: 4px; d: 2ms;\n");
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "a.slint:1:4: length literal 4px; use a theme token\na.slint:1:12: duration literal 2ms; use a theme token\n"
        );
    }

    #[test]
    fn check_passes_without_slint_files() {
        let mut sys = FakeSystem::default().with_capture(LS_FILES, "README.md\n");
        assert!(check(&mut sys, &mut Vec::new()).unwrap());
    }

    #[test]
    fn check_fails_when_files_cannot_be_listed() {
        let mut sys = FakeSystem::default().with_failed_capture(LS_FILES, "not a git repository");
        assert!(check(&mut sys, &mut Vec::new()).is_err());
    }

    #[test]
    fn check_fails_when_a_file_cannot_be_read() {
        let mut sys = FakeSystem::default().with_capture(LS_FILES, "gone.slint\n");
        let error = check(&mut sys, &mut Vec::new()).unwrap_err();
        assert_eq!(error.to_string(), "cannot read gone.slint");
    }
}
