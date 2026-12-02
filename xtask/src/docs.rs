//! `check-docs`: links and anchors resolve, every crate has a README, and the ADR index matches the ADRs.

use crate::system::{System, list_files};
use anyhow::Context;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::sync::LazyLock;

/// The ADR index, relative to the workspace root.
pub const ADR_INDEX: &str = "docs/adr/README.md";

/// A link found in Markdown: its 1-based line and its target as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Line number, from 1.
    pub line: usize,
    /// The target, e.g. `../adr/README.md#adrs`.
    pub target: String,
}

#[allow(clippy::expect_used)] // invariant: constant pattern
static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^ {0,3}#{1,6}[ \t]+(.+?)[ \t]*$").expect("invariant: constant pattern")
});

#[allow(clippy::expect_used)] // invariant: constant pattern
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"!?\[[^\]]*\]\(\s*(?:<([^>\n]*)>|([^)\s]+))(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)"#)
        .expect("invariant: constant pattern")
});

/// A reference definition such as `[name]: path`; footnotes (`[^1]: text`) are not links.
#[allow(clippy::expect_used)] // invariant: constant pattern
static DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^ {0,3}\[[^\]^][^\]]*\]:[ \t]*(?:<([^>\n]*)>|(\S+))")
        .expect("invariant: constant pattern")
});

#[allow(clippy::expect_used)] // invariant: constant pattern
static CODE_SPAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`[^`]*`").expect("invariant: constant pattern"));

#[allow(clippy::expect_used)] // invariant: constant pattern
static SCHEME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:").expect("invariant: constant pattern")
});

/// The anchor GitHub gives a heading: link syntax reduced to its text, `` ` `` and `*` removed, lower case,
/// every character other than a letter, number, mark, space, `-` or `_` dropped, spaces turned into `-`.
#[must_use]
pub fn slug(heading: &str) -> String {
    let text = LINK_TEXT.replace_all(heading, "$1");
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') || is_mark(*c))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[allow(clippy::expect_used)] // invariant: constant pattern
static LINK_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").expect("invariant: constant pattern"));

/// Combining marks (Unicode general category M) in the ranges Koma's docs can contain.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{3099}'..='\u{309A}')
}

/// Every anchor GitHub creates for the headings of a Markdown file, with `-1`, `-2` … for repeats.
#[must_use]
pub fn anchors(markdown: &str) -> HashSet<String> {
    let mut seen = HashSet::new();
    for line in without_fences(markdown).lines() {
        let Some(captures) = HEADING.captures(line) else {
            continue;
        };
        let base = slug(&captures[1]);
        // GitHub appends the smallest unused -N; one of the first seen.len() + 1 candidates is always free.
        let anchor = (0..=seen.len())
            .map(|n| {
                if n == 0 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                }
            })
            .find(|candidate| !seen.contains(candidate))
            .unwrap_or_default();
        seen.insert(anchor);
    }
    seen
}

/// Inline links, images and reference definitions outside code, except those with a scheme (`https:`,
/// `mailto:` …). Link text may wrap across lines; the line is the one holding the target.
#[must_use]
pub fn links(markdown: &str) -> Vec<Link> {
    let prose = without_fences(markdown);
    let prose = CODE_SPAN.replace_all(&prose, |span: &regex::Captures| {
        span[0].replace(|c: char| c != '\n', " ")
    });
    let mut targets: Vec<regex::Match> = LINK
        .captures_iter(&prose)
        .chain(DEFINITION.captures_iter(&prose))
        .filter_map(|captures| captures.get(1).or_else(|| captures.get(2)))
        .filter(|target| !SCHEME.is_match(target.as_str()))
        .collect();
    targets.sort_by_key(regex::Match::start);
    targets
        .into_iter()
        .map(|target| Link {
            line: 1 + prose[..target.start()].matches('\n').count(),
            target: target.as_str().to_owned(),
        })
        .collect()
}

/// Checks every relative link in `files` (Markdown path → contents) against `all_paths`, and every anchor into a
/// Markdown file against that file's headings.
#[must_use]
pub fn link_problems(files: &BTreeMap<String, String>, all_paths: &[String]) -> Vec<String> {
    let anchors_of: HashMap<&str, HashSet<String>> = files
        .iter()
        .map(|(path, text)| (path.as_str(), anchors(text)))
        .collect();
    let mut problems = Vec::new();
    for (path, text) in files {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        for link in links(text) {
            let (file_part, anchor) = link.target.split_once('#').unwrap_or((&link.target, ""));
            let resolved = if file_part.is_empty() {
                Some(path.clone())
            } else {
                resolve(folder, file_part)
            };
            let Some(resolved) = resolved.filter(|target| exists(target, all_paths)) else {
                problems.push(format!(
                    "{path}:{}: missing file {}",
                    link.line, link.target
                ));
                continue;
            };
            let known = anchors_of
                .get(resolved.as_str())
                .is_none_or(|known| anchor.is_empty() || known.contains(anchor));
            if !known {
                problems.push(format!(
                    "{path}:{}: missing anchor {}",
                    link.line, link.target
                ));
            }
        }
    }
    problems
}

/// Folders holding a `Cargo.toml` (other than the workspace root) without a `README.md`.
#[must_use]
pub fn missing_readmes(paths: &[String]) -> Vec<String> {
    let all: HashSet<&str> = paths.iter().map(String::as_str).collect();
    paths
        .iter()
        .filter_map(|path| path.strip_suffix("/Cargo.toml"))
        .filter(|folder| !all.contains(format!("{folder}/README.md").as_str()))
        .map(|folder| format!("{folder} has no README.md"))
        .collect()
}

/// Checks that every ADR (path → contents) is in the index and that the first word of its status matches.
#[must_use]
pub fn adr_index_problems(index: &str, adrs: &BTreeMap<String, String>) -> Vec<String> {
    let mut problems = Vec::new();
    for (path, text) in adrs {
        let name = path
            .rsplit_once('/')
            .map_or(path.as_str(), |(_, name)| name);
        let Some(status) = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("- **Status:**"))
            .map(first_word)
        else {
            problems.push(format!("{path}: no **Status:** line"));
            continue;
        };
        let row = index.lines().find(|line| {
            line.trim_start().starts_with('|') && line.contains(&format!("]({name})"))
        });
        let Some(row) = row else {
            problems.push(format!("{ADR_INDEX}: {name} is missing from the index"));
            continue;
        };
        let listed = first_word(
            row.trim()
                .trim_end_matches('|')
                .rsplit('|')
                .next()
                .unwrap_or_default(),
        );
        if listed != status {
            problems.push(format!(
                "{ADR_INDEX}: {name} is {listed} in the index but {status} in the ADR"
            ));
        }
    }
    problems
}

/// Runs every docs check and reports each problem.
///
/// # Errors
/// Fails when git cannot list the files or a Markdown file cannot be read.
pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    let all_paths = list_files(sys)?;
    let mut markdown = BTreeMap::new();
    for path in all_paths.iter().filter(|path| is_markdown(path)) {
        let text = sys
            .read_to_string(path)
            .with_context(|| format!("cannot read {path}"))?;
        markdown.insert(path.clone(), text);
    }
    let adrs: BTreeMap<String, String> = markdown
        .iter()
        .filter(|(path, _)| is_adr(path))
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect();
    let index = markdown.get(ADR_INDEX).map_or("", String::as_str);
    let mut problems = link_problems(&markdown, &all_paths);
    problems.extend(missing_readmes(&all_paths));
    problems.extend(adr_index_problems(index, &adrs));
    for problem in &problems {
        let _ = writeln!(out, "{problem}");
    }
    Ok(problems.is_empty())
}

/// The Markdown text with the lines of fenced code blocks emptied, so line numbers stay the same.
fn without_fences(markdown: &str) -> String {
    let mut fenced = false;
    let lines: Vec<&str> = markdown
        .lines()
        .map(|line| {
            let fence =
                line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
            fenced ^= fence;
            if fence || fenced { "" } else { line }
        })
        .collect();
    lines.join("\n")
}

/// Joins a relative target to a folder, resolving `.` and `..`; `None` when it leaves the repository.
fn resolve(folder: &str, target: &str) -> Option<String> {
    let mut segments: Vec<&str> = folder
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            other => segments.push(other),
        }
    }
    Some(segments.join("/"))
}

/// A file in the list, or a folder containing one.
fn exists(target: &str, all_paths: &[String]) -> bool {
    let folder = format!("{target}/");
    all_paths
        .iter()
        .any(|path| path == target || path.starts_with(&folder))
}

fn is_markdown(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|extension| extension == "md")
}

fn is_adr(path: &str) -> bool {
    path.strip_prefix("docs/adr/").is_some_and(|name| {
        let bytes = name.as_bytes();
        bytes.len() > 5 && bytes[..4].iter().all(u8::is_ascii_digit) && bytes[4] == b'-'
    })
}

fn first_word(text: &str) -> String {
    text.trim()
        .trim_start_matches('*')
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use std::collections::{BTreeMap, HashSet};

    const LS_FILES: &str = "git ls-files --cached --others --exclude-standard";

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    fn files(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect()
    }

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| (*path).to_owned()).collect()
    }

    fn problems_in(entries: &[(&str, &str)], extra: &[&str]) -> Vec<String> {
        let files = files(entries);
        let mut all: Vec<String> = files.keys().cloned().collect();
        all.extend(paths(extra));
        link_problems(&files, &all)
    }

    #[test]
    fn slug_lowercases_and_hyphenates() {
        assert_eq!(slug("Phase 0 — Spikes"), "phase-0--spikes");
    }

    #[test]
    fn slug_uses_link_text() {
        assert_eq!(
            slug("7.2 Segment model — [ADR-0012](x.md)"),
            "72-segment-model--adr-0012"
        );
    }

    #[test]
    fn slug_drops_code_ticks_and_apostrophes() {
        assert_eq!(
            slug("Binaries under Slint's Royalty-free licence"),
            "binaries-under-slints-royalty-free-licence"
        );
        assert_eq!(slug("`cargo xtask` *now*"), "cargo-xtask-now");
    }

    #[test]
    fn slug_keeps_non_ascii_letters_and_underscores() {
        assert_eq!(slug("コマ"), "コマ");
        assert_eq!(slug("Ünïcode café"), "ünïcode-café");
        assert_eq!(slug("check_budget"), "check_budget");
    }

    #[test]
    fn slug_keeps_combining_marks() {
        assert_eq!(slug("Cafe\u{301}!"), "cafe\u{301}");
        assert_eq!(slug("か\u{3099}"), "か\u{3099}");
    }

    #[test]
    fn duplicate_headings_get_suffixes() {
        assert_eq!(
            anchors("## Notes\n## Notes\n## Notes\n## Notes 1\n"),
            set(&["notes", "notes-1", "notes-2", "notes-1-1"])
        );
    }

    #[test]
    fn headings_in_code_fences_are_ignored() {
        assert_eq!(
            anchors("```\n# Not\n```\n~~~\n# Also\n~~~\n# Yes\n"),
            set(&["yes"])
        );
    }

    #[test]
    fn crlf_headings_are_parsed() {
        assert_eq!(anchors("# One\r\n## Two\r\n"), set(&["one", "two"]));
    }

    #[test]
    fn hashes_without_a_space_are_not_headings() {
        assert!(anchors("#hashtag\n####### seven\n").is_empty());
    }

    #[test]
    fn links_skip_urls_and_code() {
        let found =
            links("[a](https://x.org) [b](mailto:x) `[c](d.md)`\n```\n[e](f.md)\n```\n[g](h.md)\n");
        assert_eq!(
            found,
            vec![Link {
                line: 5,
                target: "h.md".to_owned()
            }]
        );
    }

    #[test]
    fn links_span_wrapped_text() {
        assert_eq!(
            links("x\nsee the [testing\nstrategy](a.md) now\n"),
            vec![Link {
                line: 3,
                target: "a.md".to_owned()
            }]
        );
    }

    #[test]
    fn code_spans_across_lines_hide_links() {
        assert_eq!(
            links("`a\n[b](c.md)` [e](f.md)\n"),
            vec![Link {
                line: 2,
                target: "f.md".to_owned()
            }]
        );
    }

    #[test]
    fn links_include_reference_definitions() {
        let found = links("[x]: ../b.md\n  [y]: <c d.md>\n[z]: https://x.org\n[^1]: a footnote\n");
        assert_eq!(
            found,
            vec![
                Link {
                    line: 1,
                    target: "../b.md".to_owned()
                },
                Link {
                    line: 2,
                    target: "c d.md".to_owned()
                }
            ]
        );
    }

    #[test]
    fn links_accept_angle_targets_and_single_quoted_titles() {
        let targets: Vec<String> = links("[a](<b c.md>) [d](e.md 'title')")
            .into_iter()
            .map(|link| link.target)
            .collect();
        assert_eq!(targets, vec!["b c.md", "e.md"]);
    }

    #[test]
    fn links_include_images_and_titles() {
        let targets: Vec<String> = links("![i](img.png) [t](a.md \"title\")")
            .into_iter()
            .map(|link| link.target)
            .collect();
        assert_eq!(targets, vec!["img.png", "a.md"]);
    }

    #[test]
    fn broken_file_link_is_reported() {
        assert_eq!(
            problems_in(&[("docs/a.md", "x\ny\n[b](../b.md)")], &[]),
            vec!["docs/a.md:3: missing file ../b.md"]
        );
    }

    #[test]
    fn broken_anchor_is_reported() {
        assert_eq!(
            problems_in(
                &[("a.md", "[x](b.md#nope) [y](b.md#yes)"), ("b.md", "# Yes")],
                &[]
            ),
            vec!["a.md:1: missing anchor b.md#nope"]
        );
    }

    #[test]
    fn same_file_anchor_resolves() {
        assert_eq!(
            problems_in(&[("a.md", "# Intro\n[x](#intro) [y](#outro)")], &[]),
            vec!["a.md:2: missing anchor #outro"]
        );
    }

    #[test]
    fn links_resolve_relative_to_file_folder() {
        let entries = [
            ("docs/adr/x.md", "[r](../README.md) [s](./y.md)"),
            ("docs/README.md", ""),
            ("docs/adr/y.md", ""),
        ];
        assert!(problems_in(&entries, &[]).is_empty());
    }

    #[test]
    fn links_to_folders_resolve() {
        assert!(
            problems_in(
                &[("docs/a.md", "[d](design/) [e](design)")],
                &["docs/design/README.md"]
            )
            .is_empty()
        );
    }

    #[test]
    fn links_outside_the_repository_are_reported() {
        assert_eq!(
            problems_in(&[("a.md", "[x](../../etc/passwd)")], &[]),
            vec!["a.md:1: missing file ../../etc/passwd"]
        );
    }

    #[test]
    fn anchors_into_other_files_are_not_checked() {
        assert!(problems_in(&[("a.md", "[x](src/lib.rs#L10)")], &["src/lib.rs"]).is_empty());
    }

    #[test]
    fn crate_without_readme_is_reported() {
        let found = missing_readmes(&paths(&[
            "Cargo.toml",
            "xtask/Cargo.toml",
            "crates/a/Cargo.toml",
            "crates/a/README.md",
        ]));
        assert_eq!(found, vec!["xtask has no README.md"]);
    }

    const INDEX: &str = "| ADR | Title | Status |\n|---|---|---|\n\
        | [0001](0001-a.md) | A | Accepted |\n\
        | [0002](0002-b.md) | B | Proposed — accepted only if S1 passes |\n";

    fn adrs(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        files(entries)
    }

    #[test]
    fn matching_index_has_no_problems() {
        let adrs = adrs(&[
            ("docs/adr/0001-a.md", "# A\n\n- **Status:** Accepted\n"),
            (
                "docs/adr/0002-b.md",
                "# B\n\n- **Status:** Proposed — accepted only if S1 passes\n",
            ),
        ]);
        assert!(adr_index_problems(INDEX, &adrs).is_empty());
    }

    #[test]
    fn index_prose_links_are_not_rows() {
        let index = format!("Format: [ADR-0001](0001-a.md).\n\n{INDEX}");
        let adrs = adrs(&[("docs/adr/0001-a.md", "- **Status:** Accepted\n")]);
        assert!(adr_index_problems(&index, &adrs).is_empty());
    }

    #[test]
    fn adr_missing_from_index_is_reported() {
        let adrs = adrs(&[("docs/adr/0003-c.md", "- **Status:** Accepted\n")]);
        assert_eq!(
            adr_index_problems(INDEX, &adrs),
            vec!["docs/adr/README.md: 0003-c.md is missing from the index"]
        );
    }

    #[test]
    fn index_status_mismatch_is_reported() {
        let adrs = adrs(&[("docs/adr/0001-a.md", "- **Status:** Proposed\n")]);
        assert_eq!(
            adr_index_problems(INDEX, &adrs),
            vec!["docs/adr/README.md: 0001-a.md is Accepted in the index but Proposed in the ADR"]
        );
    }

    #[test]
    fn adr_without_status_is_reported() {
        let adrs = adrs(&[("docs/adr/0001-a.md", "# A\n")]);
        assert_eq!(
            adr_index_problems(INDEX, &adrs),
            vec!["docs/adr/0001-a.md: no **Status:** line"]
        );
    }

    #[test]
    fn adr_paths_are_recognised() {
        assert!(is_adr("docs/adr/0001-a.md"));
        assert!(!is_adr("docs/adr/README.md"));
        assert!(!is_adr("docs/adr/abcd-x.md"));
        assert!(!is_adr("docs/adr/0001.md"));
        assert!(!is_adr("docs/adr/1234-"));
        assert!(!is_adr("docs/other/0001-a.md"));
        assert!(!is_adr("docs/adr/abcü.md"));
    }

    #[test]
    fn check_reports_adr_index_problems() {
        let mut sys = FakeSystem::default()
            .with_capture(LS_FILES, "docs/adr/README.md\ndocs/adr/0001-a.md\n")
            .with_file(
                "docs/adr/README.md",
                "| ADR | Title | Status |\n|---|---|---|\n| [0001](0001-a.md) | A | Proposed |\n",
            )
            .with_file("docs/adr/0001-a.md", "- **Status:** Accepted\n");
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "docs/adr/README.md: 0001-a.md is Proposed in the index but Accepted in the ADR\n"
        );
    }

    #[test]
    fn check_passes_on_clean_docs() {
        let mut sys = FakeSystem::default()
            .with_capture(LS_FILES, "README.md\ndocs/adr/README.md\ndocs/adr/0001-a.md\nxtask/Cargo.toml\nxtask/README.md\n")
            .with_file("README.md", "# Koma\n[adr](docs/adr/README.md#adrs)\n")
            .with_file("docs/adr/README.md", "# ADRs\n| ADR | Title | Status |\n|---|---|---|\n| [0001](0001-a.md) | A | Accepted |\n")
            .with_file("docs/adr/0001-a.md", "# A\n- **Status:** Accepted\n")
            .with_file("xtask/README.md", "# xtask\n");
        let mut out = Vec::new();
        assert!(check(&mut sys, &mut out).unwrap());
        assert!(out.is_empty());
    }

    #[test]
    fn check_reports_every_problem() {
        let mut sys = FakeSystem::default()
            .with_capture(LS_FILES, "README.md\nxtask/Cargo.toml\n")
            .with_file("README.md", "[x](gone.md)\n");
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "README.md:1: missing file gone.md\nxtask has no README.md\n"
        );
    }

    #[test]
    fn check_fails_when_a_file_cannot_be_read() {
        let mut sys = FakeSystem::default().with_capture(LS_FILES, "gone.md\n");
        assert_eq!(
            check(&mut sys, &mut Vec::new()).unwrap_err().to_string(),
            "cannot read gone.md"
        );
    }

    #[test]
    fn check_fails_when_files_cannot_be_listed() {
        let mut sys = FakeSystem::default().with_failed_capture(LS_FILES, "not a git repository");
        assert!(check(&mut sys, &mut Vec::new()).is_err());
    }
}
