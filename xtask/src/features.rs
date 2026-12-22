//! The list in `crates/koma-features` must follow the dependencies: an entry left behind by an upgrade builds a
//! version of its own that nothing else uses (ADR-0055).

use crate::system::System;
use anyhow::Context;
use std::collections::BTreeSet;
use std::io::Write;

/// The lock file, relative to the workspace root.
pub const LOCK: &str = "Cargo.lock";

/// The crate that only unifies features.
const UNIFIER: &str = "koma-features";

/// One message for each dependency of `koma-features` that no other package of `lock` has.
///
/// Cargo writes a dependency as the crate name, followed by the version where the lock file holds more than one, the
/// same way for every package, so equal entries are the same crate.
///
/// # Errors
/// Fails when `lock` is not a lock file with the crate in it.
pub fn problems(lock: &str) -> anyhow::Result<Vec<String>> {
    let table: toml::Table = lock.parse().context("Cargo.lock is not valid TOML")?;
    let packages = table
        .get("package")
        .and_then(toml::Value::as_array)
        .context("Cargo.lock lists no packages")?;
    let is_unifier =
        |package: &&toml::Value| package.get("name").and_then(toml::Value::as_str) == Some(UNIFIER);
    let unifier = packages
        .iter()
        .find(is_unifier)
        .context("Cargo.lock has no package koma-features")?;
    let used: BTreeSet<&str> = packages
        .iter()
        .filter(|package| !is_unifier(package))
        .flat_map(dependencies)
        .collect();
    Ok(dependencies(unifier)
        .filter(|dependency| !used.contains(dependency))
        .map(|dependency| {
            format!(
                "only koma-features depends on `{dependency}`: update or remove its entry (ADR-0055)"
            )
        })
        .collect())
}

/// The `dependencies` of one `[[package]]`.
fn dependencies(package: &toml::Value) -> impl Iterator<Item = &str> {
    package
        .get("dependencies")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(toml::Value::as_str)
}

/// Prints every stale entry; true when there is none.
///
/// # Errors
/// Fails when [`LOCK`] cannot be read or understood.
pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    let lock = sys
        .read_to_string(LOCK)
        .with_context(|| format!("cannot read {LOCK}"))?;
    let found = problems(&lock)?;
    for problem in &found {
        let _ = writeln!(out, "{problem}");
    }
    Ok(found.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    /// A lock file: `koma-features` depends on `unified`, another package on `used`.
    fn lock(unified: &[&str], used: &[&str]) -> String {
        format!(
            "version = 4\n\n\
             [[package]]\nname = \"koma-features\"\nversion = \"0.1.0\"\ndependencies = {unified:?}\n\n\
             [[package]]\nname = \"koma-core\"\nversion = \"0.1.0\"\ndependencies = {used:?}\n\n\
             [[package]]\nname = \"leaf\"\nversion = \"1.0.0\"\n"
        )
    }

    fn run(sys: &mut FakeSystem) -> (anyhow::Result<bool>, String) {
        let mut out = Vec::new();
        let result = check(sys, &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn entries_that_other_packages_use_pass() {
        let text = lock(&["log", "syn 3.0.1"], &["syn 3.0.1", "log", "extra"]);
        assert_eq!(problems(&text).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn an_entry_that_only_koma_features_uses_is_reported() {
        let text = lock(&["log", "old"], &["log"]);
        assert_eq!(
            problems(&text).unwrap(),
            ["only koma-features depends on `old`: update or remove its entry (ADR-0055)"]
        );
    }

    #[test]
    fn another_version_of_a_used_crate_is_reported() {
        let text = lock(&["syn 2.0.1"], &["syn 3.0.1"]);
        assert_eq!(problems(&text).unwrap().len(), 1);
    }

    #[test]
    fn a_lock_file_without_the_crate_is_an_error() {
        let text = "[[package]]\nname = \"leaf\"\nversion = \"1.0.0\"\n";
        let error = problems(text).unwrap_err().to_string();
        assert_eq!(error, "Cargo.lock has no package koma-features");
    }

    #[test]
    fn a_lock_file_without_packages_is_an_error() {
        assert!(problems("version = 4\n").is_err());
        assert!(problems("not toml").is_err());
    }

    #[test]
    fn check_passes_and_prints_nothing_for_a_current_list() {
        let mut sys = FakeSystem::default().with_file(LOCK, &lock(&["log"], &["log"]));
        let (result, printed) = run(&mut sys);
        assert!(result.unwrap());
        assert_eq!(printed, "");
    }

    #[test]
    fn check_prints_every_stale_entry_and_fails() {
        let mut sys = FakeSystem::default().with_file(LOCK, &lock(&["a", "b"], &[]));
        let (result, printed) = run(&mut sys);
        assert!(!result.unwrap());
        assert_eq!(printed.lines().count(), 2);
        assert!(printed.contains("`a`") && printed.contains("`b`"));
    }

    #[test]
    fn check_fails_on_a_lock_file_it_does_not_understand() {
        let mut sys = FakeSystem::default().with_file(LOCK, "version = 4\n");
        let (result, printed) = run(&mut sys);
        assert_eq!(
            result.unwrap_err().to_string(),
            "Cargo.lock lists no packages"
        );
        assert_eq!(printed, "");
    }

    #[test]
    fn check_fails_without_a_lock_file() {
        let (result, _) = run(&mut FakeSystem::default());
        assert_eq!(result.unwrap_err().to_string(), "cannot read Cargo.lock");
    }
}
