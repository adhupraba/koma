//! Release checks run before the release workflow builds anything (ADR-0034).

use crate::system::System;
use anyhow::Context;
use std::io::Write;

/// Checks that `tag` is `v` followed by the workspace `version`.
///
/// # Errors
/// Returns a message naming both values when the tag lacks the `v` prefix or names another version.
pub fn check_tag(tag: &str, version: &str) -> Result<(), String> {
    let Some(tag_version) = tag.strip_prefix('v') else {
        return Err(format!(
            "tag `{tag}` must start with `v` and name workspace version `{version}`"
        ));
    };
    if tag_version == version {
        Ok(())
    } else {
        Err(format!(
            "tag `{tag}` does not match workspace version `{version}`"
        ))
    }
}

/// Checks the tag against the workspace version, then that `HEAD` is reachable from `origin/main`.
///
/// Returns `false` after printing the reason when a check fails.
///
/// # Errors
/// Fails when git cannot be started.
pub fn check(
    tag: &str,
    version: &str,
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<bool> {
    if let Err(message) = check_tag(tag, version) {
        let _ = writeln!(out, "[FAILED] {message}");
        return Ok(false);
    }
    let args = ["merge-base", "--is-ancestor", "HEAD", "origin/main"].map(str::to_owned);
    let on_main = sys
        .capture("git", &args)
        .context("cannot start git")?
        .success;
    if !on_main {
        let _ = writeln!(out, "[FAILED] tag `{tag}` is not on origin/main");
        return Ok(false);
    }
    let _ = writeln!(
        out,
        "[ok] tag `{tag}` matches version {version} and is on origin/main"
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const ANCESTOR: &str = "git merge-base --is-ancestor HEAD origin/main";

    #[test]
    fn tag_must_match_workspace_version() {
        let error = check_tag("v0.2.0", "0.1.0").unwrap_err();
        assert!(
            error.contains("v0.2.0") && error.contains("0.1.0"),
            "{error}"
        );
        assert_eq!(check_tag("v0.1.0", "0.1.0"), Ok(()));
    }

    #[test]
    fn tag_needs_v_prefix() {
        let error = check_tag("0.1.0", "0.1.0").unwrap_err();
        assert!(
            error.contains("`0.1.0`") && error.contains("start with `v`"),
            "{error}"
        );
    }

    #[test]
    fn matching_tag_on_main_passes() {
        let mut sys = FakeSystem::default().with_capture(ANCESTOR, "");
        let mut out = Vec::new();
        assert!(check("v0.1.0", "0.1.0", &mut sys, &mut out).unwrap());
        assert_eq!(sys.commands, [ANCESTOR]);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "[ok] tag `v0.1.0` matches version 0.1.0 and is on origin/main\n"
        );
    }

    #[test]
    fn tag_not_on_main_fails() {
        let mut sys = FakeSystem::default().with_failed_capture(ANCESTOR, "");
        let mut out = Vec::new();
        assert!(!check("v0.1.0", "0.1.0", &mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "[FAILED] tag `v0.1.0` is not on origin/main\n"
        );
    }

    #[test]
    fn wrong_tag_fails_without_running_git() {
        let mut sys = FakeSystem::default();
        let mut out = Vec::new();
        assert!(!check("v0.2.0", "0.1.0", &mut sys, &mut out).unwrap());
        assert!(sys.commands.is_empty());
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("[FAILED] ") && text.contains("v0.2.0") && text.contains("0.1.0"));
    }

    #[test]
    fn unstartable_git_is_an_error() {
        let error = check(
            "v0.1.0",
            "0.1.0",
            &mut FakeSystem::default(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "cannot start git");
    }
}
