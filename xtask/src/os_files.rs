//! Source files that only one system compiles: their names, which keep the mutation gate of the other systems away from
//! them, and the check that the names tell the truth (ADR-0061).

use crate::system::{System, list_files};
use crate::tools::HostOs;
use anyhow::Context;
use regex::Regex;
use std::io::Write;
use std::sync::LazyLock;

/// The systems, the names of their source files without `.rs`, which are also those of the modules, and of the systems
/// in `target_os`.
const MODULES: [(HostOs, &str); 3] = [
    (HostOs::Linux, "linux"),
    (HostOs::MacOs, "macos"),
    (HostOs::Windows, "windows"),
];

/// The names of the files that `os` does not compile. cargo-mutants does not read `cfg`, so it would count every
/// mutant in them as missed; each is tested on its own system.
pub fn of_other_systems(os: HostOs) -> impl Iterator<Item = String> {
    MODULES
        .into_iter()
        .filter(move |(compiled_on, _)| *compiled_on != os)
        .map(|(_, module)| format!("{module}.rs"))
}

/// A module declared directly below a `cfg` for one system: the system and the module.
#[allow(clippy::expect_used)] // invariant: constant pattern
static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*#\[cfg\(target_os = "(\w+)"\)\]\s*^\s*(?:pub(?:\([^)]*\))? )?mod (\w+);"#)
        .expect("invariant: constant pattern")
});

/// Whether `source` declares `module` directly below `#[cfg(target_os = "module")]`.
fn declares(source: &str, module: &str) -> bool {
    DECLARATION
        .captures_iter(source)
        .any(|found| found.extract().1 == [module, module])
}

/// The files that may declare the modules in `folder`.
fn parents(folder: &str) -> [String; 4] {
    [
        format!("{folder}/lib.rs"),
        format!("{folder}/main.rs"),
        format!("{folder}/mod.rs"),
        format!("{folder}.rs"),
    ]
}

/// Prints every file with the name of a system that is not declared for this system only; true when there is none.
/// Without the declaration all systems compile the file, but only one tests its mutants.
///
/// # Errors
/// Fails when git cannot list the files or a file cannot be read.
pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    let files = list_files(sys)?;
    let mut clean = true;
    for path in &files {
        let Some((folder, name)) = path.rsplit_once('/') else {
            continue;
        };
        for (_, module) in MODULES {
            if name != format!("{module}.rs") {
                continue;
            }
            let mut declared = false;
            for parent in parents(folder)
                .iter()
                .filter(|parent| files.contains(parent))
            {
                let source = sys
                    .read_to_string(parent)
                    .with_context(|| format!("cannot read {parent}"))?;
                declared |= declares(&source, module);
            }
            if !declared {
                clean = false;
                let _ = writeln!(
                    out,
                    "{path}: declare it as `#[cfg(target_os = \"{module}\")] mod {module};` or rename it (ADR-0061)"
                );
            }
        }
    }
    Ok(clean)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const LS_FILES: &str = "git ls-files --cached --others --exclude-standard";

    /// Checks a repository with these files.
    fn run(files: &[(&str, &str)]) -> (bool, String) {
        let listed: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let mut sys = FakeSystem::default().with_capture(LS_FILES, &listed.join("\n"));
        for (path, source) in files {
            sys = sys.with_file(path, source);
        }
        let mut out = Vec::new();
        let clean = check(&mut sys, &mut out).unwrap();
        (clean, String::from_utf8(out).unwrap())
    }

    #[test]
    fn each_system_leaves_out_the_files_of_the_others() {
        for (os, others) in [
            (HostOs::Linux, ["macos.rs", "windows.rs"]),
            (HostOs::MacOs, ["linux.rs", "windows.rs"]),
            (HostOs::Windows, ["linux.rs", "macos.rs"]),
        ] {
            assert_eq!(of_other_systems(os).collect::<Vec<_>>(), others, "{os:?}");
        }
    }

    #[test]
    fn a_file_declared_for_its_system_passes() {
        for (parent, module) in [
            ("a/src/lib.rs", "a/src/linux.rs"),
            ("a/src/main.rs", "a/src/linux.rs"),
            ("a/src/b/mod.rs", "a/src/b/linux.rs"),
            ("a/src/b.rs", "a/src/b/linux.rs"),
        ] {
            for visible in ["", "pub ", "pub(crate) "] {
                let source =
                    format!("//! A.\n\n#[cfg(target_os = \"linux\")]\n{visible}mod linux;\n");
                let files = [(parent, source.as_str()), (module, "")];
                assert_eq!(run(&files), (true, String::new()), "{parent} {visible}");
            }
        }
    }

    #[test]
    fn a_file_that_other_systems_compile_is_reported() {
        for source in [
            "pub mod macos;\n",
            "#[cfg(target_os = \"linux\")]\npub mod macos;\n",
            "#[cfg(not(target_os = \"macos\"))]\npub mod macos;\n",
            "#[cfg(target_os = \"macos\")]\nmod other;\npub mod macos;\n",
            "// #[cfg(target_os = \"macos\")]\npub mod macos;\n",
            "",
        ] {
            let (clean, printed) = run(&[("a/src/lib.rs", source), ("a/src/macos.rs", "")]);
            assert!(!clean, "{source}");
            assert_eq!(
                printed,
                "a/src/macos.rs: declare it as `#[cfg(target_os = \"macos\")] mod macos;` or rename it (ADR-0061)\n"
            );
        }
    }

    #[test]
    fn every_undeclared_file_is_reported() {
        let (clean, printed) = run(&[
            ("a/src/linux.rs", ""),
            ("a/src/windows.rs", ""),
            ("windows.rs", ""),
            ("a/src/not_linux.rs", ""),
        ]);
        assert!(!clean);
        assert_eq!(printed.lines().count(), 2);
        assert!(printed.contains("a/src/linux.rs: ") && printed.contains("a/src/windows.rs: "));
    }

    #[test]
    fn check_fails_when_the_files_cannot_be_listed_or_read() {
        let mut sys = FakeSystem::default().with_failed_capture(LS_FILES, "not a git repository");
        assert!(check(&mut sys, &mut Vec::new()).is_err());
        let mut sys =
            FakeSystem::default().with_capture(LS_FILES, "a/src/lib.rs\na/src/linux.rs\n");
        let error = check(&mut sys, &mut Vec::new()).unwrap_err();
        assert_eq!(error.to_string(), "cannot read a/src/lib.rs");
    }
}
