//! The environment of the cross commands: what `cargo xwin env` prints, and what Wine needs.

use super::{FFMPEG, PREFIX};
use crate::system::System;
use anyhow::Context;

/// Reads the `export NAME=value;` lines of `cargo xwin env`, in order. Blank lines and `unset` lines are
/// skipped: cargo-xwin unsets only `RUSTFLAGS`, and `windows` refuses to run with that variable set.
///
/// # Errors
/// Fails on any other line and names it, so that a new output format cannot go unnoticed.
pub fn parse_exports(text: &str) -> anyhow::Result<Vec<(String, String)>> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("unset "))
        .map(|line| {
            parse_export(line)
                .with_context(|| format!("cannot read this line of `cargo xwin env`: {line}"))
        })
        .collect()
}

fn parse_export(line: &str) -> Option<(String, String)> {
    let (name, word) = line.strip_prefix("export ")?.split_once('=')?;
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let value = unquote(word.strip_suffix(';')?)?;
    is_name.then(|| (name.to_owned(), value))
}

/// The value of one shell word, or `None` when it is not one: a quote stays open, or a space or `;` is bare.
fn unquote(word: &str) -> Option<String> {
    let mut value = String::new();
    let mut rest = word.chars();
    while let Some(next) = rest.next() {
        match next {
            '\'' => loop {
                match rest.next()? {
                    '\'' => break,
                    quoted => value.push(quoted),
                }
            },
            '"' => loop {
                match rest.next()? {
                    '"' => break,
                    // Inside double quotes a backslash escapes only these; before anything else it stays.
                    '\\' => {
                        let escaped = rest.next()?;
                        if !"\"\\$`".contains(escaped) {
                            value.push('\\');
                        }
                        value.push(escaped);
                    }
                    quoted => value.push(quoted),
                }
            },
            '\\' => value.push(rest.next()?),
            ' ' | ';' => return None,
            bare => value.push(bare),
        }
    }
    Some(value)
}

/// What Wine leaves out: the debugger, in which a crashed test would hang, entries in the user's menus and file types
/// (`winemenubuilder`), and the dialogs that offer to download the .NET and HTML engines, which would wait for a click.
const OVERRIDES: &str = "winedbg.exe=d;winemenubuilder.exe=d;mscoree=d;mshtml=d";

/// What every program that starts Wine gets: a prefix of its own, the libraries of the build for Windows and no debug
/// output. Tests run on one thread: the theme tests of `koma-ui` crash in `windows-core` under Wine when they run in
/// parallel (seen 2026-12-28).
#[must_use]
pub fn wine(sys: &dyn System) -> Vec<(String, String)> {
    [
        ("WINEPREFIX", sys.absolute(PREFIX)),
        (
            "WINEPATH",
            format!("Z:{}", sys.absolute(&format!("{FFMPEG}/bin"))),
        ),
        ("WINEDEBUG", "-all".to_owned()),
        ("WINEDLLOVERRIDES", OVERRIDES.to_owned()),
        ("RUST_TEST_THREADS", "1".to_owned()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// Lines as `cargo xwin env` 0.25.0 prints them (read 2026-12-28), with shorter lists and neutral paths.
    const PRINTED: &str = concat!(
        "export AR_x86_64_pc_windows_msvc=llvm-ar;\n",
        "export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=wine;\n",
        "export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS='-C linker-flavor=lld-link -Lnative=/ws/xwin/crt/lib/x86_64';\n",
        "export CC_SHELL_ESCAPED_FLAGS=1;\n",
        "export LIB='/ws/xwin/crt/lib/x86_64;/ws/xwin/sdk/lib/um/x86_64';\n",
        "unset RUSTFLAGS;\n",
        "export WINEDEBUG=-all;\n",
    );

    #[test]
    fn the_exports_of_cargo_xwin_are_read_in_order() {
        assert_eq!(
            parse_exports(PRINTED).unwrap(),
            vars(&[
                ("AR_x86_64_pc_windows_msvc", "llvm-ar"),
                ("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER", "wine"),
                (
                    "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS",
                    "-C linker-flavor=lld-link -Lnative=/ws/xwin/crt/lib/x86_64"
                ),
                ("CC_SHELL_ESCAPED_FLAGS", "1"),
                ("LIB", "/ws/xwin/crt/lib/x86_64;/ws/xwin/sdk/lib/um/x86_64"),
                ("WINEDEBUG", "-all"),
            ])
        );
    }

    #[test]
    fn every_way_of_quoting_gives_the_value() {
        for (word, value) in [
            ("plain", "plain"),
            ("", ""),
            ("''", ""),
            ("\"\"", ""),
            ("'two words; $HOME \\'", "two words; $HOME \\"),
            (r"'it'\''s'", "it's"),
            ("\"it's two words\"", "it's two words"),
            ("\"q\\\"b\\\\d\\$t\\`e\\f\"", "q\"b\\d$t`e\\f"),
            (r"a\ b\'c", "a b'c"),
            (r#"'a b'"'"c\ d"#, "a b'c d"),
        ] {
            let line = format!("export A={word};");
            assert_eq!(
                parse_exports(&line).unwrap(),
                vars(&[("A", value)]),
                "{word}"
            );
        }
    }

    #[test]
    fn blank_and_unset_lines_say_nothing() {
        assert_eq!(parse_exports("\n  \nunset A;\n").unwrap(), vars(&[]));
    }

    #[test]
    fn any_other_line_is_an_error_that_names_it() {
        for line in [
            "set A=1;",
            "export A;",
            "export =1;",
            "export A B=1;",
            "export A=1",
            "export A=two words;",
            "export A=a;b;",
            "export A='open;",
            "export A=\"open;",
            "export A=\"open\\",
            "export A=\"open\\;",
            "export A=\\;",
            "warning: something",
        ] {
            let error = parse_exports(&format!("export B=1;\n{line}\n")).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("cannot read this line of `cargo xwin env`: {line}")
            );
        }
    }

    #[test]
    fn wine_gets_its_own_prefix_and_the_libraries_and_no_debugger() {
        assert_eq!(
            wine(&FakeSystem::default()),
            vars(&[
                ("WINEPREFIX", "/ws/.ffmpeg/cross/wine"),
                ("WINEPATH", "Z:/ws/.ffmpeg/cross/ffmpeg/bin"),
                ("WINEDEBUG", "-all"),
                (
                    "WINEDLLOVERRIDES",
                    "winedbg.exe=d;winemenubuilder.exe=d;mscoree=d;mshtml=d"
                ),
                ("RUST_TEST_THREADS", "1"),
            ])
        );
    }
}
