//! Coverage exclusions: the table in `docs/testing/coverage-exclusions.md` is the single source of the
//! coverage regex and the mutation-testing excludes.

use crate::system::{System, list_files};
use anyhow::Context;
use std::collections::BTreeSet;
use std::io::Write;

/// Where the exclusion table lives, relative to the workspace root.
pub const PATH: &str = "docs/testing/coverage-exclusions.md";

/// One excluded file pattern and why it is excluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exclusion {
    /// A path glob relative to the workspace root: `*` matches within one folder, `**/` any folders.
    pub glob: String,
    /// Why the files hold no logic worth measuring.
    pub reason: String,
}

/// Reads the exclusion table. The first two table lines are the header and the separator.
///
/// # Errors
/// Returns every problem found, one message per problem, each naming its line.
pub fn parse_table(markdown: &str) -> Result<Vec<Exclusion>, Vec<String>> {
    let mut exclusions = Vec::new();
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    let rows = markdown
        .lines()
        .enumerate()
        .filter(|(_, line)| line.trim_start().starts_with('|'))
        .skip(2);
    for (index, line) in rows {
        let number = index + 1;
        match parse_row(line) {
            Ok(exclusion) if !seen.insert(exclusion.glob.clone()) => {
                problems.push(format!("line {number}: duplicate path {}", exclusion.glob));
            }
            Ok(exclusion) => exclusions.push(exclusion),
            Err(problem) => problems.push(format!("line {number}: {problem}")),
        }
    }
    if problems.is_empty() {
        Ok(exclusions)
    } else {
        Err(problems)
    }
}

fn parse_row(line: &str) -> Result<Exclusion, &'static str> {
    let cells: Vec<&str> = line
        .trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect();
    let [path, reason, date] = cells.as_slice() else {
        return Err("expected 3 cells: path, reason, date");
    };
    let glob = path
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .filter(|glob| !glob.is_empty());
    let Some(glob) = glob else {
        return Err("the path must be in backticks");
    };
    if reason.is_empty() {
        return Err("the reason is empty");
    }
    if date.is_empty() {
        return Err("the date is empty");
    }
    Ok(Exclusion {
        glob: glob.to_owned(),
        reason: (*reason).to_owned(),
    })
}

/// Reads and parses the exclusion table.
///
/// # Errors
/// Fails when the table cannot be read or has problems (`check` reports them one by one).
pub fn load(sys: &dyn System) -> anyhow::Result<Vec<Exclusion>> {
    let table = sys
        .read_to_string(PATH)
        .with_context(|| format!("cannot read {PATH}"))?;
    parse_table(&table)
        .map_err(|problems| anyhow::anyhow!("{PATH} is invalid: {}", problems.join("; ")))
}

/// Checks that every glob matches at least one of `files` (paths with either separator).
#[must_use]
pub fn validate(exclusions: &[Exclusion], files: &[String]) -> Vec<String> {
    let files: Vec<Vec<String>> = files
        .iter()
        .map(|file| {
            file.replace('\\', "/")
                .split('/')
                .map(str::to_owned)
                .collect()
        })
        .collect();
    exclusions
        .iter()
        .filter(|exclusion| {
            let glob: Vec<&str> = exclusion.glob.split('/').collect();
            !files.iter().any(|file| {
                path_matches(&glob, &file.iter().map(String::as_str).collect::<Vec<_>>())
            })
        })
        .map(|exclusion| format!("{} matches no file", exclusion.glob))
        .collect()
}

/// The `--ignore-filename-regex` for `cargo llvm-cov`, or `None` when nothing is excluded (an empty regex
/// would exclude every file).
#[must_use]
pub fn coverage_regex(exclusions: &[Exclusion]) -> Option<String> {
    if exclusions.is_empty() {
        return None;
    }
    let globs: Vec<String> = exclusions
        .iter()
        .map(|exclusion| glob_pattern(&exclusion.glob))
        .collect();
    Some(format!(r"(^|[/\\])({})$", globs.join("|")))
}

/// Validates the table against the files in the repository and reports each problem; returns the exclusions
/// when there are none.
///
/// # Errors
/// Fails when the table cannot be read or git cannot list the files.
pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<Option<Vec<Exclusion>>> {
    let table = sys
        .read_to_string(PATH)
        .with_context(|| format!("cannot read {PATH}"))?;
    let (exclusions, problems) = match parse_table(&table) {
        Ok(exclusions) => {
            let problems = validate(&exclusions, &list_files(sys)?);
            (exclusions, problems)
        }
        Err(problems) => (Vec::new(), problems),
    };
    for problem in &problems {
        let _ = writeln!(out, "{PATH}: {problem}");
    }
    Ok(problems.is_empty().then_some(exclusions))
}

/// Translates a glob into a regex fragment that accepts `/` and `\` as separators. The syntax is valid both
/// for the `regex` crate and for LLVM's POSIX-style engine, which `llvm-cov` uses.
fn glob_pattern(glob: &str) -> String {
    let mut pattern = String::new();
    let mut rest = glob;
    while let Some(next) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("**/") {
            pattern.push_str(r"([^/\\]+[/\\])*");
            rest = after;
            continue;
        }
        match next {
            '*' => pattern.push_str(r"[^/\\]*"),
            '/' => pattern.push_str(r"[/\\]"),
            other => {
                if r"\.+*?()|[]{}^$".contains(other) {
                    pattern.push('\\');
                }
                pattern.push(other);
            }
        }
        rest = &rest[next.len_utf8()..];
    }
    pattern
}

/// Matches path segments against glob segments; a `**` segment matches any number of segments.
fn path_matches(glob: &[&str], path: &[&str]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| path_matches(rest, &path[skip..])),
        Some((segment, rest)) => path.split_first().is_some_and(|(first, tail)| {
            segment_matches(segment, first) && path_matches(rest, tail)
        }),
    }
}

/// Matches one segment; `*` matches any run of characters within it.
fn segment_matches(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((prefix, rest)) => text.strip_prefix(prefix).is_some_and(|text| {
            text.char_indices()
                .map(|(index, _)| index)
                .chain([text.len()])
                .any(|index| segment_matches(rest, &text[index..]))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;
    use regex::Regex;

    const LS_FILES: &str = "git ls-files --cached --others --exclude-standard";
    const TABLE: &str = "# Coverage exclusions

Intro text.

| Path (glob) | Reason | Added in |
|---|---|---|
| `xtask/src/main.rs` | wiring | 2026-12-03 |
| `xtask/src/real_system.rs` | process and file calls | 2026-12-03 |
";

    fn exclusion(glob: &str, reason: &str) -> Exclusion {
        Exclusion {
            glob: glob.to_owned(),
            reason: reason.to_owned(),
        }
    }

    fn table(rows: &str) -> String {
        format!("| Path (glob) | Reason | Added in |\n|---|---|---|\n{rows}")
    }

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn parse_table_reads_rows() {
        assert_eq!(
            parse_table(TABLE),
            Ok(vec![
                exclusion("xtask/src/main.rs", "wiring"),
                exclusion("xtask/src/real_system.rs", "process and file calls"),
            ])
        );
    }

    #[test]
    fn row_without_backticked_path_is_rejected() {
        let result = parse_table(&table("| xtask/src/main.rs | wiring | 2026-12-03 |\n"));
        assert_eq!(
            result,
            Err(vec!["line 3: the path must be in backticks".to_owned()])
        );
    }

    #[test]
    fn row_without_reason_is_rejected() {
        let result = parse_table(&table("| `a.rs` |  | 2026-12-03 |\n"));
        assert_eq!(result, Err(vec!["line 3: the reason is empty".to_owned()]));
    }

    #[test]
    fn row_without_date_is_rejected() {
        let result = parse_table(&table("| `a.rs` | wiring |  |\n"));
        assert_eq!(result, Err(vec!["line 3: the date is empty".to_owned()]));
    }

    #[test]
    fn row_with_missing_cells_is_rejected() {
        let result = parse_table(&table("| `a.rs` | wiring |\n"));
        assert_eq!(
            result,
            Err(vec![
                "line 3: expected 3 cells: path, reason, date".to_owned()
            ])
        );
    }

    #[test]
    fn duplicate_glob_is_rejected() {
        let result = parse_table(&table(
            "| `a.rs` | wiring | 2026-12-03 |\n| `a.rs` | again | 2026-12-03 |\n",
        ));
        assert_eq!(result, Err(vec!["line 4: duplicate path a.rs".to_owned()]));
    }

    #[test]
    fn all_problems_are_reported() {
        let result = parse_table(&table(
            "| a.rs | wiring | 2026-12-03 |\n| `b.rs` |  | 2026-12-03 |\n",
        ));
        assert_eq!(result.unwrap_err().len(), 2);
    }

    #[test]
    fn glob_matching_no_file_is_rejected() {
        let problems = validate(
            &[exclusion("xtask/src/gone.rs", "r")],
            &paths(&["xtask/src/main.rs"]),
        );
        assert_eq!(
            problems,
            vec!["xtask/src/gone.rs matches no file".to_owned()]
        );
    }

    #[test]
    fn glob_matching_a_file_is_accepted() {
        let problems = validate(
            &[exclusion("xtask/src/main.rs", "r")],
            &paths(&["xtask/src/main.rs"]),
        );
        assert!(problems.is_empty());
    }

    #[test]
    fn windows_file_paths_are_matched() {
        let problems = validate(
            &[exclusion("xtask/src/main.rs", "r")],
            &paths(&["xtask\\src\\main.rs"]),
        );
        assert!(problems.is_empty());
    }

    #[test]
    fn star_matches_within_one_segment() {
        let glob = [exclusion("xtask/src/*.rs", "r")];
        assert!(validate(&glob, &paths(&["xtask/src/a.rs"])).is_empty());
        assert_eq!(validate(&glob, &paths(&["xtask/src/x/a.rs"])).len(), 1);
    }

    #[test]
    fn double_star_matches_any_depth() {
        let glob = [exclusion("**/out/*.rs", "r")];
        assert!(validate(&glob, &paths(&["a/b/out/c.rs"])).is_empty());
        assert!(validate(&glob, &paths(&["out/c.rs"])).is_empty());
        assert_eq!(validate(&glob, &paths(&["a/b/c.rs"])).len(), 1);
    }

    #[test]
    fn star_matches_part_of_a_segment() {
        let glob = [exclusion("xtask/src/real_*.rs", "r")];
        assert!(validate(&glob, &paths(&["xtask/src/real_system.rs"])).is_empty());
        assert_eq!(
            validate(&glob, &paths(&["xtask/src/fake_system.rs"])).len(),
            1
        );
        assert_eq!(
            validate(&glob, &paths(&["xtask/src/real_system.rs/x"])).len(),
            1
        );
    }

    #[test]
    fn glob_dots_are_literal() {
        let glob = [exclusion("a.rs", "r")];
        assert_eq!(validate(&glob, &paths(&["axrs"])).len(), 1);
    }

    #[test]
    fn regex_matches_both_separators() {
        let regex =
            Regex::new(&coverage_regex(&[exclusion("xtask/src/main.rs", "r")]).unwrap()).unwrap();
        assert!(regex.is_match("/w/koma/xtask/src/main.rs"));
        assert!(regex.is_match(r"C:\w\koma\xtask\src\main.rs"));
        assert!(!regex.is_match("/w/koma/xtask/src/cli.rs"));
        assert!(!regex.is_match("/w/koma/xtask/src/main.rs.bak"));
        assert!(!regex.is_match("/w/notxtask/src/main.rs"));
    }

    #[test]
    fn regex_escapes_metacharacters() {
        let regex = Regex::new(&coverage_regex(&[exclusion("a+b.rs", "r")]).unwrap()).unwrap();
        assert!(regex.is_match("/w/a+b.rs"));
        assert!(!regex.is_match("/w/aab.rs"));
        assert!(!regex.is_match("/w/a+bxrs"));
    }

    #[test]
    fn regex_star_stays_within_a_segment() {
        let regex = Regex::new(&coverage_regex(&[exclusion("src/*.rs", "r")]).unwrap()).unwrap();
        assert!(regex.is_match(r"C:\w\src\a.rs"));
        assert!(!regex.is_match("/w/src/x/a.rs"));
    }

    #[test]
    fn regex_double_star_spans_folders() {
        let regex = Regex::new(&coverage_regex(&[exclusion("**/out/*.rs", "r")]).unwrap()).unwrap();
        assert!(regex.is_match("/w/target/debug/build/x/out/a.rs"));
        assert!(regex.is_match(r"C:\w\out\a.rs"));
        assert!(!regex.is_match("/w/out/x/a.rs"));
    }

    #[test]
    fn regex_uses_posix_syntax_for_llvm_cov() {
        // llvm-cov applies the regex with LLVM's POSIX-style engine: no `(?:` groups, no escapes of
        // characters that are not special in POSIX extended regexes.
        let regex = coverage_regex(&[exclusion("**/a-b#c.rs", "r")]).unwrap();
        assert!(!regex.contains("(?"));
        assert!(!regex.contains(r"\-") && !regex.contains(r"\#"));
    }

    #[test]
    fn regex_joins_every_glob() {
        let regex =
            Regex::new(&coverage_regex(&[exclusion("a.rs", "r"), exclusion("b.rs", "r")]).unwrap())
                .unwrap();
        assert!(regex.is_match("/w/a.rs"));
        assert!(regex.is_match("/w/b.rs"));
    }

    #[test]
    fn no_exclusions_gives_no_regex() {
        assert_eq!(coverage_regex(&[]), None);
    }

    #[test]
    fn load_returns_the_exclusions() {
        let sys = FakeSystem::default().with_file(PATH, TABLE);
        assert_eq!(load(&sys).unwrap().len(), 2);
    }

    #[test]
    fn load_rejects_invalid_table() {
        let sys = FakeSystem::default().with_file(PATH, &table("| a.rs | r | d |\n"));
        let error = load(&sys).unwrap_err().to_string();
        assert_eq!(
            error,
            "docs/testing/coverage-exclusions.md is invalid: line 3: the path must be in backticks"
        );
    }

    #[test]
    fn load_fails_when_table_is_missing() {
        assert!(load(&FakeSystem::default()).is_err());
    }

    #[test]
    fn check_passes_on_valid_table() {
        let mut sys = FakeSystem::default()
            .with_file(PATH, TABLE)
            .with_capture(LS_FILES, "xtask/src/main.rs\nxtask/src/real_system.rs\n");
        let mut out = Vec::new();
        assert_eq!(check(&mut sys, &mut out).unwrap().unwrap().len(), 2);
        assert!(out.is_empty());
    }

    #[test]
    fn check_reports_problems_and_fails() {
        let mut sys = FakeSystem::default()
            .with_file(PATH, TABLE)
            .with_capture(LS_FILES, "xtask/src/main.rs\n");
        let mut out = Vec::new();
        assert_eq!(check(&mut sys, &mut out).unwrap(), None);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "docs/testing/coverage-exclusions.md: xtask/src/real_system.rs matches no file\n"
        );
    }

    #[test]
    fn check_reports_table_errors_and_fails() {
        let mut sys = FakeSystem::default().with_file(PATH, &table("| a.rs | r | d |\n"));
        let mut out = Vec::new();
        assert_eq!(check(&mut sys, &mut out).unwrap(), None);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "docs/testing/coverage-exclusions.md: line 3: the path must be in backticks\n"
        );
    }

    #[test]
    fn check_fails_when_file_list_fails() {
        let mut sys = FakeSystem::default()
            .with_file(PATH, TABLE)
            .with_failed_capture(LS_FILES, "not a git repository");
        assert!(check(&mut sys, &mut Vec::new()).is_err());
    }
}
