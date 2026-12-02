//! The boundary between the checks and the machine.

use anyhow::{Context, bail};
use std::io;
use std::time::Duration;

/// How a command whose output went to the terminal ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOutcome {
    /// Whether the command exited successfully.
    pub success: bool,
    /// How long it ran.
    pub elapsed: Duration,
}

/// The result of a command whose output was captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Whether the command exited successfully.
    pub success: bool,
    /// Its standard output.
    pub stdout: String,
    /// Its standard error.
    pub stderr: String,
}

/// Processes and files, with paths relative to the workspace root.
///
/// Implementations hold no decisions: those live in the helpers below and in the checks.
pub trait System {
    /// Runs `program` with `args`, its output streamed to the terminal.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    fn run(&mut self, program: &str, args: &[String]) -> io::Result<RunOutcome>;

    /// Runs `program` with `args` and captures its output.
    ///
    /// # Errors
    /// Fails when the program cannot be started.
    fn capture(&mut self, program: &str, args: &[String]) -> io::Result<Captured>;

    /// Reads a UTF-8 file.
    ///
    /// # Errors
    /// Fails when the file cannot be read.
    fn read_to_string(&self, path: &str) -> io::Result<String>;

    /// Writes a file, creating its folder when needed.
    ///
    /// # Errors
    /// Fails when the folder or the file cannot be written.
    fn write(&mut self, path: &str, contents: &str) -> io::Result<()>;
}

/// Runs a command and returns its standard output.
///
/// # Errors
/// Fails when the command cannot start or exits unsuccessfully; the message carries its standard error.
pub fn stdout_of(sys: &mut dyn System, program: &str, args: &[&str]) -> anyhow::Result<String> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let captured = sys
        .capture(program, &args)
        .with_context(|| format!("cannot start {program}"))?;
    if !captured.success {
        bail!(
            "`{program} {}` failed: {}",
            args.join(" "),
            captured.stderr.trim()
        );
    }
    Ok(captured.stdout)
}

/// Lists the files git tracks or would track (untracked files that are not ignored).
///
/// # Errors
/// Fails when git fails.
pub fn list_files(sys: &mut dyn System) -> anyhow::Result<Vec<String>> {
    let listing = stdout_of(
        sys,
        "git",
        &["ls-files", "--cached", "--others", "--exclude-standard"],
    )?;
    Ok(listing.lines().map(str::to_owned).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    #[test]
    fn stdout_of_returns_stdout_on_success() {
        let mut sys = FakeSystem::default().with_capture("git status", "clean\n");
        assert_eq!(stdout_of(&mut sys, "git", &["status"]).unwrap(), "clean\n");
        assert_eq!(sys.commands, vec!["git status".to_owned()]);
    }

    #[test]
    fn stdout_of_fails_with_stderr() {
        let mut sys = FakeSystem::default().with_failed_capture("git diff x", "bad revision 'x'\n");
        let error = stdout_of(&mut sys, "git", &["diff", "x"]).unwrap_err();
        assert_eq!(error.to_string(), "`git diff x` failed: bad revision 'x'");
    }

    #[test]
    fn stdout_of_fails_when_program_cannot_start() {
        let error = stdout_of(&mut FakeSystem::default(), "nope", &[]).unwrap_err();
        assert!(error.to_string().starts_with("cannot start nope"));
    }

    #[test]
    fn list_files_returns_one_path_per_line() {
        let mut sys = FakeSystem::default().with_capture(
            "git ls-files --cached --others --exclude-standard",
            "a.rs\ndocs/b.md\n",
        );
        assert_eq!(
            list_files(&mut sys).unwrap(),
            vec!["a.rs".to_owned(), "docs/b.md".to_owned()]
        );
    }
}
